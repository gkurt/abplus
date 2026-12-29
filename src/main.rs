//! Opens any file and shows what is in it. The Blood core reads the file, this draws it with Rune.

mod core;
mod files;
mod load;
mod pane;
mod preferences;
mod settings;
mod view;

use std::cell::RefCell;
use std::env;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;
use std::time::Duration;

use rune::{App, AppSpec, FileDialogOptions, ImageCache, Key, KeyEvent, MenuItem, PageImage, Pixels, TextEdit, Tx, Waker};
use rune_kit::{DockDropTarget, DockEdge, DockLayout, SortDir};

use crate::core::{Kind, Sort};
use crate::files::Files;
use crate::load::Loaded;
use crate::pane::{Open, Pane, PaneId, Pdf, next_version};
use crate::settings::{Defaults, Settings};

/// What a worker has finished.
pub enum Done {
    Loaded { pane: PaneId, ticket: u64, path: PathBuf, result: Result<Loaded, String> },
    Arranged { pane: PaneId, ticket: u64, shown: Result<usize, String> },
    Page { pane: PaneId, version: u64, index: usize, page: Option<PageImage> },
    Listed { dir: PathBuf, hidden: bool, result: Result<Vec<(String, bool)>, String> },
    Defaults(Defaults),
    DefaultsSet { failed: Vec<(String, String)>, now: Defaults },
}

/// A file dragged out of the side panel.
pub struct Dragged(pub PathBuf);

pub struct State {
    waker: Waker,
    send: Sender<Done>,
    receive: Receiver<Done>,
    images: ImageCache,
    pub panes: Vec<Pane>,
    pub layout: DockLayout<PaneId>,
    /// The panel that a file picked in the side panel opens in.
    pub focus: PaneId,
    /// Where a dragged file would go.
    pub hover: Option<DockDropTarget<PaneId>>,
    pub files: Files,
    /// Folders being read.
    listing: usize,
    pub settings: Settings,
    pub settings_open: bool,
    pub defaults: Option<Defaults>,
    /// A change of default apps is under way.
    pub changing: bool,
    pub change_result: Option<String>,
}

/// The file named on the command line, for `setup`, which can't capture anything.
static FIRST: LazyLock<Mutex<Option<PathBuf>>> = LazyLock::new(|| Mutex::new(None));

impl State {
    fn new() -> State {
        let (send, receive) = channel();
        let waker: Waker = Arc::new(|| {});
        let settings = Settings::load();
        let root = settings.root.clone().filter(|r| r.is_dir()).unwrap_or_else(files::home);
        State {
            images: ImageCache::new(waker.clone()),
            waker,
            send,
            receive,
            panes: Vec::new(),
            layout: DockLayout::empty(),
            focus: 0,
            hover: None,
            files: Files::new(root),
            listing: 0,
            settings,
            settings_open: false,
            defaults: None,
            changing: false,
            change_result: None,
        }
    }

    /// Runs `f` on a worker and hands its answer to `finish`.
    fn work(&self, f: impl FnOnce() -> Done + Send + 'static) {
        let (send, waker) = (self.send.clone(), self.waker.clone());
        thread::spawn(move || {
            let _ = send.send(f());
            waker();
        });
    }

    pub fn pane(&self, id: PaneId) -> Option<&Pane> {
        self.panes.iter().find(|p| p.id == id)
    }

    pub fn pane_mut(&mut self, id: PaneId) -> Option<&mut Pane> {
        self.panes.iter_mut().find(|p| p.id == id)
    }

    /// Opens a file in the panel in use, or a folder in the side panel.
    pub fn load(&mut self, path: &Path) {
        // Relative names come from the command line, and the tree needs whole ones.
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
        if path.is_dir() {
            self.settings.panel = true;
            return self.set_root(path);
        }
        self.settings_open = false;
        if self.pane(self.focus).is_none() {
            let id = self.add_pane();
            self.layout.set_root(id);
        }
        self.show_in_tree(&path);
        self.load_sheet(self.focus, &path, 0);
    }

    fn add_pane(&mut self) -> PaneId {
        let id = next_version();
        self.panes.push(Pane::new(id));
        self.focus = id;
        id
    }

    /// Opens a file where it was dropped: beside a panel, or in it.
    pub fn drop_at(&mut self, path: &Path, target: DockDropTarget<PaneId>) {
        self.hover = None;
        if path.is_dir() {
            return self.load(path);
        }
        match target {
            DockDropTarget::Leaf { pane, edge: DockEdge::Center } => self.focus = pane,
            DockDropTarget::Empty => {}
            split => {
                let id = self.add_pane();
                self.layout.apply_drop(id, &split, 0.5);
            }
        }
        self.load(path);
    }

    pub fn close_pane(&mut self, id: PaneId, tx: &mut Tx) {
        self.layout.remove(&id);
        self.panes.retain(|p| p.id != id);
        if self.focus == id {
            let next = self.layout.panes().first().map_or(0, |p| **p);
            self.use_pane(next, tx);
        }
    }

    /// Makes `id` the panel in use.
    pub fn use_pane(&mut self, id: PaneId, tx: &mut Tx) {
        if self.focus == id && self.pane(id).is_some() {
            return;
        }
        self.focus = id;
        let path = self.pane(id).and_then(Pane::path).cloned();
        tx.set_title(path.as_deref().map_or("AB+".into(), load::file_name));
        tx.set_represented_file(path.clone());
        if let Some(p) = path {
            self.show_in_tree(&p);
        }
    }

    pub fn load_sheet(&mut self, id: PaneId, path: &Path, sheet: usize) {
        let Some(pane) = self.pane_mut(id) else { return };
        let ticket = pane.next_ticket();
        pane.loading = Some(path.to_owned());
        pane.error = None;
        pane.arranging = false;
        let path = path.to_owned();
        self.work(move || {
            let result = load::load(&path, sheet);
            Done::Loaded { pane: id, ticket, path, result }
        });
    }

    /// Filters and sorts on a worker.
    fn arrange(&mut self, id: PaneId) {
        let Some(pane) = self.pane_mut(id) else { return };
        let Some(open) = &pane.open else { return };
        let (doc, needle, sort) = (open.doc.clone(), pane.filter.text.to_owned(), pane.sort);
        pane.applied = needle.clone();
        pane.arranging = true;
        let ticket = pane.next_ticket();
        self.work(move || Done::Arranged { pane: id, ticket, shown: doc.arrange(&needle, sort) });
    }

    /// A header click: up, then down, then back to the file's order.
    pub fn sort_by(&mut self, id: PaneId, column: usize, dir: SortDir) {
        if let Some(p) = self.pane_mut(id) {
            p.sort_clicked(column, dir);
            self.arrange(id);
        }
    }

    pub fn toggle_header(&mut self, id: PaneId) {
        let Some(pane) = self.pane_mut(id) else { return };
        let Some(open) = &mut pane.open else { return };
        match open.doc.set_header(!open.info.header).and_then(|()| open.doc.info()) {
            Ok(info) => {
                open.relist(info.total);
                open.info = info;
                pane.table = view::table_state(open);
                pane.picked = None;
                pane.sort = Sort::None;
                self.arrange(id);
            }
            Err(e) => pane.error = Some(e),
        }
    }

    fn finish(&mut self, done: Done, tx: &mut Tx) {
        match done {
            Done::Loaded { pane, ticket, path, result } => self.loaded(pane, ticket, path, result, tx),
            Done::Arranged { pane, ticket, shown } => {
                let Some(pane) = self.pane_mut(pane).filter(|p| p.ticket == ticket) else { return };
                pane.arranging = false;
                match (shown, &mut pane.open) {
                    (Ok(n), Some(open)) => {
                        open.relist(n);
                        pane.table.reset_selection();
                        pane.picked = None;
                    }
                    (Err(e), _) => pane.error = Some(e),
                    _ => {}
                }
            }
            Done::Page { pane, version, index, page } => {
                let open = self.pane_mut(pane).and_then(|p| p.open.as_mut()).filter(|o| o.version == version);
                if let Some(pdf) = open.and_then(|o| o.pdf.as_mut()) {
                    pdf.arrived(index, page.map(|p| Pixels::from_rgba(p.width, p.height, p.rgba)));
                }
            }
            Done::Listed { dir, hidden, result } => {
                self.listing -= 1;
                if hidden == self.settings.hidden && let Some(next) = self.files.arrived(dir, result) {
                    self.list(next);
                }
            }
            Done::Defaults(now) => self.defaults = Some(now),
            Done::DefaultsSet { failed, now } => {
                self.changing = false;
                self.change_result = Some(match &failed[..] {
                    [] => "Done.".into(),
                    [(ext, why), ..] => format!("{} types were not changed. {ext}: {why}", failed.len()),
                });
                self.defaults = Some(now);
            }
        }
    }

    fn loaded(&mut self, id: PaneId, ticket: u64, path: PathBuf, result: Result<Loaded, String>, tx: &mut Tx) {
        let (send, waker) = (self.send.clone(), self.waker.clone());
        let image = result.as_ref().ok().and_then(|l| l.image(&self.images));
        let focused = self.focus == id;
        let Some(pane) = self.pane_mut(id).filter(|p| p.ticket == ticket) else { return };
        pane.loading = None;
        let l = match result {
            Ok(l) => l,
            Err(e) => {
                pane.error = Some(format!("Can't open {}: {e}", load::file_name(&path)));
                return;
            }
        };
        if focused {
            tx.set_title(load::file_name(&path));
            tx.set_represented_file(Some(path.clone()));
        }
        let version = next_version();
        // Laying out more than this at once would be slow, so it is shown as text.
        let markdown = (l.info.kind == Kind::Markdown && l.doc.file().len() < 1 << 20)
            .then(|| String::from_utf8_lossy(l.doc.file()).into_owned());
        let shown = l.info.total;
        let pdf = l.pdf.map(|p| Pdf::new(p, version, send, waker, id));
        let open = Open { path, doc: l.doc, info: l.info, shown, image, pdf, size: l.size, markdown, blocks: RefCell::default(), version };
        pane.table = view::table_state(&open);
        pane.open = Some(open);
        pane.filter = TextEdit::new("");
        pane.applied.clear();
        pane.sort = Sort::None;
        pane.picked = None;
    }

    pub fn choose(&mut self, tx: &mut Tx) {
        tx.open_file(FileDialogOptions { title: "Open".into(), ..Default::default() }, |s: &mut State, result, _| s.chosen(result.map_err(|e| e.to_string())));
    }

    pub fn choose_folder(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions { title: "Open Folder".into(), directory: Some(self.files.root.clone()), ..Default::default() };
        tx.open_folder(options, |s: &mut State, result, _| s.chosen(result.map_err(|e| e.to_string())));
    }

    fn chosen(&mut self, result: Result<Option<PathBuf>, String>) {
        match result {
            Ok(Some(path)) => self.load(&path),
            Ok(None) => {}
            Err(e) => self.files.error = Some(e),
        }
    }

    // The side panel.

    pub fn list(&mut self, dir: PathBuf) {
        self.listing += 1;
        let hidden = self.settings.hidden;
        self.work(move || {
            let result = files::list(&dir, hidden);
            Done::Listed { dir, hidden, result }
        });
    }

    pub fn set_root(&mut self, root: PathBuf) {
        self.files.set_root(root.clone());
        self.settings.root = Some(root.clone());
        self.save_settings();
        self.list(root);
    }

    /// Reads every open folder again.
    pub fn refresh(&mut self) {
        for dir in self.files.open_folders() {
            self.list(dir);
        }
    }

    fn show_in_tree(&mut self, file: &Path) {
        let Some(folder) = file.parent() else { return };
        // Until a folder has been picked, the panel shows the one that the file is in.
        let away = self.settings.root.is_none() && !self.files.is_listed(folder);
        if away || !file.starts_with(&self.files.root) {
            self.files.set_root(folder.to_owned());
        }
        if let Some(dir) = self.files.reveal(file) {
            self.list(dir);
        }
    }

    pub fn toggle_panel(&mut self) {
        self.settings.panel = !self.settings.panel;
        self.save_settings();
    }

    // Settings.

    pub fn toggle_settings(&mut self) {
        self.settings_open = !self.settings_open;
        self.change_result = None;
        if self.settings_open {
            self.work(|| Done::Defaults(settings::defaults()));
        }
    }

    /// Saves shortly after the last change, so that dragging a divider writes once.
    pub fn save_settings(&self) {
        static LAST: AtomicU64 = AtomicU64::new(0);
        let ticket = next_version();
        LAST.store(ticket, Ordering::Relaxed);
        let settings = self.settings.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            if LAST.load(Ordering::Relaxed) == ticket {
                settings.save();
            }
        });
    }

    /// Makes AB+ the default app for `extensions`, and notes which app each one had.
    pub fn become_default(&mut self, extensions: Vec<&'static str>) {
        let (Some(app), Some(now)) = (settings::bundle(), &self.defaults) else { return };
        let changes = settings::take_over(&extensions, &app, now, &mut self.settings.before);
        self.settings.save();
        self.change_defaults(changes);
    }

    /// Gives types back to the apps that had them, where AB+ still has them now.
    pub fn restore_defaults(&mut self) {
        let changes = self.restorable();
        self.change_defaults(changes);
    }

    pub fn restorable(&self) -> Defaults {
        let (Some(app), Some(now)) = (settings::bundle(), &self.defaults) else { return Defaults::new() };
        settings::give_back(&app, now, &self.settings.before)
    }

    fn change_defaults(&mut self, changes: Defaults) {
        if self.changing {
            return;
        }
        self.changing = true;
        self.change_result = None;
        self.work(move || Done::DefaultsSet { failed: settings::set_defaults(&changes), now: settings::defaults() });
    }

    fn next_done(&self) -> Option<Done> {
        // Headless frames don't take real time, so there the window waits for its workers.
        let settings = self.settings_open && self.defaults.is_none();
        if cfg!(feature = "tooling") && (self.listing > 0 || self.changing || settings || self.panes.iter().any(Pane::busy)) {
            return self.receive.recv_timeout(Duration::from_secs(20)).ok();
        }
        self.receive.try_recv().ok()
    }

    /// The filter runs once typing has reached the state, and again when it changed meanwhile.
    fn poll(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        while let Some(done) = self.next_done() {
            self.finish(done, tx);
            changed = true;
        }
        if let Some(id) = self.files.found.take() {
            self.files.tree.reveal(&id, tx);
            changed = true;
        }
        let typed: Vec<PaneId> = self.panes.iter().filter(|p| p.wants_arranging()).map(|p| p.id).collect();
        for id in typed {
            self.arrange(id);
            changed = true;
        }
        changed
    }

    /// Moves to the file before or after this one in its folder.
    fn step(&mut self, by: isize) {
        let path = self.pane(self.focus).and_then(|p| p.open.as_ref()).map(|o| o.path.clone());
        if let Some(next) = path.and_then(|p| load::neighbour(&p, by)) {
            self.load(&next);
        }
    }
}

fn on_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let focus = s.focus;
    if ev.key == Key::Escape && s.settings_open {
        s.toggle_settings();
        return true;
    }
    let Some(p) = s.pane_mut(focus) else { return false };
    match &ev.key {
        Key::Escape if !p.filter.text.is_empty() => p.filter = TextEdit::new(""),
        Key::Escape if p.picked.is_some() => {
            p.picked = None;
            p.table.reset_selection();
        }
        Key::Command('f') => tx.focus(format!("filter-{focus}"), true),
        _ => return false,
    }
    true
}

fn menu(menu: &str, title: &str, keys: &str, action: fn(&mut State, &mut Tx)) -> MenuItem<State> {
    let item = MenuItem::new(title, action).key_equivalent(keys.parse().expect("a valid shortcut"));
    if menu.is_empty() { item } else { item.menu(menu) }
}

fn main() {
    // `abp data.csv`, or `abp --snap out.png -- data.csv` with Rune's own flags first.
    let args: Vec<_> = env::args_os().skip(1).collect();
    let at = args.iter().position(|a| a == "--").map_or(0, |i| i + 1);
    *FIRST.lock().unwrap() = args.get(at).filter(|a| !a.to_string_lossy().starts_with('-')).map(PathBuf::from);
    let spec = AppSpec {
        min_size: Some((560.0, 360.0)),
        setup: Some(|s: &mut State, waker: Waker| {
            s.images = ImageCache::new(waker.clone());
            s.waker = waker;
            match FIRST.lock().unwrap().take() {
                Some(p) => s.load(&p),
                None => s.refresh(),
            }
        }),
        poll: Some(|s: &mut State, _, tx: &mut Tx| s.poll(tx)),
        on_key: Some(on_key),
        ..AppSpec::new("AB+", (1100.0, 720.0), State::new, view::view)
    };
    App::new(spec)
        .on_open_files(|s, files, _| {
            if let Some(f) = files.first() {
                s.load(f);
            }
        })
        // Files can have changed while another app was in front.
        .on_focus(|s, focused, _| {
            if focused {
                s.refresh();
            }
        })
        .menu_item(menu("", "Settings…", "cmd+,", |s, _| s.toggle_settings()))
        .menu_item(menu("File", "Open…", "cmd+o", |s, tx| s.choose(tx)))
        .menu_item(menu("File", "Open Folder…", "cmd+shift+o", |s, tx| s.choose_folder(tx)))
        .menu_item(menu("File", "Next File in Folder", "cmd+]", |s, _| s.step(1)))
        .menu_item(menu("File", "Previous File in Folder", "cmd+[", |s, _| s.step(-1)))
        .menu_item(menu("File", "Close Panel", "cmd+shift+w", |s, tx| s.close_pane(s.focus, tx)))
        .menu_item(menu("View", "Show or Hide Files", "cmd+b", |s, _| s.toggle_panel()))
        .run();
}
