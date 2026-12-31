//! The windows, tabs and panels that were open, which come back at the next start.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use rune::Tx;
use rune_kit::{DockAxis, DockLayout, DockNode};

use crate::pane::{Later, Pane, PaneId, next_version};
use crate::settings::side_file;
use crate::viewer::Viewer;
use crate::window::{Place, Tab, TabId, WinId};
use crate::{State, archive};

/// Files that "Go to File" offers first.
const RECENT: usize = 50;
/// Closed tabs that can be opened again.
const CLOSED: usize = 50;
/// A damaged file could nest without end.
const DEEP: usize = 32;

#[derive(Debug, PartialEq, Default)]
pub struct Session {
    pub windows: Vec<SavedWindow>,
    /// The files opened last, newest first.
    pub recent: Vec<PathBuf>,
}

#[derive(Debug, PartialEq)]
pub struct SavedWindow {
    /// Its place and size, in points.
    pub at: [f64; 4],
    active: usize,
    /// Each with whether it is only for looking.
    tabs: Vec<(Saved, bool)>,
}

/// A tab that was closed: its place, and its panels in the format of the session.
pub struct ClosedTab {
    at: usize,
    what: String,
}

/// A panel, or two parts beside each other.
#[derive(Debug, PartialEq)]
enum Saved {
    File { smart: Option<String>, viewer: Option<Viewer>, sheet: usize, path: PathBuf, with: Option<PathBuf> },
    Settings,
    Split { axis: DockAxis, ratio: f32, parts: Box<[Saved; 2]> },
}

impl Session {
    pub fn load() -> Session {
        side_file("session.txt").and_then(|f| fs::read_to_string(f).ok()).map_or_else(Session::default, |t| Session::parse(&t))
    }

    fn save(text: &str) {
        let Some(f) = side_file("session.txt") else { return };
        let _ = f.parent().map(fs::create_dir_all);
        let _ = fs::write(f, text);
    }

    fn parse(text: &str) -> Session {
        let mut out = Session::default();
        let mut lines = text.lines();
        while let Some(line) = lines.next() {
            let (key, rest) = line.split_once(' ').unwrap_or((line, ""));
            match key {
                "recent" => out.recent.push(rest.into()),
                "window" => {
                    let n: Vec<f64> = rest.split(' ').filter_map(|n| n.parse().ok()).filter(|n: &f64| n.is_finite()).collect();
                    if let &[x, y, w, h, active] = &n[..] {
                        out.windows.push(SavedWindow { at: [x, y, w, h], active: active as usize, tabs: Vec::new() });
                    }
                }
                "tab" => {
                    if let (Some(tab), Some(w)) = (Saved::parse(&mut lines, 0), out.windows.last_mut()) {
                        w.tabs.push((tab, rest == "passing"));
                    }
                }
                _ => {}
            }
        }
        out.windows.retain(|w| !w.tabs.is_empty());
        out
    }
}

impl Saved {
    fn parse<'a>(lines: &mut impl Iterator<Item = &'a str>, deep: usize) -> Option<Saved> {
        let line = lines.next().filter(|_| deep < DEEP)?;
        if line == "settings" {
            return Some(Saved::Settings);
        }
        if let Some(rest) = line.strip_prefix("smart ") {
            let (name, path) = rest.split_once('\t')?;
            return Some(Saved::File { smart: Some(name.into()), viewer: Some(Viewer::Search), sheet: 0, path: path.into(), with: None });
        }
        if let Some(rest) = line.strip_prefix("file ") {
            let mut parts = rest.splitn(4, '\t');
            let viewer = Viewer::parse(parts.next()?);
            return Some(Saved::File {
                smart: None,
                viewer,
                sheet: parts.next()?.parse().ok()?,
                path: parts.next()?.into(),
                with: parts.next().map(PathBuf::from),
            });
        }
        let (axis, ratio) = line.strip_prefix("split ")?.split_once(' ')?;
        let axis = if axis == "down" { DockAxis::Vertical } else { DockAxis::Horizontal };
        let ratio = ratio.parse().ok().filter(|r: &f32| r.is_finite())?.clamp(0.05, 0.95);
        let parts = Box::new([Saved::parse(lines, deep + 1)?, Saved::parse(lines, deep + 1)?]);
        Some(Saved::Split { axis, ratio, parts })
    }

    /// Makes empty panels that read their files once they are on screen.
    fn open(self, panes: &mut Vec<Pane>) -> DockNode<PaneId> {
        match self {
            Saved::File { smart, viewer, sheet, path, with } => {
                let id = next_version();
                let mut pane = Pane::new(id);
                pane.loading = Some(path);
                pane.with = with;
                pane.smart = smart;
                pane.later = Some(Later { viewer, sheet });
                panes.push(pane);
                DockNode::Leaf(id)
            }
            Saved::Settings => {
                let mut pane = Pane::new(next_version());
                pane.settings = true;
                let id = pane.id;
                panes.push(pane);
                DockNode::Leaf(id)
            }
            Saved::Split { axis, ratio, parts } => {
                let [first, second] = *parts;
                DockNode::Split { axis, ratio, first: Box::new(first.open(panes)), second: Box::new(second.open(panes)) }
            }
        }
    }
}

impl State {
    fn print_node(&self, node: &DockNode<PaneId>, out: &mut String) {
        match node {
            DockNode::Leaf(id) => {
                let Some(p) = self.pane(*id) else { return };
                if p.settings {
                    *out += "settings\n";
                    return;
                }
                let path = p.path().map(|p| p.display().to_string()).unwrap_or_default();
                if let Some(name) = &p.smart {
                    *out += &format!("smart {name}\t{path}\n");
                    return;
                }
                let (viewer, sheet) = match (&p.open, &p.later) {
                    (Some(o), _) => (Some(o.viewer), o.info.sheet),
                    (_, Some(l)) => (l.viewer, l.sheet),
                    _ => (None, 0),
                };
                let with = p.with.as_ref().map(|w| format!("\t{}", w.display())).unwrap_or_default();
                *out += &format!("file {}\t{sheet}\t{path}{with}\n", viewer.filter(|v| !crate::edit::is_editor(*v)).map_or("", Viewer::name));
            }
            DockNode::Split { axis, ratio, first, second } => {
                *out += &format!("split {} {ratio}\n", if *axis == DockAxis::Vertical { "down" } else { "right" });
                self.print_node(first, out);
                self.print_node(second, out);
            }
        }
    }

    /// Nothing for tabs that are empty, that have names which would break the format, or files from an archive, which go when the app quits.
    fn print_tab(&self, t: &Tab) -> Option<String> {
        let fits = |p: &PathBuf| p.to_str().is_some_and(|p| !p.is_empty() && !p.contains(['\n', '\t'])) && archive::origin(p).is_none();
        let ok = |id: &&PaneId| {
            self.pane(**id).is_some_and(|p| p.settings || p.snapshot.is_none() && p.path().is_some_and(fits) && p.with.as_ref().is_none_or(fits))
        };
        let root = t.layout.root().filter(|_| t.layout.panes().iter().all(ok))?;
        let mut out = String::new();
        self.print_node(root, &mut out);
        Some(out)
    }

    /// Keeps what a tab has before it is closed.
    pub fn note_closed(&mut self, w: WinId, tab: TabId) {
        let Some((at, t)) = self.win(w).tabs.iter().enumerate().find(|(_, t)| t.id == tab) else { return };
        let Some(what) = self.print_tab(t) else { return };
        self.closed.push(ClosedTab { at, what });
        let most = self.closed.len().saturating_sub(CLOSED);
        self.closed.drain(..most);
    }

    /// Opens the tab that was closed last, in its place.
    pub fn reopen_tab(&mut self, w: WinId) {
        let Some(ClosedTab { at, what }) = self.closed.pop() else { return };
        let Some(saved) = Saved::parse(&mut what.lines(), 0) else { return };
        let tab = self.saved_tab(saved, false);
        let id = tab.id;
        let win = self.win_mut(w);
        // A window that has only an empty tab gives its place.
        if win.is_bare() {
            win.tabs.clear();
        }
        win.tabs.insert(at.min(win.tabs.len()), tab);
        self.show_tab(w, id);
    }

    fn saved_tab(&mut self, saved: Saved, passing: bool) -> Tab {
        let layout = DockLayout::from_root(Some(saved.open(&mut self.panes)));
        let focus = layout.panes().first().map_or(0, |p| **p);
        Tab { id: next_version(), layout, focus, solo: None, passing }
    }

    fn print_session(&self) -> String {
        let mut out = String::new();
        for w in self.windows.iter().filter(|w| w.picking.is_none()) {
            let tabs: Vec<(&Tab, String)> = w.tabs.iter().filter_map(|t| Some((t, self.print_tab(t)?))).collect();
            let [x, y, width, height] = w.at;
            let active = tabs.iter().position(|(t, _)| t.id == w.active).unwrap_or(0);
            out += &format!("window {x} {y} {width} {height} {active}\n");
            for (t, text) in tabs {
                out += if t.passing { "tab passing\n" } else { "tab\n" };
                out += &text;
            }
        }
        for r in self.recent.iter().filter_map(|r| r.to_str()).filter(|r| !r.contains('\n')) {
            out += &format!("recent {r}\n");
        }
        out
    }

    /// Writes the session shortly after it has changed. Runs before each frame.
    pub fn keep_session(&mut self) {
        static LAST: AtomicU64 = AtomicU64::new(0);
        // While the app quits its windows close one by one, which is not what should come back.
        if self.quitting || self.saved.is_none() || self.only_picks() {
            return;
        }
        let now = self.print_session();
        if self.saved.as_ref() == Some(&now) {
            return;
        }
        self.saved = Some(now.clone());
        let ticket = next_version();
        LAST.store(ticket, Ordering::Relaxed);
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(500));
            if LAST.load(Ordering::Relaxed) == ticket {
                Session::save(&now);
            }
        });
    }

    /// The only windows are those for dialogs of other apps. What should come back was saved when the last other one closed.
    fn only_picks(&self) -> bool {
        self.windows.iter().all(|w| w.picking.is_some())
    }

    pub fn save_session(&self) {
        if self.saved.is_some() && !self.only_picks() {
            Session::save(&self.print_session());
        }
    }

    pub fn quit(&mut self) {
        // Without a window, what should come back was saved when the last one closed.
        if !self.quitting {
            self.save_session();
        }
        if !self.quitting {
            // For those that remember where the reader was.
            self.panes.iter_mut().filter_map(|p| p.open.as_mut()?.body.as_mut()).for_each(|b| b.shown(false));
        }
        self.quitting = true;
        // Rune keeps one handler for this, so what else has to happen at the end goes here too.
        archive::leave();
    }

    fn fill(&mut self, w: WinId, saved: SavedWindow) {
        let tabs: Vec<Tab> = saved.tabs.into_iter().map(|(tab, passing)| self.saved_tab(tab, passing)).collect();
        let win = self.win_mut(w);
        win.go(tabs.get(saved.active).or(tabs.first()).map_or(0, |t| t.id));
        win.tabs = tabs;
        if self.has_settings() {
            self.look_at_system();
        }
        self.follow(w);
    }

    /// Fills the first window with what was in it. The others need the app to be running: see `restore_windows`.
    pub fn restore(&mut self, session: Session) {
        self.recent = session.recent;
        self.saved = Some(String::new());
        let mut windows = session.windows.into_iter();
        if let (true, Some(first)) = (self.settings.reopen | crate::update::has_restarted(), windows.next()) {
            self.fill(self.windows[0].id, first);
            self.to_restore = windows.collect();
        }
    }

    pub fn restore_windows(&mut self, tx: &mut Tx) {
        for saved in std::mem::take(&mut self.to_restore) {
            let at = saved.at;
            let w = self.open_window(None, Place::Frame(at), tx);
            self.fill(w, saved);
        }
    }

    pub fn note_recent(&mut self, path: &std::path::Path) {
        if archive::origin(path).is_some() {
            return;
        }
        self.recent.retain(|r| r != path);
        self.recent.insert(0, path.to_owned());
        self.recent.truncate(RECENT);
    }
}

/// Where the first window goes, which has to be known before there is any state.
pub fn first_place(session: &Session) -> Option<[f64; 4]> {
    session.windows.first().map(|w| w.at).filter(|[_, _, w, h]| *w > 0.0 && *h > 0.0)
}

pub fn on_quit(s: &mut State, _: &mut Tx) {
    s.quit();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_comes_back() {
        let text = "window 10 20 1100 720 1\ntab\nfile Table\t2\t/a b.xlsx\ntab\nsplit right 0.25\nfile Code\t0\t/x.rs\nsplit down 0.5\n\
                    file Comparison\t0\t/y\t/y 2\nfile Hex\t0\t/z\ntab passing\nsettings\ntab\nsmart Reports\t/a b\nwindow -5 0 600 400 0\ntab\nfile Tree\t0\t/c.json\nrecent /a b.xlsx\n";
        let session = Session::parse(text);
        assert_eq!((session.windows.len(), session.windows[0].tabs.len(), session.recent.len()), (2, 4, 1));
        let mut s = State::new();
        s.restore(session);
        // The second window opens once the app runs, so here only the first is there.
        let first = text.split("window -5").next().unwrap();
        assert_eq!(s.print_session(), format!("{}recent /a b.xlsx\n", first.replace("10 20 1100 720", "120 80 1100 720")));
        assert_eq!(s.panes.len(), 6);
        assert!(s.panes.iter().all(|p| p.open.is_none() && p.later.is_some() != p.settings), "nothing is read yet");
    }

    #[test]
    fn damaged_sessions_give_what_is_whole() {
        let deep = format!("window 0 0 9 9 0\ntab\n{}", "split right 0.5\n".repeat(100_000));
        for bad in ["", "tab\nfile Hex\t0\t/a", "window 1 2\ntab\n", "window 0 0 9 9 0\ntab\nsplit right x\n", "window 0 0 9 9 7\ntab\nfile", &deep] {
            assert_eq!(Session::parse(bad).windows.len(), 0, "{:.40}", bad);
        }
        let s = Session::parse("window 0 0 9 9 0\ntab\nsplit right 0.5\nfile Hex\t0\t/a\ntab\nfile Hex\t0\t/b\n");
        assert_eq!(s.windows.len(), 0, "half a split takes the line after it");
    }
}
