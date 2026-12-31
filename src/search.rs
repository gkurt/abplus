//! The search page. It finds text in all files of a folder, also in documents, tables and archives, files by their names, and Git
//! repositories. `search/run.rs` goes through the folder, `search/read.rs` reads the files, and this is the page with the results.

pub mod command;
mod ignore;
mod matcher;
mod read;
mod run;
mod smart;
pub use smart::SmartFolder;

use std::any::Any;
use std::borrow::Cow;
use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use rune::{El, Icon, Key, KeyEvent, TextEdit, TextHighlight, Tx, Waker, col, el, row, text};
use rune_kit::{Button, IconButton, IconButtonVariant, Kit, ScrollBar, SegmentedControl, Select, SelectAppearance, TextInput, natural_cmp};

use crate::checkouts::{self, Checkout};
use crate::core::{Bytes, Doc, Info, Mode};
use crate::finder::{self, Hit as Name, Index};
use crate::folder::later;
use crate::load::{Loaded, file_name};
use crate::pane::{Pane, PaneId, next_version};
use crate::side::{Look, chevron, file_icon};
use crate::view::{Fades, Tone, banner, count, message, thousands};
use crate::viewer::{Body, Make, Viewer, extension, plain_name};
use crate::window::WinId;
use crate::{Done, State, archive, code, edit, icons, office};
use matcher::Query;
pub use read::Place;
use run::{Kinds, Limits, Results, Tally, Which};

/// The first word of the command that searches.
pub const COMMAND: &str = "--search";

/// More results than this help nobody.
const LIMITS: Limits = Limits { all: 20_000, file: 1000 };
/// A search begins when nothing was typed for this long.
const PAUSE: Duration = Duration::from_millis(180);
const ROW: f32 = 26.0;
/// How wide the place of a result can be.
const PLACE: f32 = 220.0;

/// With everything on one page, this many files and repositories come before the text.
const FEW: usize = 5;

/// The last search, for a page that is made again.
static LAST: Mutex<Option<(PathBuf, Query, Which, Part)>> = Mutex::new(None);

/// What is searched.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Part {
    #[default]
    All,
    Text,
    Names,
    Repos,
}

impl Part {
    const EACH: [Part; 4] = [Part::All, Part::Text, Part::Names, Part::Repos];

    fn name(self) -> &'static str {
        match self {
            Part::All => "Everything",
            Part::Text => "Text in files",
            Part::Names => "File names",
            Part::Repos => "Repositories",
        }
    }

    fn has(self, other: Part) -> bool {
        self == Part::All || self == other
    }
}

/// Where a result is, for the viewer that shows it.
#[derive(Clone, Debug)]
pub struct Seek {
    pub path: PathBuf,
    pub place: Place,
    pub needle: String,
    /// How often the needle comes before it in the same page, slide or chapter.
    pub before: u32,
}

impl Seek {
    /// The number of its line in the file.
    pub fn line(&self) -> Option<u32> {
        if let Place::Line(n) = self.place { u32::try_from(n).ok() } else { None }
    }

    /// The viewer that can show the place, and the sheet.
    fn viewer(&self) -> (Option<Viewer>, usize) {
        let name = file_name(&self.path);
        let ext = extension(&name);
        match &self.place {
            // The lines are those of the source.
            Place::Line(_) if code::reads(plain_name(&name)) => (Some(Viewer::Code), 0),
            Place::Line(_) | Place::Member { .. } => (None, 0),
            Place::Page(_) => (Some(Viewer::Pages), 0),
            Place::Slide(_) => (Some(Viewer::Slides), 0),
            Place::Part(_) if ext == "ipynb" => (Some(Viewer::Notebook), 0),
            Place::Part(_) => (office::viewer(&ext).or(Some(Viewer::Web)), 0),
            Place::Chapter { .. } => (Some(Viewer::Book), 0),
            Place::Cell { sheet, .. } => (Some(Viewer::Table), *sheet),
            Place::Value { .. } => (Some(Viewer::Data), 0),
        }
    }
}

/// A file of an archive that is on the disk now.
pub struct Unpacked {
    win: WinId,
    pane: PaneId,
    from: (PathBuf, String),
    seek: Seek,
    apart: bool,
    result: Result<PathBuf, String>,
}

struct Group {
    found: Results,
    closed: bool,
}

/// A line of the list: a file, one of its results, or how many more it has. With everything on one page there are also headings.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Row {
    Head(Part),
    Repo(u32),
    Name(u32),
    File(u32),
    Hit(u32, u32),
    More(u32),
}

enum News {
    /// Files by their names, and whether the folder has too many to list.
    Names(Vec<Name>, bool),
    Found(Vec<Results>),
    Done(Result<(), String>),
}

/// The files under a folder, and whether hidden ones are among them.
type Listed = Option<(bool, Arc<Index>)>;

pub struct Search {
    smart: Option<smart::Editor>,
    folder: PathBuf,
    query: TextEdit,
    only: TextEdit,
    /// What is searched for now. Its text and list of names come from the fields.
    asked: Query,
    which: Which,
    part: Part,
    repos: Vec<Checkout>,
    names: Vec<Name>,
    /// Listed once for all searches.
    index: Arc<Mutex<Listed>>,
    /// The names are still searched.
    naming: bool,
    /// Not all files are among the names.
    cut: bool,
    groups: Vec<Group>,
    rows: Rc<[Row]>,
    at: Option<Row>,
    tally: Arc<Tally>,
    /// Set to end the search under way.
    stop: Option<Arc<AtomicBool>>,
    /// The person ended it.
    stopped: bool,
    /// What is listed is from the search before.
    old: bool,
    error: Option<String>,
    /// Files of archives that were opened.
    unpacked: HashMap<(PathBuf, String), PathBuf>,
    opening: bool,
    menu: bool,
    pane: Cell<PaneId>,
    ticket: u64,
    version: u64,
    /// Differs for each list that starts at its top.
    turn: u64,
    /// Someone has scrolled the list.
    scrolled: bool,
    waker: Waker,
    send: Sender<(u64, News)>,
    receive: Receiver<(u64, News)>,
}

impl Drop for Search {
    fn drop(&mut self) {
        self.halt();
    }
}

pub fn load(folder: &Path) -> Result<Loaded, String> {
    load_with(folder, None)
}
pub fn load_with(folder: &Path, smart: Option<SmartFolder>) -> Result<Loaded, String> {
    let doc = Doc::open(Bytes::Owned(Vec::new()), "a.txt", 0, Mode::Hex)?;
    let info = Info { format: "Search".into(), note: String::new(), ..doc.info()? };
    let folder = folder.to_owned();
    let make: Make = Box::new(move |waker| Box::new(Search::new(folder, waker, smart)));
    Ok(Loaded::made(doc, info, Viewer::Search, make))
}

impl Search {
    fn new(folder: PathBuf, waker: Waker, saved: Option<SmartFolder>) -> Search {
        let (send, receive) = channel();
        let last = LAST.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let (mut asked, mut which, part) = last.as_ref().map_or_else(Default::default, |(_, q, w, p)| (q.clone(), w.clone(), *p));
        if last.is_none_or(|(f, ..)| f != folder) {
            asked.text.clear();
            which.only.clear();
        }
        let (asked, which, part) = saved.as_ref().map_or((asked, which, part), |f| (f.query.clone(), f.which.clone(), Part::Text));
        let mut out = Search {
            smart: saved.map(smart::Editor::new),
            folder,
            query: TextEdit::new(&*asked.text),
            only: TextEdit::new(&*which.only),
            asked,
            which,
            part,
            repos: Vec::new(),
            names: Vec::new(),
            index: Arc::default(),
            naming: false,
            cut: false,
            groups: Vec::new(),
            rows: Rc::new([]),
            at: None,
            tally: Arc::default(),
            stop: None,
            stopped: false,
            old: false,
            error: None,
            unpacked: HashMap::new(),
            opening: false,
            menu: false,
            pane: Cell::new(0),
            ticket: 0,
            version: next_version(),
            turn: 0,
            scrolled: false,
            waker,
            send,
            receive,
        };
        out.begin(Duration::ZERO);
        out
    }

    fn halt(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop.store(true, Relaxed);
        }
    }

    /// Searches again, after `pause` unless something changes before.
    fn begin(&mut self, pause: Duration) {
        self.halt();
        self.asked.text = self.query.text.to_owned();
        self.which.only = self.only.text.to_owned();
        self.ticket = next_version();
        (self.error, self.stopped, self.tally) = (None, false, Arc::default());
        self.find_repos();
        self.find_names(pause);
        if let Some(editor) = &mut self.smart {
            editor.pending = None;
            match editor.rules(&self.asked, &self.which) {
                Ok(rules) => self.which.rules = Some(rules),
                Err(why) => {
                    self.error = Some(why.into());
                    return self.clear();
                }
            }
        } else {
            *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some((self.folder.clone(), self.asked.clone(), self.which.clone(), self.part));
        }
        if self.smart.is_none() && self.asked.text.is_empty() || !self.part.has(Part::Text) {
            return self.clear();
        }
        self.list();
        // While something is typed the list stays until there is a new one.
        self.old = true;
        let stop = Arc::new(AtomicBool::new(false));
        self.stop = Some(stop.clone());
        let (folder, query, which, tally) = (self.folder.clone(), self.asked.clone(), self.which.clone(), self.tally.clone());
        let (ticket, send, waker) = (self.ticket, self.send.clone(), self.waker.clone());
        thread::spawn(move || {
            thread::sleep(pause);
            if stop.load(Relaxed) {
                return;
            }
            let done = run::check(&query, &which).and_then(|()| {
                run::run(&folder, &query, &which, LIMITS, &tally, &stop, |group| {
                    let _ = send.send((ticket, News::Found(group)));
                    waker();
                })
            });
            let _ = send.send((ticket, News::Done(done)));
            waker();
        });
    }

    fn find_repos(&mut self) {
        let wanted = self.part == Part::Repos || self.part == Part::All && !self.asked.text.trim().is_empty();
        self.repos = if wanted { checkouts::matching(&self.asked.text) } else { Vec::new() };
    }

    fn find_names(&mut self, pause: Duration) {
        self.naming = self.part == Part::Names || self.part == Part::All && !self.asked.text.trim().is_empty();
        if !self.naming {
            self.names.clear();
            return;
        }
        let (folder, query, which, index) = (self.folder.clone(), self.asked.text.clone(), self.which.clone(), self.index.clone());
        let (ticket, send, waker) = (self.ticket, self.send.clone(), self.waker.clone());
        thread::spawn(move || {
            thread::sleep(pause);
            let all = {
                // The next search waits here for the list of this one.
                let mut kept = index.lock().unwrap_or_else(|e| e.into_inner());
                if kept.as_ref().is_none_or(|k| k.0 != which.hidden) {
                    *kept = Some((which.hidden, Arc::new(finder::read(folder.clone(), Vec::new(), which.hidden))));
                }
                kept.as_ref().expect("just listed").1.clone()
            };
            let found = run::takes(&folder, &which).map_or_else(|_| Vec::new(), |takes| finder::find_among(&all, &query, takes));
            let _ = send.send((ticket, News::Names(found, all.cut)));
            waker();
        });
    }

    /// Searches again from the start, also for the names of files.
    fn again(&mut self) {
        *self.index.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.begin(Duration::ZERO);
    }

    fn show_part(&mut self, part: Part) {
        if self.part != part {
            self.part = part;
            self.at = None;
            self.groups.clear();
            (self.turn, self.scrolled) = (next_version(), false);
            self.begin(Duration::ZERO);
        }
    }

    fn clear(&mut self) {
        self.old = false;
        self.groups.clear();
        self.at = None;
        (self.turn, self.scrolled) = (next_version(), false);
        self.list();
    }

    fn list(&mut self) {
        let mut rows = Vec::new();
        let all = self.part == Part::All;
        let most = if all { FEW } else { usize::MAX };
        let lists = [(Part::Repos, self.repos.len(), Row::Repo as fn(u32) -> Row), (Part::Names, self.names.len(), Row::Name)];
        for (part, count, row) in lists {
            if all && count > 0 {
                rows.push(Row::Head(part));
            }
            rows.extend((0..count.min(most) as u32).map(row));
        }
        if !rows.is_empty() && !self.groups.is_empty() {
            rows.push(Row::Head(Part::Text));
        }
        for (g, group) in self.groups.iter().enumerate() {
            let g = g as u32;
            rows.push(Row::File(g));
            if group.closed || self.smart.is_some() {
                continue;
            }
            rows.extend((0..group.found.hits.len() as u32).map(|h| Row::Hit(g, h)));
            if shown(&group.found) < group.found.count {
                rows.push(Row::More(g));
            }
        }
        self.rows = rows.into();
        self.version = next_version();
    }

    fn hear(&mut self, news: News) {
        match news {
            News::Names(found, cut) => {
                (self.names, self.cut, self.naming) = (found, cut, false);
                self.list();
            }
            News::Found(all) => {
                if let Some(pending) = self.smart.as_mut().and_then(|e| e.pending.as_mut()) {
                    pending.extend(all);
                    return;
                }
                if self.old && !all.is_empty() {
                    self.clear();
                }
                if !all.is_empty() {
                    self.groups.extend(all.into_iter().map(|found| Group { found, closed: false }));
                    self.list();
                }
            }
            News::Done(done) => {
                self.stop = None;
                if let Some(editor) = &mut self.smart {
                    editor.finished = std::time::Instant::now();
                    if let Some(mut files) = editor.pending.take() {
                        files.sort_by(|a, b| natural_cmp(&a.path.to_string_lossy(), &b.path.to_string_lossy()));
                        self.at = self.at.and_then(|row| {
                            let Row::File(i) = row else { return None };
                            let path = &self.groups.get(i as usize)?.found.path;
                            files.iter().position(|f| f.path == *path).map(|j| Row::File(j as u32))
                        });
                        self.groups = files.into_iter().map(|found| Group { found, closed: false }).collect();
                        self.old = false;
                        self.error = done.err();
                        self.list();
                        return;
                    }
                }
                if self.old {
                    self.clear();
                }
                self.error = done.err();
                // They come in the order that the threads finish. Once someone goes through them they stay in place.
                if self.at.is_none() && !self.scrolled {
                    self.turn = next_version();
                    self.groups.sort_by(|a, b| natural_cmp(&a.found.path.to_string_lossy(), &b.found.path.to_string_lossy()));
                    self.list();
                }
            }
        }
    }

    fn end(&mut self) {
        if self.stop.is_some() {
            self.halt();
            self.stopped = true;
            if let Some(e) = &mut self.smart {
                e.pending = None;
            }
            self.ticket = next_version();
            if self.old {
                self.clear();
            }
        }
    }

    fn list_name(&self) -> String {
        format!("found-{}-{}", self.pane.get(), self.turn)
    }

    fn index(&self) -> Option<usize> {
        let at = self.at?;
        self.rows.iter().position(|r| *r == at)
    }

    fn key(&self, row: Row) -> String {
        let path = |g: u32| self.groups.get(g as usize).map_or(Path::new(""), |g| &g.found.path).display();
        match row {
            Row::Head(part) => format!("head:{}", part.name()),
            Row::Repo(i) => format!("repo:{}", self.repos.get(i as usize).map_or(Path::new(""), |c| &c.path).display()),
            Row::Name(i) => format!("name:{}", self.names.get(i as usize).map_or(Path::new(""), |n| &n.path).display()),
            Row::File(g) => format!("file:{}", path(g)),
            Row::Hit(g, h) => format!("hit-{h}:{}", path(g)),
            Row::More(g) => format!("more:{}", path(g)),
        }
    }

    fn fold(&mut self, g: u32, closed: bool) {
        let Some(group) = self.groups.get_mut(g as usize) else { return };
        group.closed = closed;
        if closed && !matches!(self.at, Some(Row::File(at)) if at != g) {
            self.at = Some(Row::File(g));
        }
        self.list();
    }

    fn move_to(&mut self, i: usize, tx: &mut Tx) {
        let Some(row) = self.rows.get(i.min(self.rows.len().saturating_sub(1))).copied() else { return };
        self.at = Some(row);
        self.version = next_version();
        tx.scroll_into_view_in(self.list_name(), self.key(row));
    }

    /// Moves through the list. `typing` leaves the keys to the field that it has a use for.
    fn list_key(&mut self, ev: &KeyEvent, typing: bool, tx: &mut Tx) -> bool {
        const PAGE: usize = 15;
        let at = self.index();
        // The headings are only to be pressed.
        let head = |i: usize| matches!(self.rows.get(i), Some(Row::Head(_)));
        match ev.key {
            Key::Down => {
                let next = at.map_or(0, |i| i + 1);
                self.move_to(if head(next) { next + 1 } else { next }, tx)
            }
            Key::Up => {
                let next = at.map_or(0, |i| i.saturating_sub(1));
                self.move_to(if head(next) { next.checked_sub(1).unwrap_or(1) } else { next }, tx)
            }
            Key::PageDown => self.move_to(at.unwrap_or(0) + PAGE, tx),
            Key::PageUp => self.move_to(at.unwrap_or(0).saturating_sub(PAGE), tx),
            Key::Home if !typing => self.move_to(0, tx),
            Key::End if !typing => self.move_to(usize::MAX, tx),
            Key::Left | Key::Right if !typing && self.smart.is_none() => match self.at {
                Some(Row::File(g) | Row::Hit(g, _) | Row::More(g)) => self.fold(g, ev.key == Key::Left),
                _ => return false,
            },
            Key::Enter => {
                // Return in the field starts what was typed just now, and otherwise goes to a result.
                if typing && (self.query.text != self.asked.text || self.old) {
                    self.begin(Duration::ZERO);
                    return true;
                }
                let first = || {
                    self.rows
                        .iter()
                        .copied()
                        .find(|r| self.smart.is_some() && matches!(r, Row::File(_)) || matches!(r, Row::Hit(..) | Row::Name(_) | Row::Repo(_)))
                };
                let Some(row) = self.at.or_else(first) else { return typing };
                let (id, apart) = (self.pane.get(), ev.mods.cmd || ev.mods.alt);
                later(tx, move |s, w, _| s.press_found(w, id, row, apart));
            }
            Key::Escape if self.stop.is_some() => self.end(),
            _ => return false,
        }
        true
    }
}

/// How many matches are in the results that were kept.
fn shown(r: &Results) -> u64 {
    r.hits.iter().map(|h| h.marks.len() as u64).sum()
}

/// What was found, in a few words.
fn sum(t: &Tally) -> String {
    let get = |n: &AtomicUsize| n.load(Relaxed);
    let matches = t.matches.load(Relaxed) as usize;
    let found = if matches == 0 {
        "No matches".into()
    } else {
        format!("{} in {}", if matches == 1 { "1 match".into() } else { format!("{} matches", thousands(matches)) }, count(get(&t.files), "file"))
    };
    let cut = if t.cut.load(Relaxed) { format!(". It ended at {} results", thousands(LIMITS.all)) } else { String::new() };
    format!("{found}{cut}  ·  {} searched", count(get(&t.searched), "file"))
}

/// What was not searched, and why.
fn left_out(t: &Tally) -> String {
    let of = |n: &AtomicUsize, why: &str| (n.load(Relaxed) > 0).then(|| format!("{} {why}", thousands(n.load(Relaxed))));
    let parts = [
        of(&t.no_text, "without text"),
        of(&t.large, "too large"),
        of(&t.locked, "protected"),
        of(&t.unreadable, "can't be read"),
        of(&t.cloud, "only in iCloud"),
    ];
    let left: Vec<String> = parts.into_iter().flatten().collect();
    let mut out = if left.is_empty() { String::new() } else { format!("Left out: {}", left.join(", ")) };
    if let Some(partly) = of(&t.partly, "searched in part") {
        out += &format!("{}{partly}", if out.is_empty() { "" } else { "  ·  " });
    }
    out
}

fn on(s: &mut State, id: PaneId, f: impl FnOnce(&mut Search)) {
    if let Some(p) = s.body_mut::<Search>(id) {
        f(p);
    }
}

impl Search {
    fn fields(&self, s: &State, id: PaneId, k: &Kit) -> El {
        let input = TextInput::new(&self.query)
            .placeholder(match self.part {
                Part::All => "Search for text, files and repositories",
                Part::Text if self.smart.is_some() => "Containing text (optional)",
                Part::Text => "Search for text in files",
                Part::Names => "Search for files by name",
                Part::Repos => "Search for repositories",
            })
            .leading_icon(&rune_kit::glyphs::SEARCH)
            .leading_icon_size(14.0)
            .clear_button()
            .width(None)
            .on_edit_opt(move |s: &mut State| s.body_mut::<Search>(id).map(|p| &mut p.query))
            .on_change(move |s: &mut State, _| on(s, id, |p| p.begin(PAUSE)))
            .on_key_preview(move |s: &mut State, ev: &KeyEvent, tx| s.body_mut::<Search>(id).is_some_and(|p| p.list_key(ev, true, tx)))
            .build(k)
            .grow(1.0)
            .min_w(0.0)
            .key(field(id))
            .on_mount(move |_: &mut State, tx: &mut Tx| tx.focus(field(id), true));
        let toggle = |key: &str, name: &str, help: &str, pressed: bool, flip: fn(&mut Search)| {
            Button::new(name)
                .help(help)
                .pressed(pressed)
                .on_press(move |s: &mut State| {
                    on(s, id, |p| {
                        flip(p);
                        p.begin(Duration::ZERO);
                    })
                })
                .build(k)
                .key(format!("{key}-{id}"))
                .shrink_by(0.0)
        };
        let (words, files) = (self.part.has(Part::Text), self.part != Part::Repos);
        let mut first = row().key("search-first").w_full().gap(6.0).center_y().child(input);
        if words {
            first = first
                .child(toggle("case", "Aa", "Match case in text", self.asked.case, |p| p.asked.case ^= true))
                .child(toggle("words", "Word", "Whole words in text", self.asked.words, |p| p.asked.words ^= true))
                .child(toggle("regex", ".*", "Regular expression for text", self.asked.regex, |p| p.asked.regex ^= true));
        }
        let first = first.child(if self.stop.is_some() {
            Button::new("Stop").on_press(move |s: &mut State| on(s, id, Search::end)).build(k).key(format!("stop-{id}")).shrink_by(0.0)
        } else {
            IconButton::new(&AGAIN)
                .variant(IconButtonVariant::Ghost)
                .help("Search again")
                .disabled(self.smart.is_none() && self.asked.text.is_empty())
                .on_press(move |s: &mut State| on(s, id, Search::again))
                .build(k)
                .key(format!("again-{id}"))
        });
        let only = TextInput::new(&self.only)
            .placeholder("Names, such as rs, *.md, !tests")
            .clear_button()
            .width(Some(260.0))
            .on_edit_opt(move |s: &mut State| s.body_mut::<Search>(id).map(|p| &mut p.only))
            .on_change(move |s: &mut State, _| on(s, id, |p| p.begin(PAUSE)))
            .on_key_preview(move |s: &mut State, ev: &KeyEvent, tx| s.body_mut::<Search>(id).is_some_and(|p| p.list_key(ev, true, tx)))
            .build(k)
            .key(format!("search-only-{id}"));
        let at = Part::EACH.iter().position(|p| *p == self.part);
        let parts = SegmentedControl::new(&Part::EACH.map(Part::name), at)
            .key("search-part")
            .label("What to search")
            .fit()
            .on_pick(move |s: &mut State, i, _| on(s, id, |p| p.show_part(Part::EACH[i])))
            .build(k);
        let mut out = col().key("search-fields").w_full().px(12.0).pb(8.0).gap(8.0).fill(k.c.page).child(first);
        if self.smart.is_none() {
            let save = Button::new("New Smart Folder…").on_press(move |s: &mut State| s.make_smart(id)).build(k).key(format!("make-smart-{id}"));
            out = out.child(row().key("search-parts").w_full().gap(6.0).flex_wrap().child(parts).children(words.then_some(save)));
        }
        if !files {
            return out;
        }
        let mut second = row().key("search-second").w_full().gap(6.0).center_y().flex_wrap();
        second = second.children(words.then(|| self.kinds(id).build_trigger(k))).child(only).child(toggle(
            "hidden",
            "Hidden files",
            "Search hidden files too",
            self.which.hidden,
            |p| p.which.hidden ^= true,
        ));
        if words {
            second = second.child(toggle(
                "ignored",
                "Ignored files",
                "Search the text of what .gitignore names and of folders such as node_modules too",
                self.which.ignored,
                |p| p.which.ignored ^= true,
            ));
        }
        out.child(second).children(self.smart.as_ref().map(|e| e.fields(s, self, id, k)))
    }

    fn kinds(&self, id: PaneId) -> Select {
        let names: Vec<_> =
            Kinds::ALL.into_iter().filter(|(k, _)| *k != Kinds::Pictures || self.which.rules.is_some()).map(|(_, name)| name).collect();
        let now = Kinds::ALL.iter().find(|(kind, _)| *kind == self.which.kinds).map(|(_, name)| *name);
        Select::new(format!("kinds-{id}"), &names)
            .current(now)
            .label("Kinds of files")
            .appearance(SelectAppearance::Inline)
            .open(self.menu)
            .on_toggle(move |s: &mut State| on(s, id, |p| p.menu ^= true))
            .on_close(move |s: &mut State| on(s, id, |p| p.menu = false))
            .on_choose(move |s: &mut State, name: &str, _: &mut Tx| {
                on(s, id, |p| {
                    p.menu = false;
                    p.which.kinds = Kinds::ALL.iter().find(|(_, n)| *n == name).map_or(Kinds::All, |(kind, _)| *kind);
                    p.begin(Duration::ZERO);
                });
            })
    }

    /// Folders that the person has to choose first.
    fn guarded(&self) -> Option<String> {
        let all = self.tally.guarded.lock().unwrap_or_else(|e| e.into_inner());
        let names: Vec<String> = all.iter().take(3).map(|p| file_name(p)).collect();
        let more = all.len() - names.len();
        let last = if more > 0 { format!(" and {more} more") } else { String::new() };
        let is = if all.len() == 1 { "is" } else { "are" };
        (!names.is_empty()).then(|| format!("{}{last} {is} not searched from here. Open such a folder to search in it.", names.join(", ")))
    }

    fn line(&self, id: PaneId, r: Row, k: &Kit) -> El {
        let look = Look::new(k);
        let mut out = row().w_full().h(ROW).px(8.0).gap(6.0).center_y().radius(6.0).focusable(false);
        out = match r {
            _ if self.at == Some(r) => out.fill(look.chosen()),
            // A heading over its results.
            Row::File(_) => out.fill(k.c.page).hover_fill(k.c.hover),
            _ => out.hover_fill(look.hover),
        };
        let quiet = |t: String| text(t).font(k.ty.text_xsmall).color(k.c.text_muted);
        // A file or repository with its folder after it.
        let found_as = |out: El, art: El, name: &str, folder: String, more: String| {
            out.role("button")
                .label(name.to_owned())
                .child(art.shrink_by(0.0))
                .child(text(name.to_owned()).font(k.ty.text_small).color(k.c.text_base).shrink_by(1.0).min_w(60.0).truncate_middle())
                .child(quiet(folder).grow(1.0).shrink_by(3.0).min_w(0.0).truncate_middle())
                .child(quiet(more).shrink_by(0.0))
        };
        let out = match r {
            Row::Head(part) => return self.heading(id, part, k),
            Row::Repo(i) => {
                let Some(c) = self.repos.get(i as usize) else { return el() };
                found_as(out, file_icon(icons::of(".gitignore"), k), &file_name(&c.path), checkouts::place(&c.path), c.branch.clone())
            }
            Row::Name(i) => {
                let Some(n) = self.names.get(i as usize) else { return el() };
                found_as(out, file_icon(icons::of(&n.name), k), &n.name, n.place.clone(), String::new())
            }
            Row::File(g) if self.which.rules.is_some() => {
                let Some(group) = self.groups.get(g as usize) else { return el() };
                let path = &group.found.path;
                let name = file_name(path);
                let place = path.parent().and_then(|p| p.strip_prefix(&self.folder).ok()).map(|p| p.display().to_string()).unwrap_or_default();
                let size = group.found.size.map(|n| crate::view::bytes(n as usize)).unwrap_or_default();
                found_as(out, file_icon(icons::of(&name), k), &name, place, size)
            }
            Row::File(g) | Row::Hit(g, _) | Row::More(g) => self.text_line(out, g, r, k),
        };
        out.on_press(move |s: &mut State, tx: &mut Tx| {
            let (w, apart) = (s.window_of(tx.window_key()), tx.mods().cmd || tx.mods().alt);
            // The field gives up the keyboard, so that the arrows fold too.
            tx.blur();
            s.press_found(w, id, r, apart);
        })
    }

    /// The name of a list, and how many it has. It leads to the list by itself.
    fn heading(&self, id: PaneId, part: Part, k: &Kit) -> El {
        let count = match part {
            Part::Repos => self.repos.len(),
            Part::Names => self.names.len(),
            _ => 0,
        };
        let more = if count > FEW { format!("Show all {count}") } else { String::new() };
        row()
            .w_full()
            .h(ROW)
            .px(8.0)
            .gap(6.0)
            .center_y()
            .fill(k.c.page)
            .border(1.0, k.c.border_muted)
            .radius(6.0)
            .focusable(false)
            .hover_fill(k.c.hover)
            .role("button")
            .label(part.name())
            .child(text(part.name()).font(k.ty.text_xsmall_medium).color(k.c.text_base).grow(1.0))
            .child(text(more).font(k.ty.text_xsmall).color(k.c.text_muted))
            .on_press(move |s: &mut State| on(s, id, |p| p.show_part(part)))
    }

    fn text_line(&self, out: El, g: u32, r: Row, k: &Kit) -> El {
        let look = Look::new(k);
        let Some(group) = self.groups.get(g as usize) else { return el() };
        let found = &group.found;
        let quiet = |t: String| text(t).font(k.ty.text_xsmall).color(k.c.text_muted);
        match r {
            Row::File(_) => {
                let name = file_name(&found.path);
                let folder = found.path.parent().and_then(|p| p.strip_prefix(&self.folder).ok()).map(|p| p.display().to_string()).unwrap_or_default();
                out.role("button")
                    .label(format!("{name}, {}", said(found.count)))
                    .expanded(!group.closed)
                    .child(chevron(!group.closed, 10.0, look))
                    .child(file_icon(icons::of(&name), k).shrink_by(0.0))
                    .child(text(name).font(k.ty.text_small_medium).color(k.c.text_base).shrink_by(1.0).min_w(60.0).truncate_middle())
                    .child(quiet(folder).grow(1.0).shrink_by(3.0).min_w(0.0).truncate_middle())
                    .child(quiet(said(found.count)).shrink_by(0.0))
            }
            Row::Hit(_, h) => {
                let Some(hit) = found.hits.get(h as usize) else { return el() };
                let place = hit.place.to_string();
                let amber = crate::theme::hues(k).mark.alpha(if k.dark { 0.38 } else { 0.45 });
                let marks = hit.marks.iter().map(|m| TextHighlight::new(m.0 as usize..m.1 as usize, amber).pad(0.0).radius(2.0));
                let words = text(hit.text.as_str()).key("words").font(k.ty.mono).color(k.c.text_base).text_highlights(marks);
                out.role("button")
                    .label(format!("{place}: {}", hit.text))
                    .pl(40.0)
                    .gap(12.0)
                    .child(
                        text(place)
                            .key("place")
                            .font(k.ty.text_xsmall)
                            .color(k.c.text_muted)
                            .min_w(34.0)
                            .max_w(PLACE)
                            .shrink_by(0.0)
                            .truncate_middle(),
                    )
                    .child(words.grow(1.0).min_w(0.0).truncate())
            }
            _ => out.pl(40.0).child(quiet(format!("{} more in this file", thousands((found.count - shown(found)) as usize)))),
        }
    }

    fn results(&self, id: PaneId, k: &Kit) -> El {
        let (rows, kit) = (self.rows.clone(), k.clone());
        let list = col()
            .key(self.list_name())
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .fill(k.c.bg_base)
            .scrolls()
            .scroll_margin(ROW)
            .child(
                col()
                    .key("rows")
                    .label("Results")
                    .w_full()
                    .px(6.0)
                    .py(6.0)
                    .virtual_rows(
                        rows.len(),
                        ROW,
                        move |s: &State, i| Cow::Owned(s.body::<Search>(id).and_then(|p| Some(p.key(*p.rows.get(i)?))).unwrap_or_default()),
                        move |s: &State, i| s.body::<Search>(id).and_then(|p| Some(p.line(id, *p.rows.get(i)?, &kit))).unwrap_or_else(el),
                    )
                    .virtual_rows_version(self.version),
            )
            .scroll_bar(k);
        list.on_scroll_offset_state(move |s: &mut State, at, _| on(s, id, |p| p.scrolled = at.offset[1] > 0.0))
    }
}

fn said(n: u64) -> String {
    if n == 1 { "1 match".into() } else { format!("{} matches", thousands(n as usize)) }
}

fn field(id: PaneId) -> String {
    format!("search-query-{id}")
}

impl Body for Search {
    fn view(&self, s: &State, pane: &Pane, k: &Kit) -> El {
        let id = pane.id;
        self.pane.set(id);
        let out = col().key("search").w_full().grow(1.0).min_h(0.0).child(self.fields(s, id, k));
        if let Some(why) = &self.error {
            return out.child(message(why, k));
        }
        let out = out.children(self.guarded().filter(|_| self.part.has(Part::Text)).map(|g| banner(Tone::Info, &g, k).build(k).key("guarded")));
        if !self.rows.is_empty() {
            return out.child(self.results(id, k));
        }
        let what = if self.part == Part::Repos {
            if self.asked.text.is_empty() { "The Git repositories are still being looked up." } else { "No repository matches." }
        } else if self.smart.is_none() && self.asked.text.is_empty() && self.part != Part::Names {
            match self.part {
                Part::All => "Finds text in files, files by their names, and Git repositories.",
                _ => "Text, code, documents, tables and archives are searched.",
            }
        } else if self.stop.is_some() || self.naming {
            "Searching…"
        } else if self.stopped {
            "Stopped. Nothing was found so far."
        } else {
            "No matches."
        };
        out.child(message(what, k))
    }

    fn over(&self, pane: &Pane, k: &Kit, layer: &mut Vec<El>) {
        self.kinds(pane.id).build_overlay(k, layer);
    }

    fn summary(&self) -> String {
        let several = |n: usize, one: &str, many: &str| if n == 1 { format!("1 {one}") } else { format!("{} {many}", thousands(n)) };
        match self.part {
            _ if self.error.is_some() => return String::new(),
            Part::Repos => return several(self.repos.len(), "repository", "repositories"),
            Part::Names => {
                // `find` hands over only the best ones.
                let cut = if self.cut { "  ·  This folder is very large, so not every file is searched" } else { "" };
                return if self.naming { "Searching…".into() } else { format!("{}{cut}", several(self.names.len(), "file", "files")) };
            }
            _ if self.smart.is_none() && self.asked.text.is_empty() => return String::new(),
            _ => {}
        }
        let state = if self.stop.is_some() {
            "Searching…  ·  "
        } else if self.stopped {
            "Stopped  ·  "
        } else {
            ""
        };
        let opening = if self.opening { "Unpacking…  ·  " } else { "" };
        let left = left_out(&self.tally);
        let summary = if self.smart.is_some() {
            format!("{}{}", count(self.groups.len(), "file"), if self.tally.cut.load(Relaxed) { " (limit reached)" } else { "" })
        } else {
            sum(&self.tally)
        };
        format!("{opening}{state}{}{}{left}", summary, if left.is_empty() { "" } else { "  ·  " })
    }

    fn on_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        self.list_key(ev, false, tx)
    }

    fn poll(&mut self) -> bool {
        let mut changed = false;
        let wait = (self.stop.is_some() || self.naming) && cfg!(feature = "tooling");
        let mut next = if wait { self.receive.recv_timeout(Duration::from_secs(20)).ok() } else { self.receive.try_recv().ok() };
        while let Some((ticket, news)) = next {
            if ticket == self.ticket {
                self.hear(news);
                changed = true;
            }
            next = self.receive.try_recv().ok();
        }
        changed
    }

    fn busy(&self) -> bool {
        self.opening
    }

    fn shown(&mut self, on: bool) {
        if let Some(e) = &mut self.smart {
            e.visible = on;
            if on {
                self.refresh_smart(false);
            }
        }
    }
    fn reload(&mut self) -> bool {
        self.refresh_smart(true);
        true
    }

    fn resume(&mut self, old: &mut dyn Any) {
        if let Some(old) = old.downcast_mut::<Search>() {
            std::mem::swap(&mut self.unpacked, &mut old.unpacked);
            self.index = old.index.clone();
        }
    }
}

impl State {
    /// Opens the search page for a folder, or goes to it. Without one, it is the folder in front or that of the side panel. `part` is what
    /// it searches, or what it searched last.
    pub fn search(&mut self, w: WinId, folder: Option<&Path>, part: Option<Part>, tx: &mut Tx) {
        self.look_for_checkouts();
        let folder = folder.map(Path::to_owned).or_else(|| self.folder_in_front(w)).unwrap_or_else(|| self.win(w).files.root.clone());
        if self.show_pane_with(w, |p| p.smart.is_none() && p.viewer() == Some(Viewer::Search) && p.path() == Some(&folder)) {
            if let Some(part) = part {
                on(self, self.focused(self.front), |p| p.show_part(part));
            }
            return tx.focus(field(self.focused(self.front)), true);
        }
        if let Some(part) = part {
            let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
            match last.as_mut() {
                Some(l) => l.3 = part,
                None => *last = Some((folder.clone(), Query::default(), Which::default(), part)),
            }
        }
        self.show_in(w, &folder, Some(Viewer::Search), None, false);
    }

    /// Opens the search page with everything that has `words`.
    pub fn search_for(&mut self, w: WinId, words: &str, tx: &mut Tx) {
        let folder = self.win(w).files.root.clone();
        let old = LAST.lock().unwrap_or_else(|e| e.into_inner()).take();
        let (query, which) = old.map_or_else(Default::default, |(_, q, w, _)| (q, w));
        *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some((folder.clone(), Query { text: words.to_owned(), ..query }, which, Part::All));
        self.search(w, Some(&folder), Some(Part::All), tx);
        on(self, self.focused(self.front), |p| {
            if p.query.text != words {
                p.query = TextEdit::new(words);
                p.begin(Duration::ZERO);
            }
        });
    }

    /// The list of repositories is another one.
    pub fn repos_changed(&mut self) {
        let ids: Vec<PaneId> = self.panes.iter().map(|p| p.id).collect();
        for id in ids {
            on(self, id, |p| {
                p.find_repos();
                p.list();
            });
        }
    }

    /// Opens a result, or folds a file.
    fn press_found(&mut self, w: WinId, id: PaneId, row: Row, apart: bool) {
        let Some(p) = self.body_mut::<Search>(id) else { return };
        p.at = Some(row);
        p.version = next_version();
        let (g, h) = match row {
            Row::Head(part) => return p.show_part(part),
            Row::Repo(i) => {
                let Some(path) = p.repos.get(i as usize).map(|c| c.path.clone()) else { return };
                return if apart { self.open_repo(w, &path) } else { self.peek_repo(w, &path) };
            }
            Row::Name(i) => {
                let Some(path) = p.names.get(i as usize).map(|n| n.path.clone()) else { return };
                return if apart { self.open_kept(w, &path) } else { self.peek(w, &path, false) };
            }
            Row::File(i) if p.smart.is_some() => {
                let Some(path) = p.groups.get(i as usize).map(|g| g.found.path.clone()) else { return };
                return if apart { self.open_kept(w, &path) } else { self.peek(w, &path, false) };
            }
            Row::Hit(g, h) => (g, h),
            Row::File(g) | Row::More(g) => {
                let closed = p.groups.get(g as usize).is_some_and(|g| g.closed);
                return if row == Row::File(g) {
                    p.fold(g, !closed)
                };
            }
        };
        let Some((found, hit)) = p.groups.get(g as usize).and_then(|g| Some((&g.found, g.found.hits.get(h as usize)?))) else { return };
        let mut seek = Seek { path: found.path.clone(), place: hit.place.clone(), needle: hit.needle.clone(), before: hit.before };
        let Place::Member { path: member, line } = seek.place.clone() else { return self.show_found(w, seek, apart) };
        seek.place = Place::Line(line);
        let from = (found.path.clone(), member.to_string());
        if let Some(path) = p.unpacked.get(&from).filter(|p| p.exists()).cloned() {
            seek.path = path;
            return self.show_found(w, seek, apart);
        }
        if std::mem::replace(&mut p.opening, true) {
            return;
        }
        self.work(move || {
            let result = archive::extract_named(&from.0, &from.1);
            Done::UnpackedFound(Unpacked { win: w, pane: id, from, seek, apart, result })
        });
    }

    pub fn unpacked_found(&mut self, done: Unpacked) {
        let Unpacked { win, pane, from, mut seek, apart, result } = done;
        // Its tab was closed meanwhile.
        let Some(p) = self.body_mut::<Search>(pane) else { return };
        p.opening = false;
        match result {
            Ok(path) => {
                p.unpacked.insert(from, path.clone());
                seek.path = path;
                let win = if self.windows.iter().any(|w| w.id == win) { win } else { self.front };
                self.show_found(win, seek, apart);
            }
            Err(why) => self.tell(win, format!("Can't open {}: {why}.", from.1)),
        }
    }

    /// Shows a file at a place in it. The next one takes its tab, unless it is to stay `apart`.
    fn show_found(&mut self, w: WinId, seek: Seek, apart: bool) {
        let path = seek.path.clone();
        let (viewer, sheet) = seek.viewer();
        let open = self.show_here(w, &path, false);
        if apart && open {
            self.keep_tab(w);
        }
        let id = if open { self.focused(w) } else { self.pane_in(w, self.passing_tab(w).filter(|_| !apart), !apart) };
        let shows = |p: &Pane| {
            let here = p.open.as_ref().filter(|o| p.loading.is_none() && o.path == path);
            here.is_some_and(|o| edit::is_editor(o.viewer) || (viewer.is_none_or(|v| v == o.viewer) && o.info.sheet == sheet))
        };
        if self.pane(id).is_some_and(shows) {
            self.seek(id, seek);
        } else if let Some(p) = self.pane_mut(id) {
            p.seek = Some(seek);
            self.load_as(id, &path, sheet, viewer);
        }
        self.follow(w);
    }

    /// Goes to a place in the file that a panel shows, with what was found there in the find field.
    pub fn seek(&mut self, id: PaneId, seek: Seek) {
        let Some(p) = self.pane_mut(id) else { return };
        p.wanted = match seek.place {
            Place::Line(n) => Some(n),
            Place::Cell { row, .. } => row,
            _ => None,
        };
        let head = matches!(seek.place, Place::Cell { row: None, .. });
        let needle = seek.needle.lines().next().unwrap_or_default();
        // The names of columns are not among the rows.
        if head || p.find_hint().is_none() {
            return p.stop_finding();
        }
        p.filter = TextEdit::new(needle);
        p.finding = true;
        self.arrange(id);
        if let Some(body) = self.pane_mut(id).and_then(|p| p.open.as_mut()).and_then(|o| o.body.as_mut()) {
            body.go_to(&seek);
        }
    }
}

/// Lines with a magnifier.
pub static IN_FILES: Icon = Icon {
    name: "ab-search-in-files",
    view: 16.0,
    body: r#"<path d="M2.5 3.5H13.5M2.5 7H6M2.5 10.5H5M12.1 12.1L14 14" stroke="currentColor" stroke-linecap="round" fill="none"/><circle cx="10" cy="10" r="2.75" stroke="currentColor" fill="none"/>"#,
};
static AGAIN: Icon = Icon {
    name: "ab-search-again",
    view: 16.0,
    body: r#"<path d="M13 8A5 5 0 1 1 11.4 4.3M13 2.5V5H10.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

#[cfg(test)]
mod tests {
    use std::time::Instant;
    use std::{env, fs};

    use super::*;
    use crate::convert::Folder;

    fn samples() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("samples")
    }

    fn query(text: &str) -> Query {
        Query { text: text.into(), ..Query::default() }
    }

    fn search(root: &Path, query: &Query, which: &Which, limits: Limits) -> (Vec<Results>, Tally) {
        let (tally, mut all) = (Tally::default(), Vec::new());
        run::run(root, query, which, limits, &tally, &AtomicBool::new(false), |group| all.extend(group)).unwrap();
        all.sort_by(|a, b| a.path.cmp(&b.path));
        (all, tally)
    }

    /// Every result as `abp --search` prints it.
    fn lines(root: &Path, query: &Query, which: &Which) -> Vec<String> {
        let (all, _) = search(root, query, which, LIMITS);
        let of = |r: &Results| {
            let path = r.path.strip_prefix(root).unwrap().display().to_string();
            r.hits.iter().map(move |h| format!("{path}:{}: {}", h.place, h.text)).collect::<Vec<_>>()
        };
        all.iter().flat_map(of).collect()
    }

    #[test]
    fn every_format_is_searched() {
        for (text, want) in [
            ("depend on others", "tasks.py:3: Each one can depend on others."),
            ("Bob", "people.csv:row 2, name: Bob"),
            ("bob", "people.csv.gz:row 2, name: Bob"),
            ("bob", "people.csv.xz:row 2, name: Bob"),
            ("Çelik", "book.xlsx:People, row 2, name: Çelik"),
            ("日本", "book.xls:People, row 2, name: Çelik 日本 😀"),
            ("merged", "book.ods:People, row 8, name: merged"),
            ("only", "book.xlsx:Second, row 1, "),
            ("çay", "shop.sqlite:items, row 2, name: çay"),
            ("price", "shop.sqlite:items, column name: price"),
            ("İzmir", "orders.parquet:row 1, "),
            ("Ada", "deck.odp:slide 3: Ada"),
            ("kahve", "deck.ppt:slide 1: Çay & kahve"),
            ("Prepared for the team", "deck.pptx:slide 1: Prepared"),
            ("rained until April", "garden.epub:Seeds: It rained"),
            ("Another part", "report.docx:paragraph 8: 2. Another part"),
            ("Read the data", "sales.ipynb:cell 1: - [x] Read the data"),
            ("Division", "sales.ipynb:cell "),
            ("çay saati", "mail.eml:Subject: Çay saati"),
            ("tea is at four", "mail.eml:paragraph 2: Tea is at four"),
            ("çay", "info.plist:Types[0].Name: Çay"),
            ("hello", "files.zip:data/a.txt:1: hello"),
            ("hello", "files.tar:data/a.txt:1: hello"),
            ("hello", "files.tgz:data/a.txt:1: hello"),
            ("hello", "files.7z:data/a.txt:1: hello"),
        ] {
            let all = lines(&samples(), &query(text), &Which::default());
            assert!(all.iter().any(|l| l.starts_with(want)), "{want}: {all:?}");
        }
    }

    fn words_in(name: &str) -> Vec<String> {
        let all = lines(&samples(), &Query { regex: true, ..query("\\w+") }, &Which { only: name.into(), ..Which::default() });
        assert!(!all.is_empty(), "{name}");
        all
    }

    #[test]
    fn pages_are_searched() {
        assert!(words_in("page.pdf")[0].starts_with("page.pdf:page 1: "));
        words_in("letter.pages");
    }

    #[test]
    fn what_only_the_system_reads_is_searched() {
        for name in ["letter.docx", "letter.rtf", "page.mhtml", "page.webarchive"] {
            words_in(name);
        }
    }

    pub(super) struct Files(Folder);

    impl Files {
        pub(super) fn new() -> Files {
            Files(Folder::new(&env::temp_dir()).unwrap())
        }

        pub(super) fn root(&self) -> &Path {
            self.0.path()
        }

        pub(super) fn put(&self, name: &str, text: impl AsRef<[u8]>) {
            let path = self.root().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        fn names(&self, which: &Which) -> String {
            let found = search(self.root(), &query("x"), which, LIMITS).0;
            found.iter().map(|r| r.path.strip_prefix(self.root()).unwrap().display().to_string()).collect::<Vec<_>>().join(" ")
        }
    }

    #[test]
    fn smart_folders_filter_without_reading_contents() {
        let f = Files::new();
        for name in ["a.png", "old.png", "b.txt", ".hidden.png", "node_modules/test.png"] {
            f.put(name, [0; 20]);
        }
        f.put("small.png", [0; 19]);
        f.put("big.png", [0; 21]);
        let old = std::time::SystemTime::now() - Duration::from_secs(8 * 86_400);
        fs::File::options().write(true).open(f.root().join("old.png")).unwrap().set_modified(old).unwrap();
        let rules = smart::Rules { min: 20, max: 20, days: 7, ..Default::default() };
        let which = Which { kinds: Kinds::Pictures, rules: Some(rules), ..Default::default() };
        let (all, _) = search(f.root(), &Query::default(), &which, LIMITS);
        assert_eq!(all.len(), 1);
        assert_eq!((all[0].path.clone(), all[0].size), (f.root().join("a.png"), Some(20)));
        assert!(all[0].hits.is_empty());
        let which = Which { only: "*.png, !old.png".into(), rules: Some(smart::Rules::default()), ..Default::default() };
        assert_eq!(search(f.root(), &Query::default(), &which, LIMITS).0.len(), 3);
    }

    #[test]
    fn smart_folders_keep_one_result_per_matching_file() {
        let f = Files::new();
        f.put("a.csv", "id,name\n1,invoice\n2,invoice");
        f.put("b.txt", "Invoice\nInvoice");
        f.put("c.txt", "receipt");
        let which = Which { rules: Some(smart::Rules::default()), ..Default::default() };
        let (all, _) = search(f.root(), &query("invoice"), &which, LIMITS);
        assert_eq!(all.len(), 2);
        assert!(all.iter().all(|r| r.hits.len() == 1));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn smart_folders_can_read_text_in_pictures_and_scans() {
        let mut which = Which { only: "words.png, scan.pdf".into(), rules: Some(smart::Rules::default()), ..Default::default() };
        assert!(search(&samples(), &query("quick"), &which, LIMITS).0.is_empty());
        which.rules.as_mut().unwrap().ocr = true;
        assert_eq!(search(&samples(), &query("quick"), &which, LIMITS).0.len(), 2);
    }

    #[test]
    fn some_files_are_left_out() {
        let f = Files::new();
        for name in ["a.rs", "b.md", ".hidden", "src/c.rs", "src/tests/d.rs", "node_modules/e.js", "out/f.txt", "src/out/g.txt", "keep.log", "h.log"]
        {
            f.put(name, "x");
        }
        f.put(".gitignore", "/out\n*.log\n!keep.log\n");
        f.put("target/CACHEDIR.TAG", "x");
        f.put(".git/config", "x");
        let default = Which::default();
        assert_eq!(f.names(&default), "a.rs b.md keep.log src/c.rs src/out/g.txt src/tests/d.rs");
        let hidden = Which { hidden: true, ..Which::default() };
        assert_eq!(f.names(&hidden), ".hidden a.rs b.md keep.log src/c.rs src/out/g.txt src/tests/d.rs");
        let ignored = Which { ignored: true, only: "txt, js, log".into(), ..Which::default() };
        assert_eq!(f.names(&ignored), "h.log keep.log node_modules/e.js out/f.txt src/out/g.txt");
        for (only, want) in [
            ("rs", "a.rs src/c.rs src/tests/d.rs"),
            (".RS !tests", "a.rs src/c.rs"),
            ("*.md, *.log", "b.md keep.log"),
            ("src/", "src/c.rs src/out/g.txt src/tests/d.rs"),
            ("src/*.rs", "src/c.rs"),
            ("src/**/*.rs", "src/c.rs src/tests/d.rs"),
            ("!rs", "b.md keep.log src/out/g.txt"),
        ] {
            assert_eq!(f.names(&Which { only: only.into(), ..Which::default() }), want, "{only}");
        }
    }

    /// A folder in a repository keeps to the lists above it.
    #[test]
    fn lists_of_the_folders_around_count() {
        let f = Files::new();
        f.put(".git/info/exclude", "secret.txt");
        f.put(".gitignore", "*.tmp");
        for name in ["in/a.txt", "in/b.tmp", "in/secret.txt"] {
            f.put(name, "x");
        }
        let found = search(&f.root().join("in"), &query("x"), &Which::default(), LIMITS).0;
        assert_eq!(found.iter().map(|r| file_name(&r.path)).collect::<Vec<_>>(), ["a.txt"]);
    }

    #[cfg(unix)]
    #[test]
    fn links_pipes_and_locked_files_do_no_harm() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let (f, outside) = (Files::new(), Files::new());
        outside.put("secret.txt", "x");
        f.put("a.txt", "x");
        f.put("locked.txt", "x");
        f.put("closed/b.txt", "x");
        symlink(outside.root(), f.root().join("folder")).unwrap();
        symlink(outside.root().join("secret.txt"), f.root().join("link.txt")).unwrap();
        symlink(".", f.root().join("circle")).unwrap();
        assert!(std::process::Command::new("/usr/bin/mkfifo").arg(f.root().join("pipe.txt")).status().unwrap().success());
        let mode = |name: &str, mode| fs::set_permissions(f.root().join(name), fs::Permissions::from_mode(mode)).unwrap();
        mode("locked.txt", 0);
        mode("closed", 0);
        let (found, tally) = search(f.root(), &query("x"), &Which::default(), LIMITS);
        mode("closed", 0o755);
        assert_eq!(found.iter().map(|r| file_name(&r.path)).collect::<Vec<_>>(), ["a.txt"]);
        assert_eq!((tally.searched.into_inner(), tally.unreadable.into_inner()), (1, 2));
    }

    #[test]
    fn limits_are_kept_and_told() {
        let f = Files::new();
        f.put("a.txt", "x x\n".repeat(50));
        f.put("b.txt", "x\n");
        let (found, tally) = search(f.root(), &query("x"), &Which::default(), Limits { all: 1000, file: 10 });
        assert_eq!((found[0].hits.len(), found[0].count, shown(&found[0])), (10, 100, 20));
        assert_eq!(sum(&tally), "101 matches in 2 files  ·  2 files searched");
        let (found, tally) = search(f.root(), &query("x"), &Which::default(), Limits { all: 5, file: 1000 });
        assert!(tally.cut.load(Relaxed) && found.iter().map(|r| r.hits.len()).sum::<usize>() <= 6);
        assert!(sum(&tally).contains("It ended at"));
    }

    #[test]
    fn damaged_and_odd_files_end_in_a_count() {
        let f = Files::new();
        for name in ["a.pdf", "b.docx", "c.xlsx", "d.sqlite", "e.epub", "f.zip", "g.gz", "h.7z", "i.parquet", "j.ipynb", "k.tgz", "l.xz", "m.pptx"] {
            f.put(name, b"PK\x03\x04 not really \0\0 x");
        }
        f.put("zeros.txt", [0; 100]);
        f.put("wide.txt", [0xff, 0xfe, b'x', 0, b'\n', 0]);
        f.put("late.txt", [vec![b'a'; 300_000], b"\nx".to_vec()].concat());
        let (found, tally) = search(f.root(), &query("x"), &Which::default(), LIMITS);
        let names: Vec<_> = found.iter().map(|r| (file_name(&r.path), r.hits[0].place.to_string())).collect();
        assert!(names.contains(&("wide.txt".into(), "1".into())) && names.contains(&("late.txt".into(), "2".into())), "{names:?}");
        let all = [&tally.searched, &tally.no_text, &tally.unreadable, &tally.locked, &tally.large].map(|n| n.load(Relaxed));
        assert_eq!(all.iter().sum::<usize>(), 16, "{all:?}");
    }

    #[test]
    fn samples_cut_short_do_not_stop_the_rest() {
        let f = Files::new();
        for e in fs::read_dir(samples()).unwrap().flatten() {
            let whole = fs::read(e.path()).unwrap();
            for part in [3, 7, 9] {
                f.put(&format!("{part}-{}", e.file_name().to_string_lossy()), &whole[..whole.len() * part / 10]);
            }
        }
        f.put("last.txt", "needle");
        let (found, _) = search(f.root(), &query("needle"), &Which::default(), LIMITS);
        assert!(found.iter().any(|r| r.path.ends_with("last.txt")));
    }

    /// A small file can hold very much, which must not get into memory.
    #[test]
    fn packed_files_that_grow_too_much_are_left_out() {
        let f = Files::new();
        let gzip = |name: &str, megabytes: usize| {
            let path = f.root().join(name);
            let make = format!("head -c {}000000 /dev/zero | tr '\\0' 'x' | gzip > {}", megabytes, path.display());
            assert!(std::process::Command::new("/bin/sh").args(["-c", &make]).status().unwrap().success());
        };
        gzip("small.txt.gz", 2);
        gzip("large.txt.gz", 300);
        let (found, tally) = search(f.root(), &query("xx"), &Which::default(), LIMITS);
        assert_eq!(found.iter().map(|r| file_name(&r.path)).collect::<Vec<_>>(), ["small.txt.gz"]);
        assert_eq!(tally.large.into_inner(), 1);
    }

    #[test]
    fn a_search_stops_when_asked() {
        let f = Files::new();
        for i in 0..200 {
            f.put(&format!("{i}.txt"), "x\n".repeat(100_000));
        }
        let (tally, stop) = (Tally::default(), AtomicBool::new(false));
        let mut at = None;
        run::run(f.root(), &query("x"), &Which::default(), Limits { all: usize::MAX, file: 10 }, &tally, &stop, |_| {
            stop.store(true, Relaxed);
            at.get_or_insert_with(Instant::now);
        })
        .unwrap();
        assert!(at.unwrap().elapsed() < Duration::from_secs(2));
        assert!(tally.searched.into_inner() < 200);
        assert!(run::run(&f.root().join("0.txt"), &query("x"), &Which::default(), LIMITS, &Tally::default(), &stop, |_| ()).is_err());
    }

    /// Values that are written in codes are found by what they say.
    #[test]
    fn data_is_searched_by_its_values_too() {
        let f = Files::new();
        f.put("a.json", r#"{"list": [1, {"some name": "say \"hi\" to \u00c7ay"}]}"#);
        f.put("b.xml", "<a><b c=\"x &amp; y\"/></a>");
        assert_eq!(lines(f.root(), &query("say \"hi\""), &Which::default()), [r#"a.json:list[1]["some name"]: say "hi" to Çay"#]);
        assert_eq!(lines(f.root(), &query("x & y"), &Which::default()).len(), 1);
    }

    pub(super) fn wait(s: &mut State, ready: impl Fn(&State) -> bool) {
        let start = Instant::now();
        while !ready(s) {
            assert!(start.elapsed() < Duration::from_secs(20), "nothing came");
            s.absorb();
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// Opens the first result whose place reads like that, and waits until its file shows.
    fn open(s: &mut State, page: PaneId, place: &str) -> PaneId {
        let w = s.windows[0].id;
        let p = s.body::<Search>(page).unwrap();
        let row = p.rows.iter().copied().find(|r| match r {
            Row::Hit(g, h) => {
                format!("{}:{}", file_name(&p.groups[*g as usize].found.path), p.groups[*g as usize].found.hits[*h as usize].place) == place
            }
            _ => false,
        });
        s.press_found(w, page, row.unwrap_or_else(|| panic!("{place}")), false);
        wait(s, |s| {
            s.focused(s.windows[0].id) != page && s.settled() && s.pane(s.focused(s.windows[0].id)).is_some_and(|p| !p.busy() && p.open.is_some())
        });
        s.absorb();
        s.focused(w)
    }

    #[test]
    fn results_open_at_their_place() {
        let mut s = State::new();
        let w = s.windows[0].id;
        s.show_in(w, &samples(), Some(Viewer::Search), None, false);
        let page = s.focused(w);
        wait(&mut s, |s| s.body::<Search>(page).is_some());
        let first = s.windows[0].tabs[0].id;
        let ask = |s: &mut State, text: &str| {
            on(s, page, |p| {
                p.query = TextEdit::new(text);
                p.begin(Duration::ZERO);
            });
            wait(s, |s| s.body::<Search>(page).unwrap().stop.is_none());
        };
        ask(&mut s, "bob");
        let id = open(&mut s, page, "people.csv:row 2, name");
        let p = s.pane(id).unwrap();
        assert_eq!((p.viewer(), &*p.filter.text.to_string(), p.picked), (Some(Viewer::Table), "Bob", Some(0)));
        assert_eq!(p.open.as_ref().unwrap().row(0).unwrap().source, 1);
        s.win_mut(w).go(first);

        ask(&mut s, "only");
        let id = open(&mut s, page, "book.xlsx:Second, row 1, A");
        assert_eq!(s.pane(id).unwrap().open.as_ref().unwrap().info.sheet, 1);
        assert_eq!(s.windows[0].tabs.len(), 2, "the next one takes the tab");
        s.win_mut(w).go(first);

        ask(&mut s, "hello");
        let id = open(&mut s, page, "files.zip:data/a.txt:1");
        let p = s.pane(id).unwrap();
        assert!(archive::origin(p.path().unwrap()).is_some_and(|o| o == "files.zip"));
        assert_eq!(p.filter.text.to_string(), "hello");
        s.win_mut(w).go(first);

        ask(&mut s, "çay");
        let id = open(&mut s, page, "info.plist:Types[0].Name");
        assert_eq!(s.pane(id).unwrap().viewer(), Some(Viewer::Data));

        // Closing the page ends its search.
        ask(&mut s, "");
        on(&mut s, page, |p| {
            p.query = TextEdit::new("e");
            p.begin(Duration::ZERO);
        });
        let stop = s.body::<Search>(page).unwrap().stop.clone().unwrap();
        s.close_pane(page);
        assert!(stop.load(Relaxed));
    }
}
