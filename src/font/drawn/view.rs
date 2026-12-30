//! A font in a panel: a sample that can be typed over, or a grid of all characters.

use std::cell::{RefCell, RefMut};
use std::sync::Arc;

use rune::{Color, Cursor, Drag, El, ExternalGlyph, GlyphRun, Key, KeyEvent, NativeView, Phase, Shape, TextStyle, Tx, Waker, WheelEvent, el, text};
use rune_font::GlyphId;
use rune_kit::Kit;

use super::file::{Cell, Read, cells};
use super::layout::{Layout, Set};
use super::names;
use crate::State;
use crate::font::{Now, Picked};
use crate::pane::PaneId;
use crate::theme::Paint;

/// Around the sample.
const INSET: f32 = 24.0;
/// The least that a cell of the grid is wide.
const CELL: f32 = 44.0;
/// How wide a scroll bar is, and the least that its handle is long.
const BAR: f32 = 10.0;
const HANDLE: f32 = 28.0;
/// More than this makes typing slow.
const LONGEST: usize = 20_000;

const LATIN: &str = "The quick brown fox jumps over the lazy dog\nABCDEFGHIJKLMNOPQRSTUVWXYZ\nabcdefghijklmnopqrstuvwxyz\n\
                     0123456789 &@€$£%!?.,:;()[]{}\nÀÉÎÕÜ çñøß ğış ąęł čřž";
const OTHERS: [&str; 9] = [
    "Съешь ещё этих мягких французских булок",
    "Ξεσκεπάζω την ψυχοφθόρα βδελυγμία",
    "نص حكيم له سر قاطع وذو شأن عظيم",
    "דג סקרן שט בים מאוכזב ולפתע מצא חברה",
    "いろはにほへと ちりぬるを",
    "天地玄黃 宇宙洪荒",
    "다람쥐 헌 쳇바퀴에 타고파",
    "ऋषियों को सताने वाले",
    "เป็นมนุษย์สุดประเสริฐ",
];

pub struct View(RefCell<Sheet>);

/// How far something is scrolled, and where to.
#[derive(Clone, Copy, Default)]
struct Scroll {
    y: f32,
    goal: Option<f32>,
}

struct Sheet {
    read: Read,
    set: Option<Set>,
    face: u32,
    cells: Arc<[Cell]>,
    shown: Vec<Cell>,
    needle: String,
    picked: Option<usize>,
    /// Shows all characters rather than the sample.
    grid: bool,
    size: f32,
    paint: Paint,
    area: [f32; 2],
    /// Of the sample and of the grid.
    scrolls: [Scroll; 2],
    dragging: Option<f32>,
    clock: f64,
    text: String,
    /// The person has changed the text, so that another face keeps it.
    typed: bool,
    /// Letters go into the text, at the first of these. What is between them is selected.
    typing: bool,
    cursor: usize,
    from: usize,
    laid: Option<(f32, f32, Layout)>,
}

impl Sheet {
    fn scroll(&mut self) -> &mut Scroll {
        &mut self.scrolls[usize::from(self.grid)]
    }

    fn cell(&self) -> f32 {
        self.size.max(CELL)
    }

    fn across(&self) -> usize {
        ((self.area[0] / self.cell()) as usize).max(1)
    }

    /// How high all of it is.
    fn high(&mut self) -> f32 {
        if self.grid {
            return self.shown.len().div_ceil(self.across()) as f32 * self.cell() + 24.0;
        }
        self.layout().map_or(0.0, |l| l.high) + INSET * 2.0
    }

    fn keep_in(&mut self) {
        let most = (self.high() - self.area[1]).max(0.0);
        let s = self.scroll();
        s.y = s.y.clamp(0.0, most);
        s.goal = s.goal.map(|g| g.clamp(0.0, most));
    }

    /// Scrolls until these are in view.
    fn reveal(&mut self, top: f32, bottom: f32) {
        let room = self.area[1];
        let s = self.scroll();
        s.goal = None;
        s.y = s.y.min(top).max(bottom - room);
        self.keep_in();
    }

    fn layout(&mut self) -> Option<&Layout> {
        let wide = (self.area[0] - INSET * 2.0 - BAR).max(20.0);
        if self.laid.as_ref().is_none_or(|l| (l.0, l.1) != (wide, self.size)) {
            self.laid = Some((wide, self.size, self.set.as_ref()?.lay_out(&self.text, self.size, wide)));
        }
        self.laid.as_ref().map(|l| &l.2)
    }

    /// Text that this font can write: the usual lines when it has the Latin letters, and else its own first characters.
    fn words(&self) -> String {
        let has = |c: char| self.cells.binary_search_by_key(&(c as u32), |x| if x.0 == 0 { u32::MAX } else { x.0 }).is_ok();
        let mut out = String::new();
        let own = self.set.as_ref().and_then(Set::file).and_then(|f| f.name().ok()?.get(19)).filter(|t| !t.trim().is_empty());
        if let Some(own) = own {
            out = own.chars().filter(|c| !c.is_control()).take(1000).collect::<String>() + "\n";
        }
        if "quickTHE".chars().all(has) {
            out.extend(LATIN.chars().filter(|c| matches!(c, '\n' | ' ') || has(*c)));
        }
        for s in OTHERS.iter().filter(|s| s.chars().take(2).all(has)) {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out += s;
        }
        if out.is_empty() {
            out.extend(self.cells.iter().filter(|c| c.0 > 0x20).take(120).filter_map(|c| char::from_u32(c.0)));
        }
        out.trim_end().to_owned()
    }

    fn filter(&mut self) {
        self.picked = None;
        self.scrolls[1] = Scroll::default();
        if self.needle.is_empty() {
            self.shown = self.cells.to_vec();
            return;
        }
        let low = self.needle.to_lowercase();
        let hex = low.strip_prefix("u+").and_then(|h| u32::from_str_radix(h, 16).ok());
        let mut letters = self.needle.chars();
        // One character stands for itself, and more of them for a name.
        let only = letters.next().filter(|_| letters.next().is_none()).map(u32::from);
        let file = self.set.as_ref().and_then(Set::file);
        let named = |c: &Cell| {
            let name = if c.0 > 0 { names::character(c.0) } else { file.as_ref().and_then(|f| names::glyph(f, GlyphId::new(c.1))) };
            name.is_some_and(|n| n.to_lowercase().contains(&low))
        };
        let fits = |c: &&Cell| match hex.or(only) {
            Some(value) => c.0 == value,
            None => named(c),
        };
        self.shown = self.cells.iter().filter(fits).copied().collect();
        self.picked = (self.shown.len() == 1).then_some(0);
    }

    fn pick(&mut self, i: isize) {
        if self.shown.is_empty() {
            return;
        }
        let i = i.clamp(0, self.shown.len() as isize - 1) as usize;
        self.picked = Some(i);
        let (cell, row) = (self.cell(), (i / self.across()) as f32);
        self.reveal(row * cell - 8.0, row * cell + cell + 24.0);
    }

    // Typing ---------------------------------------------------------------------------------------

    fn selected(&self) -> std::ops::Range<usize> {
        self.cursor.min(self.from)..self.cursor.max(self.from)
    }

    fn put(&mut self, new: &str) {
        let at = self.selected();
        let new: String = new.chars().filter(|c| *c == '\n' || !c.is_control()).collect();
        if self.text.len() + new.len() > LONGEST {
            return;
        }
        self.text.replace_range(at.clone(), &new);
        self.typed = !self.text.is_empty();
        self.go(at.start + new.len(), false);
    }

    /// Moves the cursor, and with `keeps` one end of the selection only.
    fn go(&mut self, to: usize, keeps: bool) {
        self.laid = None;
        self.cursor = to;
        if !keeps {
            self.from = to;
        }
        if let Some((top, high)) = self.layout().map(|l| (l.place(to).0, l)).and_then(|(n, l)| l.lines.get(n)).map(|l| (l.top, l.high)) {
            self.reveal(top + INSET - 8.0, top + high + INSET + 8.0);
        }
    }

    /// The place one step before or after the cursor, over whole letters.
    fn beside(&mut self, back: bool) -> usize {
        let at = self.cursor;
        let all: Vec<usize> =
            self.layout().map(|l| l.lines.iter().flat_map(|l| l.spots.iter().map(|s| s.from).chain([l.to])).collect()).unwrap_or_default();
        let found = if back { all.into_iter().filter(|p| *p < at).max() } else { all.into_iter().filter(|p| *p > at).min() };
        found.unwrap_or(at)
    }

    fn type_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let keeps = ev.mods.shift;
        match &ev.key {
            Key::Escape => {
                self.typing = false;
                self.from = self.cursor;
            }
            Key::Command('a') => (self.from, self.cursor) = (0, self.text.len()),
            Key::Command(c @ ('c' | 'x')) => {
                let at = self.selected();
                if !at.is_empty() {
                    tx.copy(self.text[at].to_owned());
                    if *c == 'x' {
                        self.put("");
                    }
                }
            }
            Key::Text(t) if !(ev.mods.ctrl || ev.mods.alt || ev.mods.cmd) => self.put(t),
            Key::Enter => self.put("\n"),
            Key::Backspace | Key::Delete => {
                if self.selected().is_empty() {
                    self.from = self.beside(ev.key == Key::Backspace);
                }
                self.put("");
            }
            Key::Left | Key::Right => {
                let (at, back) = (self.selected(), ev.key == Key::Left);
                let to = if at.is_empty() || keeps {
                    self.beside(back)
                } else if back {
                    at.start
                } else {
                    at.end
                };
                self.go(to, keeps);
            }
            Key::Up | Key::Down | Key::Home | Key::End => {
                let at = self.cursor;
                let Some(l) = self.layout() else { return true };
                let (n, x) = l.place(at);
                let to = match ev.key {
                    Key::Up if n == 0 => 0,
                    Key::Down if n + 1 >= l.lines.len() => l.lines.last().map_or(0, |l| l.to),
                    Key::Up => l.at(x, l.lines[n - 1].top + 1.0),
                    Key::Down => l.at(x, l.lines[n + 1].top + 1.0),
                    Key::Home => l.lines[n].from,
                    _ => l.at(f32::MAX, l.lines[n].top + 1.0),
                };
                self.go(to, keeps);
            }
            _ => return false,
        }
        true
    }

    // The mouse -------------------------------------------------------------------------------------

    fn drag(&mut self, phase: Phase, [x, y]: [f32; 2], clicks: u32, moved: bool) {
        let y = y + self.scroll().y;
        if self.grid {
            if phase == Phase::Down {
                let (column, row) = ((x / self.cell()) as usize, (y / self.cell()) as usize);
                let i = row * self.across() + column;
                if column >= self.across() || i >= self.shown.len() || self.picked == Some(i) {
                    self.picked = None;
                } else {
                    self.pick(i as isize);
                }
            }
            return;
        }
        if phase == Phase::Up {
            return;
        }
        let Some(at) = self.layout().map(|l| l.at(x - INSET, y - INSET)) else { return };
        self.typing = true;
        if phase == Phase::Down {
            (self.cursor, self.from) = (at, at);
            if clicks > 1 {
                let part = |c: char| !c.is_alphanumeric();
                let whole = clicks > 2;
                self.from = self.text[..at]
                    .rfind(|c| if whole { c == '\n' } else { part(c) })
                    .map_or(0, |i| i + self.text[i..].chars().next().map_or(1, char::len_utf8));
                self.cursor = self.text[at..].find(|c| if whole { c == '\n' } else { part(c) }).map_or(self.text.len(), |i| at + i);
            }
        } else if moved {
            self.cursor = at;
        }
    }

    // How it is drawn -------------------------------------------------------------------------------

    fn ink(&self) -> Color {
        self.paint.ink_or(0x141414, 0xededed)
    }

    fn run(&self, size: f32, glyphs: impl Into<Arc<[ExternalGlyph]>>) -> Option<GlyphRun> {
        let set = self.set.as_ref()?;
        Some(GlyphRun::new(set.font.clone(), size, glyphs).face_index(set.face).normalized_coords(set.coords.clone()).color(self.ink()))
    }

    /// A glyph with its middle in the middle of a box, and smaller when it is very wide.
    fn alone(&self, glyph: u16, size: f32, [w, h]: [f32; 2]) -> Option<GlyphRun> {
        let set = self.set.as_ref()?;
        let wide = set.wide(glyph);
        let size = if wide > 1.9 { size * 1.9 / wide } else { size };
        let pos = [(w - wide * size) / 2.0, h / 2.0 + (set.ascent - set.descent) / 2.0 * size];
        self.run(size, [ExternalGlyph { glyph_id: glyph, pos }])
    }

    fn draw_grid(&self) -> Vec<El> {
        let (cell, across, y) = (self.cell(), self.across(), self.scrolls[1].y);
        let accent = Color::srgb(0x2e7bf5);
        let first = (y / cell) as usize * across;
        let last = (((y + self.area[1]) / cell) as usize + 1) * across;
        let mut out = Vec::new();
        for (i, c) in self.shown.iter().enumerate().take(last).skip(first) {
            let at = [(i % across) as f32 * cell, (i / across) as f32 * cell - y];
            let coded = cell >= 60.0;
            let mut one = el().key(format!("cell-{}-{}", c.0, c.1)).absolute(at[0], at[1]).size(cell, cell).instant_changes();
            if self.picked == Some(i) {
                one = one.child(el().absolute(2.0, 2.0).size(cell - 4.0, cell - 4.0).radius(6.0).fill(accent.alpha(0.22)));
            }
            if let Some(run) = self.alone(c.1, cell * 0.5, [cell, cell - if coded { 10.0 } else { 0.0 }]) {
                one = one.child(el().absolute(0.0, 0.0).size(cell, cell).glyph_run(run));
            }
            if coded && c.0 > 0 {
                let code = text(format!("{:04X}", c.0)).font(TextStyle::new(8.5, 400.0).mono()).color(self.ink().alpha(0.45));
                one = one.child(rune::row().absolute(0.0, cell - 16.0).size(cell, 12.0).center().child(code));
            }
            out.push(one);
        }
        if let Some((i, c)) = self.picked.and_then(|i| Some((i, self.shown.get(i)?))) {
            // The picked glyph, large, over the cells around it.
            let side = (cell * 1.6).max(150.0);
            let row = (i / across) as f32 * cell - y;
            let x = ((i % across) as f32 + 0.5) * cell - side / 2.0;
            let top = if row - side - 6.0 < 4.0 { row + cell + 6.0 } else { row - side - 6.0 };
            let face = if self.paint.dark { Color::srgb(0x333333) } else { Color::WHITE };
            let mut one = el().key("bubble").absolute(x.min(self.area[0] - side - 6.0).max(6.0), top).size(side, side).instant_changes();
            one = one.radius(12.0).fill(face).border(1.0, accent.alpha(0.6));
            out.push(one.children(self.alone(c.1, side * 0.6, [side, side]).map(|r| el().absolute(0.0, 0.0).size(side, side).glyph_run(r))));
        }
        out
    }

    fn draw_sample(&mut self) -> Vec<El> {
        let (y, high, size, ink) = (self.scrolls[0].y, self.area[1], self.size, self.ink());
        let (typing, cursor, at) = (self.typing, self.cursor, self.selected());
        let wide = self.area[0];
        let Some(l) = self.layout() else { return Vec::new() };
        let mut shape = Shape::new();
        for [x, top, w, h] in if at.is_empty() { Vec::new() } else { l.boxes(at.start, at.end) } {
            shape = shape.rect([x + INSET, top + INSET - y, w, h], Color::srgb(0x2f7bf6).alpha(0.3));
        }
        if typing && at.is_empty() {
            let (n, x) = l.place(cursor);
            if let Some(line) = l.lines.get(n) {
                shape = shape.rect([x + INSET - 0.75, line.top + INSET - y, 1.5, line.high], ink);
            }
        }
        // Letters can reach far out of their line.
        let seen = |l: &&super::layout::Line| l.top + l.high * 2.0 + INSET - y > 0.0 && l.top - l.high + INSET - y < high;
        let lines: Vec<(usize, f32, f32, Arc<[ExternalGlyph]>)> =
            l.lines.iter().enumerate().filter(|(_, l)| seen(l)).map(|(i, l)| (i, l.top, l.high, l.glyphs.clone())).collect();
        let mut out = vec![el().key("marks").absolute(0.0, 0.0).w_full().h_full().inert().instant_changes().shape(shape)];
        for (i, top, high, glyphs) in lines {
            let one = el().key(format!("line-{i}")).absolute(INSET, top + INSET - y).size(wide, high).instant_changes();
            out.extend(self.run(size, glyphs).map(|r| one.glyph_run(r)));
        }
        out
    }

    fn bar(&mut self, id: PaneId, k: &Kit) -> Option<El> {
        let (room, all) = (self.area[1], self.high());
        if room < HANDLE * 2.0 || all <= room + 1.0 {
            return None;
        }
        let long = (room / all * room).max(HANDLE);
        let top = self.scroll().y / (all - room) * (room - long);
        let shade = k.alpha(k.c.text_base, if self.dragging.is_some() { 0.55 } else { 0.3 });
        let face = el().absolute(2.0, 2.0).size(BAR - 4.0, long - 4.0).radius(3.0).fill(shade);
        let pull = move |s: &mut State, d: &mut Drag, _: &mut Tx| {
            with(s, id, |s| match d.phase {
                Phase::Down => s.dragging = Some(s.scroll().y),
                Phase::Move => {
                    let Some(from) = s.dragging else { return };
                    *s.scroll() = Scroll { y: from + d.dy / (room - long) * (all - room), goal: None };
                    s.keep_in();
                }
                Phase::Up => s.dragging = None,
            });
        };
        let at = [self.area[0] - BAR, top];
        Some(
            el().key("font-bar").role("scrollbar").label("Scroll").absolute(at[0], at[1]).size(BAR, long).instant_changes().on_drag(pull).child(face),
        )
    }
}

#[cfg(not(target_os = "macos"))]
fn with(s: &mut State, id: PaneId, f: impl FnOnce(&mut Sheet)) {
    if let Some(v) = crate::font::view_of(s, id) {
        f(&mut v.0.borrow_mut());
    }
}

#[cfg(target_os = "macos")]
fn with(_: &mut State, _: PaneId, _: impl FnOnce(&mut Sheet)) {}

impl View {
    pub fn new(_: &NativeView, read: Read, _: Waker) -> Option<View> {
        let cells = read.cells.clone();
        Some(View(RefCell::new(Sheet {
            read,
            set: None,
            face: 0,
            shown: cells.to_vec(),
            cells,
            needle: String::new(),
            picked: None,
            grid: false,
            size: 48.0,
            paint: Paint::default(),
            area: [0.0; 2],
            scrolls: [Scroll::default(); 2],
            dragging: None,
            clock: 0.0,
            text: String::new(),
            typed: false,
            typing: false,
            cursor: 0,
            from: 0,
            laid: None,
        })))
    }

    fn sheet(&self) -> RefMut<'_, Sheet> {
        self.0.borrow_mut()
    }

    /// Shows a face with values for its axes, and with features on or off that aren't as the font has them.
    pub fn face(&self, face: usize, axes: &[(u32, f32)], features: &[(String, bool)]) {
        let mut s = self.sheet();
        let other = s.set.is_none() || s.face != face as u32;
        s.set = Set::new(s.read.font.clone(), face as u32, axes, features);
        s.laid = None;
        if !other {
            return;
        }
        s.face = face as u32;
        s.cells = if face == 0 { s.read.cells.clone() } else { s.set.as_ref().and_then(Set::file).map_or(Arc::from([]), |f| cells(&f)) };
        s.filter();
        if !s.typed {
            s.text = s.words();
            (s.cursor, s.from) = (0, 0);
        }
    }

    pub fn show(&self, _: bool, grid: bool, paint: Paint, size: f32) {
        let mut s = self.sheet();
        // What is in the middle stays there.
        let by = if s.grid == grid && s.size > 0.0 { size / s.size } else { 1.0 };
        (s.grid, s.paint, s.size) = (grid, paint, size);
        if by != 1.0 {
            let half = s.area[1] / 2.0;
            let y = (s.scroll().y + half) * by - half;
            *s.scroll() = Scroll { y, goal: None };
        }
        s.keep_in();
    }

    /// Leaves only the characters that `text` names, by itself, as `U+41` or by a part of a name.
    pub fn find(&self, text: &str) {
        let mut s = self.sheet();
        s.needle = text.into();
        s.filter();
    }

    /// Moves the pick in the grid: `l`, `r`, `u` and `d`.
    pub fn step(&self, way: char) {
        let mut s = self.sheet();
        let across = s.across() as isize;
        let by = match way {
            'l' => -1,
            'r' => 1,
            'u' => -across,
            _ => across,
        };
        let to = s.picked.map_or(0, |p| p as isize + by);
        s.pick(to);
    }

    pub fn now(&self) -> Now {
        let s = self.sheet();
        let picked = s.picked.and_then(|i| {
            let c = *s.shown.get(i)?;
            let named = || names::glyph(&s.set.as_ref()?.file()?, GlyphId::new(c.1));
            let name = names::character(c.0).filter(|_| c.0 > 0).or_else(named).unwrap_or_else(|| "Glyph without a name".into());
            Some(Picked { at: i, character: char::from_u32(c.0).filter(|_| c.0 > 0), glyph: c.1.into(), name })
        });
        Now { shown: s.shown.len(), picked }
    }

    /// A key for the text, once it has been clicked, or for scrolling.
    pub fn key(&self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let mut s = self.sheet();
        if s.typing && !s.grid {
            return s.type_key(ev, tx);
        }
        let room = s.area[1] * 0.9;
        let by = match ev.key {
            Key::PageUp => -room,
            Key::PageDown => room,
            Key::Home => -1e9,
            Key::End => 1e9,
            Key::Up if !s.grid => -60.0,
            Key::Down if !s.grid => 60.0,
            _ => return false,
        };
        let now = s.scroll();
        now.goal = Some(now.goal.unwrap_or(now.y) + by);
        s.keep_in();
        true
    }

    pub fn paste(&self, text: &str) -> bool {
        let mut s = self.sheet();
        let on = s.typing && !s.grid;
        if on {
            s.put(text);
        }
        on
    }

    /// Runs before each frame.
    pub fn frame(&self, now: f64, tx: &mut Tx) -> bool {
        let mut s = self.sheet();
        let past = (now - s.clock).clamp(0.0, 0.1) as f32;
        s.clock = now;
        let scroll = s.scroll();
        let Some(to) = scroll.goal else { return false };
        let far = to - scroll.y;
        scroll.y += far * (1.0 - (-past * 18.0).exp());
        if far.abs() < 0.5 {
            *scroll = Scroll { y: to, goal: None };
        }
        tx.wake_at(now);
        true
    }

    /// Puts the font in `el`, which fills the panel.
    pub fn under(&self, el_: El, _: &NativeView, id: PaneId, k: &Kit) -> El {
        let mut s = self.sheet();
        let sized = move |s: &mut State, r: [f32; 4], tx: &mut Tx| {
            with(s, id, |s| {
                if s.area != [r[2], r[3]] {
                    s.area = [r[2], r[3]];
                    s.keep_in();
                    tx.wake_at(0.0);
                }
            });
        };
        let back = s.paint.sheet_or(0xffffff, 0x1c1c1f);
        let page = el_.fill(back).clip_rounded(0.0).on_layout_tx(sized);
        if s.area[0] < 1.0 {
            return page;
        }
        let parts = if s.grid { s.draw_grid() } else { s.draw_sample() };
        let glass = el()
            .key("font-glass")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .cursor(if s.grid { Cursor::Default } else { Cursor::Text })
            .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
                if d.phase == Phase::Down {
                    let w = s.window_of(tx.window_key());
                    s.use_pane(w, id);
                }
                with(s, id, |s| s.drag(d.phase, [d.x, d.y], d.clicks, d.dx.hypot(d.dy) > 2.0));
            })
            .on_wheel(move |s: &mut State, ev: WheelEvent, _| {
                with(s, id, |s| {
                    let now = s.scroll();
                    if ev.precise {
                        *now = Scroll { y: now.y - ev.dy, goal: None };
                    } else {
                        now.goal = Some(now.goal.unwrap_or(now.y) - ev.dy);
                    }
                    s.keep_in();
                });
                true
            });
        page.children(parts).child(glass).children(s.bar(id, k))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHAPES: &[u8] = include_bytes!("../../../samples/shapes.ttf");

    fn view(bytes: &[u8], grid: bool) -> View {
        let v = View::new(&NativeView::new(), Read::open(bytes).unwrap().0, Arc::new(|| {})).unwrap();
        v.face(0, &[], &[]);
        v.show(true, grid, Paint::default(), 48.0);
        v.sheet().area = [600.0, 400.0];
        v
    }

    fn inter() -> View {
        view(rune_text_fonts::fonts::default_fonts::native_inter_bytes(0), false)
    }

    fn click(s: &mut Sheet, x: f32, y: f32, clicks: u32) {
        s.drag(Phase::Down, [x, y], clicks, false);
        s.drag(Phase::Up, [x, y], clicks, false);
    }

    #[test]
    fn a_sample_is_typed_over() {
        let v = inter();
        let s = &mut *v.sheet();
        assert!(s.text.starts_with("The quick brown fox"));
        click(s, INSET + 1.0, INSET + 10.0, 2);
        assert_eq!(&s.text[s.selected()], "The");
        s.put("A\u{7}\r\n");
        assert!(s.text.starts_with("A\n quick"));
        let back = s.beside(true);
        assert_eq!((s.cursor, back), (2, 1));
        (s.from, s.cursor) = (0, s.text.len());
        s.put("ab");
        assert_eq!((&*s.text, s.cursor, s.typed), ("ab", 2, true));
        s.put(&"x".repeat(LONGEST));
        assert_eq!(s.text, "ab");
    }

    #[test]
    fn characters_are_found_and_picked() {
        let v = inter();
        v.show(true, true, Paint::default(), 48.0);
        let all = v.now().shown;
        assert!(all > 1000);
        for (needle, wants) in [("A", 'A'), ("u+e9", 'é'), ("latin capital letter q", 'Q')] {
            v.find(needle);
            let now = v.now();
            assert!(now.shown < 40 && v.sheet().shown.iter().any(|c| c.0 == wants as u32), "{needle}");
        }
        v.find("A");
        let picked = v.now().picked.unwrap();
        assert_eq!((picked.character, &*picked.name), (Some('A'), "LATIN CAPITAL LETTER A"));
        v.find("");
        assert_eq!(v.now().shown, all);
        for way in ['r', 'r', 'd', 'u', 'l'] {
            v.step(way);
        }
        assert_eq!(v.now().picked.unwrap().at, 0);
        (0..400).for_each(|_| v.step('d'));
        assert_eq!(v.now().picked.unwrap().at, all - 1);
        let s = &mut *v.sheet();
        let last = s.scrolls[1].y;
        s.scrolls[1].y = f32::MAX;
        s.keep_in();
        assert!((s.scrolls[1].y - last).abs() < 1.0);
    }

    #[test]
    fn a_font_with_few_characters_shows_them() {
        let v = view(SHAPES, false);
        assert!(!v.sheet().text.is_empty());
        v.find("nothing has this name");
        assert_eq!(v.now().shown, 0);
        v.step('r');
        assert!(v.now().picked.is_none());
    }

    #[test]
    fn damaged_fonts_never_stop_the_window() {
        let inter = rune_text_fonts::fonts::default_fonts::native_inter_bytes(0);
        let k = Kit::neutral(false);
        for (whole, tries) in [(SHAPES, 200), (&inter[..], 15)] {
            for n in 0..tries {
                let mut bad = whole.to_vec();
                // The first bytes say where the tables are, so most changes are after them.
                bad.iter_mut().skip(if n % 5 == 0 { 12 } else { 300 } + n).step_by(97 + n * 31 % 4001).for_each(|b| *b ^= (n as u8) | 1);
                let _ = super::super::small::picture(&bad, 48);
                let Ok((read, faces)) = Read::open(&bad) else { continue };
                let v = View::new(&NativeView::new(), read, Arc::new(|| {})).unwrap();
                let axes: Vec<(u32, f32)> = faces[0].axes.iter().map(|a| (a.tag, a.most)).collect();
                v.face(0, &axes, &[("liga".into(), false)]);
                v.sheet().area = [600.0, 400.0];
                for grid in [false, true] {
                    v.show(true, grid, Paint { dark: true, ..Paint::default() }, 48.0);
                    v.step('r');
                    v.now();
                    let _ = v.under(el(), &NativeView::new(), PaneId::default(), &k);
                }
                v.find("a");
            }
        }
    }
}
