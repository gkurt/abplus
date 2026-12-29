//! Windows, and the tabs in them. Every window shares one `State`.

use std::sync::Mutex;

use rune::{SharedWindowSpec, Tx, WindowHandle, WindowOptions, WindowPlacement};
use rune_kit::{DockDropTarget, DockEdge, DockLayout, DockOutcome};

use crate::State;
use crate::files::{self, Files};
use crate::load::file_name;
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

/// Panels side by side.
pub struct Tab {
    pub id: TabId,
    pub layout: DockLayout<PaneId>,
    /// The panel that a file picked in the side panel opens in.
    pub focus: PaneId,
}

pub struct Win {
    pub id: WinId,
    /// Rune's name for the window.
    pub key: String,
    pub tabs: Vec<Tab>,
    pub active: TabId,
    /// Where something dragged would go.
    pub hover: Option<DockDropTarget<PaneId>>,
    pub files: Files,
    pub settings_open: bool,
    /// Where a dragged tab or file would go in the strip of tabs.
    pub strip_drop: Option<usize>,
    /// Its place on the screen, in points.
    place: (f64, f64),
    /// Its last tab is gone, so it closes.
    closing: bool,
    handle: Option<WindowHandle>,
    /// The title the window has now.
    title: String,
}

impl Win {
    pub fn new(key: &str, settings: &Settings) -> Win {
        let root = settings.root.clone().filter(|r| r.is_dir()).unwrap_or_else(files::home);
        let mut w = Win {
            id: next_version(),
            key: key.into(),
            tabs: Vec::new(),
            active: 0,
            hover: None,
            files: Files::new(root),
            settings_open: false,
            strip_drop: None,
            place: (120.0, 80.0),
            closing: false,
            handle: None,
            title: String::new(),
        };
        w.add_tab();
        w
    }

    pub fn tab(&self) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.id == self.active)
    }

    pub fn tab_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == self.active)
    }

    /// Adds an empty tab after the one in front, and shows it.
    pub fn add_tab(&mut self) -> TabId {
        let id = next_version();
        let at = self.tabs.iter().position(|t| t.id == self.active).map_or(self.tabs.len(), |i| i + 1);
        self.tabs.insert(at, Tab { id, layout: DockLayout::empty(), focus: 0 });
        self.active = id;
        id
    }

    /// Takes a tab out, and shows the one beside it.
    fn take_tab(&mut self, id: TabId) -> Option<Tab> {
        let at = self.tabs.iter().position(|t| t.id == id)?;
        let tab = self.tabs.remove(at);
        if self.active == id {
            self.active = self.tabs.get(at).or(self.tabs.last()).map_or(0, |t| t.id);
        }
        Some(tab)
    }

    /// Shows the tab `by` places from the one in front, going around the ends.
    pub fn step_tab(&mut self, by: isize) {
        let Some(at) = self.tabs.iter().position(|t| t.id == self.active) else { return };
        let to = (at as isize + by).rem_euclid(self.tabs.len() as isize);
        self.active = self.tabs[to as usize].id;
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
        win.active = tab;
        win.settings_open = false;
        self.follow(w);
    }

    pub fn new_tab(&mut self, w: WinId) {
        let win = self.win_mut(w);
        win.settings_open = false;
        win.add_tab();
    }

    /// Closes a tab and its files. A window goes with its last tab, but the only window keeps an
    /// empty one, and closes when that is closed too.
    pub fn close_tab(&mut self, w: WinId, tab: TabId) {
        let only = self.windows.len() == 1 && self.win(w).tabs.len() == 1;
        let Some(t) = self.win_mut(w).take_tab(tab) else { return };
        let had_files = !t.layout.is_empty();
        self.panes.retain(|p| !t.layout.contains(&p.id));
        if only && had_files {
            self.win_mut(w).add_tab();
        }
        self.close_if_empty(w);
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
        let Some(t) = self.take_tab(tab) else { return };
        // Taking it out moved the ones after it.
        let at = if from.is_some_and(|f| f < at) { at - 1 } else { at };
        let win = self.win_mut(w);
        // A window that is only an empty tab gives its place to the file.
        if from.is_none() && matches!(&win.tabs[..], [only] if only.layout.is_empty()) {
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
            if let DockOutcome::Replaced { previous } = t.layout.apply_drop(id, &target, 0.5) {
                // What was there gets a tab of its own.
                let win = self.win_mut(w);
                win.add_tab();
                win.show_pane(previous);
                win.active = front;
            }
            // The rest go beside the first.
            target = DockDropTarget::Leaf { pane: id, edge: DockEdge::Right };
        }
        if let Some(t) = self.win_mut(w).tab_mut() {
            t.focus = from.focus;
        }
        self.follow(w);
    }

    /// Opens a window with `tab`, or with an empty one. `at` is where the tab was let go on the screen.
    pub fn open_window(&mut self, tab: Option<TabId>, at: Option<(i32, i32)>, tx: &mut Tx) {
        let (x, y) = self.win(self.window_of(tx.window_key())).place;
        let w = self.add_window(tab);
        let mut options = WindowOptions::default();
        options.min_size = Some(MIN_SIZE);
        // The pointer ends up on the tab.
        options.position = at.map(|(x, y)| (x - 160, y - 40));
        let mut spec = SharedWindowSpec::new(self.win(w).key.clone(), "AB+", SIZE, crate::view::view)
            .options(options)
            .poll(crate::poll)
            .on_key(crate::on_key)
            .on_focus(crate::on_focus)
            .on_placement(on_placement)
            .on_close(on_close);
        if at.is_none() {
            spec = spec.logical_position((x + 28.0, y + 28.0));
        }
        self.win_mut(w).handle = Some(tx.open_shared_window(spec));
        self.refresh(w);
        self.follow(w);
    }

    fn add_window(&mut self, tab: Option<TabId>) -> WinId {
        let from = self.windows.iter().find(|w| w.tabs.iter().any(|t| Some(t.id) == tab)).map(|w| w.id);
        let mut win = Win::new(&format!("window-{}", next_version()), &self.settings);
        if let Some(t) = tab.and_then(|t| self.take_tab(t)) {
            win.active = t.id;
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
        let first = FIRST_WINDOW.lock().unwrap();
        if let Some(h) = self.win(w).handle.as_ref().or(first.as_ref().filter(|_| self.win(w).key == MAIN)) {
            h.focus();
        }
    }

    /// Tells the viewers which of them are on screen.
    pub fn update_shown(&mut self) {
        let on: Vec<PaneId> = self
            .windows
            .iter()
            .filter(|w| !w.settings_open)
            .filter_map(Win::tab)
            .flat_map(|t| t.layout.panes().into_iter().copied())
            .collect();
        for p in &mut self.panes {
            let now = on.contains(&p.id);
            if let Some(body) = p.open.as_mut().filter(|o| o.on_screen != now).map(|o| {
                o.on_screen = now;
                &mut o.body
            }) {
                body.iter_mut().for_each(|b| b.shown(now));
            }
        }
    }

    /// Names the window after the file in use.
    pub fn name_window(&mut self, w: WinId, tx: &mut Tx) {
        let path = self.pane(self.focused(w)).and_then(Pane::path).cloned();
        let title = path.as_deref().map_or("AB+".into(), file_name);
        let win = self.win_mut(w);
        if win.title != title {
            win.title = title.clone();
            tx.set_title(title);
            tx.set_represented_file(path);
        }
    }
}

pub fn on_placement(s: &mut State, at: WindowPlacement, tx: &mut Tx) -> bool {
    let w = s.window_of(tx.window_key());
    s.win_mut(w).place = at.logical_position();
    false
}

/// A window has closed: its files go with it, and the app after the last one.
pub fn on_close(s: &mut State, tx: &mut Tx) {
    let key = tx.window_key().unwrap_or(MAIN).to_owned();
    let Some(at) = s.windows.iter().position(|w| w.key == key) else { return };
    let win = s.windows.remove(at);
    s.panes.retain(|p| !win.tabs.iter().any(|t| t.layout.contains(&p.id)));
    match s.windows.first() {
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
    fn closing_tabs() {
        let (mut s, w, t) = state(&[1, 2, 1]);
        s.show_tab(w, t[1]);
        s.close_tab(w, t[1]);
        assert_eq!((s.win(w).active, s.panes.len()), (t[2], 2));
        s.close_tab(w, t[2]);
        assert_eq!(s.win(w).active, t[0]);
        s.close_tab(w, t[0]);
        assert_eq!((s.win(w).tabs.len(), s.panes.len(), s.win(w).closing), (1, 0, false), "the only window stays");
        let empty = s.win(w).active;
        s.close_tab(w, empty);
        assert!(s.win(w).closing);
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
