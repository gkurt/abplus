//! What can be done to a file or folder: its menu, the clipboard, copying, moving, the Trash and deleting.

use std::ffi::{CStr, c_char};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use rune::{DragPayload, El, Key, KeyEvent, Keybind, PointerPress, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, Dialog, Kit, Menu, MenuItem, Progress, Spinner, context_menu};

use crate::convert::{Folder, settle};
use crate::files::{self, Kind, id};
use crate::load::file_name;
use crate::pane::{Pane, PaneId, next_version};
use crate::system::{REVEAL, TRASH, c_path as c, disk, home, os_string};
use crate::window::{Place, TabId, WinId};
use crate::{APP, Done, Dragged, State, archive, keys};

#[cfg(target_os = "macos")]
unsafe extern "C" {
    safe fn ab_alt_down() -> bool;
    safe fn ab_clipboard_change() -> std::ffi::c_long;
    safe fn ab_clipboard_count() -> std::ffi::c_long;
    fn ab_copy_file(path: *const c_char) -> std::ffi::c_long;
    fn ab_clipboard_files(ask: bool, length: *mut usize) -> *mut c_char;
    fn ab_copy_to(from: *const c_char, to: *const c_char) -> *mut c_char;
    fn ab_trash(path: *const c_char) -> *mut c_char;
}

#[cfg(target_os = "linux")]
#[path = "fileops/linux.rs"]
pub mod native;
#[cfg(windows)]
#[path = "fileops/windows.rs"]
pub mod native;
#[cfg(not(target_os = "macos"))]
pub use native::*;

unsafe extern "C" {
    fn free(what: *mut std::ffi::c_void);
}

/// Where a menu was asked for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum From {
    Tree,
    Favorites,
    Checkouts,
    Grid(PaneId),
    Recent,
    /// The panel is the one whose name was clicked.
    Tab(TabId, Option<PaneId>),
}

/// The menu of a file or folder, or of a tab.
pub struct FileMenu {
    /// Empty for a tab that is not one file or folder.
    pub path: PathBuf,
    pub kind: Kind,
    pub from: From,
    at: PointerPress,
    /// The Option key is down, which turns some commands into others.
    alt: bool,
    clip: Clip,
    watch: u64,
}

/// The files on the clipboard.
#[derive(Default)]
struct Clip {
    count: usize,
    /// Unless macOS would have to ask the person first.
    names: Option<Vec<PathBuf>>,
}

/// The menu whose Option key is being watched. 0 when there is none.
static WATCHED: AtomicU64 = AtomicU64::new(0);

impl Drop for FileMenu {
    fn drop(&mut self) {
        let _ = WATCHED.compare_exchange(self.watch, 0, Ordering::Relaxed, Ordering::Relaxed);
    }
}

/// What a worker is doing to files.
pub struct Doing {
    id: u64,
    what: String,
    /// What it removes.
    pub gone: Option<PathBuf>,
}

/// Something that takes a worker.
pub enum Act {
    Copy(Vec<PathBuf>, PathBuf),
    Move(Vec<PathBuf>, PathBuf),
    Trash(PathBuf),
    Delete(PathBuf),
}

/// `why` is null, or a text that is ours to free.
fn answer(why: *mut c_char) -> Result<(), String> {
    if why.is_null() {
        return Ok(());
    }
    // SAFETY: a text of `strdup`, which nothing else has.
    let said = unsafe { CStr::from_ptr(why) }.to_string_lossy().into_owned();
    unsafe { free(why.cast()) };
    Err(said)
}

/// Whether macOS moved a file to the Trash, or why not.
pub fn trash(path: &Path) -> Result<(), String> {
    // SAFETY: the path outlives the call.
    answer(unsafe { ab_trash(c(path)?.as_ptr()) })
}

fn delete(path: &Path) -> Result<(), String> {
    let about = path.symlink_metadata().map_err(|e| e.to_string())?;
    // What a link leads to stays.
    if about.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) }.map_err(|e| e.to_string())
}

/// Whether AB+ offers to remove this. The home folder, what is around it, and disks are not for a menu.
fn removable(path: &Path) -> bool {
    path.parent().is_some_and(|p| p != Path::new("/Volumes")) && !home().starts_with(path)
}

/// `name`, or one like Finder's when `folder` has something of that name.
fn vacant(folder: &Path, name: &str, dir: bool) -> PathBuf {
    let (stem, ending) = match name.rfind('.').filter(|i| *i > 0 && !dir) {
        Some(dot) => name.split_at(dot),
        None => (name, ""),
    };
    let nth = |n: usize| match n {
        0 => name.to_owned(),
        1 => format!("{stem} copy{ending}"),
        n => format!("{stem} copy {n}{ending}"),
    };
    (0..).map(|n| folder.join(nth(n))).find(|p| p.symlink_metadata().is_err()).expect("some name is free")
}

/// Puts files in a folder, and never over others. Returns where the last one went.
fn put(files: &[PathBuf], into: &Path, moving: bool) -> Result<PathBuf, String> {
    let real = into.canonicalize().map_err(|e| format!("{} can't be opened: {e}", file_name(into)))?;
    let mut last = into.to_owned();
    for file in files {
        let name = file_name(file);
        let about = file.symlink_metadata().map_err(|_| format!("{name} no longer exists"))?;
        if about.is_dir() && file.canonicalize().is_ok_and(|f| real.starts_with(f)) {
            return Err(format!("{name} can't be moved or copied into itself"));
        }
        if moving && file.parent().and_then(|p| p.canonicalize().ok()).as_ref() == Some(&real) {
            last = file.clone();
            continue;
        }
        if moving && disk(file) == disk(&real) {
            last = vacant(into, &name, about.is_dir());
            settle(file, &last)?;
            continue;
        }
        // Only a whole copy gets its name.
        let hidden = Folder::new(into)?;
        let half = hidden.path().join(&name);
        answer(unsafe { ab_copy_to(c(file)?.as_ptr(), c(&half)?.as_ptr()) })?;
        last = vacant(into, &name, about.is_dir());
        settle(&half, &last)?;
        if moving {
            delete(file).map_err(|e| format!("{name} was copied, but the old one can't be removed: {e}"))?;
        }
    }
    Ok(last)
}

impl Act {
    fn run(&self) -> Result<Option<PathBuf>, String> {
        let on = |path: &Path, what: &str, e: String| format!("{} can't be {what}: {e}", file_name(path));
        match self {
            Act::Copy(files, into) => put(files, into, false).map(Some),
            Act::Move(files, into) => put(files, into, true).map(Some),
            Act::Trash(path) => trash(path).map(|()| None).map_err(|e| on(path, &format!("moved to the {TRASH}"), e)),
            Act::Delete(path) => delete(path).map(|()| None).map_err(|e| on(path, "deleted", e)),
        }
    }

    /// What the side panel says while it goes on.
    fn doing(&self) -> String {
        let some = |files: &[PathBuf]| match files {
            [one] => file_name(one),
            more => format!("{} items", more.len()),
        };
        match self {
            Act::Copy(files, into) => format!("Copying {} to {}…", some(files), file_name(into)),
            Act::Move(files, into) => format!("Moving {} to {}…", some(files), file_name(into)),
            Act::Trash(path) => format!("Moving {} to the {TRASH}…", file_name(path)),
            Act::Delete(path) => format!("Deleting {}…", file_name(path)),
        }
    }
}

impl State {
    fn clipboard(&self, ask: bool) -> Clip {
        let count = usize::try_from(ab_clipboard_count()).unwrap_or(0);
        if count == 0 {
            return Clip::default();
        }
        if let Some((_, path)) = self.copied.as_ref().filter(|c| c.0 == ab_clipboard_change()) {
            return Clip { count, names: Some(vec![path.clone()]) };
        }
        let mut length = 0;
        // SAFETY: the answer is null, or `length` bytes that are ours to free.
        let bytes = unsafe { ab_clipboard_files(ask, &mut length) };
        if bytes.is_null() {
            return Clip { count, names: None };
        }
        let all = unsafe { std::slice::from_raw_parts(bytes.cast::<u8>(), length) }.to_vec();
        unsafe { free(bytes.cast()) };
        let names: Vec<PathBuf> = all.split(|b| *b == 0).filter(|p| !p.is_empty()).map(|p| os_string(p.to_vec()).into()).collect();
        Clip { count, names: Some(names) }
    }

    fn copy_file(&mut self, path: &Path) {
        if let Ok(p) = c(path) {
            // SAFETY: the path outlives the call.
            self.copied = Some((unsafe { ab_copy_file(p.as_ptr()) }, path.to_owned()));
        }
    }

    /// Copies the files on the clipboard to a folder, or moves them there.
    pub fn paste_files(&mut self, w: WinId, into: &Path, moving: bool) {
        let files = self.clipboard(true).names.unwrap_or_default();
        if files.is_empty() {
            return self.tell(w, "There are no files on the clipboard.".into());
        }
        let into = into.to_owned();
        self.act(w, if moving { Act::Move(files, into) } else { Act::Copy(files, into) });
    }

    /// Shows what went wrong where the person sees it.
    pub fn tell(&mut self, w: WinId, why: String) {
        let focus = self.focused(w);
        if self.settings.panel {
            self.win_mut(w).files.error = Some(why);
        } else if let Some(p) = self.pane_mut(focus) {
            p.error = Some(why);
        }
    }

    pub fn act(&mut self, w: WinId, act: Act) {
        let gone = match &act {
            Act::Trash(p) | Act::Delete(p) => Some(p.clone()),
            _ => None,
        };
        if gone.as_ref().is_some_and(|p| self.win(w).is_going(p)) {
            return;
        }
        let id = next_version();
        let win = self.win_mut(w);
        win.acting.push(Doing { id, what: act.doing(), gone });
        win.files.error = None;
        self.work(move || Done::Acted { win: w, id, result: act.run() });
    }

    pub fn acted(&mut self, w: WinId, id: u64, result: Result<Option<PathBuf>, String>) {
        self.win_mut(w).acting.retain(|a| a.id != id);
        match result {
            Err(why) => self.tell(w, format!("{why}.")),
            Ok(new) => {
                self.refresh(w);
                let Some(new) = new.filter(|n| n.starts_with(&self.win(w).files.root)) else { return };
                if let Some(dir) = self.win_mut(w).files.reveal(&new) {
                    self.list(w, dir);
                }
            }
        }
    }

    pub fn open_menu(&mut self, w: WinId, path: &Path, kind: Kind, from: From, at: PointerPress) {
        let watch = next_version();
        self.win_mut(w).menu = Some(FileMenu { path: path.to_owned(), kind, from, at, alt: ab_alt_down(), clip: self.clipboard(false), watch });
        WATCHED.store(watch, Ordering::Relaxed);
        // Rune tells nobody when the Option key goes down alone.
        let Some(app) = APP.get().cloned().filter(|_| !cfg!(feature = "tooling")) else { return };
        thread::spawn(move || {
            let mut before = false;
            while WATCHED.load(Ordering::Relaxed) == watch {
                let now = ab_alt_down();
                if now != before {
                    before = now;
                    app.update(move |s, _| {
                        if let Some(m) = s.win_mut(w).menu.as_mut().filter(|m| m.watch == watch) {
                            m.alt = now;
                        }
                    });
                }
                thread::sleep(Duration::from_millis(40));
            }
        });
    }

    /// The menu of a tab, which also has the commands for the file in it.
    pub fn open_tab_menu(&mut self, w: WinId, tab: TabId, pane: Option<PaneId>, at: PointerPress) {
        let Some(t) = self.win(w).tabs.iter().find(|t| t.id == tab) else { return };
        let pane = pane.or_else(|| t.layout.contains(&t.focus).then_some(t.focus));
        // A comparison is about two files, and a file from an archive is a copy that goes with the app.
        let path = pane.and_then(|p| self.pane(p)).filter(|p| p.with.is_none()).and_then(|p| p.path());
        let path = path.filter(|p| archive::origin(p).is_none()).cloned().unwrap_or_default();
        self.open_menu(w, &path, files::kind(&path), From::Tab(tab, pane), at);
    }

    /// The keys for files, in the tree and in the grid of a folder. `path` is what is chosen.
    pub fn file_key(&mut self, w: WinId, path: &Path, ev: &KeyEvent) -> bool {
        match ev.key {
            Key::Command('c') => self.copy_file(path),
            Key::Command('v') => {
                let into = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
                self.paste_files(w, into, ev.mods.alt);
            }
            Key::Backspace if ev.mods.cmd && removable(path) => {
                if ev.mods.alt {
                    self.win_mut(w).deleting = Some(path.to_owned());
                } else {
                    self.act(w, Act::Trash(path.to_owned()));
                }
            }
            _ => return false,
        }
        true
    }
}

/// What every row and tile of a file does: it can be dragged, and has a menu.
pub fn grips(e: El, w: WinId, path: &Path, name: &str, kind: Kind, from: From) -> El {
    let (drag, out, menu) = (path.to_owned(), path.to_owned(), path.to_owned());
    e.drag_out(move |_: &State| Some(crate::drag::file_item(out.clone())))
        .on_drag_payload(move |_: &State| Some(DragPayload::new(Dragged::File(drag.clone()))))
        .drag_preview_label(name)
        .on_secondary_press(move |s: &mut State, at: PointerPress, _| s.open_menu(w, &menu, kind, from, at))
}

fn quoted(path: &Path) -> String {
    format!("“{}”", file_name(path))
}

/// What is being done to files, with something that moves until it is done.
pub fn doing(s: &State, w: WinId, k: &Kit) -> Option<El> {
    let all = &s.win(w).acting;
    if all.is_empty() {
        return None;
    }
    let lines = all.iter().map(|a| {
        row()
            .key(format!("doing-{}", a.id))
            .w_full()
            .gap(8.0)
            .center_y()
            .child(Spinner::new().size(14.0).essential(true).color(k.c.text_accent).build(k))
            .child(text(a.what.clone()).font(k.ty.text_xsmall).color(k.c.text_base).grow(1.0).min_w(0.0).truncate_middle().role("status"))
    });
    let bar = Progress::new(None).height(3.0);
    Some(col().key("doing").w_full().px(12.0).py(8.0).gap(6.0).fill(k.c.surface_raised).children(lines).child(bar.build(k).label("Working on files")))
}

/// The menu and the question of a window.
pub fn view(s: &State, w: WinId, k: &Kit, layer: &mut Vec<El>) {
    if let Some(m) = &s.win(w).menu {
        let mut over = Vec::new();
        layer.push(menu(s, w, m, k, &mut over));
        layer.extend(over);
    }
    let Some(path) = &s.win(w).deleting else { return };
    let close = move |s: &mut State| s.win_mut(w).deleting = None;
    let gone = path.clone();
    let foot = row().w_full().gap(8.0).child(el().grow(1.0)).child(Button::new("Cancel").on_press(close).build(k).key("cancel").autofocus()).child(
        Button::new("Delete")
            .variant(ButtonVariant::Danger)
            .on_press(move |s: &mut State| {
                s.win_mut(w).deleting = None;
                s.act(w, Act::Delete(gone.clone()));
            })
            .build(k)
            .key("delete"),
    );
    let why = format!("It is not moved to the {TRASH} and can't be restored.");
    Dialog::new("delete-file", format!("Delete {} permanently?", quoted(path)))
        .open(true)
        .width(440.0)
        .fit()
        .body_padded(true)
        .on_close(close)
        .child(text(why).font(k.ty.text_small).color(k.c.text_muted).wrap().w_full())
        .footer(foot)
        .build(k, layer);
}

fn menu(s: &State, w: WinId, m: &FileMenu, k: &Kit, layer: &mut Vec<El>) -> El {
    let item = |name: &str, act: fn(&mut State, WinId, &Path, &mut Tx)| {
        let path = m.path.clone();
        MenuItem::new(name).on_select_tx(move |s: &mut State, tx: &mut Tx| {
            s.win_mut(w).menu = None;
            act(s, w, &path, tx);
        })
    };
    let mut menu =
        context_menu("file-menu", el(), Some(m.at)).label("File actions").min_width(230.0).on_close(move |s: &mut State| s.win_mut(w).menu = None);
    if m.from == From::Tree {
        menu = menu.focus_return("files");
    }
    let there = m.kind != Kind::Missing;
    let of_tab = matches!(m.from, From::Tab(..));
    if let From::Tab(tab, pane) = m.from {
        menu = tab_items(s, w, tab, pane, menu);
        if m.path.as_os_str().is_empty() {
            return menu.build(k, layer);
        }
        if m.kind == Kind::Folder {
            menu = menu.separator();
        }
    }
    // The keys work on what is chosen in the tree or a folder, which this is not.
    let hint = |item: MenuItem, keys: &str| if of_tab { item } else { item.shortcut(Keybind::new(keys).label()) };
    if there && !of_tab {
        menu = menu.item(if m.alt {
            item("Open in New Window", |s, _, p, tx| {
                let new = s.open_window(None, Place::Beside, tx);
                s.open_kept(new, p);
            })
        } else {
            item("Open in New Tab", |s, w, p, _| s.open_kept(w, p))
        });
    }
    if m.kind == Kind::Folder {
        menu = menu.item(item("Use as Root", |s, w, p, _| s.set_root(w, p.to_owned())));
        menu = menu.item(item("Search in Files…", |s, w, p, tx| s.search_in_files(w, Some(p), tx)));
        if s.repo_at(&m.path).is_some_and(|r| r == m.path) {
            menu = menu.item(item("Show Repository", |s, w, p, _| s.open_repo(w, p)));
        }
    }
    menu = menu.separator();
    if there {
        menu =
            menu.item(if m.alt { item("Copy Path", |_, _, p, tx| tx.copy(id(p))) } else { hint(item("Copy", |s, _, p, _| s.copy_file(p)), "mod+c") });
        menu = menu.item(paste(w, m)).separator();
    }
    let starred = s.settings.favorites.contains(&m.path);
    menu = menu.item(item(if starred { "Remove from Favorites" } else { "Add to Favorites" }, |s, _, p, _| s.star(p)));
    if m.kind == Kind::File
        && let Some(open) = s.comparable(w).filter(|o| **o != m.path)
    {
        menu = menu.item(item(&format!("Compare with {}", quoted(open)), |s, w, p, _| {
            if let Some(open) = s.comparable(w).cloned() {
                s.compare(w, &open, p);
            }
        }));
    }
    if there {
        menu = menu.item(item("Compare with…", |s, w, p, tx| s.choose_compare(w, Some(p.to_owned()), tx)));
    }
    if m.kind == Kind::File {
        menu = menu.item(item("Convert…", |s, w, p, _| s.ask_convert(w, vec![p.to_owned()])));
    }
    menu = menu.separator();
    if there {
        menu = menu.item(item(REVEAL, |s, w, p, tx| {
            if let Err(e) = tx.reveal_path(p) {
                s.tell(w, format!("{} can't be shown: {e}", file_name(p)));
            }
        }));
    }
    if let Some(host) = s.web_host(&m.path).filter(|_| there) {
        menu = menu.item(item(&format!("Open in {host}"), |s, w, p, _| s.open_on_web(w, p)));
    }
    menu = menu.item(if m.alt { item("Copy Name", |_, _, p, tx| tx.copy(file_name(p))) } else { item("Copy Path", |_, _, p, tx| tx.copy(id(p))) });
    if there && removable(&m.path) {
        menu = menu.separator().item(if m.alt {
            hint(item("Delete Immediately…", |s, w, p, _| s.win_mut(w).deleting = Some(p.to_owned())), "mod+alt+backspace").danger(true)
        } else {
            hint(item(&format!("Move to {TRASH}"), |s, w, p, _| s.act(w, Act::Trash(p.to_owned()))), "mod+backspace")
        });
    }
    menu.build(k, layer)
}

type Run = Box<dyn Fn(&mut State, &mut Tx)>;

/// The commands for a tab itself.
fn tab_items(s: &State, w: WinId, tab: TabId, pane: Option<PaneId>, mut menu: Menu) -> Menu {
    let item = |name: &str, act: Run| {
        MenuItem::new(name).on_select_tx(move |s: &mut State, tx: &mut Tx| {
            s.win_mut(w).menu = None;
            act(s, tx);
        })
    };
    let tabs = &s.win(w).tabs;
    let Some((at, t)) = tabs.iter().enumerate().find(|(_, t)| t.id == tab) else { return menu };
    if t.passing {
        menu = menu.item(item("Keep Tab", Box::new(move |s, _| s.keep(tab))));
    }
    let others: Vec<TabId> = tabs.iter().map(|t| t.id).filter(|t| *t != tab).collect();
    let after: Vec<TabId> = tabs[at + 1..].iter().map(|t| t.id).collect();
    let (alone, last) = (others.is_empty(), after.is_empty());
    menu = menu
        .item(item("Move to New Window", Box::new(move |s, tx| _ = s.open_window(Some(tab), Place::Beside, tx))).aria_disabled(alone))
        .separator()
        .item(item("Close Tab", Box::new(move |s, _| s.close_tab(w, tab))).shortcut(Keybind::new(keys::CLOSE_TAB).label()))
        .item(item("Close Other Tabs", Box::new(move |s, _| s.close_tabs(w, others.clone()))).aria_disabled(alone))
        .item(item("Close Tabs to the Right", Box::new(move |s, _| s.close_tabs(w, after.clone()))).aria_disabled(last));
    match pane {
        Some(pane) if t.layout.pane_count() > 1 => {
            let name = s.pane(pane).and_then(Pane::name).unwrap_or_else(|| "Panel".into());
            menu.item(item(&format!("Close “{name}”"), Box::new(move |s, _| s.close_pane(pane))))
        }
        _ => menu,
    }
}

/// The command for the files on the clipboard, which it names when it can.
fn paste(w: WinId, m: &FileMenu) -> MenuItem {
    let verb = if m.alt { "Move" } else { "Paste" };
    let what = match (&m.clip.names, m.clip.count) {
        (_, 0) => String::new(),
        (Some(names), _) if names.len() == 1 => format!(" {}", quoted(&names[0])),
        (_, 1) => " 1 File".into(),
        (_, n) => format!(" {n} Files"),
    };
    let into = if m.kind == Kind::Folder { m.path.clone() } else { m.path.parent().unwrap_or(&m.path).to_owned() };
    let moving = m.alt;
    let mut out = MenuItem::new(format!("{verb}{what}{}", if moving && m.clip.count > 0 { " Here" } else { "" })).aria_disabled(m.clip.count == 0);
    if !matches!(m.from, From::Tab(..)) {
        out = out.shortcut(Keybind::new(if moving { "mod+alt+v" } else { "mod+v" }).label());
    }
    if let Some(names) = m.clip.names.as_ref().filter(|n| n.len() > 1) {
        let some: Vec<String> = names.iter().take(3).map(|p| file_name(p)).collect();
        out = out.description(some.join(", ") + if names.len() > 3 { "…" } else { "" });
    }
    let folder = into.clone();
    out.help(format!("Into {}", file_name(&into))).on_select_tx(move |s: &mut State, _| {
        s.win_mut(w).menu = None;
        s.paste_files(w, &folder, moving);
    })
}

#[cfg(test)]
mod tests {
    use std::env;

    use super::*;

    #[cfg(unix)]
    #[test]
    fn files_are_copied_and_moved_but_never_over_others() {
        use std::os::unix::fs::symlink;

        let f = Folder::new(&env::temp_dir()).unwrap();
        let at = |p: &str| f.path().join(p);
        fs::create_dir_all(at("a/deep")).unwrap();
        fs::create_dir_all(at("b")).unwrap();
        fs::write(at("a/x.txt"), "x").unwrap();
        fs::write(at("a/deep/y"), "y").unwrap();
        fs::write(at("b/x.txt"), "other").unwrap();
        symlink("x.txt", at("a/link")).unwrap();

        assert_eq!(put(&[at("a/x.txt")], &at("b"), false).unwrap(), at("b/x copy.txt"));
        assert_eq!(put(&[at("a/x.txt")], &at("b"), false).unwrap(), at("b/x copy 2.txt"));
        assert_eq!(fs::read(at("b/x.txt")).unwrap(), b"other");
        assert_eq!(put(&[at("a")], &at("b"), false).unwrap(), at("b/a"));
        assert_eq!(fs::read(at("b/a/deep/y")).unwrap(), b"y");
        assert_eq!(fs::read_link(at("b/a/link")).unwrap(), Path::new("x.txt"));
        assert_eq!(fs::read_dir(at("b")).unwrap().count(), 4, "nothing is left of the copying");

        // A folder can't hold itself, also through a link.
        symlink(at("a/deep"), at("way")).unwrap();
        for into in ["a", "a/deep", "way"] {
            for moving in [false, true] {
                assert!(put(&[at("a")], &at(into), moving).unwrap_err().contains("itself"));
            }
        }
        // Moving to where it is changes nothing.
        assert_eq!(put(&[at("a/x.txt")], &at("a"), true).unwrap(), at("a/x.txt"));
        assert_eq!(put(&[at("a/x.txt"), at("a/deep")], &at("b"), true).unwrap(), at("b/deep"));
        assert!(!at("a/x.txt").exists() && at("b/x copy 3.txt").exists());
        assert!(put(&[at("none")], &at("b"), false).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn deleting_a_link_keeps_what_it_leads_to() {
        use std::os::unix::fs::symlink;

        let f = Folder::new(&env::temp_dir()).unwrap();
        fs::create_dir(f.path().join("real")).unwrap();
        fs::write(f.path().join("real/file"), "").unwrap();
        symlink(f.path().join("real"), f.path().join("link")).unwrap();
        symlink(f.path().join("real"), f.path().join("real/inner")).unwrap();
        delete(&f.path().join("link")).unwrap();
        assert!(f.path().join("real/file").exists());
        delete(&f.path().join("real")).unwrap();
        assert_eq!(fs::read_dir(f.path()).unwrap().count(), 0);
    }

    #[test]
    fn some_folders_are_never_removed() {
        let disk = if crate::system::IS_MACOS { "/Volumes/Disk" } else { "/" };
        for p in ["/", disk].map(Path::new).into_iter().chain([home().as_path(), home().parent().unwrap()]) {
            assert!(!removable(p), "{p:?}");
        }
        assert!(removable(&home().join("a")) && removable(Path::new("/tmp/x")));
    }

    #[test]
    fn copies_are_named_as_in_finder() {
        let f = Folder::new(&env::temp_dir()).unwrap();
        for name in [".env", "v1.2"] {
            fs::write(f.path().join(name), "").unwrap();
        }
        let name = |n: &str, dir| file_name(&vacant(f.path(), n, dir));
        assert_eq!((name("new", false), name(".env", false), name("v1.2", true)), ("new".into(), ".env copy".into(), "v1.2 copy".into()));
    }
}
