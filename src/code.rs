//! Source code, with colours, line numbers, folding and search.

pub mod fold;
pub mod text;

use std::any::Any;
use std::borrow::Cow;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use rune::{Align, ColorSpan, Cursor, El, Icon, Key, KeyEvent, TextHighlight, Tx, Waker, col, el, icon, row, text as words};
use rune_kit::syntax::{SessionConfig, SyntaxSession, SyntaxTheme};
use rune_kit::{IconButton, Kit};

use crate::State;
use crate::edit::text::Editor;
use crate::pane::{Pane, PaneId, next_version};
use crate::search::Seek;
use crate::view::{FADE, Fades, count, keep_scroll, message, notice, thousands};
use crate::viewer::{Body, Make, Source};
use fold::{Fold, folds};
use text::{BLOCK, Block, Colours, MAX_MATCHES, Text, cells, find};

/// Larger files are cut here.
const MAX_SHOWN: usize = 64 << 20;
/// Larger files get no colours, which take several times the room of the text.
const MAX_COLOURED: usize = 32 << 20;
/// Longer lines always wrap, in rows of their own, as laying one out whole would take seconds.
const LONG: usize = 5000;
/// Larger files are searched on a worker.
const SEARCH_HERE: usize = 1 << 20;
pub const LINE: f32 = 18.0;
/// About how wide a character is, before it is measured.
pub const CHAR: f32 = 7.23;
const FOLD: f32 = 18.0;

/// Whether lines wrap, for the next file too.
pub static WRAP: AtomicBool = AtomicBool::new(false);

/// The language of a file by its name, or nothing.
pub fn language(name: &str) -> String {
    text::language(name).unwrap_or_default().to_string()
}

/// Whether a file of this name is source code in a known language.
pub fn reads(name: &str) -> bool {
    text::language(name).is_some()
}

pub fn prepare(source: Source) -> Result<Make, String> {
    let bytes = source.doc.text()?;
    let mut note = String::new();
    let mut end = bytes.len();
    if end > MAX_SHOWN {
        end = bytes[..MAX_SHOWN].iter().rposition(|b| *b == b'\n').map_or(MAX_SHOWN, |i| i + 1);
        note = format!("Only the first {} MB of this file are shown here. The Plain text viewer shows all of it.", MAX_SHOWN >> 20);
    } else if end > MAX_COLOURED {
        note = format!("Files over {} MB are shown without colours.", MAX_COLOURED >> 20);
    }
    let lossy = String::from_utf8_lossy(&bytes[..end]);
    let text = Arc::new(Text::new(lossy.strip_prefix('\u{feff}').unwrap_or(&lossy).to_owned()));
    let lang = text::language(&source.name).unwrap_or("plain");
    let mut widest = 0;
    let mut long = false;
    for i in 0..text.count() {
        let line = text.line(i);
        if line.len() > LONG { long = true } else { widest = widest.max(text::width(line)) }
    }
    let mut colours = Colours::default();
    let mut session = None;
    let mut found = Vec::new();
    if end <= MAX_COLOURED {
        // Most files are done before they show. The rest arrives while they are read.
        let mut s = SyntaxSession::with_config(Some(lang), &text.all, SessionConfig::new().with_max_line_bytes(None));
        let started = Instant::now();
        while colours.0.len() * BLOCK < text.count() && started.elapsed() < Duration::from_millis(80) {
            colours.0.push(Arc::new(Block::read(&mut s, &text, colours.0.len() * BLOCK)));
        }
        if colours.0.len() * BLOCK < text.count() {
            session = Some(s);
        } else {
            found = folds(&text, Some(&colours), lang);
        }
    } else {
        found = folds(&text, None, lang);
    }
    let title = text::title(lang, &source.name);
    Ok(Box::new(move |waker| {
        let (send, receive) = channel();
        let working = session.is_some();
        if let Some(s) = session {
            colour_rest(s, text.clone(), colours.clone(), lang, send.clone(), waker.clone());
        }
        let mut code = Code {
            text,
            title,
            note,
            widest,
            long,
            colours,
            working,
            folds: found.into(),
            closed: BTreeSet::new(),
            rows: Rc::new([]),
            version: 0,
            wrap: WRAP.load(Ordering::Relaxed),
            width: 0.0,
            advance: CHAR,
            needle: String::new(),
            matches: Vec::new(),
            at: 0,
            search: 0,
            searching: false,
            wanted: None,
            kept: None,
            go: None,
            send,
            receive,
            waker,
        };
        code.list();
        Box::new(code)
    }))
}

/// The folds of a text, for a worker.
pub fn folds_of(text: &str, lang: &str) -> Vec<Fold> {
    let text = Text::new(text.to_owned());
    if text.all.len() > MAX_COLOURED {
        return folds(&text, None, lang);
    }
    let mut session = SyntaxSession::with_config(Some(lang), &text.all, SessionConfig::new().with_max_line_bytes(None));
    let mut colours = Colours::default();
    while colours.0.len() * BLOCK < text.count() {
        colours.0.push(Arc::new(Block::read(&mut session, &text, colours.0.len() * BLOCK)));
    }
    folds(&text, Some(&colours), lang)
}

/// Colours the lines after those in `done` on a worker, then finds the folds.
fn colour_rest(mut session: SyntaxSession, text: Arc<Text>, mut done: Colours, lang: &'static str, send: Sender<Done>, waker: Waker) {
    thread::spawn(move || {
        while done.0.len() * BLOCK < text.count() {
            let block = Arc::new(Block::read(&mut session, &text, done.0.len() * BLOCK));
            done.0.push(block.clone());
            // Nobody listens once the file is closed.
            if send.send(Done::Block(block)).is_err() {
                return;
            }
            waker();
        }
        let _ = send.send(Done::Folds(folds(&text, Some(&done), lang)));
        waker();
    });
}

/// What a worker has finished.
enum Done {
    Block(Arc<Block>),
    Folds(Vec<Fold>),
    Found { search: u64, matches: Vec<(u32, u32)> },
}

/// One row on screen: a line, or a part of a long one.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Row {
    line: u32,
    /// Bytes of the text. The start is also the row's key.
    start: u32,
    end: u32,
}

pub struct Code {
    text: Arc<Text>,
    /// The language.
    title: String,
    note: String,
    /// The widest line that is not a long one, in characters.
    widest: usize,
    long: bool,
    colours: Colours,
    /// A worker is colouring.
    working: bool,
    folds: Arc<[Fold]>,
    /// Lines whose folds are closed.
    closed: BTreeSet<u32>,
    rows: Rc<[Row]>,
    /// Differs for every list of rows.
    version: u64,
    wrap: bool,
    /// The panel's width, and a character's.
    width: f32,
    advance: f32,
    needle: String,
    matches: Vec<(u32, u32)>,
    /// The match in use.
    at: usize,
    search: u64,
    searching: bool,
    /// The line that a search in files leads to.
    wanted: Option<u32>,
    /// The match that was in use before the file changed.
    kept: Option<usize>,
    /// The number of a request to scroll to the match in use.
    go: Option<u64>,
    send: Sender<Done>,
    receive: Receiver<Done>,
    waker: Waker,
}

impl Code {
    pub fn closed(&self) -> &BTreeSet<u32> {
        &self.closed
    }

    fn gutter(&self) -> f32 {
        (thousands(self.text.count()).len().max(2) as f32 * self.advance).ceil() + 16.0 + FOLD
    }

    /// Characters that fit beside the line numbers.
    fn columns(&self) -> usize {
        (((self.width - self.gutter() - 20.0) / self.advance) as usize).clamp(20, 1000)
    }

    /// Lists the rows again, after a fold or the width changed.
    fn list(&mut self) {
        let columns = self.columns();
        let mut rows = Vec::with_capacity(self.text.count());
        let mut line = 0;
        while line < self.text.count() {
            let r = self.text.range(line);
            if r.len() > LONG {
                let (mut start, mut at) = (r.start, 0);
                for (i, c) in self.text.all[r.clone()].char_indices() {
                    let w = cells(c, at);
                    if at + w > columns {
                        rows.push(Row { line: line as u32, start: start as u32, end: (r.start + i) as u32 });
                        (start, at) = (r.start + i, 0);
                    }
                    at += w;
                }
                rows.push(Row { line: line as u32, start: start as u32, end: r.end as u32 });
            } else {
                rows.push(Row { line: line as u32, start: r.start as u32, end: r.end as u32 });
            }
            line = match self.fold(line as u32).filter(|f| self.closed.contains(&f.line)) {
                Some(f) => f.last as usize + 1,
                None => line + 1,
            };
        }
        self.rows = rows.into();
        self.version = next_version();
    }

    fn fold(&self, line: u32) -> Option<Fold> {
        self.folds.binary_search_by_key(&line, |f| f.line).ok().map(|i| self.folds[i])
    }

    fn toggle(&mut self, line: u32) {
        if !self.closed.remove(&line) {
            self.closed.insert(line);
        }
        self.list();
    }

    fn fold_all(&mut self, on: bool) {
        self.closed = if on { self.folds.iter().map(|f| f.line).collect() } else { BTreeSet::new() };
        self.list();
    }

    fn toggle_wrap(&mut self) {
        self.wrap = !self.wrap;
        WRAP.store(self.wrap, Ordering::Relaxed);
        self.version = next_version();
    }

    fn sized(&mut self, width: f32, advance: f32) {
        let before = self.columns();
        (self.width, self.advance) = (width, advance);
        if self.columns() != before {
            if self.long { self.list() } else { self.version = next_version() }
        }
    }

    fn found(&mut self, matches: Vec<(u32, u32)>) {
        self.matches = matches;
        self.searching = false;
        self.at = 0;
        // After a change on disk the reader stays where they are.
        match self.kept.take() {
            Some(at) => self.at = at.min(self.matches.len().saturating_sub(1)),
            None => self.reach(),
        }
    }

    /// Goes to the wanted line, or to the first match.
    fn reach(&mut self) {
        if let Some(line) = self.wanted.take().filter(|l| (*l as usize) < self.text.count()) {
            let start = self.text.range(line as usize).start as u32;
            self.at = self.matches.partition_point(|m| m.0 < start);
            if self.at == self.matches.len() {
                self.at = 0;
            }
        }
        self.show_match();
    }

    fn step(&mut self, by: isize) -> bool {
        if self.matches.is_empty() {
            return false;
        }
        self.at = (self.at as isize + by).rem_euclid(self.matches.len() as isize) as usize;
        self.show_match();
        true
    }

    /// Opens the folds around the match in use and asks to scroll there.
    fn show_match(&mut self) {
        let Some(m) = self.matches.get(self.at) else { return };
        let line = self.text.line_at(m.0 as usize) as u32;
        let before = self.closed.len();
        let folds = self.folds.clone();
        self.closed.retain(|l| *l >= line || folds.binary_search_by_key(l, |f| f.line).is_ok_and(|i| folds[i].last < line));
        if self.closed.len() != before {
            self.list();
        }
        self.go = Some(next_version());
    }

    /// The key of the row that holds a byte of the text.
    fn row_at(&self, byte: u32) -> Option<String> {
        let i = self.rows.partition_point(|r| r.start <= byte).checked_sub(1)?;
        Some(self.rows[i].start.to_string())
    }

    /// What copying from one place on screen to another gives: all that is between, folded or not.
    fn copier(&self) -> impl Fn(&rune::VirtualDocumentCopyRange) -> Option<String> + 'static {
        let (text, rows) = (self.text.clone(), self.rows.clone());
        move |range| {
            let at = |e: &rune::VirtualDocumentEndpoint| {
                let r = rows.get(e.row_index())?;
                Some((r.start as usize + e.byte_offset()).min(r.end as usize))
            };
            text.all.get(at(range.start())?..at(range.end())?).map(str::to_owned)
        }
    }

    fn row(&self, i: usize, id: PaneId, look: &Look) -> El {
        let Some(r) = self.rows.get(i) else { return el() };
        let line = r.line as usize;
        let from = self.text.range(line).start as u32;
        let (lo, hi) = (r.start - from, r.end - from);
        let tokens = self.colours.line(line);
        let spans: Rc<[ColorSpan]> = tokens[tokens.partition_point(|t| t.end <= lo)..]
            .iter()
            .take_while(|t| t.start < hi)
            .map(|t| ColorSpan::new(t.start.max(lo) - lo, t.end.min(hi) - lo, look.theme.color(t.kind)))
            .collect();
        let first = self.matches.partition_point(|m| m.1 <= r.start);
        let marks = self.matches[first..].iter().take_while(|m| m.0 < r.end).take(500).enumerate().map(|(n, m)| {
            let range = (m.0.max(r.start) - r.start) as usize..(m.1.min(r.end) - r.start) as usize;
            if first + n == self.at {
                TextHighlight::new(range, look.mark).color(look.mark_ink).pad(0.0).radius(2.0).key("match")
            } else {
                TextHighlight::new(range, look.faint_mark).pad(0.0).radius(2.0)
            }
        });
        let mut code = words(&self.text.all[r.start as usize..r.end as usize])
            .key("code")
            .font(look.mono)
            .color(look.ink)
            .color_spans_shared(spans)
            .text_highlights(marks)
            .selectable(true)
            .selection_color(crate::view::selection());
        code = crate::links::on(code, &self.text.all[r.start as usize..r.end as usize], id, look.link);
        // The rows of a long line are already as wide as the panel.
        if self.wrap && self.text.range(line).len() <= LONG {
            code = code.wrap_anywhere().min_w(0.0).shrink();
        }

        let begins = lo == 0;
        let fold = self.fold(r.line).filter(|_| begins);
        let closed = self.closed.contains(&r.line);
        let number = words(if begins { thousands(line + 1) } else { String::new() }).font(look.mono).color(look.faint).align(Align::End).grow(1.0);
        let mut arrow = el().key("fold").w(FOLD).h(LINE).center();
        if let Some(f) = fold {
            let line = f.line;
            arrow = arrow
                .child(icon(if closed { look.right } else { look.down }, 12.0).color(if closed { look.ink } else { look.faint }))
                .role("button")
                .label(format!("{} line {}", if closed { "Unfold" } else { "Fold" }, line + 1))
                .cursor(Cursor::Pointer)
                .on_press(move |s: &mut State| on(s, id, |c| c.toggle(line)));
        }
        let mut out = row()
            .w_full()
            .pr(12.0)
            .items_start()
            .child(
                row().key("gutter").w(look.gutter).shrink_by(0.0).pl(8.0).sticky_left(0.0).fill(look.page).unselectable().child(number).child(arrow),
            )
            .child(code);
        let last = self.rows.get(i + 1).is_none_or(|n| n.line != r.line);
        if closed && last {
            let line = r.line;
            let hidden = self.fold(line).map_or(0, |f| f.last - f.line);
            out = out.child(
                row()
                    .key("more")
                    .h(LINE)
                    .ml(6.0)
                    .px(6.0)
                    .shrink_by(0.0)
                    .center_y()
                    .unselectable()
                    .child(row().px(6.0).h(14.0).radius(4.0).fill(look.chip).center().child(words("…").font(look.mono).color(look.ink)))
                    .role("button")
                    .label(format!("Show {} hidden", count(hidden as usize, "line")))
                    .help(format!("Show {} hidden", count(hidden as usize, "line")))
                    .cursor(Cursor::Pointer)
                    .on_press(move |s: &mut State| on(s, id, |c| c.toggle(line))),
            );
        }
        out
    }
}

/// Changes the viewer of a panel.
fn on(s: &mut State, id: PaneId, f: impl FnOnce(&mut Code)) {
    if let Some(c) = s.body_mut::<Code>(id) {
        f(c);
    }
}

/// What every row shares.
struct Look {
    theme: SyntaxTheme,
    mono: rune::TextStyle,
    ink: rune::Color,
    link: rune::Color,
    faint: rune::Color,
    page: rune::Color,
    chip: rune::Color,
    mark: rune::Color,
    mark_ink: rune::Color,
    faint_mark: rune::Color,
    right: &'static Icon,
    down: &'static Icon,
    gutter: f32,
}

impl Body for Code {
    fn view(&self, _: &State, pane: &Pane, k: &Kit) -> El {
        let id = pane.id;
        let mut out = col().key("source").w_full().grow(1.0).min_h(0.0).fill(k.c.bg_base);
        if !self.note.is_empty() {
            out = out.child(notice(&self.note, k));
        }
        if self.text.all.is_empty() {
            return out.child(message("This file is empty.", k));
        }
        let amber = rune::Color::srgb(0xf5b83d);
        let look = Look {
            theme: SyntaxTheme::from_kit(k),
            mono: k.ty.mono,
            ink: k.c.text_base,
            link: k.c.text_accent,
            faint: k.c.text_faint,
            page: k.c.bg_base,
            chip: k.c.text_base.alpha(0.14),
            mark: amber,
            mark_ink: rune::Color::srgb(0x1a1a1a),
            faint_mark: amber.alpha(if k.dark { 0.3 } else { 0.35 }),
            right: &RIGHT,
            down: &DOWN,
            gutter: self.gutter(),
        };
        let (keys, rows) = (self.rows.clone(), self.rows.clone());
        let columns = if self.wrap { self.columns() } else { usize::MAX };
        let mut list = col()
            .key("rows")
            .py(8.0)
            .selection_group(true)
            .virtual_rows(
                self.rows.len(),
                LINE,
                move |_: &State, i| Cow::Owned(keys.get(i).map_or(0, |r| r.start).to_string()),
                move |s: &State, i| s.body::<Code>(id).map_or_else(el, |c| c.row(i, id, &look)),
            )
            .virtual_rows_version(self.version)
            .virtual_row_estimates(move |_: &State, i| rows.get(i).map(|r| LINE * ((r.end - r.start) as usize).div_ceil(columns).max(1) as f32))
            .virtual_row_estimates_version(self.version)
            .virtual_document_copy(self.version, self.copier());
        let place = if self.wrap {
            list = list.w_full();
            col().scrolls()
        } else {
            // A little more than the widest line, for the mark of a fold.
            list = list.w((self.gutter() + self.widest as f32 * self.advance + 60.0).max(self.width));
            col().scroll_xy().scroll_edge_fade(FADE)
        };
        let mut place =
            place.key(format!("lines-{id}")).w_full().grow(1.0).min_h(0.0).scroll_margin_sides([40.0, 40.0, 40.0, self.gutter() + 20.0]).child(list);
        place = keep_scroll(place, id).on_layout(move |s: &mut State, r| on(s, id, |c| c.sized(r[2], c.advance)));
        // Laid out only for its width: a hundred characters.
        let ruler = words("0".repeat(100))
            .key("ruler")
            .font(k.ty.mono)
            .absolute(0.0, 0.0)
            .opacity(0.0)
            .unselectable()
            .on_layout(move |s: &mut State, r| on(s, id, |c| c.sized(c.width, r[2] / 100.0)));
        out = out.child(place).child(ruler);
        if let Some((go, m)) = self.go.zip(self.matches.get(self.at))
            && let Some(row) = self.row_at(m.0)
        {
            // Only handlers can scroll, and this one runs as soon as it is drawn.
            out = out.child(el().key(format!("go-{go}")).size(0.0, 0.0).on_mount(move |s: &mut State, tx: &mut Tx| {
                tx.scroll_center_highlight_unless_visible_in_instant(format!("panel-{id}"), row.clone(), "match");
                on(s, id, |c| c.go = None);
            }));
        }
        out
    }

    fn summary(&self) -> String {
        let mut out = format!("{}  ·  {}", self.title, count(self.text.count(), "line"));
        if !self.needle.is_empty() {
            let n = self.matches.len();
            out = if self.searching {
                "Searching…".into()
            } else if n == 0 {
                "No matches".into()
            } else {
                format!("{} of {}{}", thousands(self.at + 1), thousands(n), if n == MAX_MATCHES { "+" } else { "" })
            } + "  ·  "
                + &out;
        }
        out
    }

    fn tools(&self, pane: &Pane, width: f32, k: &Kit) -> Vec<El> {
        self.buttons(pane.id, width > 720.0, k)
    }

    fn search_hint(&self) -> Option<&'static str> {
        Some("Find")
    }

    fn search(&mut self, needle: &str) {
        self.needle = needle.to_owned();
        self.search = next_version();
        self.go = None;
        if needle.is_empty() || self.text.all.len() <= SEARCH_HERE {
            let matches = find(&self.text.all, needle);
            return self.found(matches);
        }
        self.searching = true;
        let (text, needle, search, send, waker) = (self.text.clone(), self.needle.clone(), self.search, self.send.clone(), self.waker.clone());
        thread::spawn(move || {
            let _ = send.send(Done::Found { search, matches: find(&text.all, &needle) });
            waker();
        });
    }

    fn go_to(&mut self, to: &Seek) {
        self.wanted = to.line();
        if !self.searching {
            self.reach();
        }
    }

    fn resume(&mut self, old: &mut dyn Any) {
        if let Some(editor) = old.downcast_ref::<Editor>() {
            self.closed = editor.closed().clone();
            return self.list();
        }
        let Some(old) = old.downcast_mut::<Code>() else { return };
        self.sized(old.width, old.advance);
        self.kept = (!old.needle.is_empty()).then_some(old.at);
        // Folds stay closed above and below the lines that changed.
        let (was, is) = (old.text.count(), self.text.count());
        let line = |t: &Text, i: usize| t.all[t.range(i)].to_owned();
        let same = |a: usize, b: usize| line(&old.text, a) == line(&self.text, b);
        let most = was.min(is);
        let head = (0..most).take_while(|&i| same(i, i)).count();
        let tail = (0..most - head).take_while(|&i| same(was - 1 - i, is - 1 - i)).count();
        let moved = |l: u32| match l as usize {
            l if l < head => Some(l as u32),
            l if l >= was - tail => Some((l + is - was) as u32),
            _ => None,
        };
        self.closed = old.closed.iter().filter_map(|l| moved(*l)).collect();
        self.list();
    }

    fn on_key(&mut self, ev: &KeyEvent, _: &mut Tx) -> bool {
        match ev.key {
            Key::Enter | Key::Command('g') => self.step(if ev.mods.shift { -1 } else { 1 }),
            _ => false,
        }
    }

    fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Some(done) = self.next_done() {
            match done {
                Done::Block(b) => self.colours.0.push(b),
                Done::Folds(f) => {
                    self.folds = f.into();
                    self.working = false;
                    if !self.closed.is_empty() {
                        self.list();
                    }
                }
                Done::Found { search, matches } if search == self.search => self.found(matches),
                Done::Found { .. } => continue,
            }
            changed = true;
        }
        changed
    }
}

impl Code {
    fn buttons(&self, id: PaneId, steps: bool, k: &Kit) -> Vec<El> {
        let mut out = Vec::new();
        let mut tool = |key: &str, glyph: &'static Icon, what: &str, pressed: Option<bool>, f: fn(&mut Code)| {
            let mut b = IconButton::new(glyph).help(what);
            if let Some(v) = pressed {
                b = b.pressed(v);
            }
            out.push(b.on_press(move |s: &mut State| on(s, id, f)).build(k).key(format!("{key}-{id}")));
        };
        if steps && !self.matches.is_empty() {
            tool("previous", k.glyph.chevron_up, "Previous match", None, |c| _ = c.step(-1));
            tool("next", k.glyph.chevron_down, "Next match", None, |c| _ = c.step(1));
        }
        if !self.folds.is_empty() {
            tool("fold-all", &FOLD_ALL, "Fold all", None, |c| c.fold_all(true));
            tool("unfold-all", &UNFOLD_ALL, "Unfold all", None, |c| c.fold_all(false));
        }
        let what = if self.long { format!("Wrap lines. Those over {} characters always wrap.", thousands(LONG)) } else { "Wrap lines".into() };
        tool("wrap", &WRAPS, &what, Some(self.wrap), Code::toggle_wrap);
        out
    }

    fn next_done(&self) -> Option<Done> {
        // As in `State::next_done`: headless frames don't take real time.
        if cfg!(feature = "tooling") && (self.working || self.searching) {
            return self.receive.recv_timeout(Duration::from_secs(20)).ok();
        }
        self.receive.try_recv().ok()
    }
}

static RIGHT: Icon =
    Icon { name: "ab-fold-right", view: 16.0, body: r#"<path d="M6 4L10 8L6 12" stroke="currentColor" stroke-width="1.5" fill="none"/>"# };
static DOWN: Icon =
    Icon { name: "ab-fold-down", view: 16.0, body: r#"<path d="M4 6L8 10L12 6" stroke="currentColor" stroke-width="1.5" fill="none"/>"# };
pub static FOLD_ALL: Icon = Icon {
    name: "ab-fold-all",
    view: 16.0,
    body: r#"<path d="M2.5 8H13.5M5.5 2.5L8 5L10.5 2.5M5.5 13.5L8 11L10.5 13.5" stroke="currentColor" fill="none"/>"#,
};
pub static UNFOLD_ALL: Icon = Icon {
    name: "ab-unfold-all",
    view: 16.0,
    body: r#"<path d="M2.5 8H13.5M5.5 5L8 2.5L10.5 5M5.5 11L8 13.5L10.5 11" stroke="currentColor" fill="none"/>"#,
};
pub static WRAPS: Icon = Icon {
    name: "ab-wrap",
    view: 16.0,
    body: r#"<path d="M2.5 3.5H13.5M2.5 12.5H6M2.5 8H11.5A2.25 2.25 0 0 1 11.5 12.5H8.5M10 10.5L8.2 12.5L10 14.5" stroke="currentColor" fill="none"/>"#,
};

#[cfg(test)]
mod tests {
    use super::*;

    fn read(name: &str, source: &str) -> Code {
        let lang = text::language(name).unwrap();
        let text = Arc::new(Text::new(source.into()));
        let mut session = SyntaxSession::new(Some(lang), &text.all);
        let mut colours = Colours::default();
        while colours.0.len() * BLOCK < text.count() {
            colours.0.push(Arc::new(Block::read(&mut session, &text, colours.0.len() * BLOCK)));
        }
        let folds = folds(&text, Some(&colours), lang).into();
        let long = (0..text.count()).any(|i| text.range(i).len() > LONG);
        let (send, receive) = channel();
        let mut code = Code {
            text,
            folds,
            colours,
            long,
            send,
            receive,
            title: text::title(lang, name),
            note: String::new(),
            widest: 0,
            working: false,
            closed: BTreeSet::new(),
            rows: Rc::new([]),
            version: 0,
            wrap: false,
            width: 1000.0,
            advance: 7.2,
            needle: String::new(),
            matches: Vec::new(),
            at: 0,
            search: 0,
            searching: false,
            wanted: None,
            kept: None,
            go: None,
            waker: Arc::new(|| {}),
        };
        code.list();
        code
    }

    fn pairs(name: &str, source: &str) -> Vec<(u32, u32)> {
        read(name, source).folds.iter().map(|f| (f.line, f.last)).collect()
    }

    fn shown(c: &Code) -> Vec<u32> {
        c.rows.iter().map(|r| r.line).collect()
    }

    #[test]
    fn languages_come_from_names() {
        for (name, title) in [
            ("a.rs", "Rust"),
            ("Makefile", "Makefile"),
            ("Dockerfile", "Dockerfile"),
            ("dockerfile.dev", "Dockerfile"),
            (".zshrc", "Shell"),
            ("a.TSX", "TSX"),
            ("page.html", "HTML"),
            ("k.yml", "YAML"),
            ("Cargo.lock", "TOML"),
            ("a.cpp", "C++"),
            ("text.svg", "SVG"),
            (".gitignore", "Ignore list"),
            ("main.blood", "Blood"),
            ("setup.cfg", "INI"),
            ("a.py", "Python"),
            ("a.sh", "Shell"),
            ("a.cs", "C#"),
            ("a.h", "C header"),
            ("a.pl", "Perl"),
            ("a.m", "Objective-C"),
        ] {
            assert_eq!(text::language(name).map(|l| text::title(l, name)).as_deref(), Some(title), "{name}");
        }
        for name in ["notes.txt", "LICENSE", "people.csv", "raw.bin", "a.unknown", "server.log", ""] {
            assert!(!reads(name), "{name}");
        }
    }

    #[test]
    fn brackets_fold_and_those_in_strings_do_not() {
        let src = "fn a() {\n    let s = \"}\"; // }\n    if x {\n        b(\n            1,\n        );\n    } else {\n        c\n    }\n}\n";
        assert_eq!(pairs("a.rs", src), [(0, 8), (2, 5), (3, 4), (6, 7)]);
        // One that is never closed doesn't break the ones around it.
        assert_eq!(pairs("a.js", "a = {\n  b: [\n  c\n}\n"), [(0, 2)]);
        assert_eq!(pairs("a.c", "}\n)\n{\n1\n"), []);
        assert_eq!(pairs("a.c", "// a\n// b\n// c\nint x;\n"), [(0, 2)]);
    }

    #[test]
    fn indentation_folds() {
        let py = "class A:\n    def f(self):\n        \"\"\"Doc\n  odd\n        \"\"\"\n        return 1\n\n    x = 2\n\ny = 3\n";
        assert_eq!(pairs("a.py", py), [(0, 7), (1, 5), (2, 4)]);
        assert_eq!(pairs("a.yaml", "a:\n- b: 1\n  c: 2\n- d\ne:\n  f: 1\n"), [(0, 3), (1, 2), (4, 5)]);
        assert_eq!(pairs("a.rb", "def a\n  if b\n    c\n  end\nend\n"), [(0, 3), (1, 2)]);
    }

    #[test]
    fn tags_fold() {
        let html = "<html>\n<body a='>'>\n<p>one\n<br>\n<!-- </body>\n-->\n<script>\nif (a) {\n  b\n}\n</script>\n</body>\n</html>\n";
        assert_eq!(pairs("a.html", html), [(0, 11), (1, 10), (6, 9), (7, 8)]);
        assert_eq!(pairs("a.xml", "<a>\n<b/>\n<c>\nx\n</c>\n</a>"), [(0, 4), (2, 3)]);
        pairs("a.html", "<script>\n</é\n<a b=\"\n<!--");
    }

    #[test]
    fn folds_nest_and_hide_lines() {
        let mut c = read("a.rs", "fn a() {\n  if b {\n    c\n  }\n}\nx");
        c.toggle(1);
        assert_eq!(shown(&c), [0, 1, 3, 4, 5]);
        c.toggle(0);
        assert_eq!(shown(&c), [0, 4, 5]);
        c.toggle(0);
        assert_eq!(shown(&c), [0, 1, 3, 4, 5]);
        c.fold_all(false);
        assert_eq!(shown(&c), [0, 1, 2, 3, 4, 5]);
        c.fold_all(true);
        assert_eq!(shown(&c), [0, 4, 5]);
    }

    #[test]
    fn folds_stay_closed_when_the_file_changes() {
        let mut old = read("a.rs", "fn a() {\n  1;\n}\nfn b() {\n  2;\n}\nfn c() {\n  3;\n}\n");
        old.toggle(0);
        old.toggle(6);
        old.search("fn");
        old.step(1);
        let mut new = read("a.rs", "fn a() {\n  1;\n}\nfn b() {\n  2;\n  more();\n}\nfn c() {\n  3;\n}\n");
        new.resume(&mut old);
        assert_eq!(new.closed.iter().copied().collect::<Vec<_>>(), [0, 7]);
        new.search("fn");
        assert!(new.summary().starts_with("2 of 3") && new.go.is_none(), "it doesn't scroll away");
    }

    #[test]
    fn search_counts_steps_and_unfolds() {
        let mut c = read("a.rs", "fn a() {\n  if b {\n    Needle\n  }\n}\nfn q() {\n    1;\n}\nneedle needle");
        c.fold_all(true);
        c.search("needle");
        assert!(c.summary().starts_with("1 of 3"), "{}", c.summary());
        // Only the folds around the match open.
        assert_eq!(shown(&c), [0, 1, 2, 3, 4, 5, 7, 8]);
        assert!(c.step(-1));
        assert!(c.summary().starts_with("3 of 3"));
        c.step(1);
        assert!(c.summary().starts_with("1 of 3"));
        c.search("zzz");
        assert!(c.summary().starts_with("No matches"));
        assert!(!c.step(1));
        c.search("");
        assert!(c.summary().starts_with("Rust"));
        assert_eq!(find("Straße ÉCOLE école", "éco"), [(8, 12), (15, 19)]);
        assert_eq!(find("aaaa", "aa"), [(0, 2), (2, 4)]);
    }

    #[test]
    fn long_lines_are_cut_without_losing_text() {
        let line = "let é = [1, 2];".repeat(1000);
        let c = read("a.js", &format!("a\n{line}\nb"));
        assert!(c.rows.len() > 100);
        let whole: String = c.rows.iter().filter(|r| r.line == 1).map(|r| &c.text.all[r.start as usize..r.end as usize]).collect();
        assert_eq!(whole, line);
    }

    #[test]
    fn copying_takes_the_file_text_with_what_is_folded() {
        let mut c = read("a.rs", "fn a() {\r\n\tb\n}\nlast");
        c.toggle(0);
        let end = |row, byte| rune::VirtualDocumentEndpoint::new(row, "", "code", byte);
        let copy = |a, b| c.copier()(&rune::VirtualDocumentCopyRange { revision: 0, start: a, end: b, backward: false, list_path: "".into() });
        assert_eq!(copy(end(0, 3), end(2, 2)).as_deref(), Some("a() {\r\n\tb\n}\nla"));
        assert_eq!(copy(end(0, 0), end(9, 0)), None);
    }

    #[test]
    fn lines_match_the_lexer() {
        let c = read("a.js", "a\r\nvar b\r\r\n// c\n");
        assert_eq!((0..c.text.count()).map(|i| c.text.line(i)).collect::<Vec<_>>(), ["a", "var b", "", "// c"]);
        assert_eq!(c.colours.line(3).len(), 1);
        assert_eq!(read("a.js", "").text.count(), 1);
    }

    #[test]
    #[ignore = "timing"]
    fn speed() {
        let rust = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/main.rs")).unwrap();
        for (name, src) in [
            ("a.rs", rust.repeat(400)),
            ("min.js", "function a(b,c){return b+\"x\"+c[1]};".repeat(100_000)),
            ("a.py", "def f(a):\n    return 'x'\n".repeat(200_000)),
        ] {
            let t = Instant::now();
            let mut c = read(name, &src);
            let all = t.elapsed();
            let t = Instant::now();
            folds(&c.text, Some(&c.colours), text::language(name).unwrap());
            let fold = t.elapsed();
            let t = Instant::now();
            c.fold_all(true);
            let list = t.elapsed();
            let t = Instant::now();
            let n = find(&c.text.all, "return").len();
            println!(
                "{name}: {} bytes, {} lines, all {all:?}, folds {fold:?}, list {list:?}, find {:?} ({n})",
                src.len(),
                c.text.count(),
                t.elapsed()
            );
        }
    }
}
