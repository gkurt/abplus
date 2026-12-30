//! The icon in the menu bar: recent files and favorites, and a place to drop files on.

use std::path::PathBuf;

use rune::{Tray, TrayEvent, TrayIcon, TrayItem, TraySpec, Tx};

use crate::load::file_name;
use crate::system::IS_MACOS;
use crate::{APP, State};

const RECENT: usize = 8;

/// What the menu shows, to build it again only when that changes.
#[derive(PartialEq, Default)]
struct Shown {
    recent: Vec<PathBuf>,
    favorites: Vec<PathBuf>,
}

pub struct MenuBar {
    tray: Tray,
    shown: Shown,
}

fn menu(shown: &Shown) -> Vec<TrayItem> {
    let title = |text: &str| TrayItem::action("title", text).enabled(false);
    let mut out = Vec::new();
    for (name, paths) in [("Recent", &shown.recent), ("Favorites", &shown.favorites)] {
        if paths.is_empty() {
            continue;
        }
        out.push(title(name));
        for path in paths.iter() {
            let name = file_name(path);
            // Files such as README.md need their folder to tell them apart.
            let twice = paths.iter().filter(|p| file_name(p) == name).count() > 1;
            let folder = path.parent().filter(|_| twice).map(|p| format!("  —  {}", file_name(p))).unwrap_or_default();
            out.push(TrayItem::action(format!("open:{}", path.display()), format!("{name}{folder}")));
        }
        out.push(TrayItem::Separator);
    }
    out.push(TrayItem::action("window", "New Window"));
    out.push(TrayItem::action("choose", "Open…"));
    out.push(TrayItem::action("folder", "Open Folder…"));
    out.push(TrayItem::Separator);
    out.push(TrayItem::action("settings", "Settings…"));
    out.push(TrayItem::action("quit", "Quit AB+"));
    out
}

/// macOS colours it. The others show it as it is, on light and dark bars.
fn art() -> Option<TrayIcon> {
    if IS_MACOS {
        return TrayIcon::from_png(include_bytes!("../icon/menubar.png")).ok().map(|i| i.point_size(26.0, 18.0).template(true));
    }
    TrayIcon::from_png(include_bytes!("../icon/built/64.png")).ok()
}

fn on_event(event: TrayEvent) {
    let Some(app) = APP.get() else { return };
    match event {
        TrayEvent::Menu(id) => app.update(move |s, tx| run(s, &id, tx)),
        // The settings say whether a tray shows the icon.
        TrayEvent::HostChanged(_) => app.update(|_, _| {}),
        TrayEvent::FilesDropped(files) => app.update(move |s, tx| s.open_files(&files, tx)),
        _ => {}
    }
}

fn run(s: &mut State, id: &str, tx: &mut Tx) {
    if let Some(path) = id.strip_prefix("open:") {
        return s.open_files(&[path.into()], tx);
    }
    match id {
        "quit" => return tx.request_quit(),
        "window" => {
            let w = s.open_window(None, crate::window::Place::Beside, tx);
            s.front = w;
        }
        _ => {
            let w = s.some_window(tx);
            match id {
                "choose" => s.choose(w, tx),
                "folder" => s.choose_folder(w, tx),
                "settings" => s.open_settings(w),
                _ => {}
            }
        }
    }
    tx.unhide_app();
    s.raise(s.front);
}

impl State {
    /// The app goes on without a window. An icon that no tray shows would leave nothing to open one with.
    pub fn stays(&self) -> bool {
        let shown = || self.menu_bar.as_ref().is_some_and(|m| m.tray.host_shown() == Some(true));
        self.settings.menu_bar && (IS_MACOS || shown())
    }

    /// Shows or hides the icon and keeps its menu up to date.
    pub fn keep_menu_bar(&mut self) {
        if cfg!(any(test, feature = "tooling")) {
            return;
        }
        if !self.settings.menu_bar {
            self.menu_bar = None;
            return;
        }
        let shown = Shown { recent: self.recent.iter().take(RECENT).cloned().collect(), favorites: self.settings.favorites.clone() };
        match &mut self.menu_bar {
            Some(bar) if bar.shown == shown => {}
            Some(bar) => {
                bar.tray.set_menu(menu(&shown));
                bar.shown = shown;
            }
            None => {
                let Some(icon) = art() else { return };
                let spec = TraySpec::new("abplus", "AB+", icon).tooltip("AB+").menu(menu(&shown)).menu_on_primary_click(true).accept_file_drops(true);
                self.menu_bar = Tray::new(spec, on_event).ok().map(|tray| MenuBar { tray, shown });
            }
        }
    }

    /// The window in front, or a new one when all are closed.
    pub fn some_window(&mut self, tx: &mut Tx) -> crate::window::WinId {
        if self.win(self.front).picking.is_some()
            && let Some(other) = self.windows.iter().find(|w| w.picking.is_none())
        {
            self.front = other.id;
        }
        if self.windows.iter().all(|w| w.picking.is_some()) {
            let place = crate::window::Place::Frame(self.win(0).at);
            self.front = self.open_window(None, place, tx);
        }
        self.front
    }

    /// Opens files that come from outside of the windows.
    pub fn open_files(&mut self, files: &[PathBuf], tx: &mut Tx) {
        let w = self.some_window(tx);
        for f in files {
            self.show_from_outside(w, f);
        }
        tx.unhide_app();
        self.raise(self.front);
    }

    /// Shows a file, or a folder with the repository in it.
    pub fn show_from_outside(&mut self, w: crate::window::WinId, f: &std::path::Path) {
        self.go_to(w, f);
        let repo = self.repo_at(f).filter(|r| f.is_dir() && r.canonicalize().ok() == f.canonicalize().ok());
        if let Some(root) = repo {
            self.open_repo(w, &root);
        }
    }
}
