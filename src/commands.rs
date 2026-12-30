//! Every command of the app, for the menu bar and for the command menu, which finds one by its name.

use std::rc::Rc;

use rune::{Chord, El, Icon, Key, KeyEvent, Keybind, MenuItem, TextEdit, Tx, col, row, text};
use rune_kit::{IconButton, Kit, Menu, MenuEntry, Placement, TextInput};

use crate::finder::{card, score};
use crate::system::IS_MACOS;
use crate::theme::Theme;
use crate::view::Fades;
use crate::viewer::Viewer;
use crate::window::{Place, WinId};
use crate::{State, keys, openin, side};

const ROW: f32 = 32.0;

pub struct Command {
    /// The menu that it is in. The app's own when empty.
    menu: &'static str,
    name: &'static str,
    keys: &'static str,
    /// Opens a window when there is none.
    opens: bool,
    run: fn(&mut State, WinId, &mut Tx),
}

const fn c(menu: &'static str, name: &'static str, keys: &'static str, opens: bool, run: fn(&mut State, WinId, &mut Tx)) -> Command {
    Command { menu, name, keys, opens, run }
}

pub static ALL: [Command; 36] = [
    c("", "Check for Updates…", "", true, |s, w, _| s.ask_for_update(w, false)),
    c("", "Settings…", keys::SETTINGS, true, |s, w, _| s.open_settings(w)),
    c("File", "New Window", "mod+n", false, |s, _, tx| _ = s.open_window(None, Place::Beside, tx)),
    c("File", "New Tab", keys::NEW_TAB, true, |s, w, _| s.new_tab(w)),
    c("File", "Open…", keys::OPEN, true, |s, w, tx| s.choose(w, tx)),
    c("File", "Go to File…", "mod+p", true, |s, w, _| s.open_finder(w)),
    c("File", "Open Folder…", "mod+shift+o", true, |s, w, tx| s.choose_folder(w, tx)),
    c("File", "Edit", keys::EDIT, false, |s, w, _| s.toggle_edit(s.focused(w))),
    c("File", "Save", keys::SAVE, false, |s, w, _| s.save(s.focused(w))),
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
    runs![0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34 35];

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
    fn go(&self, s: &mut State, tx: &mut Tx) {
        let w = if self.opens && s.windows.is_empty() { s.some_window(tx) } else { s.window_of(tx.window_key()) };
        (self.run)(s, w, tx);
    }
}

/// The command menu while it is open.
pub struct Palette {
    query: TextEdit,
    at: usize,
}

type Run = Rc<dyn Fn(&mut State, &mut Tx)>;

/// A row of the command menu.
struct Entry {
    name: String,
    keys: &'static str,
    run: Run,
}

/// The commands that make sense now: those of the file in use first.
fn entries(s: &State, w: WinId) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut add = |name: String, run: Run| out.push(Entry { name, keys: "", run });
    let id = s.focused(w);
    if let Some((p, o)) = s.pane(id).and_then(|p| Some((p, p.open.as_ref()?))) {
        for v in o.choices.iter().copied().filter(|v| *v != o.viewer) {
            let name = if crate::edit::is_editor(v) { v.name().to_owned() } else { format!("View as {}", v.name()) };
            add(name, Rc::new(move |s, _| s.pick_viewer(id, v)));
        }
        if o.viewer != Viewer::Compare {
            for (name, app) in openin::suggested(s, id) {
                add(format!("Open in {name}"), Rc::new(move |s, _| openin::open_with(s, id, app.clone())));
            }
        }
        if let Some(path) = p.path().cloned().filter(|_| p.with.is_none()) {
            if let Some(host) = s.web_host(&path) {
                let path = path.clone();
                add(format!("Open in {host}"), Rc::new(move |s, _| s.open_on_web(w, &path)));
            }
            add("Copy Path".into(), Rc::new(move |_, tx| tx.copy(path.to_string_lossy())));
        }
        if !p.history.is_empty() {
            add("Back".into(), Rc::new(move |s, _| s.back(id)));
        }
        if !p.ahead.is_empty() {
            add("Forward".into(), Rc::new(move |s, _| s.forward(id)));
        }
    }
    let fixed = ALL.iter().filter(|c| c.keys != keys::COMMANDS);
    out.extend(fixed.map(|c| Entry { name: c.name.into(), keys: c.keys, run: Rc::new(|s, tx| c.go(s, tx)) }));
    out.extend(Theme::ALL.map(|t| Entry { name: format!("Theme: {}", t.name()), keys: "", run: Rc::new(move |s, _| s.use_theme(t)) }));
    out
}

/// The commands that fit what was typed, best first.
fn matching(all: Vec<Entry>, query: &str) -> Vec<Entry> {
    let words: Vec<String> = query.to_lowercase().split_whitespace().map(str::to_owned).collect();
    let fit = |e: &Entry| words.iter().map(|w| score(&e.name, w)).sum::<Option<i32>>();
    let mut out: Vec<(i32, Entry)> = all.into_iter().filter_map(|e| Some((-fit(&e)?, e))).collect();
    if !words.is_empty() {
        out.sort_by_key(|e| e.0);
    }
    out.into_iter().map(|e| e.1).collect()
}

impl State {
    pub fn toggle_palette(&mut self, w: WinId) {
        let win = self.win_mut(w);
        win.finder = None;
        win.palette = if win.palette.is_some() { None } else { Some(Palette { query: TextEdit::new(""), at: 0 }) };
    }

    fn listed(&self, w: WinId) -> Vec<Entry> {
        self.win(w).palette.as_ref().map_or(Vec::new(), |p| matching(entries(self, w), &p.query.text))
    }

    fn run_listed(&mut self, w: WinId, at: usize, tx: &mut Tx) {
        let run = self.listed(w).get(at).map(|e| e.run.clone());
        if let Some(run) = run {
            self.win_mut(w).palette = None;
            run(self, tx);
        }
    }

    fn palette_key(&mut self, w: WinId, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let last = self.listed(w).len().saturating_sub(1);
        let Some(p) = &mut self.win_mut(w).palette else { return false };
        match ev.key {
            Key::Escape | Key::Function(1) => self.win_mut(w).palette = None,
            Key::Enter => {
                let at = p.at;
                self.run_listed(w, at, tx);
            }
            Key::Down | Key::Up => {
                p.at = match ev.key {
                    Key::Down if p.at >= last => 0,
                    Key::Down => p.at + 1,
                    _ => p.at.checked_sub(1).unwrap_or(last),
                };
                tx.scroll_into_view_in("commands-list", format!("command-{}", p.at));
            }
            _ => return false,
        }
        true
    }

    /// Moves to the tab `by` places from the one in front.
    fn step_tab(&mut self, w: WinId, by: isize) {
        self.win_mut(w).step_tab(by);
        self.follow(w);
    }
}

pub fn view(s: &State, w: WinId, k: &Kit) -> Option<El> {
    let p = s.win(w).palette.as_ref()?;
    let input = TextInput::new(&p.query)
        .placeholder("Run a command")
        .leading_icon(&rune_kit::glyphs::SEARCH)
        .leading_icon_size(14.0)
        .width(None)
        .on_edit_opt(move |s: &mut State| s.win_mut(w).palette.as_mut().map(|p| &mut p.query))
        .on_change(move |s: &mut State, _| {
            if let Some(p) = &mut s.win_mut(w).palette {
                p.at = 0;
            }
        })
        .on_key_preview(move |s: &mut State, ev: &KeyEvent, tx| s.palette_key(w, ev, tx))
        .build(k)
        .key("commands-query")
        .autofocus();
    let all = s.listed(w);
    let mut list = col().key("commands-list").w_full().max_h(ROW * 11.0).scrolls();
    for (i, e) in all.iter().enumerate() {
        let mut line = row()
            .key(format!("command-{i}"))
            .w_full()
            .h(ROW)
            .px(8.0)
            .gap(10.0)
            .center_y()
            .radius(6.0)
            .role("option")
            .label(e.name.clone())
            .child(text(e.name.clone()).font(k.ty.text_small).color(k.c.text_base).grow(1.0).min_w(0.0).truncate())
            .on_press(move |s: &mut State, tx: &mut Tx| s.run_listed(w, i, tx));
        if !e.keys.is_empty() {
            line = line.child(text(Keybind::new(e.keys).label()).font(k.ty.text_small).color(k.c.text_muted).shrink_by(0.0).a11y_hidden());
        }
        list = list.child(if i == p.at { line.fill(side::chosen(k)) } else { line.hover_fill(k.c.bg_base) });
    }
    let say = if all.is_empty() { "No command has this name." } else { "" };
    Some(card("commands", input, list, say, k).modal(true, move |s: &mut State| s.win_mut(w).palette = None))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pane::Pane;

    #[test]
    fn a_command_is_found_by_a_part_of_its_name() {
        let all = || ALL.iter().map(|c| Entry { name: c.name.into(), keys: c.keys, run: Rc::new(|_, _| ()) }).collect::<Vec<_>>();
        let first = |q: &str| matching(all(), q).first().map(|e| e.name.clone()).unwrap_or_default();
        assert_eq!(first("full"), "File in Full Screen");
        assert_eq!(first("tab new"), "New Tab");
        assert_eq!(first("merge"), "Merge All Windows");
        assert_eq!(matching(all(), "").len(), ALL.len());
        assert!(matching(all(), "qqq").is_empty());
    }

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

    #[test]
    fn a_file_adds_its_viewers() {
        let mut s = State::new();
        let w = s.windows[0].id;
        let none = entries(&s, w).len();
        s.load(w, &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/people.csv"));
        while s.pane(s.focused(w)).and_then(Pane::viewer).is_none() {
            s.absorb();
        }
        let now = entries(&s, w);
        assert!(now.len() > none);
        assert!(now.iter().any(|e| e.name == "View as Plain text"));
    }
}
