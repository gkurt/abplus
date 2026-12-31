//! Opens any file and shows what is in it. The Blood core reads the file, this draws it with Rune.
// Otherwise Windows opens a terminal beside the window.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

mod access;
mod archive;
mod book;
mod checkouts;
mod code;
mod commands;
mod compare;
mod convert;
mod core;
mod crumbs;
mod data;
mod demo;
mod details;
mod drag;
mod edit;
mod fileops;
mod files;
mod finder;
mod folder;
mod folder_icons;
mod font;
mod git;
mod html;
mod icons;
mod keys;
mod launch;
mod links;
mod live;
mod load;
mod logs;
mod math;
mod media;
mod menubar;
mod model;
mod notebook;
mod office;
mod openin;
mod palette;
mod pane;
mod pdf;
mod picker;
mod picture;
mod preferences;
mod repo;
mod search;
mod session;
mod settings;
mod side;
mod system;
mod tabs;
mod theme;
mod update;
mod view;
mod viewer;
mod web;
mod window;

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::env;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use rune::{App, AppHandle, AppSpec, FileDialogOptions, ImageCache, Key, KeyEvent, Pixels, TextEdit, Tx, Waker};
use rune_kit::diff::DiffState;
use rune_kit::{DockDropTarget, DockEdge, ImageZoom, MenuState, SortDir};

use crate::core::{Kind, Sort};
use crate::edit::Then;
use crate::edit::rich::Rich;
use crate::load::Loaded;
use crate::pane::{Open, Pane, PaneId, Past, next_version};
use crate::preferences::Page;
use crate::settings::{Defaults, Settings};
use crate::viewer::{Body, Viewer};
use crate::window::{TabId, Win, WinId};

/// What a worker has finished.
pub enum Done {
    Loaded {
        pane: PaneId,
        ticket: u64,
        path: PathBuf,
        again: bool,
        result: Result<Loaded, String>,
    },
    Indexed {
        win: WinId,
        index: Arc<finder::Index>,
    },
    FoundFiles {
        win: WinId,
        ticket: u64,
        hits: Vec<finder::Hit>,
    },
    Arranged {
        pane: PaneId,
        ticket: u64,
        /// How many rows are left, and where the one is that was wanted.
        shown: Result<(usize, Option<usize>), String>,
    },
    Listed {
        win: WinId,
        dir: PathBuf,
        hidden: bool,
        result: Result<Vec<files::Item>, String>,
    },
    /// What the favorites are on disk.
    Favorites(HashMap<PathBuf, files::Kind>),
    /// What the panel with the details of a file asked for.
    Details {
        pane: PaneId,
        ticket: u64,
        news: details::News,
    },
    /// Something outside AB+ was asked for.
    Told {
        win: WinId,
        result: Result<(), String>,
    },
    Avatar {
        owner: String,
        bytes: Vec<u8>,
    },
    /// Something was done to files.
    Acted {
        win: WinId,
        id: u64,
        result: Result<Option<PathBuf>, String>,
    },
    /// The repositories on this Mac. Not `whole` are those that were known before.
    Checkouts {
        list: Vec<checkouts::Checkout>,
        whole: bool,
    },
    /// How a Git repository stands.
    Repo {
        root: PathBuf,
        result: Result<Arc<git::Status>, String>,
    },
    Defaults {
        now: Defaults,
        icons: HashMap<PathBuf, Pixels>,
    },
    DefaultsSet {
        failed: Vec<(String, String)>,
        now: Defaults,
    },
    Apps {
        key: String,
        found: openin::Found,
    },
    OpenedIn {
        pane: PaneId,
        result: Result<(), String>,
    },
    Convert {
        win: WinId,
        ticket: u64,
        step: convert::dialog::Step,
    },
    Snapshot {
        pane: PaneId,
        version: u64,
        result: Result<edit::Snapshot, String>,
    },
    Saved {
        pane: PaneId,
        version: u64,
        result: Result<edit::Saved, edit::file::Trouble>,
    },
    /// A file of an archive.
    Unpacked(archive::Opened),
    /// The same for a result of a search.
    UnpackedFound(search::Unpacked),
    Update(update::Step),
    /// A dialog of another app has taken what was chosen for it, or not.
    Given {
        win: WinId,
        result: Result<(), String>,
    },
}

/// What can be dragged onto the panels and the tabs.
pub enum Dragged {
    Files(Vec<PathBuf>),
    Tab(TabId),
}

pub struct State {
    waker: Waker,
    send: Sender<Done>,
    receive: Receiver<Done>,
    images: ImageCache,
    pub panes: Vec<Pane>,
    pub windows: Vec<Win>,
    /// Stands in for a window that has just closed.
    gone: Win,
    menu_bar: Option<menubar::MenuBar>,
    /// The window used last.
    pub front: WinId,
    /// Folders being read.
    listing: usize,
    pub settings: Settings,
    pub defaults: Option<Defaults>,
    /// The icons of the apps in `defaults`.
    pub app_icons: HashMap<PathBuf, Pixels>,
    /// macOS lets AB+ read every file. Looked at while the settings show.
    pub full_access: bool,
    /// Finder shows AB+ in its menu.
    pub in_finder: bool,
    /// macOS lets AB+ see the dialogs of other apps, and the settings ask for that.
    pub dialogs_allowed: bool,
    /// Whether the window is dark now, which the system can decide.
    pub dark: Cell<bool>,
    /// The person wants less motion.
    pub still: Cell<bool>,
    /// For handlers of a picture that is gone.
    pub no_zoom: ImageZoom,
    /// For handlers of a repository that is gone.
    pub no_diff: DiffState,
    /// For handlers of a player that is gone.
    pub no_menu: MenuState,
    /// For handlers of a field that is gone.
    pub no_text: TextEdit,
    pub repos: git::Repos,
    pub checkouts: checkouts::Checkouts,
    /// The tabs that were closed, the last one at the end.
    pub closed: Vec<session::ClosedTab>,
    /// The pictures of owners on GitHub, `None` while one is fetched.
    pub avatars: HashMap<String, Option<rune::Image>>,
    /// A change of default apps is under way.
    pub changing: bool,
    pub change_result: Option<String>,
    pub apps: openin::Apps,
    /// The files opened last, newest first.
    pub recent: Vec<PathBuf>,
    /// The commands that were run from the command menu, the last one first.
    pub ran: Vec<String>,
    /// The session as it was last written. `None` keeps it from being written.
    saved: Option<String>,
    /// Windows of the last session that are yet to open.
    to_restore: Vec<session::SavedWindow>,
    quitting: bool,
    /// A question about edits that are not saved.
    pub asking: Option<edit::Asking>,
    pub waiting: Option<edit::Waiting>,
    /// To do as soon as a window can.
    pub next: Option<edit::Then>,
    pub details: details::Details,
    pub updates: update::Updates,
    /// Searches for files under way.
    finding: usize,
    #[cfg(test)]
    workers: Arc<AtomicU64>,
    /// The tab being dragged, also while other apps see it as its files.
    dragged_tab: Option<window::TabId>,
}

/// What the command line names, for `setup`, which can't capture anything.
static FIRST: Mutex<Vec<launch::Asked>> = Mutex::new(Vec::new());

/// The last session, for `setup`.
static SESSION: Mutex<Option<session::Session>> = Mutex::new(None);

static APP: OnceLock<AppHandle<State>> = OnceLock::new();

impl State {
    fn new() -> State {
        let (send, receive) = channel();
        let waker: Waker = Arc::new(|| {});
        let settings = Settings::load();
        let main = Win::new(window::MAIN, &settings);
        State {
            front: main.id,
            images: ImageCache::new(waker.clone()),
            waker,
            send,
            receive,
            panes: Vec::new(),
            windows: vec![main],
            gone: Win::new("", &settings),
            menu_bar: None,
            listing: 0,
            settings,
            defaults: None,
            app_icons: HashMap::new(),
            full_access: false,
            in_finder: false,
            dialogs_allowed: false,
            dark: Cell::new(false),
            still: Cell::new(false),
            no_zoom: ImageZoom::new(),
            no_diff: DiffState::default(),
            no_menu: MenuState::new(),
            no_text: TextEdit::new(""),
            repos: git::Repos::default(),
            checkouts: checkouts::Checkouts::default(),
            avatars: HashMap::new(),
            closed: Vec::new(),
            changing: false,
            change_result: None,
            apps: openin::Apps::default(),
            recent: Vec::new(),
            ran: palette::ran(),
            saved: None,
            to_restore: Vec::new(),
            quitting: false,
            asking: None,
            waiting: None,
            next: None,
            details: details::Details::default(),
            updates: update::Updates::default(),
            finding: 0,
            #[cfg(test)]
            workers: Arc::default(),
            dragged_tab: None,
        }
    }

    /// Runs `f` on a worker and hands its answer to `finish`.
    fn work(&self, f: impl FnOnce() -> Done + Send + 'static) {
        let (send, waker) = (self.send.clone(), self.waker.clone());
        #[cfg(test)]
        let workers = self.workers.clone();
        #[cfg(test)]
        workers.fetch_add(1, Ordering::Relaxed);
        thread::spawn(move || {
            let _ = send.send(f());
            #[cfg(test)]
            workers.fetch_sub(1, Ordering::Relaxed);
            waker();
        });
    }

    pub fn pane(&self, id: PaneId) -> Option<&Pane> {
        self.panes.iter().find(|p| p.id == id)
    }

    pub fn pane_mut(&mut self, id: PaneId) -> Option<&mut Pane> {
        self.panes.iter_mut().find(|p| p.id == id)
    }

    pub fn win(&self, w: WinId) -> &Win {
        self.windows.iter().find(|x| x.id == w).unwrap_or(&self.gone)
    }

    pub fn win_mut(&mut self, w: WinId) -> &mut Win {
        self.windows.iter_mut().find(|x| x.id == w).unwrap_or(&mut self.gone)
    }

    /// The window that a menu command or a key is for.
    pub fn window_of(&self, key: Option<&str>) -> WinId {
        let key = key.unwrap_or(window::MAIN);
        self.windows.iter().find(|w| w.key == key).or(self.windows.first()).map_or(0, |w| w.id)
    }

    /// The panel in use in a window.
    pub fn focused(&self, w: WinId) -> PaneId {
        self.win(w).tab().map_or(0, |t| t.focus)
    }

    /// The viewer of a panel, when it is a `T`.
    pub fn body<T: Body>(&self, id: PaneId) -> Option<&T> {
        let body: &dyn Any = self.pane(id)?.open.as_ref()?.body.as_deref()?;
        body.downcast_ref()
    }

    pub fn body_mut<T: Body>(&mut self, id: PaneId) -> Option<&mut T> {
        let body: &mut dyn Any = self.pane_mut(id)?.open.as_mut()?.body.as_deref_mut()?;
        body.downcast_mut()
    }

    /// Opens a file in the panel in use, or a folder in the side panel.
    pub fn load(&mut self, w: WinId, path: &Path) {
        // Relative names come from the command line, and the tree needs whole ones.
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
        if path.is_dir() {
            self.settings.panel = true;
            return self.set_root(w, path);
        }
        let focus = self.focused(w);
        if self.pane(focus).is_some_and(|p| p.settings) {
            self.win_mut(w).add_tab();
        }
        if self.pane(self.focused(w)).is_none() {
            let id = self.add_pane();
            self.win_mut(w).show_pane(id);
        }
        self.show_in_tree(w, &path);
        self.load_as(self.focused(w), &path, 0, None);
    }

    /// Opens a file in a new tab, unless the tab in front is still empty.
    pub fn load_in_tab(&mut self, w: WinId, path: &Path) {
        if self.pane(self.focused(w)).is_some() && !path.is_dir() {
            self.win_mut(w).add_tab();
        }
        self.load(w, path);
    }

    /// Shows a file or folder that was picked in the side panel. The next one takes its place, unless the tab is kept.
    pub fn peek(&mut self, w: WinId, path: &Path, dir: bool) {
        if !self.show_here(w, path, dir) {
            self.show_in(w, path, dir.then_some(Viewer::Folder), self.passing_tab(w), true);
        }
    }

    /// The same for a repository.
    pub fn peek_repo(&mut self, w: WinId, root: &Path) {
        if !self.show_repo(w, root) {
            self.show_in(w, root, Some(Viewer::Repo), self.passing_tab(w), true);
        }
    }

    pub fn passing_tab(&self, w: WinId) -> Option<TabId> {
        self.win(w).tabs.iter().find(|t| t.passing).map(|t| t.id)
    }

    /// Goes to the tab with a file or folder, or gives it one that stays.
    pub fn open_kept(&mut self, w: WinId, path: &Path) {
        let dir = path.is_dir();
        if !self.show_here(w, path, dir) {
            self.show_in(w, path, dir.then_some(Viewer::Folder), None, false);
        }
        self.keep_tab(w);
        self.follow(w);
    }

    /// Goes to the tab of this window that has a file, or the grid of a folder.
    pub fn show_here(&mut self, w: WinId, path: &Path, dir: bool) -> bool {
        let suits = |id: &&PaneId| {
            let is = |p: &Pane| p.with.is_none() && p.path().is_some_and(|x| x == path) && (!dir || p.viewer() == Some(Viewer::Folder));
            self.pane(**id).is_some_and(is)
        };
        let found = self.win(w).tabs.iter().find_map(|t| Some((t.id, *t.layout.panes().into_iter().find(suits)?)));
        let Some((tab, pane)) = found else { return false };
        self.win_mut(w).go(tab);
        if let Some(t) = self.win_mut(w).tab_mut() {
            t.focus = pane;
        }
        true
    }

    /// Opens something in a tab: `tab`, the empty one in front, or a new one.
    pub fn show_in(&mut self, w: WinId, path: &Path, viewer: Option<Viewer>, tab: Option<TabId>, passing: bool) {
        let id = self.pane_in(w, tab, passing);
        self.load_as(id, path, 0, viewer);
    }

    /// The panel for something new, in one of those tabs.
    pub fn pane_in(&mut self, w: WinId, tab: Option<TabId>, passing: bool) -> PaneId {
        match tab {
            Some(tab) => self.win_mut(w).go(tab),
            None if self.pane(self.focused(w)).is_some() => _ = self.win_mut(w).add_tab(),
            None => {}
        }
        if self.pane(self.focused(w)).is_none() {
            let id = self.add_pane();
            self.win_mut(w).show_pane(id);
        }
        if let Some(t) = self.win_mut(w).tab_mut() {
            t.passing = passing;
        }
        self.focused(w)
    }

    /// The tab in front stays when another file is picked.
    pub fn keep_tab(&mut self, w: WinId) {
        self.keep(self.win(w).active);
    }

    pub fn keep(&mut self, tab: TabId) {
        if let Some(t) = self.windows.iter_mut().flat_map(|w| &mut w.tabs).find(|t| t.id == tab) {
            t.passing = false;
        }
    }

    fn add_pane(&mut self) -> PaneId {
        let id = next_version();
        self.panes.push(Pane::new(id));
        id
    }

    /// Takes in what was dropped on the panels of a window.
    pub fn drop_at(&mut self, w: WinId, what: &Dragged, target: DockDropTarget<PaneId>) {
        self.win_mut(w).hover = None;
        match what {
            Dragged::Files(all) => self.drop_files(w, all, target),
            Dragged::Tab(tab) => self.drop_tab(w, *tab, target),
        }
    }

    /// Opens the first file where it was dropped, and the others in tabs.
    pub fn drop_files(&mut self, w: WinId, files: &[PathBuf], target: DockDropTarget<PaneId>) {
        let Some((first, more)) = files.split_first() else { return };
        self.drop_file(w, first, target);
        if !more.is_empty() {
            let shown = self.win(w).active;
            self.keep(shown);
            self.open_all(w, more);
            self.show_tab(w, shown);
        }
    }

    /// Opens a file where it was dropped: beside a panel, or in it.
    pub fn drop_file(&mut self, w: WinId, path: &Path, target: DockDropTarget<PaneId>) {
        self.win_mut(w).hover = None;
        if let DockDropTarget::Leaf { pane, edge: DockEdge::Center } = target
            && media::subtitles::is_subtitles(&load::file_name(path))
            && let Some(p) = self.body_mut::<media::Playing>(pane)
        {
            return p.add_text(path.to_owned());
        }
        match target {
            DockDropTarget::Empty => {}
            DockDropTarget::Leaf { pane, edge: DockEdge::Center } => {
                if let Some(t) = self.win_mut(w).tab_mut() {
                    t.focus = pane;
                }
            }
            split => {
                let id = self.add_pane();
                if let Some(t) = self.win_mut(w).tab_mut() {
                    (t.solo, t.passing) = (None, false);
                    t.layout.apply_drop(id, &split, 0.5);
                    t.focus = id;
                }
            }
        }
        if !path.is_dir() {
            return self.load(w, path);
        }
        if self.pane(self.focused(w)).is_none_or(|p| p.settings) {
            return self.open_kept(w, path);
        }
        self.enter(w, self.focused(w), path);
    }

    /// Shows a dropped file or folder in the tree. One from outside the tree's folder becomes that folder, or its folder does.
    pub fn drop_on_tree(&mut self, w: WinId, path: &Path) {
        self.win_mut(w).checkouts = false;
        if !path.is_dir() {
            return self.show_in_tree(w, path);
        }
        if path == self.win(w).files.root || !path.starts_with(&self.win(w).files.root) {
            return self.set_root(w, path.to_owned());
        }
        self.show_in_tree(w, path);
        self.fold(w, path, false);
    }

    /// Opens a file or folder in another viewer, in a tab of its own.
    pub fn view_apart(&mut self, id: PaneId, viewer: Viewer) {
        let (Some(path), Some(w)) = (self.pane(id).and_then(Pane::path).cloned(), self.window_with(id)) else { return };
        self.show_in(w, &path, Some(viewer), None, false);
    }

    pub fn close_pane(&mut self, id: PaneId) {
        if self.ask_for(id, Then::ClosePane(id)) {
            return;
        }
        self.panes.retain(|p| p.id != id);
        for win in &mut self.windows {
            win.remove_pane(id);
        }
    }

    /// Makes `id` the panel in use.
    pub fn use_pane(&mut self, w: WinId, id: PaneId) {
        let Some(t) = self.win_mut(w).tab_mut() else { return };
        if t.focus == id {
            return;
        }
        t.focus = id;
        self.follow(w);
    }

    /// Shows the file in use in the side panel.
    pub fn follow(&mut self, w: WinId) {
        if let Some(p) = self.pane(self.focused(w)).and_then(Pane::path).cloned() {
            self.show_in_tree(w, &p);
        }
    }

    /// Shows a panel's file in another viewer, which becomes the one for its type.
    pub fn pick_viewer(&mut self, id: PaneId, viewer: Viewer) {
        let Some(path) = self.pane(id).and_then(Pane::path).cloned() else { return };
        if !edit::is_editor(viewer) && !path.is_dir() {
            self.settings.viewers.insert(viewer::extension(&load::file_name(&path)), viewer);
            self.save_settings();
        }
        self.load_as(id, &path, 0, Some(viewer));
    }

    pub fn load_as(&mut self, id: PaneId, path: &Path, sheet: usize, viewer: Option<Viewer>) {
        self.load_with(id, path, sheet, viewer, false);
    }

    /// `again` is for a file that is open already and has changed.
    fn load_with(&mut self, id: PaneId, path: &Path, sheet: usize, viewer: Option<Viewer>, again: bool) {
        if !again && !self.hands_over(id, path, viewer) && self.ask_for(id, Then::Load { pane: id, path: path.to_owned(), sheet, viewer }) {
            return;
        }
        if let Some(p) = self.pane_mut(id).filter(|_| !again) {
            p.shown_from = None;
        }
        if viewer.is_some_and(edit::is_editor) {
            let tabs = self.windows.iter_mut().flat_map(|w| &mut w.tabs);
            tabs.filter(|t| t.layout.contains(&id)).for_each(|t| t.passing = false);
        }
        let saved = self.settings.viewers.clone();
        let smart = self.pane(id).and_then(|p| p.smart.as_ref()).filter(|_| viewer == Some(Viewer::Search)).map(|name| {
            self.settings
                .smart_folders
                .iter()
                .find(|f| f.name == *name && f.root == path)
                .cloned()
                .unwrap_or_else(|| search::SmartFolder::blank(path))
        });
        let Some(pane) = self.pane_mut(id) else { return };
        if let Some(old) = pane.entry().filter(|(old, _)| !again && *old != path) {
            pane.history.push(old);
            pane.ahead.clear();
            let most = pane.history.len().saturating_sub(files::REMEMBERED);
            pane.history.drain(..most);
        }
        let ticket = pane.next_ticket();
        // What is on screen stays there while a file is read again.
        pane.later = None;
        pane.loading = (!again).then(|| path.to_owned());
        pane.error = None;
        pane.arranging = false;
        if viewer != Some(Viewer::Compare) {
            pane.with = None;
            pane.snapshot = None;
        }
        pane.smart = smart.as_ref().map(|f| f.name.clone());
        let snapshot = pane.snapshot.clone();
        let with = pane.with.clone();
        let path = path.to_owned();
        self.work(move || {
            let (start, stamp) = (Instant::now(), live::stamp(&path));
            let result = match &with {
                Some(with) => {
                    let stamp = live::stamp(with);
                    let result = compare::load(&path, with, snapshot.clone());
                    if snapshot.is_none() && !with.is_dir() {
                        live::watch_file(id, with, stamp, start.elapsed());
                    }
                    result
                }
                None if smart.is_some() => search::load_with(&path, smart),
                None => load::load(&path, sheet, viewer, &saved),
            };
            // A folder's stamp says nothing of the folders in it, so two folders are compared again only when asked.
            if with.is_none() || !path.is_dir() {
                live::watch_file(id, &path, stamp, start.elapsed());
            }
            Done::Loaded { pane: id, ticket, path, again, result }
        });
    }

    /// Filters and sorts on a worker.
    fn arrange(&mut self, id: PaneId) {
        let Some(pane) = self.pane_mut(id) else { return };
        let Some(open) = &pane.open else { return };
        let (doc, needle, sort) = (open.doc.clone(), pane.filter.text.to_owned(), pane.sort);
        pane.applied = needle.clone();
        pane.arranging = true;
        if let Some(body) = pane.open.as_mut().and_then(|o| o.body.as_mut()) {
            body.search(&needle);
            pane.arranging = false;
            return;
        }
        let ticket = pane.next_ticket();
        let wanted = pane.wanted.take();
        self.work(move || {
            let shown = doc.arrange(&needle, sort).map(|n| (n, wanted.and_then(|w| doc.listed(w, n))));
            Done::Arranged { pane: id, ticket, shown }
        });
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

    fn finish(&mut self, done: Done) {
        match done {
            Done::Loaded { pane, ticket, path, again, result } => self.loaded(pane, ticket, path, again, result),
            Done::Indexed { win, index } => self.indexed(win, index),
            Done::FoundFiles { win, ticket, hits } => self.found_files(win, ticket, hits),
            Done::Arranged { pane, ticket, shown } => {
                let Some(pane) = self.pane_mut(pane).filter(|p| p.ticket == ticket) else { return };
                pane.arranging = false;
                match (shown, &mut pane.open) {
                    (Ok((n, at)), Some(open)) => {
                        open.relist(n);
                        pane.table.reset_selection();
                        pane.picked = None;
                        if let Some(at) = at {
                            pane.show_row(at);
                        }
                    }
                    (Err(e), _) => pane.error = Some(e),
                    _ => {}
                }
            }
            Done::Listed { win, dir, hidden, result } => {
                self.listing -= 1;
                if hidden == self.settings.hidden
                    && let Some(next) = self.win_mut(win).files.arrived(dir, result)
                {
                    self.list(win, next);
                }
            }
            Done::Favorites(kinds) => {
                self.listing -= 1;
                self.windows.iter_mut().for_each(|w| w.files.kinds.clone_from(&kinds));
            }
            Done::Details { pane, ticket, news } => self.details_arrived(pane, ticket, news),
            Done::Told { win, result } => {
                if let Err(why) = result {
                    self.tell(win, why);
                }
            }
            Done::Avatar { owner, bytes } => self.avatar_arrived(owner, &bytes),
            Done::Acted { win, id, result } => self.acted(win, id, result),
            Done::Checkouts { list, whole } => self.checkouts_found(list, whole),
            Done::Repo { root, result } => {
                self.repos.reading -= 1;
                self.repo_read(root, result);
            }
            Done::Apps { key, found } => self.apps.arrived(key, found),
            Done::Convert { win, ticket, step } => self.convert_step(win, ticket, step),
            Done::Snapshot { pane, version, result } => self.compared_edits(pane, version, result),
            Done::Saved { pane, version, result } => self.saved(pane, version, result),
            Done::Unpacked(done) => archive::opened(self, done),
            Done::UnpackedFound(done) => self.unpacked_found(done),
            Done::Update(step) => self.update_step(step),
            Done::Given { win, result } => self.given(win, result),
            Done::OpenedIn { pane, result } => openin::opened(self, pane, result),
            Done::Defaults { now, icons } => {
                self.defaults = Some(now);
                self.app_icons = icons;
            }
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

    fn loaded(&mut self, id: PaneId, ticket: u64, path: PathBuf, again: bool, result: Result<Loaded, String>) {
        let waker = self.waker.clone();
        let image = result.as_ref().ok().and_then(|l| l.image(&self.images));
        let Some(pane) = self.pane_mut(id).filter(|p| p.ticket == ticket) else { return };
        pane.loading = None;
        // Something was typed while the file was read again.
        if again && pane.unsaved() {
            return;
        }
        let kept = pane.unsaved();
        pane.discard = false;
        let l = match result {
            Ok(l) => l,
            Err(e) if again => {
                pane.stale = Some(format!("This file has changed, but it can't be read: {e}. Its previous contents are shown."));
                return;
            }
            Err(e) => {
                pane.error = Some(format!("Can't open {}: {e}", load::file_name(&path)));
                return;
            }
        };
        if kept && !self.hands_over(id, &path, Some(l.viewer)) {
            // The edits were to go along, but the file or the edits have changed since then.
            if let Some(pane) = self.pane_mut(id) {
                pane.error = Some("This was edited meanwhile, so nothing else was opened here.".into());
            }
            return;
        }
        if !again && !matches!(l.viewer, Viewer::Repo | Viewer::Folder | Viewer::Compare | Viewer::Search) {
            self.note_recent(&path);
        }
        let Some(pane) = self.pane_mut(id) else { return };
        let version = next_version();
        let mut body = l.make.map(|m| m(waker.clone()));
        if std::mem::take(&mut pane.start) {
            body.iter_mut().for_each(|b| b.start());
        }
        // Laying out more than this at once would be slow, so it is shown as text.
        let markdown = (l.viewer == Viewer::Reader)
            .then(|| l.doc.text().ok().filter(|t| t.len() < 1 << 20).map(|t| String::from_utf8_lossy(&t).into_owned()))
            .flatten();
        let shown = l.info.total;
        let mut open = Open {
            path,
            doc: l.doc,
            info: l.info,
            shown,
            image,
            size: l.size,
            markdown,
            viewer: l.viewer,
            choices: l.choices,
            body,
            beside: l.beside,
            endings: l.endings,
            on_screen: false,
            blocks: RefCell::default(),
            version,
        };
        pane.stale = None;
        if again && let Some(old) = pane.open.take() {
            return self.reopen(id, old, open);
        }
        let from = pane.open.take().filter(|o| o.path == open.path);
        let scrolled = from.as_ref().and_then(|o| o.body.as_ref()?.scrolled()).unwrap_or(pane.scrolled);
        pane.scrolled = 0.0;
        pane.go_part = None;
        let text = |v| matches!(v, Viewer::Text | Viewer::Code | Viewer::Edit | Viewer::Rich);
        if let Some(mut old) = from {
            // The pencil changes nothing of what is in view.
            let given_up = !kept && edit::share(old.viewer, open.viewer) && old.body.as_ref().is_some_and(|b| b.unsaved());
            if let Some((new, old)) = open.body.as_mut().zip(old.body.as_mut()).filter(|_| !given_up) {
                new.resume(old.as_mut());
            }
            if text(old.viewer) && text(open.viewer) {
                pane.scrolled = scrolled;
                pane.scroll_to = Some((version, scrolled));
                let editor: Option<&mut dyn Any> = open.body.as_deref_mut().map(|b| b as &mut dyn Any);
                if let Some(e) = editor.and_then(|b| b.downcast_mut::<edit::text::Editor>()) {
                    e.start_at((scrolled / code::LINE).ceil() as usize);
                }
                if let Some(r) = open.body.as_deref_mut().and_then(|b| (b as &mut dyn Any).downcast_mut::<Rich>()) {
                    r.start_at(scrolled / code::LINE);
                }
            }
            if let (Viewer::Reader, Some(r)) = (old.viewer, open.body.as_deref_mut().and_then(|b| (b as &mut dyn Any).downcast_mut::<Rich>())) {
                r.start_part(pane.part);
            }
            let rich = old.body.as_deref().and_then(|b| (b as &dyn Any).downcast_ref::<Rich>());
            pane.go_part = rich.filter(|_| open.viewer == Viewer::Reader).map(Rich::part);
        }
        pane.at_end = false;
        pane.table = view::table_state(&open);
        pane.open = Some(open);
        pane.stop_finding();
        pane.applied.clear();
        pane.sort = Sort::None;
        pane.picked = None;
        if let Some(seek) = pane.seek.take().filter(|s| pane.path() == Some(&s.path)) {
            self.seek(id, seek);
        }
    }

    /// Puts a file that has changed in place of what was in it before.
    fn reopen(&mut self, id: PaneId, mut old: Open, mut new: Open) {
        if new.info.kind == Kind::Table && new.info.header != old.info.header && new.doc.set_header(old.info.header).is_ok() {
            new.info = new.doc.info().unwrap_or(new.info);
            new.relist(new.info.total);
        }
        if let (Some(body), Some(before)) = (&mut new.body, &mut old.body) {
            body.resume(before.as_mut());
        }
        let Some(pane) = self.pane_mut(id) else { return };
        let same = new.info.columns.iter().map(|c| &c.name).eq(old.info.columns.iter().map(|c| &c.name));
        if !same {
            pane.table = view::table_state(&new);
            pane.sort = Sort::None;
        }
        pane.picked = pane.picked.filter(|i| same && *i < new.shown);
        pane.open = Some(new);
        pane.applied.clear();
        if !pane.filter.text.is_empty() || pane.sort != Sort::None {
            self.arrange(id);
        }
    }

    pub fn choose(&mut self, w: WinId, tx: &mut Tx) {
        tx.open_file(FileDialogOptions { title: "Open".into(), ..Default::default() }, move |s: &mut State, result, _| {
            s.chosen(w, result.map_err(|e| system::why_no_dialog(&e)));
        });
    }

    pub fn choose_folder(&mut self, w: WinId, tx: &mut Tx) {
        let root = self.win(w).files.root.clone();
        let options = FileDialogOptions { title: "Open Folder".into(), directory: Some(root), ..Default::default() };
        tx.open_folder(options, move |s: &mut State, result, _| s.chosen(w, result.map_err(|e| system::why_no_dialog(&e))));
    }

    fn chosen(&mut self, w: WinId, result: Result<Option<PathBuf>, String>) {
        match result {
            Ok(Some(path)) => self.load_in_tab(w, &path),
            Ok(None) => {}
            Err(e) => self.win_mut(w).files.error = Some(e),
        }
    }

    // The side panel.

    pub fn list(&mut self, win: WinId, dir: PathBuf) {
        self.listing += 1;
        let hidden = self.settings.hidden;
        self.work(move || {
            let result = files::list(&dir, hidden);
            live::watch_folder(win, &dir);
            Done::Listed { win, dir, hidden, result }
        });
    }

    pub fn set_root(&mut self, w: WinId, root: PathBuf) {
        let root = demo::root(root);
        self.win_mut(w).files.set_root(root.clone());
        self.win_mut(w).checkouts = false;
        self.settings.root = Some(root.clone());
        self.save_settings();
        self.list(w, root);
    }

    /// Reads every open folder of a window again.
    pub fn refresh(&mut self, w: WinId) {
        self.check_favorites();
        self.forget_places();
        if self.windows.iter().any(|w| w.checkouts) {
            self.check_checkouts();
        }
        for dir in self.win(w).files.open_folders() {
            self.list(w, dir);
        }
    }

    pub fn show_in_tree(&mut self, w: WinId, file: &Path) {
        // What comes out of an archive is in a folder that nobody looks for.
        if archive::origin(file).is_some() {
            return;
        }
        // A folder doesn't move the root of the tree.
        if file.is_dir() {
            let files = &mut self.win_mut(w).files;
            if file != files.root
                && let Some(dir) = files.reveal(file)
            {
                self.list(w, dir);
            }
            return;
        }
        let Some(folder) = file.parent() else { return };
        let chosen = self.settings.root.is_some();
        let files = &mut self.win_mut(w).files;
        // Until a folder has been picked, the panel shows the one that the file is in.
        let away = !chosen && !files.is_listed(folder);
        if away || !file.starts_with(&files.root) {
            files.set_root(folder.to_owned());
        }
        if let Some(dir) = files.reveal(file) {
            self.list(w, dir);
        }
    }

    pub fn toggle_panel(&mut self, w: WinId) {
        // A file that fills the window hides the side panel, so asking for it brings everything back.
        let solo = self.win_mut(w).tab_mut().and_then(|t| t.solo().is_some().then(|| t.solo = None)).is_some();
        self.settings.panel = solo || !self.settings.panel;
        self.save_settings();
    }

    /// Opens or closes a panel's viewer picker. `None` flips it.
    pub fn picking(&mut self, id: PaneId, on: Option<bool>) {
        if let Some(p) = self.pane_mut(id) {
            p.picking = on.unwrap_or(!p.picking);
        }
    }

    // Settings.

    /// Shows the settings in a tab, or goes to the tab that has them.
    pub fn open_settings(&mut self, w: WinId) {
        self.change_result = None;
        self.look_at_system();
        if self.show_pane_with(w, |p| p.settings) {
            return;
        }
        if self.pane(self.focused(w)).is_some() {
            self.win_mut(w).add_tab();
        }
        let id = self.add_pane();
        self.win_mut(w).show_pane(id);
        if let Some(p) = self.pane_mut(id) {
            p.settings = true;
        }
    }

    pub fn show_settings_page(&mut self, id: PaneId, page: Page) {
        if let Some(p) = self.pane_mut(id) {
            p.page = page;
        }
    }

    pub fn has_settings(&self) -> bool {
        self.panes.iter().any(|p| p.settings)
    }

    /// Asks macOS again for what the settings show of it.
    pub fn look_at_system(&mut self) {
        self.full_access = access::is_full();
        self.in_finder = settings::in_finder();
        self.work(|| {
            let now = settings::defaults();
            let apps: BTreeSet<&PathBuf> = now.values().collect();
            let icons = apps.into_iter().map(|a| (a.clone(), openin::app_icon(a))).collect();
            Done::Defaults { now, icons }
        });
    }

    /// Goes from dark to light or back, whatever the system has.
    pub fn toggle_theme(&mut self) {
        self.settings.switch_theme(self.dark.get());
        self.save_settings();
    }

    pub fn use_theme(&mut self, theme: theme::Theme) {
        self.settings.use_theme(theme);
        self.save_settings();
    }

    pub fn show_hidden(&mut self, on: bool) {
        self.settings.hidden = on;
        self.save_settings();
        let all: Vec<WinId> = self.windows.iter().map(|w| w.id).collect();
        all.into_iter().for_each(|w| self.refresh(w));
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

    /// No worker of a test is still at it.
    #[cfg(test)]
    pub fn settled(&self) -> bool {
        self.workers.load(Ordering::Relaxed) == 0
    }

    fn next_done(&self) -> Option<Done> {
        // Headless frames don't take real time, so there the window waits for its workers.
        let settings = self.has_settings() && self.defaults.is_none();
        if cfg!(feature = "tooling")
            && (self.listing > 0
                || self.finding > 0
                || self.repos.reading > 0
                || self.checkouts.looking
                || self.changing
                || settings
                || self.apps.waiting()
                || self.details.busy()
                || self.updates.busy()
                || self.panes.iter().any(Pane::busy))
        {
            return self.receive.recv_timeout(Duration::from_secs(20)).ok();
        }
        self.receive.try_recv().ok()
    }

    /// Takes in what workers have finished. The filter runs once typing has reached the state, and
    /// again when it changed meanwhile.
    fn absorb(&mut self) -> bool {
        let mut changed = web::native::pump();
        while let Some(done) = self.next_done() {
            self.finish(done);
            changed = true;
        }
        for pane in &mut self.panes {
            if let Some(body) = pane.open.as_mut().and_then(|o| o.body.as_mut()) {
                changed |= body.poll();
            }
        }
        let typed: Vec<PaneId> = self.panes.iter().filter(|p| p.wants_arranging()).map(|p| p.id).collect();
        for id in typed {
            self.arrange(id);
            changed = true;
        }
        changed |= self.keep_details();
        self.update_shown();
        self.close_emptied();
        changed
    }

    /// Runs before each frame of each window.
    fn poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        web::native::scale(tx.scale());
        if let (Some(scheme), Some(app)) = (theme::native(self.settings.theme), APP.get()) {
            app.set_color_scheme(scheme);
        }
        let mut changed = self.absorb();
        if self.window_of(tx.window_key()) == self.front {
            for key in web::native::keys() {
                // A shortcut can open something to type in, which has to get the keyboard. The page keeps it for its own.
                let own =
                    matches!(key.key, Key::Command('=' | '+' | '-' | '0' | '9' | 'l' | 'r' | 'z')) || key.key == Key::Command('s') && !key.mods.shift;
                if matches!(key.key, Key::Command(_) | Key::Function(_)) && !own {
                    web::native::release();
                }
                on_key(self, &key, tx);
                changed = true;
            }
        }
        changed |= self.go_on(tx);
        self.keep_menu_bar();
        changed |= self.windows.iter().any(|w| w.convert.as_ref().is_some_and(convert::dialog::Convert::busy));
        for body in self.panes.iter_mut().filter_map(|p| p.open.as_mut()?.body.as_mut()) {
            changed |= body.frame(now, tx);
        }
        // The first window goes on polling after it has closed, and has nothing to show then.
        let key = tx.window_key().unwrap_or(window::MAIN);
        let Some(w) = self.windows.iter().find(|w| w.key == key).map(|w| w.id) else { return changed };
        if let Some(id) = self.win_mut(w).files.found.take() {
            self.win_mut(w).files.tree.reveal(&id, tx);
            changed = true;
        }
        changed |= self.keep_picking(w);
        self.name_window(w, tx);
        self.restore_windows(tx);
        self.keep_session();
        self.keep_repos();
        changed
    }

    /// Shows what a panel had before.
    pub fn back(&mut self, id: PaneId) {
        if self.pane(id).is_some_and(|p| p.above().is_some()) {
            return self.show_settings_page(id, Page::Main);
        }
        self.travel(id, |p| (&mut p.history, &mut p.ahead));
    }

    /// Undoes `back`.
    pub fn forward(&mut self, id: PaneId) {
        self.travel(id, |p| (&mut p.ahead, &mut p.history));
    }

    /// Goes to the last entry of one list, and puts what the panel has now on the other.
    fn travel(&mut self, id: PaneId, lists: fn(&mut Pane) -> (&mut Past, &mut Past)) {
        let Some(p) = self.pane_mut(id) else { return };
        let Some((path, viewer)) = lists(p).0.last().cloned() else { return };
        let (now, before, ahead) = (p.entry(), p.history.clone(), p.ahead.clone());
        self.load_as(id, &path, 0, viewer);
        // A question about edits can come first, and then nothing has changed yet.
        let Some(p) = self.pane_mut(id).filter(|p| p.path() == Some(&path)) else { return };
        (p.history, p.ahead) = (before, ahead);
        let (from, to) = lists(p);
        from.pop();
        to.extend(now);
        if let Some(w) = self.window_with(id) {
            self.show_in_tree(w, &path);
        }
    }

    /// Goes back to the folder that the side panel showed before.
    pub fn root_back(&mut self, w: WinId) {
        let Some(root) = self.win_mut(w).files.before.pop() else { return };
        let before = self.win(w).files.before.clone();
        self.set_root(w, root);
        self.win_mut(w).files.before = before;
    }

    /// Moves to the file before or after this one in its folder.
    fn step(&mut self, w: WinId, by: isize) {
        self.step_among(self.focused(w), by, |_| true);
    }

    /// The same among the files whose names `suits` takes. Returns whether there was one.
    pub fn step_among(&mut self, id: PaneId, by: isize, suits: fn(&str) -> bool) -> bool {
        let path = self.pane(id).filter(|p| p.with.is_none()).and_then(Pane::path).cloned();
        let Some(next) = path.filter(|p| !p.is_dir()).and_then(|p| load::neighbour(&p, by, suits)) else { return false };
        let before = self.pane(id).map_or(0, |p| p.history.len());
        self.load_as(id, &next, 0, None);
        // Going back leads to the folder, not through every file.
        if let Some(p) = self.pane_mut(id) {
            p.history.truncate(before);
        }
        if let Some(w) = self.window_with(id) {
            self.show_in_tree(w, &next);
        }
        true
    }
}

impl State {
    /// Option with the left and right arrow goes back and forward in a panel. An editor keeps them for its words.
    pub fn history_key(&mut self, w: WinId, ev: &KeyEvent) -> bool {
        let id = self.focused(w);
        let arrow = ev.mods.alt && !ev.mods.cmd && !ev.mods.shift && matches!(ev.key, Key::Left | Key::Right);
        if !arrow || self.pane(id).and_then(Pane::viewer).is_some_and(edit::is_editor) {
            return false;
        }
        if ev.key == Key::Left {
            self.back(id)
        } else {
            self.forward(id)
        }
        true
    }

    /// Shows the find field of the panel in use.
    pub fn find(&mut self, w: WinId, tx: &mut Tx) {
        let id = self.focused(w);
        let Some(p) = self.pane_mut(id).filter(|p| p.find_hint().is_some()) else { return };
        // A new field takes the keyboard when it is drawn.
        if p.is_finding() {
            tx.focus(format!("filter-{id}"), true);
        }
        p.finding = true;
    }

    /// Closes the find field. An editor gets the keyboard back.
    pub fn stop_finding(&mut self, id: PaneId, tx: &mut Tx) {
        let Some(p) = self.pane_mut(id) else { return };
        p.stop_finding();
        tx.blur();
        if let Some(e) = self.body_mut::<edit::text::Editor>(id) {
            e.take_keyboard();
        }
        if let Some(r) = self.body_mut::<Rich>(id) {
            r.take_keyboard();
        }
    }

    /// The keys that are one letter, for when nothing is being typed.
    pub fn letter(&mut self, w: WinId, key: &str, tx: &mut Tx) -> bool {
        let focus = self.focused(w);
        let Some(viewer) = self.pane(focus).and_then(Pane::viewer).filter(|v| !edit::is_editor(*v)) else { return false };
        match key {
            "n" if viewer == Viewer::Media => self.play_another(focus, 1),
            "p" if viewer == Viewer::Media => self.play_another(focus, -1),
            "f" => self.toggle_full(w, focus, self.win(w).full, tx),
            "m" => self.toggle_solo(w, focus),
            _ => return false,
        }
        true
    }
}

pub fn on_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let w = s.window_of(tx.window_key());
    let focus = s.focused(w);
    if s.asking.as_ref().is_some_and(|a| a.win == w) {
        return edit::on_key(s, ev);
    }
    if s.win(w).convert.is_some() {
        return false;
    }
    if !s.win(w).deleting.is_empty() {
        if ev.key == Key::Escape {
            s.win_mut(w).deleting.clear();
        }
        return ev.key == Key::Escape;
    }
    if ev.key == Key::Function(1) || (ev.key == Key::Command('p') && ev.mods.shift) {
        s.toggle_palette(w);
        return true;
    }
    if commands::on_key(s, ev, tx) || s.history_key(w, ev) {
        return true;
    }
    // The menu takes this first, except in headless runs.
    if ev.key == Key::Command('p') {
        s.open_finder(w);
        return true;
    }
    let leaves = ev.key == Key::Escape && !s.pane(focus).is_some_and(Pane::is_finding) && s.win(w).tab().and_then(window::Tab::solo).is_none();
    if leaves && picker::on_key(s, w, ev) {
        return true;
    }
    let Some(p) = s.pane_mut(focus) else { return picker::on_key(s, w, ev) };
    match &ev.key {
        Key::Escape if p.is_finding() => s.stop_finding(focus, tx),
        Key::Escape if p.above().is_some() => s.back(focus),
        Key::Escape if p.picked.is_some() => {
            p.picked = None;
            p.table.reset_selection();
        }
        // The menu takes this first, except in headless runs.
        Key::Command('f') if !ev.mods.shift => s.find(w, tx),
        _ => {
            // Letters in the side panel are for its lists, not for the file.
            if matches!(ev.key, Key::Text(_)) && !(ev.mods.cmd || ev.mods.ctrl || ev.mods.alt) && tx.focus_within("side") {
                return false;
            }
            let took = p.open.as_mut().and_then(|o| o.body.as_mut()).is_some_and(|b| b.on_key(ev, tx));
            let by = match ev.key {
                _ if took || ev.mods != rune::Mods::default() => 0,
                Key::Left | Key::Up => -1,
                Key::Right | Key::Down => 1,
                _ => 0,
            };
            if let (Key::Text(t), false) = (&ev.key, took || ev.mods.cmd || ev.mods.ctrl || ev.mods.alt) {
                return s.letter(w, &t.to_lowercase(), tx);
            }
            if by != 0 && s.pane(focus).and_then(Pane::viewer) == Some(Viewer::Picture) {
                s.step_among(focus, by, picture::shows);
                return true;
            }
            return took || (ev.key == Key::Escape && s.leave_solo(w, tx)) || picker::on_key(s, w, ev);
        }
    }
    true
}

pub fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    s.poll(now, tx)
}

/// Files can have changed while another app was in front.
pub fn on_focus(s: &mut State, focused: bool, tx: &mut Tx) {
    git::in_front(focused);
    if focused {
        let w = s.window_of(tx.window_key());
        s.front = w;
        s.refresh(w);
        // The person may come back from System Settings.
        if s.has_settings() && !s.changing {
            s.look_at_system();
        }
        if s.settings.dialogs && !s.dialogs_allowed {
            s.watch_dialogs();
        }
    }
}

fn main() {
    system::use_terminal();
    web::native::prepare();
    let rest = || env::args_os().skip(2).collect::<Vec<_>>();
    if env::args_os().nth(1).is_some_and(|a| a == model::HELPER) {
        std::process::exit(model::help(&rest()));
    }
    if env::args_os().nth(1).is_some_and(|a| a == convert::PRINTER) {
        std::process::exit(convert::print(&rest()));
    }
    let comparing = env::args_os().nth(1).is_some_and(|a| a == compare::COMMAND);
    if comparing {
        match compare::named(&rest()) {
            Ok(both) if system::IS_MACOS => std::process::exit(compare::hand_over(&both)),
            Ok(_) => {}
            Err(why) => {
                eprintln!("abp: {why}");
                std::process::exit(2);
            }
        }
    }
    if env::args_os().nth(1).is_some_and(|a| a == search::COMMAND) {
        std::process::exit(search::command::run(&rest()));
    }
    if env::args_os().nth(1).is_some_and(|a| a == convert::COMMAND) {
        std::process::exit(convert::command(&rest()));
    }
    update::help_if_asked();
    // `abp data.csv`, or `abp --snap out.png -- data.csv` with Rune's own flags first.
    let args: Vec<_> = env::args_os().skip(1).collect();
    let at = args.iter().position(|a| a == "--").map_or(0, |i| i + 1);
    if !launch::is_first() {
        return;
    }
    // The command `abp` starts the app without names on macOS, and this is only for trying it there.
    let named = if system::IS_MACOS { &args[at..args.len().min(at + 1)] } else { &args[at..] };
    *FIRST.lock().unwrap() = launch::read(named, &env::current_dir().unwrap_or_default());
    let last = session::Session::load();
    let place = session::first_place(&last);
    *SESSION.lock().unwrap() = Some(last);
    thread::spawn(archive::clean_up);
    let spec = AppSpec {
        min_size: Some(window::MIN_SIZE),
        setup: Some(|s: &mut State, waker: Waker| {
            // The first window can close before the others, and its own waker does nothing then.
            let waker: Waker = match APP.get().cloned() {
                Some(app) => Arc::new(move || {
                    app.update(|s, _| {
                        s.absorb();
                    })
                }),
                None => waker,
            };
            s.images = ImageCache::new(waker.clone());
            if let Some(app) = APP.get().cloned() {
                web::native::wake_with(Arc::new(move || app.update_if(|s, _| s.absorb())));
            }
            s.waker = waker;
            let w = s.windows[0].id;
            if let Some(last) = SESSION.lock().unwrap().take() {
                if let Some([x, y, ..]) = session::first_place(&last) {
                    s.place_again(w, window::Corner::Points((x, y)));
                }
                s.restore(last);
            }
            let asked = std::mem::take(&mut *FIRST.lock().unwrap());
            if asked.is_empty() {
                s.refresh(w);
            } else {
                s.check_favorites();
            }
            for what in asked {
                match what {
                    launch::Asked::File(path) if system::IS_MACOS => s.go_to(w, &path),
                    what => s.show_asked(w, what),
                }
            }
            s.start_updates();
            s.watch_dialogs();
        }),
        poll: Some(poll),
        on_key: Some(on_key),
        ..AppSpec::new("AB+", place.map_or(window::SIZE, |[_, _, w, h]| window::size_of([w, h])), State::new, view::view)
    };
    drag::ab_watch_mouse();
    let mut app = App::new(spec);
    if let Some([x, y, ..]) = place {
        app = app.logical_position((x, y));
    }
    let _ = APP.set(app.handle());
    // On the others, files and addresses come on the command line of another start.
    let app = if system::IS_MACOS {
        app.on_open_files(|s, files, tx| s.open_files(files, tx)).on_open_url(|s, url, tx| {
            let w = s.some_window(tx);
            s.show_address(w, url);
        })
    } else {
        app.on_open_args(launch::started_again)
    };
    #[cfg(not(target_os = "macos"))]
    let app = app.on_modifiers(fileops::native::on_modifiers);
    let app = app
        // Someone clicks the icon in the Dock, and every window may be closed.
        .on_reopen(|s, _, tx| {
            let none = s.windows.is_empty();
            s.some_window(tx);
            none
        })
        // The tabs are in the titlebar. Without this macOS moves the window from any press there, on a tab too.
        .titlebar(tabs::titlebar())
        .on_focus(on_focus)
        // The app goes on while another window is open.
        .keep_running()
        .on_quit(session::on_quit)
        .on_quit_request(edit::on_quit_request)
        .on_close_request(edit::on_close_request)
        .on_close(window::on_close)
        .on_window(|h| *window::FIRST_WINDOW.lock().unwrap() = Some(h.clone()))
        .on_placement(window::on_placement);
    commands::menu_items().fold(app, App::menu_item).run();
}
