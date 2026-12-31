//! Dragging a tab. Over this app's windows and the desktop it stays a tab. Over another app's window it becomes the files
//! in it, so that Finder, an editor or a chat can take them.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use rune::{DragItem, DragOutcome, Mods, PayloadDragOutcome, Tx};

use crate::pane::Pane;
use crate::window::{Place, TabId, WinId};
use crate::{APP, State};

#[cfg(target_os = "macos")]
unsafe extern "C" {
    safe fn ab_over_other_app() -> bool;
    safe fn ab_escape_down() -> bool;
    pub safe fn ab_watch_mouse();
    safe fn ab_pressed_with() -> i32;
    safe fn ab_drag_refused() -> bool;
    fn ab_pointer(x: *mut f64, y: *mut f64);
}

#[cfg(not(target_os = "macos"))]
#[path = "drag/other.rs"]
pub mod native;
#[cfg(not(target_os = "macos"))]
pub use native::*;

/// The tab being dragged, for the thread that watches the pointer. 0 when there is none.
static DRAGGED: AtomicU64 = AtomicU64::new(0);

fn pointer() -> (f64, f64) {
    let (mut x, mut y) = (0.0, 0.0);
    // SAFETY: both point to live numbers.
    unsafe { ab_pointer(&mut x, &mut y) };
    (x, y)
}

/// The keys of a click. Rune has only those at the release of the button, and Cmd or Shift can be let go a moment before that.
pub fn click_mods(tx: &Tx) -> Mods {
    let (mut mods, held) = (tx.mods(), ab_pressed_with());
    mods.cmd |= held & 1 != 0;
    mods.shift |= held & 2 != 0;
    mods
}

/// Rows of the file tree are the files themselves everywhere outside this app.
pub fn file_items(paths: Vec<PathBuf>) -> DragItem {
    paths.into_iter().fold(DragItem::new(), DragItem::file).files_only().within_app()
}

impl State {
    /// Says why a drag to another program did not even begin, and whether that is so.
    pub fn drag_refused(&mut self, w: WinId) -> bool {
        let refused = ab_drag_refused();
        if refused {
            let why = "Nothing can be dragged out, because the program that got the last drag has not answered. Restart that program or AB+.";
            self.tell(w, why.into());
        }
        refused
    }

    fn tab_files(&self, tab: TabId) -> Vec<PathBuf> {
        let Some(t) = self.windows.iter().flat_map(|w| &w.tabs).find(|t| t.id == tab) else { return Vec::new() };
        t.layout.panes().into_iter().filter_map(|id| self.pane(*id).and_then(Pane::path).cloned()).collect()
    }

    /// Watches where the pointer goes, because Rune reports nothing between leaving a window and the drop.
    pub fn tab_drag_started(&mut self, tab: TabId, tx: &Tx) {
        DRAGGED.store(tab, Ordering::Relaxed);
        self.dragged_tab = Some(tab);
        let Some(app) = APP.get().cloned() else { return };
        let Some(window) = self.handle(self.window_of(tx.window_key())) else { return };
        thread::spawn(move || {
            while DRAGGED.load(Ordering::Relaxed) == tab {
                if ab_over_other_app() {
                    app.update_window(&window, move |s, tx| s.hand_over(tab, tx));
                }
                thread::sleep(Duration::from_millis(40));
            }
        });
    }

    /// Turns the drag of a tab into one of its files.
    fn hand_over(&mut self, tab: TabId, tx: &mut Tx) {
        if tx.active_app_drag().is_none() || DRAGGED.load(Ordering::Relaxed) != tab {
            return;
        }
        let files = self.tab_files(tab);
        if !files.is_empty() {
            tx.handoff_drag_out(files.into_iter().fold(DragItem::new(), DragItem::file).files_only().within_app());
        }
    }

    pub fn tab_drag_ended(&mut self, tab: TabId, how: PayloadDragOutcome, tx: &mut Tx) {
        DRAGGED.store(0, Ordering::Relaxed);
        if how == PayloadDragOutcome::HandedOff {
            return;
        }
        self.dragged_tab = None;
        if let PayloadDragOutcome::ReleasedOutside { screen } = how {
            self.tear_out(tab, screen.map_or(Place::Beside, Place::Pixels), tx);
        }
    }

    /// The files of a tab were let go. Where nothing took them, the tab gets a window.
    pub fn tab_files_dropped(&mut self, tab: TabId, how: DragOutcome, tx: &mut Tx) {
        if self.drag_refused(self.window_of(tx.window_key())) {
            self.dragged_tab = None;
            return;
        }
        let untaken = matches!(how, DragOutcome::NotAccepted | DragOutcome::Cancelled) && !ab_escape_down();
        if self.dragged_tab.take().is_some() && untaken {
            self.tear_out(tab, Place::Points(pointer()), tx);
        }
    }

    /// Gives a tab a window of its own, unless it already has one.
    fn tear_out(&mut self, tab: TabId, at: Place, tx: &mut Tx) {
        if !self.windows.iter().any(|w| w.tabs.len() == 1 && w.tabs[0].id == tab) {
            self.open_window(Some(tab), at, tx);
        }
    }

    /// The files that were dropped here are a tab of this app that came back.
    pub fn take_dragged_tab(&mut self) -> Option<TabId> {
        self.dragged_tab.take()
    }

    /// Files dropped on the strip of tabs get tabs there.
    pub fn drop_files_on_strip(&mut self, w: WinId, files: &[PathBuf], at: usize) {
        if let Some(tab) = self.take_dragged_tab() {
            return self.move_tab(tab, w, at);
        }
        for (i, f) in files.iter().enumerate() {
            self.open_kept(w, f);
            let new = self.win(w).active;
            self.move_tab(new, w, at + i);
        }
    }
}
