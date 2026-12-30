//! The command menu: one field for commands, for files by their names after a `-`, and for help after a `?`.

use std::rc::Rc;
use std::sync::Arc;
use std::{fs, mem};

use rune::{Color, El, Key, KeyEvent, Keybind, TextEdit, Tx, col, el, row, text};
use rune_kit::{Kit, TextInput};

use crate::commands::{self, ALL};
use crate::finder::{Hit, Index, find, read, score};
use crate::keys::{self, in_words};
use crate::pane::next_version;
use crate::settings::side_file;
use crate::theme::Theme;
use crate::view::{Fades, thousands};
use crate::viewer::Viewer;
use crate::window::WinId;
use crate::{Done, State, icons, openin, side};

const ROW: f32 = 32.0;
const HEAD: f32 = 26.0;
/// What a query for files and one for help start with.
const FILES: char = '-';
const HELP: char = '?';
/// Commands that were run here before. This many are kept, and the first ones show at the top.
const KEPT: usize = 50;
const RECENT: usize = 5;
/// How much a command that was run lately gains on the others.
const LATELY: i32 = 30;
const LIST: &str = "commands.txt";

pub struct Palette {
    query: TextEdit,
    at: usize,
    /// The files under the side panel's folder. They are listed when the first `-` is typed.
    index: Option<Arc<Index>>,
    listing: bool,
    hits: Vec<Hit>,
    /// The search for files under way.
    ticket: u64,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Commands,
    Files,
    Help,
}

/// What a query asks for, and its words.
fn read_query(query: &str) -> (Mode, &str) {
    let query = query.trim_start();
    match query.chars().next() {
        Some(FILES) => (Mode::Files, query[1..].trim()),
        Some(HELP) => (Mode::Help, query[1..].trim()),
        _ => (Mode::Commands, query.trim_end()),
    }
}

type Run = Rc<dyn Fn(&mut State, &mut Tx)>;

/// A row of the menu.
struct Entry {
    name: String,
    /// After the name, in a paler colour.
    more: String,
    keys: &'static str,
    /// The heading over it, when it is the first of its kind.
    head: Option<&'static str>,
    /// The file name whose icon it has.
    icon: Option<String>,
    /// It only changes what is typed, so the menu stays open.
    stays: bool,
    /// It was made from what is typed, so it is no command to come back to.
    once: bool,
    run: Run,
}

impl Entry {
    fn new(name: impl Into<String>, run: Run) -> Entry {
        Entry { name: name.into(), more: String::new(), keys: "", head: None, icon: None, stays: false, once: false, run }
    }
}

/// The commands that make sense now: those of the file in use first.
fn entries(s: &State, w: WinId) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut add = |name: String, run: Run| out.push(Entry::new(name, run));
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
    out.extend(fixed.map(|c| Entry { keys: c.keys, ..Entry::new(c.name, Rc::new(|s, tx| c.go(s, tx))) }));
    out.extend(Theme::ALL.map(|t| Entry::new(format!("Theme: {}", t.name()), Rc::new(move |s: &mut State, _: &mut Tx| s.use_theme(t)))));
    out
}

/// The commands that fit what was typed, best first. Without anything typed, the ones in `ran` come first.
fn matching(all: Vec<Entry>, query: &str, ran: &[String]) -> Vec<Entry> {
    let words: Vec<String> = query.to_lowercase().split_whitespace().map(str::to_owned).collect();
    let lately = |e: &Entry| ran.iter().position(|r| *r == e.name);
    if words.is_empty() {
        let (mut recent, mut rest): (Vec<_>, Vec<_>) = all.into_iter().partition(|e| lately(e).is_some());
        recent.sort_by_key(|e| lately(e));
        // The ones that were run longer ago go back to their place among the others.
        let old: Vec<Entry> = recent.split_off(recent.len().min(RECENT));
        rest.extend(old);
        if let Some(first) = recent.first_mut() {
            first.head = Some("Recently used");
            if let Some(first) = rest.first_mut() {
                first.head = Some("All commands");
            }
        }
        recent.append(&mut rest);
        return recent;
    }
    let fit = |e: &Entry| Some(words.iter().map(|w| score(&e.name, w)).sum::<Option<i32>>()? + if lately(e).is_some() { LATELY } else { 0 });
    let mut out: Vec<(i32, Entry)> = all.into_iter().filter_map(|e| Some((-fit(&e)?, e))).collect();
    out.sort_by_key(|e| e.0);
    out.into_iter().map(|e| e.1).collect()
}

/// `name` at the start of the commands that were run.
fn remembered(mut ran: Vec<String>, name: &str) -> Vec<String> {
    ran.retain(|r| r != name);
    ran.insert(0, name.to_owned());
    ran.truncate(KEPT);
    ran
}

/// The commands that were run from the menu, the last one first.
pub fn ran() -> Vec<String> {
    let text = side_file(LIST).and_then(|f| fs::read_to_string(f).ok()).unwrap_or_default();
    text.lines().map(str::to_owned).collect()
}

fn typed(words: &str) -> TextEdit {
    let mut out = TextEdit::new(words);
    out.set_caret(words.len());
    out
}

impl State {
    /// Opens the command menu, or closes it when it has the commands already.
    pub fn toggle_palette(&mut self, w: WinId) {
        let commands = |p: &Palette| read_query(&p.query.text).0 == Mode::Commands;
        if self.win(w).palette.as_ref().is_some_and(commands) {
            self.win_mut(w).palette = None;
        } else {
            self.open_palette(w, "");
        }
    }

    /// Opens the menu for files. Once it is open, the same keys go to the next one.
    pub fn open_finder(&mut self, w: WinId) {
        if let Some(p) = &mut self.win_mut(w).palette
            && read_query(&p.query.text).0 == Mode::Files
        {
            p.at = if p.at + 1 < p.hits.len() { p.at + 1 } else { 0 };
            return;
        }
        self.open_palette(w, "- ");
    }

    fn open_palette(&mut self, w: WinId, query: &str) {
        let old = self.win_mut(w).palette.take();
        let (index, listing) = old.map_or((None, false), |p| (p.index, p.listing));
        self.win_mut(w).palette = Some(Palette { query: typed(query), at: 0, index, listing, hits: Vec::new(), ticket: 0 });
        self.palette_changed(w);
    }

    /// Something else is typed. Files are listed on a worker once they are asked for.
    fn palette_changed(&mut self, w: WinId) {
        let root = self.win(w).files.root.clone();
        let Some(p) = &mut self.win_mut(w).palette else { return };
        p.at = 0;
        if read_query(&p.query.text).0 != Mode::Files {
            return;
        }
        if p.index.is_some() {
            return self.search_files(w);
        }
        if mem::replace(&mut p.listing, true) {
            return;
        }
        let (recent, hidden) = (self.recent.clone(), self.settings.hidden);
        self.finding += 1;
        self.work(move || Done::Indexed { win: w, index: Arc::new(read(root, recent, hidden)) });
    }

    pub fn indexed(&mut self, w: WinId, index: Arc<Index>) {
        self.finding -= 1;
        if let Some(p) = &mut self.win_mut(w).palette {
            (p.index, p.listing) = (Some(index), false);
            self.search_files(w);
        }
    }

    fn search_files(&mut self, w: WinId) {
        let Some(p) = &mut self.win_mut(w).palette else { return };
        let ((Mode::Files, query), Some(index)) = (read_query(&p.query.text), p.index.clone()) else { return };
        p.ticket = next_version();
        let (query, ticket) = (query.to_owned(), p.ticket);
        self.finding += 1;
        self.work(move || Done::FoundFiles { win: w, ticket, hits: find(&index, &query) });
    }

    pub fn found_files(&mut self, w: WinId, ticket: u64, hits: Vec<Hit>) {
        self.finding -= 1;
        if let Some(p) = self.win_mut(w).palette.as_mut().filter(|p| p.ticket == ticket) {
            (p.hits, p.at) = (hits, 0);
        }
    }

    /// An entry that types `words` in the menu.
    fn typing(w: WinId, name: &str, words: String) -> Entry {
        let run: Run = Rc::new(move |s, _| {
            if let Some(p) = &mut s.win_mut(w).palette {
                p.query = typed(&words);
                s.palette_changed(w);
            }
        });
        Entry { stays: true, ..Entry::new(name, run) }
    }

    fn listed(&self, w: WinId) -> Vec<Entry> {
        let Some(p) = &self.win(w).palette else { return Vec::new() };
        let (mode, query) = read_query(&p.query.text);
        match mode {
            Mode::Commands => {
                let mut out = matching(entries(self, w), query, &self.ran);
                if !query.is_empty() {
                    let head = (!out.is_empty()).then_some("Look elsewhere");
                    out.push(Entry { once: true, head, ..State::typing(w, &format!("Find files named “{query}”"), format!("{FILES} {query}")) });
                    let words = query.to_owned();
                    let search: Run = Rc::new(move |s, tx| s.search_for(w, &words, tx));
                    out.push(Entry { once: true, ..Entry::new(format!("Search for “{query}” in files, names and repositories"), search) });
                }
                out
            }
            Mode::Files => {
                let recent = p.hits.iter().filter(|h| h.recent).count();
                let heads = query.is_empty() && recent > 0;
                let of = |(i, h): (usize, &Hit)| {
                    let to = h.path.clone();
                    let head = match i {
                        0 if heads => Some("Recently opened"),
                        _ if heads && i == recent => Some("Files"),
                        _ => None,
                    };
                    let run: Run = Rc::new(move |s, _| s.go_to(w, &to));
                    Entry { more: h.place.clone(), icon: Some(h.name.clone()), head, ..Entry::new(h.name.clone(), run) }
                };
                p.hits.iter().enumerate().map(of).collect()
            }
            Mode::Help => {
                let kind = |name: &str, more: &str, keys, words: &str| Entry { more: more.into(), keys, ..State::typing(w, name, words.into()) };
                let command = |name: &'static str| ALL.iter().find(|c| c.name == name).expect("a command of this name");
                let go = |c: &'static commands::Command, more: &str| Entry {
                    more: more.into(),
                    keys: c.keys,
                    ..Entry::new(c.name, Rc::new(|s: &mut State, tx: &mut Tx| c.go(s, tx)))
                };
                let mut out = vec![
                    kind("Type a name", "Run a command. The ones used last come first", "F1", ""),
                    kind("-", "Find a file in the side panel’s folder by its name or path", "mod+p", "- "),
                    kind("- ~/", "Open a file by its whole path", "", "- ~/"),
                    kind("?", "Show this help", "", "?"),
                    go(command("Search…"), "Text, files and repositories, with more choices"),
                    go(command("Settings…"), "Also has the list of keys"),
                ];
                out[0].head = Some("What to type");
                out[4].head = Some("More");
                out
            }
        }
    }

    fn run_listed(&mut self, w: WinId, at: usize, tx: &mut Tx) {
        let commands = self.win(w).palette.as_ref().is_some_and(|p| read_query(&p.query.text).0 == Mode::Commands);
        let mut all = self.listed(w);
        if at >= all.len() {
            return;
        }
        let e = all.swap_remove(at);
        if !e.stays {
            self.win_mut(w).palette = None;
        }
        if commands && !e.once {
            self.ran = remembered(mem::take(&mut self.ran), &e.name);
            if let Some(f) = side_file(LIST) {
                let _ = f.parent().map(fs::create_dir_all);
                // Losing the order is not worth an error on screen.
                let _ = fs::write(f, self.ran.join("\n") + "\n");
            }
        }
        (e.run)(self, tx);
    }

    fn palette_key(&mut self, w: WinId, ev: &KeyEvent, tx: &mut Tx) -> bool {
        const PAGE: usize = 10;
        let last = self.listed(w).len().saturating_sub(1);
        let Some(p) = &mut self.win_mut(w).palette else { return false };
        p.at = match ev.key {
            Key::Escape | Key::Function(1) => {
                self.win_mut(w).palette = None;
                return true;
            }
            Key::Enter => {
                let at = p.at;
                self.run_listed(w, at, tx);
                return true;
            }
            Key::Down if p.at >= last => 0,
            Key::Down => p.at + 1,
            Key::Up => p.at.checked_sub(1).unwrap_or(last),
            Key::PageDown => (p.at + PAGE).min(last),
            Key::PageUp => p.at.saturating_sub(PAGE),
            _ => return false,
        };
        tx.scroll_into_view_in("commands-list", format!("command-{}", p.at));
        true
    }

    #[cfg(test)]
    fn palette_type(&mut self, w: WinId, words: &str) {
        if let Some(p) = &mut self.win_mut(w).palette {
            p.query = typed(words);
        }
        self.palette_changed(w);
    }
}

/// A field and what it finds, over the window. `say` is a line under them.
fn card(input: El, list: El, say: &str, k: &Kit) -> El {
    let mut card = col()
        .key("card")
        .w_full()
        .max_w(620.0)
        .padding(8.0)
        .gap(6.0)
        .radius(12.0)
        .fill(k.c.page)
        .border(1.0, k.c.border_base)
        .shadow(12.0, 40.0, Color::BLACK.alpha(0.35))
        .child(input)
        .child(list);
    if !say.is_empty() {
        card = card.child(text(say).font(k.ty.text_small).color(k.c.text_muted).px(8.0).py(4.0).wrap().w_full().role("status"));
    }
    el().key("commands").absolute(0.0, 0.0).w_full().h_full().child(col().w_full().h_full().px(24.0).pt(64.0).items_center().child(card))
}

pub fn view(s: &State, w: WinId, k: &Kit) -> Option<El> {
    let p = s.win(w).palette.as_ref()?;
    let (mode, query) = read_query(&p.query.text);
    let input = TextInput::new(&p.query)
        .placeholder("Run a command. Type - to find a file, or ? for help")
        .leading_icon(&rune_kit::glyphs::SEARCH)
        .leading_icon_size(14.0)
        .width(None)
        .on_edit_opt(move |s: &mut State| s.win_mut(w).palette.as_mut().map(|p| &mut p.query))
        .on_change(move |s: &mut State, _| s.palette_changed(w))
        .on_key_preview(move |s: &mut State, ev: &KeyEvent, tx| s.palette_key(w, ev, tx))
        .build(k)
        .key("commands-query")
        .autofocus();
    let all = s.listed(w);
    let mut list = col().key("commands-list").w_full().max_h(ROW * 11.0).scrolls();
    for (i, e) in all.iter().enumerate() {
        if let Some(head) = e.head {
            let name = text(head).font(k.ty.text_xsmall_medium).color(k.c.text_muted);
            list = list.child(row().key(format!("head-{i}")).w_full().h(HEAD).px(8.0).center_y().child(name));
        }
        list = list.child(line(e, i, i == p.at, w, k));
    }
    let say = match (mode, &p.index) {
        (Mode::Files, None) => "Listing the files…".to_owned(),
        (Mode::Files, Some(_)) if all.is_empty() => "No file has this name.".into(),
        (Mode::Files, Some(i)) if i.cut => format!("This folder is very large. Only {} files are searched.", thousands(i.len())),
        (Mode::Help, _) => {
            in_words("↑ and ↓ choose, Return runs, and Escape closes. Words can be in any order, and the first letters of words are enough.").into()
        }
        (Mode::Commands, _) if !query.is_empty() && all.iter().all(|e| e.once) => "No command has this name.".into(),
        _ => String::new(),
    };
    Some(card(input, list, &say, k).modal(true, move |s: &mut State| s.win_mut(w).palette = None))
}

fn line(e: &Entry, i: usize, on: bool, w: WinId, k: &Kit) -> El {
    let mut out = row()
        .key(format!("command-{i}"))
        .w_full()
        .h(ROW)
        .shrink_by(0.0)
        .px(8.0)
        .gap(10.0)
        .center_y()
        .radius(6.0)
        .role("option")
        .label(if e.more.is_empty() { e.name.clone() } else { format!("{}, {}", e.name, e.more) })
        .children(e.icon.as_ref().map(|name| side::file_icon(icons::of(name), k).shrink_by(0.0)))
        .child(text(e.name.clone()).font(k.ty.text_small).color(k.c.text_base).shrink_by(1.0).min_w(0.0).truncate_middle())
        .child(text(e.more.clone()).font(k.ty.text_xsmall).color(k.c.text_muted).grow(1.0).shrink_by(3.0).min_w(0.0).truncate_middle())
        .on_press(move |s: &mut State, tx: &mut Tx| s.run_listed(w, i, tx));
    if !e.keys.is_empty() {
        let keys = if e.keys == "F1" { "F1".into() } else { Keybind::new(e.keys).label() };
        out = out.child(text(keys).font(k.ty.text_small).color(k.c.text_muted).shrink_by(0.0).a11y_hidden());
    }
    if on { out.fill(side::chosen(k)) } else { out.hover_fill(k.c.bg_base) }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::pane::Pane;

    fn names(s: &State, w: WinId) -> Vec<String> {
        s.listed(w).into_iter().map(|e| e.name).collect()
    }

    fn all() -> Vec<Entry> {
        ALL.iter().map(|c| Entry { keys: c.keys, ..Entry::new(c.name, Rc::new(|_, _| ())) }).collect()
    }

    #[test]
    fn a_command_is_found_by_a_part_of_its_name() {
        let first = |q: &str| matching(all(), q, &[]).first().map(|e| e.name.clone()).unwrap_or_default();
        assert_eq!(first("full"), "File in Full Screen");
        assert_eq!(first("tab new"), "New Tab");
        assert_eq!(first("merge"), "Merge All Windows");
        assert_eq!(matching(all(), "", &[]).len(), ALL.len());
        assert!(matching(all(), "", &[]).iter().all(|e| e.head.is_none()), "no headings before something was run");
        assert!(matching(all(), "qqq", &[]).is_empty());
    }

    #[test]
    fn commands_that_were_run_come_first() {
        let mut ran = Vec::new();
        for name in ["Save", "Edit", "Gone", "New Tab", "Save"] {
            ran = remembered(ran, name);
        }
        assert_eq!(ran, ["Save", "New Tab", "Gone", "Edit"]);
        let shown = matching(all(), "", &ran);
        assert_eq!(shown.iter().take(3).map(|e| &*e.name).collect::<Vec<_>>(), ["Save", "New Tab", "Edit"]);
        assert_eq!((shown[0].head, shown[3].head, shown.len()), (Some("Recently used"), Some("All commands"), ALL.len()));
        // Of names that fit alike, the one that was run wins.
        let tabs = |ran: &[String]| matching(all(), "tab", ran).remove(0).name;
        assert_eq!(tabs(&["Reopen Closed Tab".into()]), "Reopen Closed Tab");
        let many = (0..KEPT + 5).fold(Vec::new(), |ran, i| remembered(ran, &i.to_string()));
        assert_eq!(many.len(), KEPT);
    }

    #[test]
    fn the_first_letter_says_what_is_meant() {
        assert_eq!(read_query("save"), (Mode::Commands, "save"));
        assert_eq!(read_query("-main rs"), (Mode::Files, "main rs"));
        assert_eq!(read_query("  - a-b "), (Mode::Files, "a-b"));
        assert_eq!(read_query("?"), (Mode::Help, ""));
        assert_eq!(read_query("what?"), (Mode::Commands, "what?"));
    }

    #[test]
    fn files_help_and_commands_are_in_one_menu() {
        let mut s = State::new();
        let w = s.windows[0].id;
        s.win_mut(w).files.root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("samples");
        s.open_finder(w);
        while s.finding > 0 {
            s.absorb();
        }
        assert!(names(&s, w).contains(&"people.csv".to_owned()));
        s.palette_type(w, "-orders");
        while s.finding > 0 {
            s.absorb();
        }
        assert_eq!(names(&s, w), ["orders.parquet"]);
        s.toggle_palette(w);
        assert!(names(&s, w).contains(&"New Tab".to_owned()), "the other keys change what it lists");
        s.palette_type(w, "?");
        assert!(names(&s, w).contains(&"-".to_owned()));
        s.palette_type(w, "qqq");
        assert_eq!(names(&s, w)[0], "Find files named “qqq”");
        s.palette_type(w, "new tab");
        let all = names(&s, w);
        assert!(all[0] == "New Tab" && all[all.len() - 2] == "Find files named “new tab”", "files are offered after the commands: {all:?}");
        s.palette_type(w, "");
        s.toggle_palette(w);
        assert!(s.win(w).palette.is_none());
    }

    #[test]
    fn a_file_adds_its_viewers() {
        let mut s = State::new();
        let w = s.windows[0].id;
        let none = entries(&s, w).len();
        s.load(w, &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("samples/people.csv"));
        while s.pane(s.focused(w)).and_then(Pane::viewer).is_none() {
            s.absorb();
        }
        let now = entries(&s, w);
        assert!(now.len() > none);
        assert!(now.iter().any(|e| e.name == "View as Plain text"));
    }
}
