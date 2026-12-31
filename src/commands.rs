//! Every command of the app, for the menu bar and for the command menu in `palette.rs`.

use rune::{Chord, El, Icon, Key, KeyEvent, Keybind, MenuItem, Tx};
use rune_kit::{IconButton, Kit, Menu, MenuEntry, Placement};

use crate::system::IS_MACOS;
use crate::window::{Place, WinId};
use crate::{State, keys, openin};

pub struct Command {
    /// The menu that it is in. The app's own when empty.
    menu: &'static str,
    pub name: &'static str,
    pub keys: &'static str,
    /// Opens a window when there is none.
    opens: bool,
    run: fn(&mut State, WinId, &mut Tx),
}

const fn c(menu: &'static str, name: &'static str, keys: &'static str, opens: bool, run: fn(&mut State, WinId, &mut Tx)) -> Command {
    Command { menu, name, keys, opens, run }
}

pub static ALL: [Command; 37] = [
    c("", "Check for Updates…", "", true, |s, w, _| s.ask_for_update(w, false)),
    c("", "Settings…", keys::SETTINGS, true, |s, w, _| s.open_settings(w)),
    c("File", "New Window", "mod+n", false, |s, _, tx| _ = s.open_window(None, Place::Beside, tx)),
    c("File", "New Tab", keys::NEW_TAB, true, |s, w, _| s.new_tab(w)),
    c("File", "Open…", keys::OPEN, true, |s, w, tx| s.choose(w, tx)),
    c("File", "Go to File…", "mod+p", true, |s, w, _| s.open_finder(w)),
    c("File", "Open Folder…", "mod+shift+o", true, |s, w, tx| s.choose_folder(w, tx)),
    c("File", "Edit", keys::EDIT, false, |s, w, _| s.toggle_edit(s.focused(w))),
    c("File", "Save", keys::SAVE, false, |s, w, _| s.save(s.focused(w))),
    c("File", "Save As…", keys::SAVE_AS, false, |s, w, tx| s.save_as(s.focused(w), tx)),
    c("File", "Find…", keys::FIND, false, |s, w, tx| s.find(w, tx)),
    c("File", "Search…", keys::SEARCH, true, |s, w, tx| s.search(w, None, None, tx)),
    c("File", "Convert…", keys::CONVERT, true, |s, w, tx| s.convert_open(w, tx)),
    c("File", "Compare…", keys::COMPARE, true, |s, w, tx| s.compare_open(w, tx)),
    c("File", "Compare Folders…", "", true, |s, w, tx| s.choose_folders(w, None, tx)),
    c("File", "Open in Last App", keys::OPEN_LAST, false, |s, w, _| openin::open_last(s, s.focused(w))),
    c("File", "Open Folder in Terminal", keys::TERMINAL, false, |s, w, _| openin::open_terminal(s, s.focused(w))),
    c("File", "Next File in Folder", "mod+]", false, |s, w, _| s.step(w, 1)),
    c("File", "Previous File in Folder", "mod+[", false, |s, w, _| s.step(w, -1)),
    c("File", "Close Tab", keys::CLOSE_TAB, false, |s, w, _| s.close_tab(w, s.win(w).active)),
    c("File", "Reopen Closed Tab", keys::REOPEN_TAB, true, |s, w, _| s.reopen_tab(w)),
    c("File", "Close Panel", keys::CLOSE_PANEL, false, |s, w, _| s.close_pane(s.focused(w))),
    c("View", "Command Menu", keys::COMMANDS, true, |s, w, _| s.toggle_palette(w)),
    c("View", "Show or Hide Side Panel", keys::SIDE, false, |s, w, _| s.toggle_panel(w)),
    c("View", "Files in Side Panel", "", false, |s, w, _| s.show_checkouts(w, false)),
    c("View", "Repositories in Side Panel", "", false, |s, w, _| s.show_checkouts(w, true)),
    c("View", "Show Repository", keys::REPO, false, |s, w, _| {
        if let Some(root) = s.repo_of(w) {
            s.open_repo(w, &root);
        }
    }),
    c("View", "Light or Dark Theme", keys::THEME, false, |s, _, _| s.toggle_theme()),
    c("View", "Maximize or Restore", keys::MAXIMIZE, false, |s, w, _| s.toggle_solo(w, s.focused(w))),
    c("View", "File in Full Screen", keys::FULL_SCREEN, false, |s, w, tx| s.toggle_full(w, s.focused(w), s.win(w).full, tx)),
    c("View", "Next Tab", "mod+shift+]", false, |s, w, _| s.step_tab(w, 1)),
    c("View", "Previous Tab", "mod+shift+[", false, |s, w, _| s.step_tab(w, -1)),
    c("View", "Move Tab to New Window", keys::TAB_TO_WINDOW, false, |s, w, tx| _ = s.open_window(Some(s.win(w).active), Place::Beside, tx)),
    c("View", "Merge All Windows", keys::MERGE, false, |s, w, _| s.merge_windows(w)),
    c("View", "Show or Hide Details", keys::DETAILS, false, |s, w, _| s.toggle_details(s.focused(w))),
    c("View", "Refresh Side Panel", "", false, |s, w, _| s.refresh(w)),
    c("View", "Show or Hide Hidden Files", "", false, |s, _, _| s.show_hidden(!s.settings.hidden)),
];

fn run<const I: usize>(s: &mut State, tx: &mut Tx) {
    ALL[I].go(s, tx);
}

/// `run` for each command, as a menu takes only plain functions.
macro_rules! runs {
    ($($i:literal)*) => { [$(run::<$i>),*] };
}
static RUNS: [fn(&mut State, &mut Tx); ALL.len()] =
    runs![0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34 35 36];

/// The items of the menu bar.
pub fn menu_items() -> impl Iterator<Item = MenuItem<State>> {
    ALL.iter().zip(RUNS).map(|(c, run)| {
        let mut item = MenuItem::new(c.name, run);
        if !c.keys.is_empty() {
            item = item.key_equivalent(c.keys.parse().expect("a valid shortcut"));
        }
        if c.menu.is_empty() { item } else { item.menu(c.menu) }
    })
}

const QUIT: &str = "mod+q";

/// The button of the menu with every command, for systems without a menu bar.
pub fn menu_button(s: &State, w: WinId, k: &Kit, layer: &mut Vec<El>) -> Option<El> {
    if IS_MACOS {
        return None;
    }
    let item = |c: &'static Command| {
        let item = rune_kit::MenuItem::new(c.name).on_select_tx(|s: &mut State, tx: &mut Tx| c.go(s, tx));
        if c.keys.is_empty() { item } else { item.shortcut(Keybind::new(c.keys).label()) }
    };
    let of = |menu: &'static str| ALL.iter().filter(move |c| c.menu == menu).map(item);
    let mut out = Menu::new(format!("main-menu-{w}"))
        .label("Menu")
        .placement(Placement::BottomStart)
        .min_width(230.0)
        .open_state(&s.win(w).main_menu, move |s: &mut State| &mut s.win_mut(w).main_menu);
    for menu in ["File", "View"] {
        out = out.item(rune_kit::MenuItem::new(menu).submenu_entries(of(menu).map(MenuEntry::item).collect()));
    }
    out = of("").fold(out.separator(), Menu::item).separator();
    out = out
        .item(rune_kit::MenuItem::new("Quit AB+").shortcut(Keybind::new(QUIT).label()).on_select_tx(|_: &mut State, tx: &mut Tx| tx.request_quit()));
    let button = IconButton::new(&LINES).help("Menu").shortcut("F10").build(k).key("main-menu");
    Some(out.trigger(button).build(k, layer))
}

static LINES: Icon =
    Icon { name: "ab-menu", view: 16.0, body: r#"<path d="M3 4.5H13M3 8H13M3 11.5H13" stroke="currentColor" stroke-linecap="round" fill="none"/>"# };

/// Runs the command of a shortcut. On macOS the menu bar does that.
pub fn on_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if IS_MACOS {
        return false;
    }
    if ev.key == Key::Function(10) {
        let w = s.window_of(tx.window_key());
        s.win_mut(w).main_menu.toggle();
        return true;
    }
    if Chord::parse(QUIT).is_ok_and(|keys| keys.matches_tx(ev, tx)) {
        tx.request_quit();
        return true;
    }
    let is_it = |c: &&Command| !c.keys.is_empty() && Chord::parse(c.keys).is_ok_and(|keys| keys.matches_tx(ev, tx));
    let Some(command) = ALL.iter().find(is_it) else { return false };
    command.go(s, tx);
    true
}

impl Command {
    pub fn go(&self, s: &mut State, tx: &mut Tx) {
        let w = if self.opens && s.windows.is_empty() { s.some_window(tx) } else { s.window_of(tx.window_key()) };
        (self.run)(s, w, tx);
    }
}

impl State {
    /// Moves to the tab `by` places from the one in front.
    fn step_tab(&mut self, w: WinId, by: isize) {
        self.win_mut(w).step_tab(by);
        self.follow(w);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shortcut_is_valid_and_used_once() {
        let mut keys: Vec<_> = ALL.iter().map(|c| c.keys).filter(|k| !k.is_empty()).collect();
        assert_eq!(menu_items().count(), ALL.len());
        let all = keys.len();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), all);
        if !IS_MACOS {
            assert!(keys.iter().all(|k| Keybind::new(k).label().contains("Ctrl+")), "{keys:?}");
        }
    }
}
