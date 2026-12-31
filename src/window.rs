//! Windows, and the tabs in them. Every window shares one `State`.

use std::path::PathBuf;
use std::sync::Mutex;

use rune::{SharedWindowSpec, Tx, WindowHandle, WindowOptions, WindowPlacement};
use rune_kit::{DockDropTarget, DockEdge, DockLayout, DockOutcome, MenuState};

use crate::State;
use crate::edit::Then;
use crate::fileops::{Doing, FileMenu};
use crate::files::Files;
use crate::palette::Palette;
use crate::pane::{Pane, PaneId, next_version};
use crate::settings::Settings;

pub type WinId = u64;
pub type TabId = u64;

/// The key of the window that the app starts with.
pub const MAIN: &str = "main";
pub const SIZE: (f32, f32) = (1100.0, 720.0);
pub const MIN_SIZE: (f32, f32) = (560.0, 360.0);

/// The first window's handle, which Rune hands out before the state can be reached.
pub static FIRST_WINDOW: Mutex<Option<WindowHandle>> = Mutex::new(None);

/// Where a new window goes.
pub enum Place {
    /// A little below the window in use.
    Beside,
    /// Under a point on the screen, in pixels or in points.
    Pixels((i32, i32)),
    Points((f64, f64)),
    /// A place and a size, in points.
    Frame([f64; 4]),
}

/// Where the corner of a window goes, in pixels or in points.
#[derive(Clone, Copy)]
pub enum Corner {
    Pixels((i32, i32)),
    Points((f64, f64)),
}

/// Panels side by side.
pub struct Tab {
    pub id: TabId,
    pub layout: DockLayout<PaneId>,
    /// The panel that a file picked in the side panel opens in.
    pub focus: PaneId,
    /// The panel that fills the window, over the others and the side panel.
    pub solo: Option<PaneId>,
    /// It is for looking: the next file picked in the side panel takes its place.
    pub passing: bool,
}

impl Tab {
    pub fn solo(&self) -> Option<PaneId> {
        self.solo.filter(|p| self.layout.contains(p))
    }

    /// The panels to draw.
    pub fn shown(&self) -> DockLayout<PaneId> {
        let Some(only) = self.solo() else { return self.layout.clone() };
        let mut layout = DockLayout::empty();
        layout.set_root(only);
        layout
    }
}

pub struct Win {
    pub id: WinId,
    /// Rune's name for the window.
    pub key: String,
    pub tabs: Vec<Tab>,
    pub active: TabId,
    /// The tabs in the order they were in front, the last one at the end.
    viewed: Vec<TabId>,
    /// Where something dragged would go.
    pub hover: Option<DockDropTarget<PaneId>>,
    pub files: Files,
    /// The window went to full screen for one file.
    pub full: bool,
    /// Where a dragged tab or file would go in the strip of tabs.
    pub strip_drop: Option<usize>,
    pub palette: Option<Palette>,
    pub convert: Option<crate::convert::dialog::Convert>,
    /// It chooses a file for a dialog of another app.
    pub picking: Option<crate::picker::Picking>,
    pub menu: Option<FileMenu>,
    /// The side panel lists the Git repositories instead of files.
    pub checkouts: bool,
    /// The one that the keys are at in that list.
    pub repo_at: Option<PathBuf>,
    /// The person is asked whether to delete these for good.
    pub deleting: Vec<PathBuf>,
    /// What is being done to files.
    pub acting: Vec<Doing>,
    /// Its place and size on the screen, in points.
    pub at: [f64; 4],
    /// Where it still has to go.
    pub wanted: Option<Corner>,
    /// The menu of the app, where the system has no bar for it.
    pub main_menu: MenuState,
    /// Its last tab is gone, so it closes.
    pub closing: bool,
    handle: Option<WindowHandle>,
    /// The title the window has now.
    title: String,
    /// macOS shows that a file is not saved.
    edited: bool,
}

impl Win {
    pub fn new(key: &str, settings: &Settings) -> Win {
        let root = settings.root.clone().filter(|r| r.is_dir()).unwrap_or_else(crate::system::home);
        let mut w = Win {
            id: next_version(),
            key: key.into(),
            tabs: Vec::new(),
            active: 0,
            viewed: Vec::new(),
            hover: None,
            files: Files::new(root),
            full: false,
            strip_drop: None,
            palette: None,
            convert: None,
            picking: None,
            menu: None,
            checkouts: false,
            repo_at: None,
            deleting: Vec::new(),
            acting: Vec::new(),
            at: [120.0, 80.0, SIZE.0 as f64, SIZE.1 as f64],
            wanted: None,
            main_menu: MenuState::new(),
            closing: false,
            handle: None,
            title: String::new(),
            edited: false,
        };
        w.add_tab();
        w
    }

    /// It is being deleted, or on its way to the Trash.
    pub fn is_going(&self, path: &std::path::Path) -> bool {
        self.acting.iter().any(|a| a.gone.iter().any(|g| g == path))
    }

    /// Puts a tab in front.
    pub fn go(&mut self, tab: TabId) {
        self.active = tab;
        self.viewed.retain(|t| *t != tab);
        self.viewed.push(tab);
    }

    pub fn tab(&self) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == self.active)
    }

    pub fn tab_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == self.active)
    }

    /// It has only an empty tab, so the window has no strip of tabs.
    pub fn is_bare(&self) -> bool {
        matches!(&self.tabs[..], [only] if only.layout.is_empty())
    }

    /// Adds an empty tab after the one in front, and shows it.
    pub fn add_tab(&mut self) -> TabId {
        let id = next_version();
        let at = self.tabs.iter().position(|t| t.id == self.active).map_or(self.tabs.len(), |i| i + 1);
        self.tabs.insert(at, Tab { id, layout: DockLayout::empty(), focus: 0, solo: None, passing: false });
        self.go(id);
        id
    }

    /// Takes a tab out, and shows the one that was in front before it, or else the one beside it.
    fn take_tab(&mut self, id: TabId) -> Option<Tab> {
        let at = self.tabs.iter().position(|t| t.id == id)?;
        let tab = self.tabs.remove(at);
        if self.active == id {
            self.viewed.retain(|v| self.tabs.iter().any(|t| t.id == *v));
            let beside = self.tabs.get(at).or(self.tabs.last()).map_or(0, |t| t.id);
            self.go(self.viewed.last().copied().unwrap_or(beside));
        }
        Some(tab)
    }

    /// Shows the tab `by` places from the one in front, going around the ends.
    pub fn step_tab(&mut self, by: isize) {
        let Some(at) = self.tabs.iter().position(|t| t.id == self.active) else { return };
        let to = (at as isize + by).rem_euclid(self.tabs.len() as isize);
        self.go(self.tabs[to as usize].id);
    }

    /// Fills the empty tab in front with a panel.
    pub fn show_pane(&mut self, id: PaneId) {
        if self.tab().is_none() {
            self.add_tab();
        }
        if let Some(t) = self.tab_mut() {
            t.layout.set_root(id);
            t.focus = id;
        }
    }

    pub fn remove_pane(&mut self, id: PaneId) {
        for t in &mut self.tabs {
            if t.layout.remove(&id) && t.focus == id {
                t.focus = t.layout.panes().first().map_or(0, |p| **p);
            }
        }
    }
}

impl State {
    pub fn show_tab(&mut self, w: WinId, tab: TabId) {
        let win = self.win_mut(w);
        win.go(tab);
        self.follow(w);
    }

    pub fn new_tab(&mut self, w: WinId) {
        let win = self.win_mut(w);
        if !win.is_bare() {
            win.add_tab();
        }
    }

    /// Closes several tabs, after one question about all their edits.
    pub fn close_tabs(&mut self, w: WinId, tabs: Vec<TabId>) {
        let panes: Vec<PaneId> =
            self.win(w).tabs.iter().filter(|t| tabs.contains(&t.id)).flat_map(|t| t.layout.panes().into_iter().copied()).collect();
        if self.ask_first(w, panes, Then::CloseTabs(w, tabs.clone())) {
            return;
        }
        for tab in tabs {
            self.close_tab(w, tab);
        }
    }

    /// Closes a tab and its files. After the last one the window has an empty tab.
    pub fn close_tab(&mut self, w: WinId, tab: TabId) {
        if self.win(w).is_bare() {
            return;
        }
        let panes: Vec<PaneId> = self.win(w).tabs.iter().filter(|t| t.id == tab).flat_map(|t| t.layout.panes().into_iter().copied()).collect();
        if self.ask_first(w, panes, Then::CloseTab(w, tab)) {
            return;
        }
        self.note_closed(w, tab);
        let Some(t) = self.win_mut(w).take_tab(tab) else { return };
        self.panes.retain(|p| !t.layout.contains(&p.id));
        if self.win(w).tabs.is_empty() {
            self.win_mut(w).add_tab();
        }
        self.follow(w);
    }

    fn close_if_empty(&mut self, w: WinId) {
        let win = self.win_mut(w);
        win.closing = win.tabs.is_empty();
    }

    /// Takes a tab out of the window it is in.
    fn take_tab(&mut self, tab: TabId) -> Option<Tab> {
        let from = self.windows.iter().find(|w| w.tabs.iter().any(|t| t.id == tab))?.id;
        let t = self.win_mut(from).take_tab(tab);
        self.close_if_empty(from);
        t
    }

    /// Moves a tab to place `at` in a window, which can be the one it is in.
    pub fn move_tab(&mut self, tab: TabId, w: WinId, at: usize) {
        let from = self.win(w).tabs.iter().position(|t| t.id == tab);
        let Some(mut t) = self.take_tab(tab) else { return };
        t.passing = false;
        // Taking it out moved the ones after it.
        let at = if from.is_some_and(|f| f < at) { at - 1 } else { at };
        let win = self.win_mut(w);
        // A window that is only an empty tab gives its place to the file.
        if from.is_none() && win.is_bare() {
            win.tabs.clear();
        }
        let at = at.min(win.tabs.len());
        win.tabs.insert(at, t);
        win.closing = false;
        self.show_tab(w, tab);
    }

    /// Moves the panels of a tab next to a panel of the tab in front.
    pub fn drop_tab(&mut self, w: WinId, tab: TabId, target: DockDropTarget<PaneId>) {
        if self.win(w).active == tab || self.win(w).tab().is_none() {
            return;
        }
        let Some(from) = self.take_tab(tab) else { return };
        let front = self.win(w).active;
        let mut target = target;
        for id in from.layout.panes().into_iter().copied() {
            let Some(t) = self.win_mut(w).tab_mut() else { return };
            (t.solo, t.passing) = (None, false);
            if let DockOutcome::Replaced { previous } = t.layout.apply_drop(id, &target, 0.5) {
                // What was there gets a tab of its own.
                let win = self.win_mut(w);
                win.add_tab();
                win.show_pane(previous);
                win.go(front);
            }
            // The rest go beside the first.
            target = DockDropTarget::Leaf { pane: id, edge: DockEdge::Right };
        }
        if let Some(t) = self.win_mut(w).tab_mut() {
            t.focus = from.focus;
        }
        self.follow(w);
    }

    /// Lets a panel fill the window, or puts everything back.
    pub fn toggle_solo(&mut self, w: WinId, pane: PaneId) {
        if let Some(t) = self.win_mut(w).tab_mut() {
            t.solo = if t.solo().is_some() { None } else { Some(pane) };
            t.focus = pane;
        }
        self.follow(w);
    }

    /// Shows only this file on the whole screen, or goes back. `on` is what the window does now.
    pub fn toggle_full(&mut self, w: WinId, pane: PaneId, on: bool, tx: &mut Tx) {
        let win = self.win_mut(w);
        win.full = !on;
        if let Some(t) = win.tab_mut() {
            t.solo = (!on).then_some(pane);
            t.focus = pane;
        }
        tx.set_full_screen(!on);
        self.follow(w);
    }

    /// Escape goes back from a file that fills the window or the screen.
    pub fn leave_solo(&mut self, w: WinId, tx: &mut Tx) -> bool {
        let Some(pane) = self.win(w).tab().and_then(Tab::solo) else { return false };
        if self.win(w).full {
            self.toggle_full(w, pane, true, tx);
        } else {
            self.toggle_solo(w, pane);
        }
        true
    }

    /// Opens a window with `tab`, or with an empty one.
    pub fn open_window(&mut self, tab: Option<TabId>, at: Place, tx: &mut Tx) -> WinId {
        let [x, y, ..] = self.win(self.window_of(tx.window_key())).at;
        let w = self.add_window(tab);
        let size = if let Place::Frame([_, _, w, h]) = at { size_of([w, h]) } else { SIZE };
        let mut options = WindowOptions::default();
        options.min_size = Some(MIN_SIZE);
        // The pointer ends up on the tab.
        if let Place::Pixels((x, y)) = at {
            let at = (x - 160, y - 40);
            options.position = Some(at);
            self.place_again(w, Corner::Pixels(at));
        }
        let mut spec = SharedWindowSpec::new(self.win(w).key.clone(), "AB+", size, crate::view::view)
            .options(options)
            .titlebar(crate::tabs::titlebar())
            .poll(crate::poll)
            .on_key(crate::on_key)
            .on_focus(crate::on_focus)
            .on_placement(on_placement)
            .on_close(on_close);
        #[cfg(not(target_os = "macos"))]
        {
            spec = spec.on_mods(crate::fileops::native::on_modifiers);
        }
        match at {
            Place::Beside => spec = self.placed(w, spec, (x + 28.0, y + 28.0)),
            Place::Points((x, y)) => spec = self.placed(w, spec, (x - 80.0, y - 20.0)),
            Place::Frame([x, y, ..]) => spec = self.placed(w, spec, (x, y)),
            Place::Pixels(_) => {}
        }
        self.win_mut(w).handle = Some(tx.open_shared_window(spec));
        self.refresh(w);
        self.follow(w);
        w
    }

    fn placed(&mut self, w: WinId, spec: SharedWindowSpec<State>, at: (f64, f64)) -> SharedWindowSpec<State> {
        self.place_again(w, Corner::Points(at));
        spec.logical_position(at)
    }

    /// X11 leaves the first place of a window to the window manager, so it is asked again once the window is there.
    pub fn place_again(&mut self, w: WinId, at: Corner) {
        self.win_mut(w).wanted = cfg!(target_os = "linux").then_some(at);
    }

    fn add_window(&mut self, tab: Option<TabId>) -> WinId {
        let from = self.windows.iter().find(|w| w.tabs.iter().any(|t| Some(t.id) == tab)).map(|w| w.id);
        let mut win = Win::new(&format!("window-{}", next_version()), &self.settings);
        if let Some(t) = tab.and_then(|t| self.take_tab(t)) {
            win.go(t.id);
            win.tabs = vec![t];
        }
        let id = win.id;
        self.windows.push(win);
        if let Some(f) = from {
            self.follow(f);
        }
        id
    }

    /// Moves every tab into one window.
    pub fn merge_windows(&mut self, w: WinId) {
        let others: Vec<TabId> = self.windows.iter().filter(|x| x.id != w).flat_map(|x| x.tabs.iter().map(|t| t.id)).collect();
        let front = self.win(w).active;
        for tab in others {
            let end = self.win(w).tabs.len();
            self.move_tab(tab, w, end);
        }
        if self.win(w).tabs.iter().any(|t| t.id == front) {
            self.show_tab(w, front);
        }
    }

    /// Closes the windows whose last tab is gone. Works for hidden ones too, which draw no frames.
    pub fn close_emptied(&mut self) {
        for win in self.windows.iter_mut().filter(|w| w.closing) {
            let first = (win.key == MAIN).then(|| FIRST_WINDOW.lock().unwrap().clone()).flatten();
            if let Some(h) = win.handle.take().or(first) {
                h.close();
                win.closing = false;
            }
        }
    }

    /// Brings a window to the front.
    pub fn raise(&self, w: WinId) {
        if let Some(h) = self.handle(w) {
            h.focus();
        }
    }

    pub fn handle(&self, w: WinId) -> Option<WindowHandle> {
        let first = || (self.win(w).key == MAIN).then(|| FIRST_WINDOW.lock().unwrap().clone()).flatten();
        self.win(w).handle.clone().or_else(first)
    }

    /// Tells the viewers which of them are on screen.
    pub fn update_shown(&mut self) {
        let on: Vec<PaneId> =
            self.windows.iter().filter_map(Win::tab).flat_map(|t| t.shown().panes().into_iter().copied().collect::<Vec<_>>()).collect();
        let due: Vec<_> =
            self.panes.iter_mut().filter(|p| on.contains(&p.id)).filter_map(|p| Some((p.id, p.later.take()?, p.loading.clone()?))).collect();
        for (id, later, path) in due {
            self.load_as(id, &path, later.sheet, later.viewer);
        }
        let mut smart = false;
        for p in &mut self.panes {
            let now = on.contains(&p.id);
            smart |= now && p.smart.as_ref().is_some_and(|name| !name.is_empty());
            if let Some(body) = p.open.as_mut().filter(|o| o.on_screen != now).map(|o| {
                o.on_screen = now;
                &mut o.body
            }) {
                body.iter_mut().for_each(|b| b.shown(now));
            }
        }
        crate::live::smart_visible(smart);
    }

    /// Names the window after the file in use.
    pub fn name_window(&mut self, w: WinId, tx: &mut Tx) {
        let pane = self.pane(self.focused(w));
        let path = pane.and_then(Pane::path).cloned();
        let title = pane.and_then(Pane::name).unwrap_or_else(|| "AB+".into());
        let edited = pane.is_some_and(Pane::unsaved);
        let win = self.win_mut(w);
        if win.edited != edited {
            win.edited = edited;
            tx.set_document_edited(edited);
        }
        if win.title != title {
            win.title = title.clone();
            tx.set_title(title);
            tx.set_represented_file(path);
        }
    }
}

pub fn on_placement(s: &mut State, at: WindowPlacement, tx: &mut Tx) -> bool {
    let w = s.window_of(tx.window_key());
    if let Some(at) = s.win_mut(w).wanted.take()
        && let Some(h) = s.handle(w)
    {
        match at {
            Corner::Pixels(at) => h.set_position(at),
            Corner::Points(at) => h.set_logical_position(at),
        }
    }
    // Full screen is not a size to come back to.
    if !at.full_screen && !at.minimized {
        let ((x, y), (width, height)) = (at.logical_position(), at.content_size);
        s.win_mut(w).at = [x, y, (width as f64 / at.scale).round(), (height as f64 / at.scale).round()];
    }
    false
}

/// A saved size that a window can have.
pub fn size_of([w, h]: [f64; 2]) -> (f32, f32) {
    ((w as f32).clamp(MIN_SIZE.0, 8000.0), (h as f32).clamp(MIN_SIZE.1, 8000.0))
}

/// A window has closed: its files go with it. After the last one the app goes too, unless its icon is in the menu bar.
pub fn on_close(s: &mut State, tx: &mut Tx) {
    let key = tx.window_key().unwrap_or(MAIN).to_owned();
    let Some(at) = s.windows.iter().position(|w| w.key == key) else { return };
    // The last window comes back at the next start, so it is saved while it is still here.
    let stays = s.stays() && !s.quitting;
    if s.windows.len() == 1 {
        if stays { s.save_session() } else { s.quit() }
    }
    let mut win = s.windows.remove(at);
    s.picker_closed(win.picking.take());
    s.gone.at = win.at;
    s.panes.retain(|p| !win.tabs.iter().any(|t| t.layout.contains(&p.id)));
    match s.windows.first() {
        None if stays => {}
        None => tx.quit(),
        Some(next) if s.front == win.id => s.front = next.id,
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window with one tab for each of `tabs`, holding that many panels.
    fn state(tabs: &[usize]) -> (State, WinId, Vec<TabId>) {
        let mut s = State::new();
        let w = s.windows[0].id;
        s.win_mut(w).tabs.clear();
        for n in tabs {
            s.win_mut(w).add_tab();
            for i in 0..*n {
                let id = next_version();
                s.panes.push(Pane::new(id));
                if i == 0 {
                    s.win_mut(w).show_pane(id);
                } else {
                    s.win_mut(w).tab_mut().unwrap().layout.dock_at_root(id, DockEdge::Right, 0.5);
                }
            }
        }
        let ids = s.win(w).tabs.iter().map(|t| t.id).collect();
        (s, w, ids)
    }

    fn order(s: &State, w: WinId) -> Vec<TabId> {
        s.win(w).tabs.iter().map(|t| t.id).collect()
    }

    #[test]
    fn settings_have_one_tab_and_keep_it() {
        let (mut s, w, _) = state(&[1]);
        s.open_settings(w);
        s.open_settings(w);
        assert_eq!((s.win(w).tabs.len(), s.has_settings()), (2, true));
        assert_eq!(s.pane(s.focused(w)).unwrap().name().as_deref(), Some("Settings"));
        // A file opens beside them, not in their place.
        s.load(w, std::path::Path::new("/nothing.txt"));
        assert_eq!((s.win(w).tabs.len(), s.has_settings()), (3, true));
        s.open_settings(w);
        let tab = s.win(w).active;
        s.close_tab(w, tab);
        assert_eq!((s.win(w).tabs.len(), s.has_settings()), (2, false));
    }

    #[test]
    fn a_tab_for_looking_is_used_again_until_it_is_kept() {
        let (mut s, w, _) = state(&[1]);
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("samples");
        let shown = |s: &State| (s.win(w).tabs.len(), s.pane(s.focused(w)).unwrap().path().unwrap().file_name().unwrap().to_owned());
        s.peek(w, &dir.join("people.csv"), false);
        s.peek(w, &dir, true);
        assert_eq!(shown(&s), (2, "samples".into()));
        s.keep_tab(w);
        s.peek(w, &dir.join("notes.md"), false);
        assert_eq!(shown(&s), (3, "notes.md".into()));
        // What is open already is not opened again, and opening it to stay keeps it.
        s.open_kept(w, &dir.join("notes.md"));
        assert_eq!(shown(&s), (3, "notes.md".into()));
        s.peek(w, &dir.join("dot.png"), false);
        assert_eq!(shown(&s), (4, "dot.png".into()));
        // Editing keeps it, too.
        s.load_as(s.focused(w), &dir.join("dot.png"), 0, Some(crate::viewer::Viewer::Bytes));
        assert!(!s.win(w).tab().unwrap().passing);
    }

    #[test]
    fn dropped_folders_open_where_they_are_dropped() {
        let (mut s, w, _) = state(&[1]);
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        s.set_root(w, dir.to_owned());
        let first = s.focused(w);
        s.drop_file(w, &dir.join("samples"), DockDropTarget::Leaf { pane: first, edge: DockEdge::Center });
        let shown = |s: &State, id| s.pane(id).unwrap().path().cloned();
        assert_eq!((s.focused(w), shown(&s, first)), (first, Some(dir.join("samples"))));
        s.drop_file(w, &dir.join("src"), DockDropTarget::Leaf { pane: first, edge: DockEdge::Right });
        assert_eq!((s.win(w).tab().unwrap().layout.pane_count(), shown(&s, s.focused(w))), (2, Some(dir.join("src"))));
        assert_eq!(s.win(w).files.root, dir, "the tree stays");
        // On the tree, a folder from outside becomes its folder.
        s.drop_on_tree(w, &dir.join("src"));
        assert_eq!(s.win(w).files.root, dir);
        s.drop_on_tree(w, dir.parent().unwrap());
        assert_eq!(s.win(w).files.root, dir.parent().unwrap());
        assert_eq!(shown(&s, first), Some(dir.join("samples")));
    }

    #[test]
    fn several_dropped_files_open_beside_each_other_in_tabs() {
        let (mut s, w, _) = state(&[1]);
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("samples");
        let files = ["dot.png", "people.csv", "notes.md"].map(|n| dir.join(n));
        let first = s.focused(w);
        s.drop_files(w, &files, DockDropTarget::Leaf { pane: first, edge: DockEdge::Center });
        let shown: Vec<_> = s.win(w).tabs.iter().filter_map(|t| s.pane(t.focus)?.path().cloned()).collect();
        assert_eq!(shown, files);
        assert_eq!(s.focused(w), first, "the first one is in front");
    }

    #[test]
    fn another_viewer_can_have_a_tab_of_its_own() {
        let (mut s, w, _) = state(&[1]);
        let id = s.focused(w);
        s.load(w, &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/people.csv"));
        s.view_apart(id, crate::viewer::Viewer::Hex);
        assert_eq!((s.win(w).tabs.len(), s.focused(w) != id), (2, true));
        assert!(s.settings.viewers.is_empty(), "the default viewer stays");
    }

    #[test]
    fn closing_a_tab_shows_the_one_before_it() {
        let (mut s, w, t) = state(&[1, 1, 1, 1]);
        for i in [0, 2, 1, 3] {
            s.show_tab(w, t[i]);
        }
        s.close_tab(w, t[3]);
        assert_eq!(s.win(w).active, t[1]);
        // One that is gone by then is passed over.
        s.close_tab(w, t[2]);
        s.close_tab(w, t[1]);
        assert_eq!(s.win(w).active, t[0]);
    }

    #[test]
    fn a_click_on_a_folder_keeps_what_is_open() {
        let (mut s, w, _) = state(&[1]);
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).to_owned();
        s.set_root(w, dir.clone());
        s.press_row(w, &dir.join("src"), true);
        assert_eq!(s.pane(s.focused(w)).unwrap().path(), Some(&dir.join("src")), "nothing was open");
        s.press_row(w, &dir.join("samples"), true);
        assert_eq!((s.win(w).tabs.len(), s.pane(s.focused(w)).unwrap().path()), (2, Some(&dir.join("src"))));
        s.open_kept(w, &dir.join("samples"));
        assert_eq!((s.win(w).tabs.len(), s.pane(s.focused(w)).unwrap().path()), (3, Some(&dir.join("samples"))));
    }

    #[test]
    fn other_tabs_close_together() {
        let (mut s, w, t) = state(&[1, 2, 1, 1]);
        s.show_tab(w, t[3]);
        s.close_tabs(w, vec![t[2], t[3]]);
        assert_eq!((order(&s, w), s.panes.len()), (vec![t[0], t[1]], 3));
        s.show_tab(w, t[0]);
        s.close_tabs(w, vec![t[0]]);
        assert_eq!((order(&s, w), s.win(w).active), (vec![t[1]], t[1]));
    }

    #[test]
    fn closed_tabs_come_back_in_their_place() {
        let (mut s, w, t) = state(&[1, 1]);
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/people.csv");
        s.show_tab(w, t[0]);
        s.load(w, &path);
        s.close_tab(w, t[0]);
        assert_eq!(s.win(w).tabs.len(), 1);
        s.reopen_tab(w);
        assert_eq!((s.win(w).tabs.len(), s.win(w).active), (2, s.win(w).tabs[0].id));
        assert_eq!(s.pane(s.focused(w)).unwrap().path(), Some(&path));
        s.reopen_tab(w);
        assert_eq!(s.win(w).tabs.len(), 2, "there is nothing more");
        // A window with only an empty tab gives its place.
        s.close_tab(w, s.win(w).active);
        s.close_pane(s.focused(w));
        s.reopen_tab(w);
        assert_eq!((s.win(w).tabs.len(), s.pane(s.focused(w)).unwrap().path()), (1, Some(&path)));
    }

    #[test]
    fn a_panel_goes_back_and_forward() {
        let (mut s, w, _) = state(&[1]);
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("samples");
        let id = s.focused(w);
        let shown = |s: &State| crate::load::file_name(s.pane(id).unwrap().path().unwrap());
        for name in ["people.csv", "notes.md", "dot.png"] {
            s.load(w, &dir.join(name));
        }
        s.back(id);
        s.back(id);
        assert_eq!(shown(&s), "people.csv");
        s.forward(id);
        assert_eq!(shown(&s), "notes.md");
        s.back(id);
        s.load(w, &dir.join("dot.png"));
        s.forward(id);
        assert_eq!(shown(&s), "dot.png", "a new file ends the way forward");
        s.back(id);
        assert_eq!(shown(&s), "people.csv");
    }

    #[test]
    fn tabs_move_within_a_window() {
        let (mut s, w, t) = state(&[1, 1, 1]);
        s.move_tab(t[0], w, 3);
        assert_eq!(order(&s, w), [t[1], t[2], t[0]]);
        s.move_tab(t[0], w, 0);
        assert_eq!(order(&s, w), [t[0], t[1], t[2]]);
        // Letting go where it was changes nothing.
        s.move_tab(t[1], w, 1);
        s.move_tab(t[1], w, 2);
        assert_eq!((order(&s, w), s.win(w).active), (vec![t[0], t[1], t[2]], t[1]));
    }

    #[test]
    fn a_tab_becomes_a_window_and_comes_back() {
        let (mut s, w, t) = state(&[1, 2]);
        let new = s.add_window(Some(t[1]));
        assert_eq!((order(&s, w), order(&s, new)), (vec![t[0]], vec![t[1]]));
        assert_eq!((s.win(new).tab().unwrap().layout.pane_count(), s.panes.len()), (2, 3));
        s.move_tab(t[1], w, 0);
        assert_eq!(order(&s, w), [t[1], t[0]]);
        assert!(s.win(new).closing && !s.win(w).closing);
        let other = s.add_window(None);
        s.move_tab(t[0], other, 0);
        assert_eq!(order(&s, other), [t[0]], "the empty tab gives way");
    }

    #[test]
    fn a_tab_dropped_on_a_panel_joins_it() {
        let (mut s, w, t) = state(&[1, 2]);
        s.show_tab(w, t[0]);
        let pane = s.focused(w);
        s.drop_tab(w, t[1], DockDropTarget::Leaf { pane, edge: DockEdge::Bottom });
        assert_eq!((order(&s, w), s.win(w).tab().unwrap().layout.pane_count(), s.panes.len()), (vec![t[0]], 3, 3));
        s.drop_tab(w, t[0], DockDropTarget::Leaf { pane, edge: DockEdge::Left });
        assert_eq!(s.panes.len(), 3, "a tab can't be dropped on itself");

        let (mut s, w, t) = state(&[1, 1]);
        s.show_tab(w, t[0]);
        let pane = s.focused(w);
        s.drop_tab(w, t[1], DockDropTarget::Leaf { pane, edge: DockEdge::Center });
        assert_eq!((s.win(w).tabs.len(), s.panes.len(), s.win(w).active), (2, 2, t[0]), "nothing is closed");
        assert_eq!(s.win(w).tabs[1].focus, pane);
    }

    #[test]
    fn one_panel_fills_the_window() {
        let (mut s, w, t) = state(&[2, 1]);
        s.show_tab(w, t[0]);
        let pane = s.focused(w);
        s.toggle_solo(w, pane);
        assert_eq!(s.win(w).tab().unwrap().shown().panes(), [&pane]);
        s.toggle_solo(w, pane);
        assert_eq!(s.win(w).tab().unwrap().shown().pane_count(), 2);
        s.toggle_solo(w, pane);
        s.close_pane(pane);
        assert_eq!(s.win(w).tab().unwrap().shown().pane_count(), 1, "the other panel shows once it is closed");
        s.toggle_solo(w, s.focused(w));
        s.drop_tab(w, t[1], DockDropTarget::Leaf { pane: s.focused(w), edge: DockEdge::Right });
        assert_eq!(s.win(w).tab().unwrap().shown().pane_count(), 2, "a drop shows both");
    }

    #[test]
    fn a_dragged_tab_comes_back_as_a_tab() {
        let (mut s, w, t) = state(&[1, 1]);
        s.dragged_tab = Some(t[0]);
        s.drop_files_on_strip(w, &["/no/such/file".into()], 2);
        assert_eq!((order(&s, w), s.panes.len(), s.dragged_tab), (vec![t[1], t[0]], 2, None));
    }

    #[test]
    fn closing_tabs() {
        let (mut s, w, t) = state(&[1, 2, 1]);
        s.show_tab(w, t[1]);
        s.close_tab(w, t[1]);
        assert_eq!((s.win(w).active, s.panes.len()), (t[2], 2));
        s.close_tab(w, t[2]);
        assert_eq!(s.win(w).active, t[0]);
        s.close_tab(w, t[0]);
        assert_eq!((order(&s, w), s.panes.len(), s.win(w).closing), (vec![s.win(w).active], 0, false));
        assert!(s.win(w).is_bare());
        // There is nothing left to close, and it is a new tab already.
        s.close_tab(w, s.win(w).active);
        s.new_tab(w);
        assert!(s.win(w).is_bare() && !s.win(w).closing);
    }

    #[test]
    fn merging_windows_keeps_every_tab() {
        let (mut s, w, t) = state(&[1, 1, 1]);
        s.show_tab(w, t[0]);
        s.add_window(Some(t[1]));
        s.add_window(Some(t[2]));
        s.merge_windows(w);
        assert_eq!((order(&s, w), s.win(w).active), (vec![t[0], t[1], t[2]], t[0]));
        assert_eq!(s.windows.iter().filter(|x| x.closing).count(), 2);
    }
}
