//! Logs: the time, the level and the message of each entry, with a chart of when they were written.
//! An entry can go on over more lines, such as a stack trace, and those open with it.

pub mod parse;

use std::any::Any;
use std::borrow::Cow;
use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering as Memory};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Duration;

use rune::text::measure;
use rune::{Align, Color, ColorSpan, El, Icon, Key, KeyEvent, ScrollSpec, TextStyle, Tx, Waker, col, el, row, text};
use rune_kit::syntax::Syntax;
use rune_kit::{Button, ButtonVariant, IconButton, Kit};

use crate::core::Doc;
use crate::data::fold_buttons;
use crate::pane::{Pane, PaneId, next_version};
use crate::search::Seek;
use crate::view::{Fades, count, message, notice, selection, thousands};
use crate::viewer::{Body, Make, Source, extension};
use crate::{State, code, data, links, theme};
pub use parse::plain;
use parse::{Field, Head, Level, head, json, named};

/// Of a larger log only the end is read, which is the part that people look for.
const MOST: usize = 1 << 30;
const MOST_ENTRIES: usize = 10_000_000;
const ROW: f32 = 22.0;
/// Characters of an entry on its row, and of its other lines when it is open.
const ON_ROW: usize = 600;
const OPEN: usize = 60_000;
/// Bars in the chart.
const BARS: usize = 120;
const CHART: f32 = 40.0;
/// Room below them for the range in view.
const STRIP: f32 = 6.0;
const LEVELS: [(Level, &str, &str); 6] = [
    (Level::Error, "Errors", "ERROR"),
    (Level::Warn, "Warnings", "WARN"),
    (Level::Info, "Info", "INFO"),
    (Level::Debug, "Debug", "DEBUG"),
    (Level::Trace, "Trace", "TRACE"),
    (Level::None, "Other", ""),
];

/// `app.log`, and what is made of its name when a new one starts: `app.log.1`, `app.log-20261229`, `app.log.old`, `app.1.log`.
pub fn is_named_log(name: &str) -> bool {
    let name = name.to_lowercase();
    name.match_indices(".log").any(|(i, _)| !name[i + 4..].starts_with(|c: char| c.is_ascii_alphabetic()))
}

/// Whether a file reads like a log. `start` is what it begins with.
pub fn suits(name: &str, start: &[u8]) -> bool {
    let ext = extension(name);
    let json_lines = matches!(&*ext, "jsonl" | "ndjson");
    // Logs have many endings, such as `app.log.2026-12-29`, `.out` or none, so all count but those of other types.
    let named = is_named_log(name);
    let other = matches!(&*ext, "csv" | "tsv" | "tab" | "psv" | "srt" | "vtt" | "eml" | "ics") || code::reads(name) || data::reads_file(name);
    if (other && !json_lines) || start.contains(&0) {
        return false;
    }
    let lines: Vec<&[u8]> = start.split(|b| *b == b'\n').filter(|l| !l.trim_ascii().is_empty()).take(60).collect();
    let good = lines
        .iter()
        .filter(|l| {
            let clean = clean(l);
            let h = head(clean.as_bytes());
            // A list of dates isn't a log, so a line needs something after its time.
            if json_lines {
                h.level > Level::None && h.at.is_some()
            } else {
                h.level > Level::None || (h.at.is_some() && h.time.start < 40 && clean.len() > h.time.end + 8)
            }
        })
        .count();
    let least = if named { 5 } else { 2 };
    good > 0 && good * least >= lines.len()
}

/// A line as text without colour codes, cut when it is very long.
fn clean(line: &[u8]) -> String {
    let line = &line[..line.len().min(ON_ROW * 8)];
    let line = String::from_utf8_lossy(line.trim_ascii_end());
    if line.contains('\u{1b}') { plain(&line).0 } else { line.into_owned() }
}

/// An entry. Places are in bytes of the log.
#[derive(Clone, Copy, Debug)]
struct Entry {
    at: Option<i64>,
    start: u32,
    /// Where its first line ends, and where all of it does.
    line: u32,
    end: u32,
    number: u32,
    level: Level,
}

struct Log {
    doc: Arc<Doc>,
    /// The text, when it isn't the document's own bytes.
    own: Option<Vec<u8>>,
    /// Bytes of a large log that are left out before what is shown.
    skipped: usize,
    entries: Vec<Entry>,
    counts: [usize; 6],
    lines: usize,
    chart: Option<Chart>,
}

struct Chart {
    from: i64,
    to: i64,
    /// Errors, warnings and the rest.
    bars: Vec<[u32; 3]>,
    most: u32,
}

impl Chart {
    fn new(entries: &[Entry]) -> Option<Chart> {
        let times = || entries.iter().filter_map(|e| e.at);
        let (from, to) = (times().min()?, times().max()?);
        if from == to {
            return None;
        }
        let mut bars = vec![[0; 3]; BARS];
        for e in entries {
            let Some(at) = e.at else { continue };
            let i = ((at - from) as i128 * BARS as i128 / (to - from + 1) as i128) as usize;
            bars[i][match e.level {
                Level::Error => 0,
                Level::Warn => 1,
                _ => 2,
            }] += 1;
        }
        let most = bars.iter().map(|b| b.iter().sum()).max()?;
        Some(Chart { from, to, bars, most })
    }

    /// The time where a bar starts.
    fn start(&self, i: usize) -> i64 {
        self.from + ((self.to - self.from + 1) as i128 * i as i128 / BARS as i128) as i64
    }

    /// How far along the chart a time is, from 0 to 1.
    fn place(&self, at: i64) -> f32 {
        ((at - self.from) as f64 / (self.to - self.from + 1) as f64).clamp(0.0, 1.0) as f32
    }

    fn label(&self, at: i64) -> String {
        stamp(at, self.to - self.from)
    }
}

/// A time as text, as exact as a chart over `span` needs it.
fn stamp(ms: i64, span: i64) -> String {
    const DAY: i64 = 86_400_000;
    let (y, m, d) = parse::date(ms.div_euclid(DAY));
    let s = ms.rem_euclid(DAY) / 1000;
    let clock =
        if span < 600_000 { format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{:02}:{:02}", s / 3600, s / 60 % 60) };
    let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][(m - 1) as usize];
    match y {
        // Times without a date start at 1970, and dates without a year are in 2000.
        1970 => clock,
        2000 | 2001 => format!("{month} {d} {clock}"),
        _ if span < DAY => clock,
        _ => format!("{month} {d} {clock}"),
    }
}

impl Log {
    fn new(doc: Arc<Doc>) -> Result<Log, String> {
        let own = match doc.text()? {
            Cow::Borrowed(_) => None,
            Cow::Owned(v) => Some(v),
        };
        let mut log = Log { doc, own, skipped: 0, entries: Vec::new(), counts: [0; 6], lines: 0, chart: None };
        let all = log.own.as_deref().unwrap_or(log.doc.file());
        if all.len() > MOST {
            let from = all.len() - MOST;
            log.skipped = from + all[from..].iter().position(|b| *b == b'\n').map_or(0, |i| i + 1);
        }
        let all = &all[log.skipped..];
        let timed = {
            let some = || all.split(|b| *b == b'\n').filter(|l| !l.trim_ascii().is_empty()).take(200);
            some().filter(|l| head(clean(l).as_bytes()).at.is_some()).count() * 5 > some().count()
        };
        let mut entries: Vec<Entry> = Vec::new();
        let (mut last, mut carry) = (None::<i64>, 0);
        let mut number = 0;
        let mut from = 0;
        while from < all.len() && entries.len() < MOST_ENTRIES {
            let end = all[from..].iter().position(|b| *b == b'\n').map_or(all.len(), |i| from + i);
            let line = &all[from..end];
            number += 1;
            let owned;
            let seen = if line.contains(&0x1b) {
                owned = clean(line);
                owned.as_bytes()
            } else {
                &line[..line.len().min(MOST_HEAD)]
            };
            let h = if seen.first() == Some(&b'{') { head(line) } else { head(seen) };
            if starts(seen, &h, timed) || entries.is_empty() {
                let mut at = h.at;
                if let (Some(t), Some(before)) = (at, last) {
                    // A log without dates goes past midnight, and one without years past New Year.
                    let round = if (0..86_400_000).contains(&t) {
                        86_400_000
                    } else if (946_684_800_000..978_307_200_000).contains(&t) {
                        366 * 86_400_000
                    } else {
                        0
                    };
                    if round > 0 && t + carry < before - round / 2 {
                        carry += round;
                    }
                    at = Some(t + if round > 0 { carry } else { 0 });
                }
                last = at.or(last);
                entries.push(Entry { at, start: from as u32, line: end as u32, end: end as u32, number, level: h.level });
            } else if let Some(e) = entries.last_mut().filter(|_| !line.trim_ascii().is_empty()) {
                e.end = end as u32;
            }
            from = end + 1;
        }
        for e in &entries {
            log.counts[e.level as usize] += 1;
        }
        log.lines = number as usize;
        log.chart = Chart::new(&entries);
        log.entries = entries;
        Ok(log)
    }

    fn all(&self) -> &[u8] {
        &self.own.as_deref().unwrap_or(self.doc.file())[self.skipped..]
    }

    fn part(&self, from: u32, to: u32) -> &[u8] {
        &self.all()[from as usize..to as usize]
    }
}

/// The level and the time are in the first bytes of a line.
const MOST_HEAD: usize = 1000;

/// Whether a line is the first one of an entry.
fn starts(line: &[u8], h: &Head, timed: bool) -> bool {
    let Some(first) = line.first() else { return false };
    if timed {
        return h.at.is_some() && h.time.start < 80 || (*first == b'{' && line.len() > 2) || (h.level > Level::None && h.word.start < 2);
    }
    let inside = first.is_ascii_whitespace() || matches!(first, b'}' | b')' | b']') || line.starts_with(b"at ") || line.starts_with(b"Caused by");
    !inside
}

pub fn prepare(source: Source) -> Result<Make, String> {
    let log = Log::new(source.doc)?;
    Ok(Box::new(move |waker| Box::new(Logs::new(log, waker))))
}

struct Found {
    ticket: u64,
    rows: Vec<u32>,
}

struct Logs {
    log: Arc<Log>,
    /// The entries listed, or all of them.
    rows: Option<Rc<Vec<u32>>>,
    version: u64,
    /// The levels to list. None of them stands for all.
    only: [bool; 6],
    needle: String,
    open: BTreeSet<u32>,
    /// The entry last clicked or gone to.
    picked: Option<u32>,
    /// The number of a request to scroll to `picked`.
    go: Option<u64>,
    /// Stay at the end when more is written.
    follow: bool,
    /// Characters in the column of times.
    widest: usize,
    latest: Arc<AtomicU64>,
    waiting: bool,
    /// How wide the rows are, and what a message has of that, with its font.
    wide: f32,
    room: Cell<(f32, Option<TextStyle>)>,
    /// The rows in view.
    seen: Range<usize>,
    send: Sender<Found>,
    receive: Receiver<Found>,
    waker: Waker,
}

/// What a row says.
#[derive(Default, Debug)]
struct Said {
    time: String,
    message: String,
    colours: Vec<(Range<usize>, Role)>,
    fields: Vec<(String, String)>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Role {
    Key,
    Text,
    Faint,
    /// A colour of the terminal, 1 to 7.
    Code(u8),
}

/// A text of JSON without its escapes.
fn unescaped(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => {}
            Some('u') => {
                let mut unit = || u16::from_str_radix(&chars.by_ref().take(4).collect::<String>(), 16).unwrap_or(0xfffd);
                let first = unit();
                let pair = if (0xd800..0xdc00).contains(&first) && chars.as_str().starts_with("\\u") {
                    chars.next();
                    chars.next();
                    let second = u16::from_str_radix(&chars.by_ref().take(4).collect::<String>(), 16).unwrap_or(0xfffd);
                    vec![first, second]
                } else {
                    vec![first]
                };
                out.push_str(&String::from_utf16_lossy(&pair));
            }
            Some(other) => out.push(other),
            None => break,
        }
    }
    out
}

/// What can stand between a time or a level and the words before and after it.
fn is_after(c: char) -> bool {
    c.is_whitespace() || "-|:])>,".contains(c)
}

fn is_before(c: char) -> bool {
    c.is_whitespace() || "-|[(<,".contains(c)
}

/// `part` with the key and the quotes that go with it, as in `level="warn"`.
fn widened(s: &str, part: Range<usize>) -> Range<usize> {
    let before = s[..part.start].trim_end_matches('"');
    if !before.ends_with('=') || part.is_empty() {
        return part;
    }
    let start = before.rfind(char::is_whitespace).map_or(0, |i| i + 1);
    let end = part.end + usize::from(s[part.end..].starts_with('"'));
    start..end
}

/// The keys of `key=value` and the texts in quotes.
fn colour(s: &str) -> Vec<(Range<usize>, Role)> {
    let mut out: Vec<(Range<usize>, Role)> = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && out.len() < 200 {
        match b[i] {
            b'"' => {
                let end = b[i + 1..].iter().position(|c| *c == b'"').map(|n| i + n + 2);
                let Some(end) = end else { break };
                out.push((i..end, Role::Text));
                i = end;
            }
            b'=' if i > 0 && b.get(i + 1).is_some_and(|c| !c.is_ascii_whitespace() && *c != b'=') => {
                let start = b[..i].iter().rposition(|c| !(c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.'))).map_or(0, |n| n + 1);
                let start = start.max(out.last().map_or(0, |o| o.0.end));
                if start < i {
                    out.push((start..i + 1, Role::Key));
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    out
}

/// What the first line of an entry says, apart from its level.
fn said(line: &[u8], most: usize) -> Said {
    let whole = if line.len() > most * 4 { &line[..most * 4] } else { line };
    if line.first() == Some(&b'{')
        && let Some(fields) = json(line)
    {
        return json_said(line, &fields, most);
    }
    let lossy = String::from_utf8_lossy(whole);
    let (s, codes) = plain(lossy.trim_end());
    let h = head(s.as_bytes());
    // A line can be cut inside a letter, which then takes more room than it did.
    let safe = |r: Range<usize>| if s.is_char_boundary(r.start) && s.is_char_boundary(r.end) { r } else { 0..0 };
    let (time, mut word) = (safe(h.time), safe(h.word));
    let near = word.start <= time.end + 60 && !s[..word.start].contains('"');
    if !near {
        word = 0..0;
    }
    let mut cuts = [widened(&s, time.clone()), widened(&s, word)];
    cuts.sort_by_key(|c| c.start);
    let mut message = String::new();
    let mut from = 0;
    let mut moved: Vec<(usize, usize, usize)> = Vec::new();
    let ends = cuts.iter().map(|c| (c.start, c.end)).chain([(s.len(), s.len())]);
    for (i, (to, next)) in ends.enumerate() {
        if from < to {
            let mut a = from;
            let mut b = to;
            // The marks around what was taken out go with it.
            if i > 0 && from > 0 {
                a += s[a..b].find(|c| !is_after(c)).unwrap_or(b - a);
            }
            if i < 2 {
                b = a + s[a..b].trim_end_matches(is_before).len();
            }
            if a < b {
                if !message.is_empty() {
                    message.push(' ');
                }
                moved.push((a, b, message.len()));
                message.push_str(&s[a..b]);
            }
        }
        from = from.max(next);
    }
    let colours = if codes.is_empty() {
        colour(&message)
    } else {
        let place = |r: &Range<usize>, c: u8| {
            moved
                .iter()
                .filter(|&&(a, b, _to)| r.start.max(a) < r.end.min(b))
                .map(|&(a, b, to)| (r.start.max(a) - a + to..r.end.min(b) - a + to, Role::Code(c)))
                .collect::<Vec<_>>()
        };
        let mut all: Vec<_> = codes.iter().flat_map(|(r, c)| place(r, *c)).collect();
        all.sort_by_key(|(r, _)| r.start);
        all
    };
    let mut out = Said { time: s[time].to_owned(), message, colours, fields: Vec::new() };
    out.cut(most);
    out
}

fn json_said(line: &[u8], fields: &[Field], most: usize) -> Said {
    let h = head(line);
    let value = |f: &Field| {
        let raw = String::from_utf8_lossy(&line[f.value.clone()]);
        if f.text { unescaped(&raw) } else { raw.into_owned() }
    };
    let raw = String::from_utf8_lossy(&line[h.time.clone()]).into_owned();
    let time = match h.at {
        // A number says little to a person.
        Some(at) if raw.bytes().all(|b| b.is_ascii_digit() || b == b'.') => {
            let (y, m, d) = parse::date(at.div_euclid(86_400_000));
            let ms = at.rem_euclid(86_400_000);
            format!("{y}-{m:02}-{d:02} {:02}:{:02}:{:02}.{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
        }
        _ => raw,
    };
    let main = named(line, fields, &parse::MESSAGE);
    let mut out = Said { time, message: main.map(value).unwrap_or_default().replace('\n', " ⏎ "), ..Said::default() };
    for f in fields {
        let (key, v) = (String::from_utf8_lossy(&line[f.key.clone()]).into_owned(), value(f));
        if f.value != h.time && f.value != h.word && main != Some(f) && out.message.len() < most {
            if !out.message.is_empty() {
                out.message.push_str("  ");
            }
            let from = out.message.len();
            out.message += &format!("{key}=");
            out.colours.push((from..out.message.len(), Role::Key));
            let from = out.message.len();
            out.message.extend(v.chars().take(120).map(|c| if c == '\n' { '⏎' } else { c }));
            out.colours.push((from..out.message.len(), Role::Faint));
        }
        out.fields.push((key, v));
    }
    out.cut(most);
    out
}

impl Said {
    fn cut(&mut self, most: usize) {
        let Some((end, _)) = self.message.char_indices().nth(most) else { return };
        self.message.truncate(end);
        self.message.push('…');
        self.colours.retain_mut(|(r, _)| {
            r.end = r.end.min(end);
            r.start < r.end
        });
    }
}

/// Where `low` is in `hay`, in any case. `low` is in lower case.
fn finds(hay: &[u8], low: &str) -> bool {
    let n = low.as_bytes();
    let Some(&first) = n.first() else { return true };
    if !low.is_ascii() {
        return String::from_utf8_lossy(hay).to_lowercase().contains(low);
    }
    let last = hay.len().checked_sub(n.len());
    last.is_some_and(|last| (0..=last).any(|i| hay[i].to_ascii_lowercase() == first && hay[i..i + n.len()].eq_ignore_ascii_case(n)))
}

/// The entries that have `low` in them and one of the levels. `None` when a newer search has started.
fn filter(log: &Log, low: &str, only: [bool; 6], ticket: u64, latest: &AtomicU64) -> Option<Vec<u32>> {
    let any = !only.contains(&true);
    let mut out = Vec::new();
    for (i, e) in log.entries.iter().enumerate() {
        if i % 65_536 == 0 && latest.load(Memory::Relaxed) != ticket {
            return None;
        }
        if (any || only[e.level as usize]) && finds(log.part(e.start, e.end), low) {
            out.push(i as u32);
        }
    }
    Some(out)
}

impl Logs {
    fn new(log: Log, waker: Waker) -> Logs {
        let (send, receive) = channel();
        let widest = |e: &Entry| said(log.part(e.start, e.line), 200).time.chars().count();
        let ends = log.entries.iter().take(100).chain(log.entries.iter().rev().take(100));
        let widest = ends.map(widest).max().unwrap_or(0).min(34);
        Logs {
            log: Arc::new(log),
            rows: None,
            version: next_version(),
            only: [false; 6],
            needle: String::new(),
            open: BTreeSet::new(),
            picked: None,
            go: None,
            follow: false,
            widest,
            latest: Arc::default(),
            waiting: false,
            wide: 0.0,
            room: Cell::default(),
            seen: 0..0,
            send,
            receive,
            waker,
        }
    }

    fn len(&self) -> usize {
        self.rows.as_ref().map_or(self.log.entries.len(), |r| r.len())
    }

    /// The entry on a row.
    fn entry(&self, i: usize) -> Option<u32> {
        match &self.rows {
            Some(r) => r.get(i).copied(),
            None => (i < self.log.entries.len()).then_some(i as u32),
        }
    }

    /// The row of an entry, or where it would be.
    fn row_of(&self, entry: u32) -> usize {
        self.rows.as_ref().map_or(entry as usize, |r| r.partition_point(|&e| e < entry))
    }

    fn filtered(&self) -> bool {
        !self.needle.is_empty() || self.only.contains(&true)
    }

    fn refilter(&mut self) {
        let ticket = next_version();
        self.latest.store(ticket, Memory::Relaxed);
        self.waiting = false;
        if !self.filtered() {
            self.show(None);
        } else if self.needle.is_empty() {
            let rows = filter(&self.log, "", self.only, ticket, &self.latest);
            self.show(rows);
        } else {
            self.waiting = true;
            let (log, low, only, latest) = (self.log.clone(), self.needle.clone(), self.only, self.latest.clone());
            let (send, waker) = (self.send.clone(), self.waker.clone());
            thread::spawn(move || {
                if let Some(rows) = filter(&log, &low, only, ticket, &latest) {
                    let _ = send.send(Found { ticket, rows });
                    waker();
                }
            });
        }
    }

    fn show(&mut self, rows: Option<Vec<u32>>) {
        self.rows = rows.map(Rc::new);
        self.version = next_version();
        // The entry that was looked at stays in view when others come back around it.
        self.go = self.picked.filter(|_| !self.follow).map(|_| next_version());
    }

    fn toggle_level(&mut self, level: Level) {
        self.only[level as usize] ^= true;
        self.refilter();
    }

    fn toggle(&mut self, entry: u32) {
        self.picked = Some(entry);
        if !self.open.remove(&entry) && self.has_more(entry) {
            self.open.insert(entry);
        }
        self.version = next_version();
    }

    /// Whether an entry says more than its row: other lines, fields of JSON, or words that there is no room for.
    fn has_more(&self, entry: u32) -> bool {
        let Some(e) = self.log.entries.get(entry as usize) else { return false };
        if e.end > e.line {
            return true;
        }
        let line = self.log.part(e.start, e.line);
        let said = said(line, ON_ROW);
        let main = json(line).filter(|_| !said.fields.is_empty()).map_or(0, |fields| {
            let h = head(line);
            let main = named(line, &fields, &parse::MESSAGE);
            fields.iter().filter(|f| f.value == h.time || f.value == h.word || main == Some(*f)).count()
        });
        if said.fields.len() > main || said.message.ends_with('…') {
            return true;
        }
        let (room, font) = self.room.get();
        font.is_some_and(|font| measure(&said.message, &[], font, None).0 > room)
    }

    /// Only entries with more lines than their row, or a large log would take long to lay out.
    fn open_all(&mut self, on: bool) {
        let more = |i: &u32| self.log.entries[*i as usize].end > self.log.entries[*i as usize].line;
        self.open = if on { (0..self.len()).filter_map(|i| self.entry(i)).filter(more).take(20_000).collect() } else { BTreeSet::new() };
        self.version = next_version();
    }

    fn jump(&mut self, row: usize) {
        self.follow = false;
        self.picked = self.entry(row.min(self.len().saturating_sub(1)));
        self.go = Some(next_version());
    }

    /// Goes to the next error among the listed entries, or the one before.
    fn next_error(&mut self, back: bool) -> bool {
        let bad = |&i: &usize| self.entry(i).is_some_and(|e| self.log.entries[e as usize].level == Level::Error);
        let here = self.picked.map(|p| self.row_of(p));
        let n = self.len();
        let to = match (here, back) {
            (None, false) => (0..n).find(bad),
            (None, true) => (0..n).rev().find(bad),
            (Some(h), false) => (h + 1..n).chain(0..h + 1).find(bad),
            (Some(h), true) => (0..h).rev().chain((h..n).rev()).find(bad),
        };
        if let Some(i) = to {
            self.jump(i);
        }
        to.is_some()
    }

    fn next_found(&self) -> Option<Found> {
        // Headless frames don't take real time.
        if cfg!(feature = "tooling") && self.waiting {
            return self.receive.recv_timeout(Duration::from_secs(20)).ok();
        }
        self.receive.try_recv().ok()
    }
}

fn on(s: &mut State, id: PaneId, f: impl FnOnce(&mut Logs)) {
    if let Some(l) = s.body_mut::<Logs>(id) {
        f(l);
    }
}

/// What all rows share.
#[derive(Clone)]
struct Look {
    kit: Kit,
    key: Color,
    text: Color,
    gutter: f32,
    time: f32,
}

fn level_ink(level: Level, k: &Kit) -> Color {
    match level {
        Level::Error => theme::hues(k).red,
        Level::Warn => theme::hues(k).amber,
        Level::Info => theme::hues(k).blue,
        _ => k.c.text_muted,
    }
}

impl Logs {
    fn row(&self, id: PaneId, i: usize, look: &Look) -> El {
        let Some((n, e)) = self.entry(i).and_then(|n| Some((n, *self.log.entries.get(n as usize)?))) else { return el() };
        let k = &look.kit;
        let line = self.log.part(e.start, e.line);
        let open = self.open.contains(&n);
        let said = said(line, if open { OPEN } else { ON_ROW });
        let ink = level_ink(e.level, k);
        let loud = matches!(e.level, Level::Error | Level::Warn);
        let links = links::find(&said.message);
        let free = |r: &Range<usize>| links.iter().all(|(l, _)| r.end <= l.start || r.start >= l.end);
        let mut spans: Vec<ColorSpan> = links.iter().map(|(r, _)| ColorSpan::new(r.start as u32, r.end as u32, k.c.text_accent)).collect();
        spans.extend(said.colours.iter().filter(|(r, _)| free(r)).map(|(r, role)| {
            let c = match role {
                Role::Key => look.key,
                Role::Text => look.text,
                Role::Faint => k.c.text_muted,
                Role::Code(c) => theme::hues(k).terminal(*c),
            };
            ColorSpan::new(r.start as u32, r.end as u32, c)
        }));
        spans.sort_by_key(|s| s.start);
        let spans: Rc<[ColorSpan]> = spans.into();
        let mut words = text(said.message.as_str()).key("message").font(k.ty.mono).color(k.c.text_base).color_spans_shared(spans);
        words = words.selectable(true).selection_color(selection()).grow(1.0).min_w(0.0);
        words = if open { words.wrap_anywhere() } else { words.truncate() };
        words = links::with(words, links, id, k.c.text_accent);
        words = self.marked(words, &said.message, k);
        let name = LEVELS.iter().find(|l| l.0 == e.level).map_or("", |l| l.2);
        let more = self.log.part(e.line, e.end).iter().filter(|b| **b == b'\n').count();
        let mut top = row().key("top").w_full().min_h(ROW).pl(8.0).pr(12.0).gap(10.0).items_start().py(2.0);
        top = top.child(
            text(thousands(e.number as usize)).font(k.ty.mono).color(k.c.text_faint).align(Align::End).w(look.gutter).shrink_by(0.0).unselectable(),
        );
        if self.widest > 0 {
            let time = text(said.time.as_str()).key("time").font(k.ty.mono).color(k.c.text_muted).w(look.time).shrink_by(0.0).truncate();
            top = top.child(time.selectable(true).selection_color(selection()));
        }
        top = top.child(text(name).key("level").font(k.ty.mono).color(ink).w(40.0).shrink_by(0.0).unselectable()).child(words);
        if more > 0 && !open {
            top = top.child(
                row()
                    .key("more")
                    .h(18.0)
                    .px(6.0)
                    .shrink_by(0.0)
                    .center_y()
                    .radius(4.0)
                    .fill(k.c.surface_raised)
                    .child(text(format!("+{}", count(more, "line"))).font(k.ty.text_xsmall).color(k.c.text_muted))
                    .unselectable(),
            );
        }
        let mut out = col().w_full().hover_fill(k.c.surface_hover);
        if loud {
            out = out.fill(ink.alpha(if k.dark { 0.10 } else { 0.07 }));
            out = out.child(el().key("edge").pin(Some(0.0), Some(0.0), None, Some(0.0)).w(3.0).fill(ink).a11y_hidden());
        }
        if self.picked == Some(n) {
            out = out.fill(k.alpha(k.c.text_accent, 0.14));
        }
        out = out.child(top);
        if open && (more > 0 || !said.fields.is_empty()) {
            out = out.child(self.rest(&e, &said, look));
        }
        out = if open || self.has_more(n) { out.role("button").expanded(open) } else { out.role("row") };
        out.focusable(false).on_press(move |s: &mut State| on(s, id, |l| l.toggle(n)))
    }

    /// The other lines of an open entry, and its fields one under the other.
    fn rest(&self, e: &Entry, said: &Said, look: &Look) -> El {
        let k = &look.kit;
        let left = 8.0 + look.gutter + 10.0;
        let mut out = col().key("rest").w_full().pl(left).pr(12.0).pb(8.0).pt(2.0).gap(3.0);
        for (i, (key, value)) in said.fields.iter().enumerate().take(200) {
            let value: String = value.chars().take(OPEN).collect();
            out = out.child(
                row()
                    .key(format!("field-{i}"))
                    .w_full()
                    .gap(10.0)
                    .items_start()
                    .child(text(key.as_str()).font(k.ty.mono).color(look.key).w(150.0).shrink_by(0.0).truncate().unselectable())
                    .child(
                        text(value)
                            .font(k.ty.mono)
                            .color(k.c.text_base)
                            .selectable(true)
                            .selection_color(selection())
                            .wrap_anywhere()
                            .grow(1.0)
                            .min_w(0.0),
                    ),
            );
        }
        let more = self.log.part(e.line, e.end);
        if !more.is_empty() {
            let cut = &more[1..more.len().min(OPEN)];
            let (mut lines, _) = plain(&String::from_utf8_lossy(cut));
            if more.len() > OPEN {
                lines.push_str("\n…");
            }
            out = out.child(
                text(lines).key("lines").font(k.ty.mono).color(k.c.text_muted).selectable(true).selection_color(selection()).wrap_anywhere().w_full(),
            );
        }
        out
    }

    fn marked(&self, words: El, message: &str, k: &Kit) -> El {
        if self.needle.is_empty() {
            return words;
        }
        let low = message.to_lowercase();
        // The places are right only where lower case is as long.
        if low.len() != message.len() {
            return words;
        }
        let found = low.match_indices(&self.needle).take(100).map(|(i, m)| i..i + m.len());
        words.text_highlights(
            found.filter(|r| message.is_char_boundary(r.start) && message.is_char_boundary(r.end)).map(|r| k.find_highlight(r, false)),
        )
    }

    fn levels(&self, id: PaneId, k: &Kit) -> El {
        let mut out = row().key("levels").w_full().px(12.0).pb(8.0).gap(6.0).center_y().fill(k.c.page);
        let some = self.log.counts.iter().filter(|c| **c > 0).count();
        for (level, name, _) in LEVELS {
            let n = self.log.counts[level as usize];
            if n == 0 || some < 2 {
                continue;
            }
            let on_now = self.only[level as usize];
            let dot = el().size(8.0, 8.0).radius(4.0).fill(level_ink(level, k)).a11y_hidden();
            let help = if on_now { format!("Stop showing only {}", name.to_lowercase()) } else { format!("Show only {}", name.to_lowercase()) };
            out = out.child(
                Button::new(format!("{name} {}", thousands(n)))
                    .variant(if on_now { ButtonVariant::Neutral } else { ButtonVariant::Ghost })
                    .leading(dot)
                    .pressed(on_now)
                    .help(help)
                    .on_press(move |s: &mut State| on(s, id, |l| l.toggle_level(level)))
                    .build(k)
                    .key(format!("level-{name}")),
            );
        }
        out = out.child(el().grow(1.0));
        let follow = self.follow;
        out.child(
            Button::new("Follow")
                .icon(&END)
                .variant(if follow { ButtonVariant::Neutral } else { ButtonVariant::Ghost })
                .pressed(follow)
                .help(if follow { "Stop following new entries" } else { "Go to the end and follow new entries" })
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    on(s, id, |l| l.follow = !follow);
                    if !follow {
                        tx.scroll_to_bottom_instant(format!("log-{id}"));
                    }
                })
                .build(k)
                .key("follow"),
        )
    }

    /// The time of an entry, or of the last one before it that has one.
    fn time_at(&self, entry: u32) -> Option<i64> {
        self.log.entries.get(..=entry as usize)?.iter().rev().take(1000).find_map(|e| e.at)
    }

    /// From when to when the rows in view are.
    fn in_view(&self) -> Option<(i64, i64)> {
        let mut times = self.seen.clone().filter_map(|i| self.entry(i).and_then(|e| self.time_at(e)));
        let first = times.next()?;
        // Not every log is in order.
        Some(times.fold((first, first), |(a, b), at| (a.min(at), b.max(at))))
    }

    /// The range in view, which goes behind the bars, and the picked entry, which goes over them.
    fn marks(&self, c: &Chart, k: &Kit) -> (Option<El>, Option<El>) {
        // The chart is as wide as the rows, without the space at its sides.
        let wide = self.wide - 24.0;
        if wide <= 0.0 {
            return (None, None);
        }
        let band = self.in_view().map(|(from, to)| {
            const LEAST: f32 = 6.0;
            let (a, b) = (c.place(from) * wide, c.place(to) * wide);
            let long = (b - a).max(LEAST);
            let at = ((a + b - long) / 2.0).clamp(0.0, wide - long);
            // Bars can hide all of it, so it goes on below them.
            let strip = el().absolute(0.0, CHART + STRIP - 3.0).size(long, 3.0).radius(1.5).fill(k.c.text_accent.alpha(0.75));
            let band = el().key("in-view").absolute(at, 0.0).size(long, CHART + STRIP).radius(3.0).fill(k.c.text_base.alpha(0.10));
            band.child(strip).inert().a11y_hidden()
        });
        let line = self.picked.and_then(|e| self.time_at(e)).map(|at| {
            let at = (c.place(at) * wide - 1.0).clamp(0.0, wide - 2.0);
            el().key("picked").absolute(at, 0.0).size(2.0, CHART).radius(1.0).fill(k.c.text_accent).inert().a11y_hidden()
        });
        (band, line)
    }

    fn chart(&self, id: PaneId, c: &Chart, k: &Kit) -> El {
        let mut bars = row().key("bars").w_full().h(CHART).gap(1.0).items_end();
        let colours = [level_ink(Level::Error, k), level_ink(Level::Warn, k), k.c.text_muted.alpha(0.45)];
        for (i, b) in c.bars.iter().enumerate() {
            let sum: u32 = b.iter().sum();
            let mut bar = col().key(format!("bar-{i}")).grow(1.0).flex_basis(0.0).h_full().justify_end();
            // Few errors among many entries would be too thin to see.
            let high = |n: u32| if n == 0 { 0.0 } else { (n as f32 / c.most as f32 * CHART).max(2.0) };
            for (n, colour) in [(b[2], colours[2]), (b[1], colours[1]), (b[0], colours[0])] {
                if n > 0 {
                    bar = bar.child(el().w_full().h(high(n)).fill(colour).shrink());
                }
            }
            if sum > 0 {
                let (from, to) = (c.start(i), c.start(i + 1));
                let mut help = format!(
                    "{} to {}: {}",
                    c.label(from),
                    c.label(to),
                    if sum == 1 { "1 entry".into() } else { format!("{} entries", thousands(sum as usize)) }
                );
                if b[0] > 0 {
                    help += &format!(", {}", count(b[0] as usize, "error"));
                }
                bar = bar.hover_fill(k.c.surface_hover).help(help).focusable(false).on_press(move |s: &mut State| {
                    on(s, id, |l| {
                        let first = (0..l.len()).find(|&r| l.entry(r).and_then(|e| l.log.entries[e as usize].at).is_some_and(|at| at >= from));
                        if let Some(r) = first {
                            l.jump(r);
                        }
                    });
                });
            }
            bars = bars.child(bar);
        }
        let (band, line) = self.marks(c, k);
        let label = |at: i64| text(c.label(at)).font(k.ty.text_xsmall).color(k.c.text_muted);
        col()
            .key("chart")
            .label("Entries over time")
            .w_full()
            .px(12.0)
            .pb(6.0)
            .gap(2.0)
            .fill(k.c.page)
            .child(el().key("marked-bars").w_full().h(CHART + STRIP).children(band).child(bars).children(line))
            .child(row().w_full().child(label(c.from)).child(el().grow(1.0)).child(label(c.to)))
    }

    /// What copying over several rows gives: their lines as they are in the file.
    fn copier(&self) -> impl Fn(&rune::VirtualDocumentCopyRange) -> Option<String> + 'static {
        let (log, rows) = (self.log.clone(), self.rows.clone());
        move |range| {
            let (a, b) = (range.start().row_index(), range.end().row_index());
            if a == b {
                return None;
            }
            let entry = |i: usize| rows.as_ref().map_or(Some(i), |r| r.get(i).map(|e| *e as usize)).and_then(|i| log.entries.get(i));
            let lines = (a..=b).filter_map(entry).map(|e| plain(&String::from_utf8_lossy(log.part(e.start, e.end))).0);
            Some(lines.collect::<Vec<_>>().join("\n"))
        }
    }
}

impl Body for Logs {
    fn view(&self, _: &State, pane: &Pane, k: &Kit) -> El {
        let id = pane.id;
        let mut out = col().key("log").w_full().grow(1.0).min_h(0.0).fill(k.c.bg_base).child(self.levels(id, k));
        if let Some(c) = &self.log.chart {
            out = out.child(self.chart(id, c, k));
        }
        if self.log.skipped > 0 {
            out = out.child(notice("This log is very large, so only the last 1 GB is shown. The Plain text viewer shows the whole file.", k));
        } else if self.log.entries.len() == MOST_ENTRIES {
            out = out.child(notice("This log has too many entries, so its end is not shown. The Plain text viewer shows the whole file.", k));
        }
        if self.len() == 0 {
            return out.child(message(if self.filtered() { "No entries match." } else { "This log is empty." }, k));
        }
        let t = theme::syntax(k);
        let look = Look {
            kit: k.clone(),
            key: t.color(Syntax::Property),
            text: t.color(Syntax::String),
            gutter: thousands(self.log.lines).len().max(2) as f32 * 7.3,
            time: self.widest as f32 * 7.3 + 8.0,
        };
        // What is left for the message on a row, after the spaces, the number, the time and the level.
        let time = if self.widest > 0 { look.time + 10.0 } else { 0.0 };
        self.room.set((self.wide - 20.0 - look.gutter - 10.0 - time - 50.0, (self.wide > 0.0).then_some(k.ty.mono)));
        let list = col()
            .key("rows")
            .w_full()
            .py(4.0)
            .on_layout(move |s: &mut State, r| {
                on(s, id, |l| {
                    if l.wide != r[2] {
                        (l.wide, l.version) = (r[2], next_version());
                    }
                })
            })
            .selection_group(true)
            .virtual_rows(
                self.len(),
                ROW,
                move |s: &State, i| Cow::Owned(s.body::<Logs>(id).and_then(|l| l.entry(i)).map_or(String::new(), |e| format!("entry-{e}"))),
                move |s: &State, i| s.body::<Logs>(id).map_or_else(el, |l| l.row(id, i, &look)),
            )
            .virtual_rows_version(self.version)
            .on_visible_rows(move |s: &mut State, rows| {
                let mut new = false;
                on(s, id, |l| {
                    new = l.seen != rows;
                    l.seen = rows;
                });
                new
            })
            .virtual_document_copy(self.version, self.copier());
        out = out.child(
            col()
                .key(format!("log-{id}"))
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scrolls_from(ScrollSpec { stick_bottom: self.follow })
                .on_scroll_offset_state(move |s: &mut State, at, _| {
                    // Scrolling away from the end stops following it, and coming back starts again.
                    on(s, id, |l| l.follow = at.max[1] > 0.0 && at.offset[1] > 0.0 && at.offset[1] >= at.max[1] - 2.0);
                })
                .child(list),
        );
        if let Some((go, entry)) = self.go.zip(self.picked) {
            let at = self.entry(self.row_of(entry).min(self.len() - 1)).unwrap_or(entry);
            // Only handlers can scroll, and this one runs as soon as it is drawn.
            out = out.child(el().key(format!("go-{go}")).size(0.0, 0.0).on_mount(move |s: &mut State, tx: &mut Tx| {
                tx.scroll_center_unless_visible_in_instant(format!("log-{id}"), format!("entry-{at}"));
                on(s, id, |l| l.go = None);
            }));
        }
        out
    }

    fn summary(&self) -> String {
        if self.waiting {
            return "Searching…".into();
        }
        let entries = |n: usize| if n == 1 { "1 entry".into() } else { format!("{} entries", thousands(n)) };
        let all = self.log.entries.len();
        if self.filtered() { format!("{} of {}", thousands(self.len()), entries(all)) } else { entries(all) }
    }

    fn tools(&self, pane: &Pane, width: f32, k: &Kit) -> Vec<El> {
        let id = pane.id;
        let mut out = Vec::new();
        if self.log.counts[Level::Error as usize] > 0 && width > 560.0 {
            let button = |glyph, help: &str, keys: &str, back: bool| {
                IconButton::new(glyph).help(help).shortcut(keys).on_press(move |s: &mut State| on(s, id, |l| _ = l.next_error(back))).build(k)
            };
            out.push(
                row()
                    .key("errors")
                    .gap(2.0)
                    .child(button(k.glyph.chevron_up, "Previous error", "⇧E", true).key("error-back"))
                    .child(button(k.glyph.chevron_down, "Next error", "E", false).key("error-next")),
            );
        }
        if width > 460.0 && self.log.entries.iter().take(100_000).any(|e| e.end > e.line) {
            out.push(fold_buttons(k, move |s, open| on(s, id, |l| l.open_all(open))));
        }
        out
    }

    fn search_hint(&self) -> Option<&'static str> {
        Some("Filter entries")
    }

    fn search(&mut self, needle: &str) {
        self.needle = needle.trim().to_lowercase();
        self.refilter();
    }

    fn on_key(&mut self, ev: &KeyEvent, _: &mut Tx) -> bool {
        let here = self.picked.map(|p| self.row_of(p));
        match &ev.key {
            Key::Text(t) if t == "e" => return self.next_error(false),
            Key::Text(t) if t == "E" => return self.next_error(true),
            Key::Down => self.jump(here.map_or(0, |h| h + 1)),
            Key::Up => self.jump(here.map_or(0, |h| h.saturating_sub(1))),
            Key::Home => self.jump(0),
            Key::End => self.jump(usize::MAX),
            Key::Enter | Key::Right | Key::Left if self.picked.is_some() => {
                let p = self.picked.unwrap_or(0);
                if ev.key == Key::Enter || self.open.contains(&p) == (ev.key == Key::Left) {
                    self.toggle(p);
                }
            }
            Key::Escape if self.picked.is_some() => self.picked = None,
            _ => return false,
        }
        true
    }

    fn go_to(&mut self, to: &Seek) {
        let Some(line) = to.line() else { return };
        // Of the lines of an entry only the first has a number, and that counts from 1.
        self.picked = self.log.entries.partition_point(|e| e.number <= line + 1).checked_sub(1).map(|i| i as u32);
        self.open.extend(self.picked.filter(|e| self.log.entries[*e as usize].number <= line));
        self.follow = false;
        self.go = Some(next_version());
    }

    fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Some(f) = self.next_found() {
            if f.ticket == self.latest.load(Memory::Relaxed) {
                self.waiting = false;
                self.show(Some(f.rows));
                changed = true;
            }
        }
        changed
    }

    fn resume(&mut self, old: &mut dyn Any) {
        let Some(old) = old.downcast_mut::<Logs>() else { return };
        self.only = old.only;
        self.follow = old.follow;
        // A log that was started over has other entries under the same numbers.
        let same = |i: u32| match (old.log.entries.get(i as usize), self.log.entries.get(i as usize)) {
            (Some(a), Some(b)) => a.start == b.start && old.log.part(a.start, a.line).cmp(self.log.part(b.start, b.line)) == Ordering::Equal,
            _ => false,
        };
        self.open = old.open.iter().copied().filter(|&i| same(i)).collect();
        self.picked = old.picked.filter(|&i| same(i));
        if self.only.contains(&true) {
            self.refilter();
        }
        self.go = None;
    }
}

static END: Icon =
    Icon { name: "ab-end", view: 16.0, body: r#"<path d="M8 2.5V10M4.5 6.75L8 10.25L11.5 6.75M3.5 13.5H12.5" stroke="currentColor" fill="none"/>"# };

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Bytes, Mode};

    fn log(text: &str) -> Log {
        Log::new(Doc::open(Bytes::Owned(text.into()), "a.log", 0, Mode::Hex).unwrap()).unwrap()
    }

    const APP: &str = "2026-12-29 14:30:00 INFO start\n2026-12-29 14:30:05 ERROR [db] lost it\nTraceback:\n  at a.rs:1\n\n2026-12-29 14:31:00 WARN slow a=1 b=\"x y\"\n";

    #[test]
    fn lines_without_a_time_belong_to_the_entry_before() {
        let l = log(APP);
        assert_eq!(l.entries.iter().map(|e| (e.number, e.level)).collect::<Vec<_>>(), [(1, Level::Info), (2, Level::Error), (6, Level::Warn)]);
        let e = l.entries[1];
        assert_eq!(l.part(e.line, e.end), b"\nTraceback:\n  at a.rs:1");
        let c = l.chart.as_ref().unwrap();
        assert_eq!((c.bars[0], c.bars[BARS - 1], c.most), ([0, 0, 1], [0, 1, 0], 1));
        assert_eq!((c.label(c.from), c.label(c.to)), ("14:30:00".into(), "14:31:00".into()));
        // Without times, what is indented belongs to the line before.
        assert_eq!(log("ERROR: a\n  b\nc\n").entries.len(), 2);
        assert_eq!(log("").entries.len(), 0);
    }

    #[test]
    fn a_clock_without_dates_goes_past_midnight() {
        let l = log("23:59:58 INFO a\n23:59:59 INFO b\n00:00:01 INFO c\n");
        assert_eq!(l.entries[2].at.unwrap() - l.entries[1].at.unwrap(), 2_000);
        let l = log("Dec 31 23:59:59 h a: x\nJan  1 00:00:01 h a: y\n");
        assert_eq!(l.entries[1].at.unwrap() - l.entries[0].at.unwrap(), 2_000);
    }

    #[test]
    fn a_message_is_what_is_left() {
        let m = |line: &str| said(line.as_bytes(), 200).message;
        assert_eq!(m("2026-12-29 14:30:05 ERROR [db] lost it"), "[db] lost it");
        assert_eq!(m("[2026-12-29 14:30:00] [warn] slow (a)"), "slow (a)");
        assert_eq!(m("2026-12-29 14:30:00,1 - app.db - ERROR - down"), "app.db down");
        assert_eq!(m("Dec 29 14:30:00 host app[12]: hello"), "host app[12]: hello");
        assert_eq!(m("time=2026-12-29T14:30:00Z level=warning msg=\"x\""), "msg=\"x\"");
        assert_eq!(m("plain words"), "plain words");
        assert_eq!(m(r#"{"level":"info","msg":"a\nb \u0041","n":5,"ts":1798554600}"#), "a ⏎ b A  n=5");
        let s = said("\u{1b}[31m2026-12-29 14:30:00 ERROR çok\u{1b}[0m kötü".as_bytes(), 200);
        assert_eq!((&*s.message, &s.colours[..]), ("çok kötü", &[(0..4, Role::Code(1))][..]));
        assert_eq!(said("ç".repeat(50).as_bytes(), 10).message, format!("{}…", "ç".repeat(10)));
        assert_eq!(said(br#"{"ts":1798554600.5,"msg":"x"}"#, 9).time, "2026-12-29 14:30:00.500");
    }

    #[test]
    fn filters_and_errors() {
        let mut l = Logs::new(log(APP), Arc::new(|| {}));
        assert!(l.next_error(false));
        assert_eq!(l.picked, Some(1));
        l.toggle_level(Level::Warn);
        assert_eq!((l.len(), l.summary()), (1, "1 of 3 entries".into()));
        l.toggle_level(Level::Warn);
        l.search("TRACEBACK");
        while l.waiting {
            l.poll();
            thread::yield_now();
        }
        assert_eq!((l.len(), l.entry(0)), (1, Some(1)));
        let mut new = Logs::new(log(&format!("{APP}2026-12-29 14:32:00 INFO more\n")), Arc::new(|| {}));
        l.toggle(1);
        l.follow = true;
        new.resume(&mut l);
        assert!(new.follow && new.open.contains(&1) && new.picked == Some(1));
    }

    #[test]
    fn the_chart_knows_what_is_in_view() {
        let mut l = Logs::new(log(APP), Arc::new(|| {}));
        let at = |l: &Logs, i: usize| l.log.entries[i].at.unwrap();
        assert_eq!(l.in_view(), None);
        l.seen = 1..3;
        assert_eq!(l.in_view(), Some((at(&l, 1), at(&l, 2))));
        // Filtered rows have the times of their own entries.
        l.toggle_level(Level::Warn);
        l.seen = 0..1;
        assert_eq!(l.in_view(), Some((at(&l, 2), at(&l, 2))));
        // After the rows got fewer, the old range can be past the end.
        l.seen = 5..9;
        assert_eq!(l.in_view(), None);
        let c = l.log.chart.as_ref().unwrap();
        assert!(c.place(c.from) == 0.0 && c.place(c.to) > 0.99 && c.place(c.to + 9_999_999) == 1.0);
    }

    #[test]
    fn only_an_entry_with_more_to_show_opens() {
        let long = "word ".repeat(300);
        let json = r#"{"time":"2026-12-29T14:32:00Z","level":"info","msg":"short"}"#;
        let more = r#"{"time":"2026-12-29T14:32:00Z","level":"info","msg":"short","port":80}"#;
        let one = "2026-12-29 14:32:00 INFO ";
        let mut l = Logs::new(log(&format!("{one}short\n{one}first\n  second\n{one}{long}\n")), Arc::new(|| {}));
        assert_eq!((0..3).map(|i| l.has_more(i)).collect::<Vec<_>>(), [false, true, true]);
        l.toggle(0);
        assert!(l.open.is_empty() && l.picked == Some(0), "it is only selected");
        l.toggle(1);
        assert!(l.open.contains(&1));
        l.toggle(1);
        assert!(l.open.is_empty());
        // The room on the row counts too.
        let font = Kit::neutral(false).ty.mono;
        l.room.set((20.0, Some(font)));
        assert!(l.has_more(0));
        l.room.set((500.0, Some(font)));
        assert!(!l.has_more(0));
        let l = Logs::new(log(&format!("{json}\n{more}\n")), Arc::new(|| {}));
        assert_eq!((l.has_more(0), l.has_more(1)), (false, true));
    }

    #[test]
    fn only_logs_are_logs() {
        assert!(suits("app.log", APP.as_bytes()));
        assert!(suits("app.txt", APP.as_bytes()));
        assert!(suits("app.log.1", APP.as_bytes()));
        assert!(suits("a.jsonl", br#"{"ts":1798554600,"level":"info","msg":"x"}"#));
        assert!(!suits("a.jsonl", br#"{"t":1,"m":"up"}"#));
        assert!(!suits("notes.txt", b"Buy tea\nCall Ada about the error\n"));
        assert!(!suits("dates.txt", b"2026-12-29 14:30:00\n2026-12-30 14:30:00\n"));
        for name in ["app.log.2026-12-29", "app.log-20261229", "app.log.old", "app.trace", "system", "build.out", "App.LOG", "nohup.OUT"] {
            assert!(suits(name, APP.as_bytes()), "{name}");
        }
        // Only a name that says so makes up for lines without times.
        let sparse = b"2026-12-29 14:30:00 INFO starting up\n  one\n  two\n  three\n";
        assert!(suits("app.log.old", sparse) && !suits("app.old", sparse) && !suits("a.login", sparse));
        assert!(!suits("app.log.csv", APP.as_bytes()));
        assert!(!suits("a.yaml", APP.as_bytes()));
        assert!(!suits("main.rs", APP.as_bytes()));
        assert!(!suits("a.log", b""));
    }

    /// Run with `BENCH=a.log` and `--nocapture` to see how long each step takes.
    #[test]
    fn times() {
        let Ok(path) = std::env::var("BENCH_LOG") else { return };
        let at = std::time::Instant::now();
        let l = Log::new(Doc::open(Bytes::read(std::path::Path::new(&path)).unwrap(), "a.log", 0, Mode::Hex).unwrap()).unwrap();
        println!("{} entries, {} lines, {:?} in {:?}", l.entries.len(), l.lines, l.counts, at.elapsed());
        let at = std::time::Instant::now();
        let found = filter(&l, "user 1234", [false; 6], 0, &AtomicU64::new(0)).unwrap().len();
        println!("{found} found in {:?}", at.elapsed());
    }
}
