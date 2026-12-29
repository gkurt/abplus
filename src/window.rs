//! Windows, and the tabs in them. Every window shares one `State`.

use rune::Tx;
use rune_kit::{DockDropTarget, DockLayout};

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
    /// Moves the panels of a tab next to a panel of the tab in front.
    pub fn drop_tab(&mut self, _w: WinId, _tab: TabId, _target: DockDropTarget<PaneId>) {}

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
