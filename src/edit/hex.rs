//! The bytes of any file, for looking and for editing. Both look the same.

use std::any::Any;
use std::borrow::Cow;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::thread;

use rune::{Align, Drag, El, Key, KeyEvent, Phase, ScrollSpec, TextStyle, Tx, Waker, col, el, row, text};
use rune_kit::{Button, IconButton, IconButtonVariant, Kit, ScrollBar};

use super::file::{Kept, read_bytes};
use super::grid::{REDO, UNDO};
use super::{Job, Saved};
use crate::State;
use crate::core::Doc;
use crate::pane::{Pane, PaneId, next_version};
use crate::system::IS_MACOS;
use crate::view::{count, notice, thousands};
use crate::viewer::{Body, Make, Source};

const MOST: u64 = 64 << 20;
const LINE: f32 = 22.0;
const PAD: f32 = 12.0;
/// A byte in hex, and as a character.
const CELL: f32 = 25.0;
const CHAR: f32 = 9.0;
/// After every eighth byte, and between the parts of a line.
const GAP: f32 = 8.0;
/// More bytes than this are not copied at once.
const COPY: usize = 4 << 20;
/// Larger files are searched by a worker.
const HERE: usize = 16 << 20;

/// Some bytes that took the place of others.
struct Change {
    at: usize,
    old: Vec<u8>,
    new: Vec<u8>,
    /// The states before and after.
    states: [u64; 2],
}

/// The bytes that show.
enum Data {
    /// Only for looking, so the file can have any size.
    Read(Arc<Doc>),
    Own(Vec<u8>),
}

impl Deref for Data {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Data::Read(doc) => doc.file(),
            Data::Own(all) => all,
        }
    }
}

/// Where a search on a worker found something, and how long that is.
type Found = Option<(usize, usize)>;

pub struct Hex {
    path: PathBuf,
    /// Only an editor has it.
    kept: Option<Kept>,
    data: Data,
    /// The bytes on disk, in an editor.
    was: Arc<[u8]>,
    /// The byte that keys are for, which can be the one after the last.
    at: usize,
    /// Where the selection started.
    from: usize,
    /// The first digit of the byte has been typed.
    half: bool,
    /// The keys are for the characters, not for the digits.
    chars: bool,
    /// Typing adds bytes instead of changing them.
    insert: bool,
    big_end: bool,
    done: Vec<Change>,
    undone: Vec<Change>,
    state: u64,
    on_disk: u64,
    needle: String,
    /// What the last key could not do.
    told: Option<String>,
    width: f32,
    /// Bring the byte into view before the next frame.
    go: bool,
    finding: Option<Receiver<Found>>,
    waker: Waker,
}

pub fn look(source: Source) -> Make {
    Box::new(move |waker| Box::new(Hex::new(source.path, None, Data::Read(source.doc), waker)))
}

pub fn edit(source: Source) -> Result<Make, String> {
    let (kept, data) = read_bytes(&source.path, MOST)?;
    Ok(Box::new(move |waker| Box::new(Hex::new(source.path, Some(kept), Data::Own(data), waker))))
}

fn on(s: &mut State, id: PaneId, f: impl FnOnce(&mut Hex)) {
    if let Some(h) = s.body_mut::<Hex>(id) {
        f(h);
    }
}

/// `text` as hex digits: `4142`, `41 42` or `0x4142`.
fn digits(text: &str) -> Option<Vec<u8>> {
    let mut all: Vec<u8> = Vec::new();
    for word in text.split_whitespace() {
        all.extend(word.strip_prefix("0x").or_else(|| word.strip_prefix("0X")).unwrap_or(word).bytes());
    }
    let (pairs, rest) = all.as_chunks::<2>();
    if pairs.is_empty() || !rest.is_empty() {
        return None;
    }
    let digit = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    pairs.iter().map(|[a, b]| Some(digit(*a)? << 4 | digit(*b)?)).collect()
}

/// The place in a needle such as `@1f0`.
fn place(needle: &str) -> Option<usize> {
    let n = needle.trim().strip_prefix('@')?;
    usize::from_str_radix(n.strip_prefix("0x").unwrap_or(n), 16).ok()
}

impl Hex {
    fn new(path: PathBuf, kept: Option<Kept>, data: Data, waker: Waker) -> Hex {
        let state = next_version();
        Hex {
            path,
            was: if kept.is_some() { data.to_vec().into() } else { Arc::from([]) },
            kept,
            data,
            at: 0,
            from: 0,
            half: false,
            chars: false,
            insert: false,
            big_end: false,
            done: Vec::new(),
            undone: Vec::new(),
            state,
            on_disk: state,
            needle: String::new(),
            told: None,
            width: 0.0,
            go: false,
            finding: None,
            waker,
        }
    }

    /// Says how to edit when this is only for looking.
    fn is_locked(&mut self) -> bool {
        if self.kept.is_none() {
            self.told = Some(format!("Press the pencil, or {}, to edit these bytes.", if IS_MACOS { "Cmd-E" } else { "Ctrl+E" }));
        }
        self.kept.is_none()
    }

    fn columns(&self) -> usize {
        if self.width >= 2.0 * PAD + PLACE + 16.0 * (CELL + CHAR) + 4.0 * GAP { 16 } else { 8 }
    }

    fn lines(&self) -> usize {
        // The place after the last byte needs a line too.
        self.data.len() / self.columns() + 1
    }

    /// The first byte of the selection and the one after its last. Without one, this is the byte at the caret.
    fn picked(&self) -> (usize, usize) {
        let (a, b) = (self.at.min(self.from), self.at.max(self.from));
        (a.min(self.data.len()), (b + 1).min(self.data.len()))
    }

    fn go_to(&mut self, at: usize, extend: bool) {
        self.at = at.min(self.data.len());
        if !extend {
            self.from = self.at;
        }
        (self.half, self.go) = (false, true);
    }

    fn step(&mut self, by: isize, extend: bool) {
        let to = self.at.saturating_add_signed(by).min(self.data.len());
        self.go_to(to, extend);
    }

    fn swap(&mut self, at: usize, gone: usize, new: &[u8]) {
        let Data::Own(data) = &mut self.data else { return };
        if gone == new.len() {
            data[at..at + gone].copy_from_slice(new);
        } else {
            data.splice(at..at + gone, new.iter().copied());
        }
    }

    /// Puts `new` in place of `gone` bytes.
    fn put(&mut self, at: usize, gone: usize, new: Vec<u8>) {
        let old = self.data[at..at + gone].to_vec();
        self.swap(at, gone, &new);
        let before = std::mem::replace(&mut self.state, next_version());
        self.done.push(Change { at, old, new, states: [before, self.state] });
        self.undone.clear();
    }

    fn undo(&mut self) {
        let Some(c) = self.done.pop() else { return };
        self.swap(c.at, c.new.len(), &c.old);
        self.state = c.states[0];
        self.go_to(c.at, false);
        self.undone.push(c);
    }

    fn redo(&mut self) {
        let Some(c) = self.undone.pop() else { return };
        self.swap(c.at, c.old.len(), &c.new);
        self.state = c.states[1];
        self.go_to(c.at, false);
        self.done.push(c);
    }

    /// Writes over what is there, or adds when that is on.
    fn write(&mut self, bytes: Vec<u8>) {
        if self.is_locked() {
            return;
        }
        let (from, to) = self.picked();
        let many = self.at != self.from;
        if self.insert {
            let n = bytes.len();
            self.put(from, if many { to - from } else { 0 }, bytes);
            return self.go_to(from + n, false);
        }
        let from = if many { from } else { self.at };
        let room = self.data.len() - from;
        if room == 0 {
            return self.tell_size();
        }
        let n = bytes.len().min(room);
        if n < bytes.len() {
            self.told = Some(format!("Only {} fit before the end of the file. “Insert” makes room.", count(n, "byte")));
        }
        self.put(from, n, bytes[..n].to_vec());
        self.go_to(from + n, false);
    }

    fn tell_size(&mut self) {
        self.told = Some("Turn on “Insert” to change the size of the file.".into());
    }

    fn digit(&mut self, d: u8) {
        if self.is_locked() {
            return;
        }
        if self.half {
            // The second digit of the byte that the first one has just changed or added.
            let new = self.data[self.at] & 0xf0 | d;
            self.swap(self.at, 1, &[new]);
            if let Some(c) = self.done.last_mut() {
                c.new[0] = new;
            }
            return self.go_to(self.at + 1, false);
        }
        let (at, _) = self.picked();
        let low = if self.insert { 0 } else { self.data.get(at).map_or(0, |b| b & 15) };
        let before = self.done.len();
        if !self.insert {
            self.go_to(at, false);
        }
        self.write(vec![d << 4 | low]);
        if self.done.len() > before {
            self.go_to(at, false);
            self.half = true;
        }
    }

    fn remove(&mut self, back: bool) {
        if self.is_locked() {
            return;
        }
        if !self.insert {
            return self.tell_size();
        }
        let many = self.at != self.from;
        let (from, to) = match back && !many {
            true => (self.at.saturating_sub(1), self.at),
            false => self.picked(),
        };
        if from < to {
            self.put(from, to - from, Vec::new());
            self.go_to(from, false);
        }
    }

    fn copy(&self) -> Option<String> {
        let (from, to) = self.picked();
        let bytes = self.data.get(from..to).filter(|b| !b.is_empty() && b.len() <= COPY)?;
        if self.chars {
            return Some(String::from_utf8_lossy(bytes).into_owned());
        }
        Some(bytes.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" "))
    }

    /// Goes to the next bytes that are what was searched for, or the ones before.
    fn find(&mut self, back: bool, here: bool) -> bool {
        if let Some(at) = place(&self.needle) {
            self.go_to(at, false);
            return true;
        }
        let mut needles = vec![self.needle.clone().into_bytes()];
        needles.extend(digits(&self.needle));
        needles.retain(|n| !n.is_empty());
        let (start, _) = self.picked();
        if needles.is_empty() {
            return false;
        }
        if let Data::Read(doc) = &self.data
            && doc.file().len() > HERE
        {
            let (send, receive) = channel();
            let (doc, waker) = (doc.clone(), self.waker.clone());
            self.finding = Some(receive);
            thread::spawn(move || {
                let _ = send.send(nearest(doc.file(), &needles, start, back, here));
                waker();
            });
            return true;
        }
        let found = nearest(&self.data, &needles, start, back, here);
        self.show(found)
    }

    fn show(&mut self, found: Found) -> bool {
        let Some((at, n)) = found else {
            self.told = Some("This is not in the file.".into());
            return false;
        };
        self.go_to(at + n - 1, false);
        self.from = at;
        true
    }

    /// The byte under a point of line `line`, and whether that is on the characters.
    fn under(&self, line: usize, x: f32, y: f32, chars: Option<bool>) -> (usize, bool) {
        let (columns, digits) = (self.columns(), x - PAD - PLACE);
        let text = digits - hex_width(columns);
        let chars = chars.unwrap_or(text > -GAP / 2.0);
        let i = if chars {
            text / CHAR
        } else {
            let half = 8.0 * CELL + GAP;
            if digits > half { 8.0 + (digits - half) / CELL } else { (digits / CELL).min(7.0) }
        };
        let line = (line as f32 + (y / LINE).floor()).clamp(0.0, (self.lines() - 1) as f32) as usize;
        ((line * columns + (i.max(0.0) as usize).min(columns - 1)).min(self.data.len()), chars)
    }

    fn line(&self, id: PaneId, line: usize, look: &Look) -> El {
        let columns = self.columns();
        let first = line * columns;
        let (from, to) = self.picked();
        let many = self.at != self.from;
        let same_size = self.kept.is_some() && self.data.len() == self.was.len();
        let mut hex = row().w(hex_width(columns)).h_full().shrink_by(0.0);
        let mut chars = row().h_full().shrink_by(0.0);
        for i in first..first + columns {
            let byte = self.data.get(i).copied();
            let ink = match byte {
                Some(b) if same_size && self.was[i] != b => look.changed,
                Some(0) => look.faint,
                _ => look.ink,
            };
            let here = i == self.at;
            let picked = many && (from..to).contains(&i);
            let mark = |e: El, own: bool| match (here, picked) {
                (_, true) => e.fill(look.accent.alpha(if own { 0.3 } else { 0.14 })),
                (true, _) if own => e.fill(look.accent.alpha(0.18)).outline(1.5, -1.5, look.accent).radius(3.0),
                (true, _) => e.fill(look.accent.alpha(0.14)).radius(3.0),
                _ => e,
            };
            let cell = |words: String, ink| row().h_full().center().child(text(words).font(look.font).color(ink).nowrap());
            let digits = cell(byte.map_or(String::new(), |b| format!("{b:02x}")), ink).w(CELL);
            hex = hex.child(mark(digits, !self.chars));
            if i % 8 == 7 && i + 1 < first + columns {
                hex = hex.child(el().w(GAP).shrink_by(0.0));
            }
            let shown = byte.map_or(String::new(), |b| if (0x20..0x7f).contains(&b) { (b as char).to_string() } else { "·".into() });
            let ink = if byte.is_some_and(|b| !(0x20..0x7f).contains(&b)) { look.faint } else { ink };
            chars = chars.child(mark(cell(shown, ink).w(CHAR), self.chars));
        }
        let place = text(format!("{first:08x}")).font(look.font).color(look.faint).align(Align::Start).w(PLACE).nowrap();
        row().w_full().h(LINE).px(PAD).center_y().child(place).child(hex).child(chars).on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
            tx.blur();
            let extend = d.phase != Phase::Down || tx.mods().shift;
            on(s, id, |h| {
                let side = (d.phase != Phase::Down).then_some(h.chars);
                let (at, chars) = h.under(line, d.x, d.y, side);
                if d.phase == Phase::Up || (extend && at == h.at) {
                    return;
                }
                h.chars = chars;
                h.told = None;
                h.go_to(at, extend);
            });
        })
    }

    /// What the bytes at the caret are as numbers.
    fn values(&self) -> Vec<(&'static str, String)> {
        let (at, _) = self.picked();
        let rest = &self.data[at..];
        fn take<const N: usize>(rest: &[u8], big: bool) -> Option<[u8; N]> {
            let mut b: [u8; N] = rest.get(..N)?.try_into().ok()?;
            if big {
                b.reverse();
            }
            Some(b)
        }
        let big = self.big_end;
        let both = |u: String, i: String| if u == i { u } else { format!("{u} or {i}") };
        let mut out = Vec::new();
        out.extend(rest.first().map(|b| ("8-bit", both(b.to_string(), (*b as i8).to_string()))));
        out.extend(take(rest, big).map(|b| ("16-bit", both(u16::from_le_bytes(b).to_string(), i16::from_le_bytes(b).to_string()))));
        out.extend(take(rest, big).map(|b| ("32-bit", both(u32::from_le_bytes(b).to_string(), i32::from_le_bytes(b).to_string()))));
        out.extend(take(rest, big).map(|b| ("64-bit", both(u64::from_le_bytes(b).to_string(), i64::from_le_bytes(b).to_string()))));
        out.extend(take(rest, big).map(|b| ("Float", short(f32::from_le_bytes(b) as f64))));
        out.extend(take(rest, big).map(|b| ("Double", short(f64::from_le_bytes(b)))));
        out
    }

    fn foot(&self, id: PaneId, k: &Kit) -> El {
        let (from, to) = self.picked();
        let place = if self.at == self.from {
            format!("{from:#x}  ·  byte {} of {}", thousands((from + 1).min(self.data.len())), thousands(self.data.len()))
        } else {
            format!("{from:#x} to {:#x}  ·  {} picked", to.saturating_sub(1), count(to - from, "byte"))
        };
        let font = k.ty.text_xsmall;
        let mut out = row().key("values").w_full().px(PAD).py(6.0).gaps(4.0, 16.0).flex_wrap().center_y().fill(k.c.page);
        out = out.child(text(place).key("place").font(font).color(k.c.text_base).nowrap());
        for (name, value) in self.values() {
            out = out.child(
                row()
                    .key(name)
                    .gap(5.0)
                    .child(text(name).font(font).color(k.c.text_muted).nowrap())
                    .child(text(value).font(font).color(k.c.text_base).nowrap().selectable(true).selection_color(crate::view::selection())),
            );
        }
        let ends = if self.big_end { "Big-endian" } else { "Little-endian" };
        out.child(
            Button::new(ends)
                .help("Which end of a number comes first")
                .on_press(move |s: &mut State| on(s, id, |h| h.big_end ^= true))
                .build(k)
                .key("ends"),
        )
    }
}

fn short(v: f64) -> String {
    if v == 0.0 || (1e-4..1e9).contains(&v.abs()) { format!("{}", (v * 1e6).round() / 1e6) } else { format!("{v:.4e}") }
}

/// The place at the start of a line.
const PLACE: f32 = 80.0;

fn hex_width(columns: usize) -> f32 {
    columns as f32 * CELL + (columns / 8 - 1) as f32 * GAP + 2.0 * GAP
}

/// The first of the needles after `start`, or before it, and its length.
fn nearest(data: &[u8], needles: &[Vec<u8>], start: usize, back: bool, here: bool) -> Found {
    let far = |at: usize| if back { start.wrapping_sub(at + 1) } else { at.wrapping_sub(start + usize::from(!here)) };
    needles.iter().filter_map(|n| Some((next(data, n, start, back, here)?, n.len()))).min_by_key(|(at, _)| far(*at))
}

/// Where `needle` is next after `start`, or before it, going around the end. `here` lets it be at `start`.
fn next(data: &[u8], needle: &[u8], start: usize, back: bool, here: bool) -> Option<usize> {
    let last = data.len().checked_sub(needle.len())?;
    let is = |i: &usize| data[*i] == needle[0] && data[*i..].starts_with(needle);
    if back {
        let start = start.min(last + 1);
        return (0..start).rev().find(is).or_else(|| (start..=last).rev().find(is));
    }
    let from = (start + usize::from(!here)).min(last + 1);
    (from..=last).find(is).or_else(|| (0..from).find(is))
}

struct Look {
    font: TextStyle,
    ink: rune::Color,
    faint: rune::Color,
    accent: rune::Color,
    changed: rune::Color,
}

impl Body for Hex {
    fn view(&self, _: &State, pane: &Pane, k: &Kit) -> El {
        let id = pane.id;
        let mut out = col()
            .key(format!("bytes-of-{}", self.path.display()))
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .fill(k.c.bg_base)
            .on_layout(move |s: &mut State, r| on(s, id, |h| h.width = r[2]));
        if let Some(told) = &self.told {
            out = out.child(notice(told, k));
        }
        if self.width == 0.0 {
            return out;
        }
        let red = rune::Color::srgb(if k.dark { 0xff8a65 } else { 0xc2410c });
        let look = Look { font: k.ty.mono, ink: k.c.text_base, faint: k.c.text_faint, accent: k.c.text_accent, changed: red };
        let rows = col().key("rows").w_full().py(8.0).virtual_rows(
            self.lines(),
            LINE,
            |_: &State, i| Cow::Owned(i.to_string()),
            move |s: &State, i| s.body::<Hex>(id).map_or_else(el, |h| h.line(id, i, &look)),
        );
        let version = (self.state, self.at, self.from, self.chars, self.columns());
        let rows = rows.virtual_rows_version(version);
        let list = col().key(format!("hex-{id}")).w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(rows).scroll_bar(k);
        out.child(list).child(self.foot(id, k))
    }

    fn summary(&self) -> String {
        match (&self.finding, &self.kept) {
            (Some(_), _) => "Searching…".into(),
            (_, None) => String::new(),
            _ if self.insert => "Typing adds bytes".into(),
            _ => "Typing changes bytes".into(),
        }
    }

    fn tools(&self, pane: &Pane, _: f32, k: &Kit) -> Vec<El> {
        if self.kept.is_none() {
            return Vec::new();
        }
        let id = pane.id;
        let tool = |i, help: &str, keys: &str, able: bool, f: fn(&mut Hex)| {
            let b = IconButton::new(i).variant(IconButtonVariant::Ghost).help(help).shortcut(keys).disabled(!able);
            b.on_press(move |s: &mut State| on(s, id, f)).build(k).key(format!("{help}-{id}"))
        };
        let insert = Button::new("Insert").help("Add and remove bytes, which changes the size of the file").pressed(self.insert);
        vec![
            tool(&UNDO, "Undo", "mod+z", !self.done.is_empty(), Hex::undo),
            tool(&REDO, "Redo", "mod+shift+z", !self.undone.is_empty(), Hex::redo),
            insert
                .on_press(move |s: &mut State| {
                    on(s, id, |h| {
                        h.insert ^= true;
                        (h.half, h.told) = (false, None);
                    });
                })
                .build(k)
                .key(format!("insert-{id}")),
        ]
    }

    fn search_hint(&self) -> Option<&'static str> {
        Some("Text, bytes or @place")
    }

    fn search(&mut self, needle: &str) {
        self.needle = needle.to_owned();
        self.told = None;
        if !needle.is_empty() {
            self.find(false, true);
        }
    }

    fn on_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let (shift, jump, columns) = (ev.mods.shift, ev.mods.cmd, self.columns() as isize);
        self.told = None;
        match &ev.key {
            Key::Command('z') => {
                if shift {
                    self.redo();
                } else {
                    self.undo();
                }
            }
            Key::Command('c' | 'x') => {
                match self.copy() {
                    Some(text) => tx.copy(text),
                    None => self.told = Some("The selection is too large to copy.".into()),
                }
                if ev.key == Key::Command('x') && self.told.is_none() {
                    self.remove(false);
                }
            }
            Key::Command('a') => {
                self.from = 0;
                self.at = self.data.len().saturating_sub(1);
            }
            Key::Enter | Key::Command('g') if !self.needle.is_empty() => _ = self.find(shift, false),
            Key::Command(_) => return false,
            Key::Up if jump => self.go_to(0, shift),
            Key::Down if jump => self.go_to(self.data.len(), shift),
            Key::Up if self.at < columns as usize => {}
            Key::Up => self.step(-columns, shift),
            Key::Down => self.step(columns, shift),
            Key::Left => self.step(-1, shift),
            Key::Right => self.step(1, shift),
            Key::PageUp => self.step(-20 * columns, shift),
            Key::PageDown => self.step(20 * columns, shift),
            Key::Home => self.go_to(self.at - self.at % columns as usize, shift),
            Key::End => self.go_to(self.at - self.at % columns as usize + columns as usize - 1, shift),
            Key::Tab => (self.chars, self.half) = (!self.chars, false),
            Key::Backspace => self.remove(true),
            Key::Delete => self.remove(false),
            Key::Escape if self.at != self.from => self.from = self.at,
            Key::Text(t) if !ev.mods.cmd && !ev.mods.ctrl && !t.chars().any(char::is_control) => {
                if self.chars {
                    self.write(t.as_bytes().to_vec());
                } else {
                    match t.chars().next().and_then(|c| c.to_digit(16)) {
                        Some(d) => self.digit(d as u8),
                        None if t == " " => self.step(1, false),
                        None => self.told = Some("Type hex digits here, or press Tab to type characters.".into()),
                    }
                }
            }
            _ => return false,
        }
        true
    }

    fn paste(&mut self, text: &str) -> bool {
        self.told = None;
        let bytes = if self.chars { None } else { digits(text) };
        let bytes = bytes.unwrap_or_else(|| text.as_bytes().to_vec());
        if !bytes.is_empty() {
            self.write(bytes);
        }
        true
    }

    fn poll(&mut self) -> bool {
        let Some(found) = self.finding.as_ref().and_then(|f| f.try_recv().ok()) else { return false };
        self.finding = None;
        self.show(found);
        true
    }

    fn frame(&mut self, _: f64, tx: &mut Tx) -> bool {
        if std::mem::take(&mut self.go) {
            let line = self.at / self.columns();
            tx.scroll_into_view_in("rows", line.to_string());
        }
        false
    }

    fn resume(&mut self, old: &mut dyn Any) {
        let Some(old) = old.downcast_mut::<Hex>() else { return };
        (self.width, self.insert, self.big_end, self.chars) = (old.width, old.insert, old.big_end, old.chars);
        self.needle = std::mem::take(&mut old.needle);
        if self.kept.as_ref().zip(old.kept.as_ref()).is_some_and(|(a, b)| a.same_bytes(b)) {
            // Nothing is new but the date, so what can be undone stays.
            std::mem::swap(&mut self.done, &mut old.done);
            std::mem::swap(&mut self.undone, &mut old.undone);
            std::mem::swap(&mut self.data, &mut old.data);
            (self.state, self.on_disk) = (old.state, old.on_disk);
        }
        self.at = old.at.min(self.data.len());
        self.from = old.from.min(self.data.len());
    }

    fn unsaved(&self) -> bool {
        self.state != self.on_disk
    }

    fn save(&mut self) -> Option<Job> {
        let (kept, data, mark) = (self.kept.clone()?, self.data.to_vec(), self.state);
        Some(Box::new(move |over| Ok(Saved { kept: kept.save_bytes(&data, over)?, mark, text: None })))
    }

    fn saved(&mut self, saved: Saved) {
        self.kept = Some(saved.kept);
        self.on_disk = saved.mark;
        if self.state == saved.mark {
            self.was = self.data.to_vec().into();
        }
    }
}

/// Whether the bytes of a file can be edited where it is.
pub fn takes(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= MOST)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::Folder;

    fn hex(bytes: &[u8]) -> Hex {
        let f = Folder::new(&std::env::temp_dir()).unwrap();
        let path = f.path().join("x.bin");
        std::fs::write(&path, bytes).unwrap();
        let (kept, data) = read_bytes(&path, MOST).unwrap();
        let mut h = Hex::new(path, Some(kept), Data::Own(data), Arc::new(|| {}));
        h.width = 1000.0;
        h
    }

    #[test]
    fn digits_change_bytes_and_come_back() {
        let mut h = hex(&[0x11, 0x22, 0x33]);
        h.go_to(1, false);
        h.digit(0xa);
        assert_eq!(*h.data, [0x11, 0xa2, 0x33]);
        h.digit(0xb);
        assert_eq!((h.data.to_vec(), h.at), (vec![0x11, 0xab, 0x33], 2));
        assert!(h.unsaved());
        // Both digits are one step.
        h.undo();
        assert_eq!(*h.data, [0x11, 0x22, 0x33]);
        assert!(!h.unsaved());
        h.redo();
        assert_eq!(*h.data, [0x11, 0xab, 0x33]);
    }

    #[test]
    fn the_size_changes_only_with_insert() {
        let mut h = hex(b"abc");
        h.chars = true;
        h.go_to(3, false);
        h.write(b"d".to_vec());
        h.remove(true);
        assert!(*h.data == *b"abc" && h.told.is_some());
        h.go_to(1, false);
        h.write(b"xyz".to_vec());
        assert_eq!(*h.data, *b"axy", "what doesn't fit is left out");
        h.insert = true;
        h.go_to(1, false);
        h.write(b"--".to_vec());
        assert_eq!((&*h.data, h.at), (&b"a--xy"[..], 3));
        h.remove(true);
        h.remove(false);
        assert_eq!(*h.data, *b"a-y");
        h.chars = false;
        h.go_to(3, false);
        h.digit(4);
        h.digit(1);
        assert_eq!(*h.data, *b"a-yA");
        // Typing over a selection replaces it.
        h.go_to(0, false);
        h.go_to(2, true);
        h.digit(4);
        h.digit(2);
        assert_eq!(*h.data, *b"BA");
        while !h.done.is_empty() {
            h.undo();
        }
        assert_eq!(*h.data, *b"abc");
        assert!(!h.unsaved());
    }

    #[test]
    fn text_bytes_and_places_are_found() {
        let mut h = hex(b"one 41 two A one");
        let mut look = |needle: &str| {
            h.go_to(0, false);
            h.needle = needle.into();
            h.find(false, true).then_some(h.picked())
        };
        assert_eq!(look("two"), Some((7, 10)));
        assert_eq!(look("41"), Some((4, 6)), "the text comes first here");
        assert_eq!(look("0x41"), Some((11, 12)));
        assert_eq!(look("74 77 6f"), Some((7, 10)));
        assert_eq!(look("@a"), Some((10, 11)));
        assert_eq!(look("none"), None);
        h.needle = "one".into();
        h.go_to(0, false);
        h.find(false, false);
        assert_eq!(h.picked(), (13, 16));
        h.find(false, false);
        assert_eq!(h.picked(), (0, 3));
        h.find(true, false);
        assert_eq!(h.picked(), (13, 16));
    }

    #[test]
    fn clicks_find_their_byte() {
        let h = hex(&[0; 40]);
        let x = |i: usize| PAD + PLACE + i as f32 * CELL + if i > 7 { GAP } else { 0.0 } + 2.0;
        assert_eq!(h.under(0, x(0), 1.0, None), (0, false));
        assert_eq!(h.under(1, x(9), 1.0, None), (25, false));
        assert_eq!(h.under(0, PAD + PLACE + hex_width(16) + CHAR * 3.5, 1.0, None), (3, true));
        assert_eq!(h.under(1, x(2), -LINE * 0.5, None), (2, false), "a drag to the line above");
        assert_eq!(h.under(9, x(15), 1.0, None), (40, false));
        assert_eq!(hex(&[]).under(0, x(3), 1.0, None), (0, false));
        assert!(hex(&[]).values().is_empty());
        assert_eq!(hex(&[1, 0]).values()[1], ("16-bit", "1".into()));
    }
}
