//! The text of a page and where each letter of it is, for selecting, copying and finding. The page is gone through as it would be drawn,
//! which also shows how much there is on it and what can't be drawn as it should be.

use std::collections::HashSet;
use std::hash::{BuildHasherDefault, Hasher};
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hayro::hayro_interpret::font::{Glyph, GlyphId, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::{BfString, WritingMode};
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps, InterpreterCache, InterpreterSettings, SoftMask, interpret_page,
};
use hayro::kurbo::{BezPath, Point, Rect, Vec2};
use rune_unicode::{canonical_combining_class, to_nfd};

use super::doc::{Doc, Link};

/// Letters of a page, and everything that is drawn on it.
const LETTERS: usize = 400_000;
const THINGS: usize = 5_000_000;
/// Longer than this no page is gone through.
const TIME: Duration = Duration::from_secs(15);
/// How far letters go above and below their line, as parts of their size.
const ABOVE: f64 = 0.8;
const BELOW: f64 = 0.22;

const SEE_THROUGH: &str = "Some see-through parts of this page can look different";
pub const TOO_SLOW: &str = "There is too much on this page to show it";

#[derive(Clone, Debug)]
pub struct Letter {
    /// Its bytes in the text of the page. A letter of the file can stand for more than one.
    pub text: Range<u32>,
    pub row: u32,
    /// Left, top, right and bottom as it is shown.
    pub place: [f32; 4],
    /// Where it starts and ends along its row.
    along: [f32; 2],
}

/// Letters that follow each other on a line.
#[derive(Clone, Debug)]
pub struct Row {
    pub letters: Range<usize>,
    pub place: [f32; 4],
    /// The way that it is read.
    way: [f32; 2],
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    /// 0 without serifs, 1 with them, and 2 when all letters are as wide.
    pub face: u8,
}

#[derive(Default, Debug)]
pub struct Words {
    pub text: String,
    pub letters: Vec<Letter>,
    pub rows: Vec<Row>,
    pub links: Vec<Link>,
    /// What can't be drawn as it should be.
    pub notes: Vec<&'static str>,
    /// Why the page can't be shown.
    pub trouble: Option<&'static str>,
}

/// Several times faster than the hasher of the standard library, which took half of the time of a page.
#[derive(Default)]
struct Mix(u64);

impl Hasher for Mix {
    fn write(&mut self, bytes: &[u8]) {
        bytes.iter().for_each(|b| self.write_u32(u32::from(*b)));
    }

    fn write_u32(&mut self, n: u32) {
        self.0 = (self.0.rotate_left(23) ^ u64::from(n)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }

    fn write_i32(&mut self, n: i32) {
        self.write_u32(n.cast_unsigned());
    }

    fn finish(&self) -> u64 {
        self.0 ^ self.0 >> 29
    }
}

/// Ends the way through a page from inside.
struct Enough;

struct Tracer<'s> {
    out: Words,
    page: [f64; 2],
    until: Instant,
    go_on: &'s dyn Fn() -> bool,
    things: usize,
    missing: usize,
    /// Where letters are already. Some programs draw a letter twice to make it bold.
    seen: HashSet<(u32, i32, i32), BuildHasherDefault<Mix>>,
    line: Option<Line>,
    /// The groups that are open, and whether what is under them should show in them.
    groups: Vec<bool>,
}

/// The row that letters are added to.
struct Line {
    way: Vec2,
    /// How far the line is from the corner of the page, across its way.
    base: f64,
    end: f64,
    start: f64,
    size: f64,
    /// The text of each letter, whether a space comes before it in the file, and how far it is from the one before.
    said: Vec<(String, bool, f64)>,
    /// The file has a space after the last letter.
    space: bool,
}

impl Tracer<'_> {
    fn count(&mut self, by: usize) {
        self.things += by.max(1);
        if self.things > THINGS || self.things % 64 < by.max(1) && (Instant::now() > self.until || !(self.go_on)()) {
            resume_unwind(Box::new(Enough));
        }
    }

    fn blend(&mut self, how: BlendMode) {
        if how != BlendMode::Normal && self.groups.last() == Some(&true) {
            note(&mut self.out.notes, SEE_THROUGH);
        }
    }

    fn letter(&mut self, said: &str, from: Point, along: Vec2, size: f64, style: impl FnOnce() -> (bool, bool, u8)) {
        if !(size > 0.01 && size.is_finite() && from.is_finite() && along.is_finite()) || self.out.letters.len() >= LETTERS {
            return;
        }
        let long = along.hypot();
        let way = if long > 1e-6 { along / long } else { return };
        // Up from the line.
        let up = Vec2::new(way.y, -way.x) * size;
        let mut place = Rect::from_points(from + up * ABOVE, from - up * BELOW);
        for p in [from + along + up * ABOVE, from + along - up * BELOW] {
            place = place.union_pt(p);
        }
        if place.x1 < 0.0 || place.y1 < 0.0 || place.x0 > self.page[0] || place.y0 > self.page[1] {
            return;
        }
        if said.trim().is_empty() {
            if let Some(l) = &mut self.line {
                l.space = true;
            }
            return;
        }
        let cell = |v: f64| (v / (size * 0.04)).round() as i32;
        let first = said.chars().next().map_or(0, |c| c as u32);
        let (cx, cy) = (cell(from.x), cell(from.y));
        if (-1..=1).any(|x| (-1..=1).any(|y| self.seen.contains(&(first, cx + x, cy + y)))) {
            return;
        }
        self.seen.insert((first, cx, cy));
        let at = from.to_vec2().dot(way);
        if !self.line.as_ref().is_some_and(|l| l.takes(way, from, size)) {
            self.end_line();
            let (bold, italic, face) = style();
            let next = self.out.letters.len();
            let place = corners(place);
            self.out.rows.push(Row { letters: next..next, place, way: [way.x as f32, way.y as f32], size: size as f32, bold, italic, face });
        }
        let new = || Line { way, base: from.to_vec2().cross(way), end: at, start: at + long, size, said: Vec::new(), space: false };
        let line = self.line.get_or_insert_with(new);
        let gap = if at >= line.end - size * 0.3 { at - line.end } else { line.start - at - long };
        line.said.push((said.to_owned(), std::mem::take(&mut line.space), gap));
        (line.end, line.start, line.size) = (at + long, at, line.size.max(size));
        let row = self.out.rows.last_mut().expect("made with the line");
        row.letters.end += 1;
        row.place = around(row.place, corners(place));
        let row = self.out.rows.len() as u32 - 1;
        self.out.letters.push(Letter { text: 0..0, row, place: corners(place), along: [at as f32, (at + long) as f32] });
    }

    /// Writes the text of the line. Only now it can be told which gaps are between words.
    fn end_line(&mut self) {
        let Some(line) = self.line.take() else { return };
        let mut gaps: Vec<f64> = line.said.iter().skip(1).map(|s| s.2).collect();
        gaps.sort_by(f64::total_cmp);
        // Letters of a title can all be far from each other.
        let usual = if gaps.len() > 2 { gaps[gaps.len() / 2].max(0.0) } else { 0.0 };
        let wide = usual + line.size * 0.17;
        if !self.out.text.is_empty() {
            self.out.text.push('\n');
        }
        let first = self.out.letters.len() - line.said.len();
        for (i, (said, space, gap)) in line.said.iter().enumerate() {
            if i > 0 && (*space || *gap > wide) {
                self.out.text.push(' ');
            }
            let start = self.out.text.len() as u32;
            self.out.text.push_str(said);
            self.out.letters[first + i].text = start..self.out.text.len() as u32;
        }
    }
}

impl Line {
    /// Whether a letter goes on with a row.
    fn takes(&self, way: Vec2, from: Point, size: f64) -> bool {
        if self.way.dot(way) < 0.99 {
            return false;
        }
        let (at, off) = (from.to_vec2().dot(self.way), (from.to_vec2().cross(self.way) - self.base).abs());
        let (small, large) = (size.min(self.size), size.max(self.size));
        // Small letters above or below the line belong to it when they are right behind it.
        let near = off < small * 0.25 || off < large * 0.6 && small < large * 0.85 && (at - self.end).abs() < large * 0.5;
        // Hebrew and Arabic go the other way, letter by letter.
        near && (at > self.end - size * 0.5 || (at - self.start).abs() < size * 1.6 && at < self.start)
    }
}

fn corners(r: Rect) -> [f32; 4] {
    [r.x0 as f32, r.y0 as f32, r.x1 as f32, r.y1 as f32]
}

pub fn around(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

impl<'a> Device<'a> for Tracer<'_> {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, _: &DrawMode) {
        self.blend(props.blend_mode);
        self.count(path.elements().len() / 16);
    }

    fn push_clip_path(&mut self, clip: &ClipPath) {
        self.count(clip.path.elements().len() / 16);
    }

    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, how: BlendMode, isolated: bool, knockout: bool) {
        self.count(8);
        self.blend(how);
        self.groups.push(!isolated);
        if knockout {
            note(&mut self.out.notes, SEE_THROUGH);
        }
    }

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, mode: &DrawMode) {
        self.count(run.glyphs().len());
        let down = run.writing_mode() == WritingMode::Vertical;
        for g in run.glyphs() {
            let to = props.transform * g.transform();
            let [a, b, c, d, ..] = to.as_coeffs();
            let (across, up) = (Vec2::new(a, b) * 1000.0, Vec2::new(c, d) * 1000.0);
            let size = up.hypot();
            let wide = match &**g {
                Glyph::Outline(o) => o.advance_width(),
                Glyph::Type3(t) => t.advance_width(),
            };
            let said = g.as_unicode();
            if let Glyph::Outline(o) = &**g
                && o.glyph_id() == GlyphId::NOTDEF
                && !matches!(mode, DrawMode::Invisible)
                && !matches!(said, Some(BfString::Char(c)) if c.is_whitespace() || c.is_control())
            {
                self.missing += 1;
            }
            let from = to * Point::ZERO;
            let along = if down { -up } else { across * f64::from(wide.unwrap_or(500.0)) / 1000.0 };
            let style = || match &**g {
                Glyph::Outline(o) => o.font_data().map_or((false, false, 0), |f| {
                    let name = f.postscript_name.unwrap_or_default();
                    let face = if f.is_monospace { 2 } else { u8::from(f.is_serif) };
                    let bold = f.weight.is_some_and(|w| w >= 600) || name.contains("Bold");
                    (bold, f.is_italic || name.contains("Italic") || name.contains("Oblique"), face)
                }),
                Glyph::Type3(_) => (false, false, 0),
            };
            match said {
                Some(BfString::Char(c)) => {
                    let mut room = [0; 4];
                    match plain(c) {
                        Some(more) => self.letter(more, from, along, size, style),
                        None if c.is_control() || c == '\u{ad}' || c == '\u{feff}' => {}
                        None => self.letter(c.encode_utf8(&mut room), from, along, size, style),
                    }
                }
                Some(BfString::String(s)) => {
                    let s: String = s.chars().filter(|c| !c.is_control()).take(64).collect();
                    self.letter(&s, from, along, size, style);
                }
                None => {}
            }
        }
    }

    fn draw_image(&mut self, _: Image<'a, '_>, props: ImageDrawProps<'a>) {
        self.blend(props.blend_mode);
        self.count(8);
    }

    fn pop_clip(&mut self) {}

    fn pop_transparency_group(&mut self) {
        self.groups.pop();
    }
}

/// Letters that are one shape in old fonts.
fn plain(c: char) -> Option<&'static str> {
    Some(match c {
        'ﬀ' => "ff",
        'ﬁ' => "fi",
        'ﬂ' => "fl",
        'ﬃ' => "ffi",
        'ﬄ' => "ffl",
        'ﬅ' | 'ﬆ' => "st",
        '\u{a0}' => " ",
        _ => return None,
    })
}

pub fn note(notes: &mut Vec<&'static str>, what: &'static str) {
    if !notes.contains(&what) {
        notes.push(what);
    }
}

pub fn settings() -> InterpreterSettings {
    InterpreterSettings::default()
}

/// Goes through a page. `None` when `go_on` said no.
pub fn read<'d>(doc: &'d Doc, i: usize, cache: &InterpreterCache<'d>, go_on: &dyn Fn() -> bool) -> Option<Arc<Words>> {
    let failed = |trouble| Some(Arc::new(Words { trouble: Some(trouble), ..Words::default() }));
    let Some(page) = doc.page(i) else { return failed(DAMAGED) };
    let checked = catch_unwind(AssertUnwindSafe(|| doc.guard.check(page))).unwrap_or(Err(DAMAGED));
    if let Err(why) = checked {
        return failed(why);
    }
    let sheet = &doc.sheets[i];
    let mut t = Tracer {
        out: Words::default(),
        page: sheet.size,
        until: Instant::now() + TIME,
        go_on,
        things: 0,
        missing: 0,
        seen: HashSet::default(),
        line: None,
        groups: Vec::new(),
    };
    let done = catch_unwind(AssertUnwindSafe(|| {
        let area = Rect::new(0.0, 0.0, sheet.size[0], sheet.size[1]);
        let mut context = Context::new(sheet.matrix, area, cache, page.xref(), settings());
        interpret_page(page, &mut context, &mut t);
        doc.links(i)
    }));
    match done {
        Ok(links) => t.out.links = links,
        Err(e) if !e.is::<Enough>() => t.out.trouble = Some(DAMAGED),
        Err(_) if !go_on() => return None,
        Err(_) => t.out.trouble = Some(TOO_SLOW),
    }
    t.end_line();
    if t.missing > 0 {
        note(&mut t.out.notes, "Some letters are missing, because the file doesn't have their font");
    }
    t.out.text.shrink_to_fit();
    Some(Arc::new(t.out))
}

pub const DAMAGED: &str = "This page is damaged and can't be shown";

/// Letters as they are compared: without case and accents, and with one space for any number of them.
fn folded(c: char, out: &mut impl FnMut(char)) {
    if c.is_ascii() {
        return out(c.to_ascii_lowercase());
    }
    let mut room = [0; 4];
    for c in to_nfd(c.encode_utf8(&mut room)).chars().filter(|c| canonical_combining_class(*c) == 0) {
        // A capital İ becomes an i with a dot of its own.
        c.to_lowercase().filter(|c| canonical_combining_class(*c) == 0).for_each(&mut *out);
    }
}

pub fn needle(text: &str) -> Vec<char> {
    let mut out = Vec::new();
    for c in text.trim().chars() {
        match plain(c) {
            _ if c.is_whitespace() => {
                if out.last() != Some(&' ') {
                    out.push(' ');
                }
            }
            Some(more) => out.extend(more.chars()),
            None => folded(c, &mut |c| out.push(c)),
        }
    }
    out
}

impl Words {
    /// How much memory it takes.
    pub fn weight(&self) -> usize {
        self.text.capacity() + self.letters.capacity() * size_of::<Letter>() + self.rows.capacity() * size_of::<Row>() + self.links.len() * 96 + 200
    }

    /// The letters of each place with the text, which comes from `needle`.
    pub fn find(&self, needle: &[char], most: usize) -> Vec<Range<usize>> {
        if needle.is_empty() {
            return Vec::new();
        }
        let mut chars: Vec<(char, usize)> = Vec::with_capacity(self.text.len() + 8);
        let mut before = 0;
        for (i, l) in self.letters.iter().enumerate() {
            if l.text.start > before && !chars.is_empty() {
                chars.push((' ', i));
            }
            before = l.text.end;
            for c in self.text[l.text.start as usize..l.text.end as usize].chars() {
                if c.is_whitespace() { chars.push((' ', i)) } else { folded(c, &mut |c| chars.push((c, i))) }
            }
        }
        let mut out = Vec::new();
        let mut at = 0;
        while out.len() < most && at + needle.len() <= chars.len() {
            if chars[at..at + needle.len()].iter().zip(needle).all(|(a, b)| a.0 == *b) {
                out.push(chars[at].1..chars[at + needle.len() - 1].1 + 1);
                at += needle.len();
            } else {
                at += 1;
            }
        }
        out
    }

    /// The place between letters that is nearest to a point, counted in letters before it.
    pub fn caret(&self, [x, y]: [f32; 2]) -> usize {
        let away = |r: &Row| {
            let [l, t, rt, b] = r.place;
            let (dx, dy) = ((l - x).max(x - rt).max(0.0), (t - y).max(y - b).max(0.0));
            dx.hypot(dy * 5.0)
        };
        let Some(row) = self.rows.iter().min_by(|a, b| away(a).total_cmp(&away(b))) else { return 0 };
        let at = x * row.way[0] + y * row.way[1];
        let letters = &self.letters[row.letters.clone()];
        let nearest = letters.iter().enumerate().min_by(|(_, a), (_, b)| {
            let away = |l: &Letter| (l.along[0] - at).max(at - l.along[1]).max(0.0);
            away(a).total_cmp(&away(b))
        });
        nearest.map_or(0, |(i, l)| row.letters.start + i + usize::from(at > (l.along[0] + l.along[1]) / 2.0))
    }

    /// The letter under a point, for picking whole words and lines.
    fn under(&self, p: [f32; 2]) -> Option<usize> {
        let at = self.caret(p);
        let inside = |i: usize| self.letters.get(i).is_some_and(|l| l.place[0] <= p[0] && p[0] <= l.place[2]);
        [at, at.wrapping_sub(1)].into_iter().find(|i| inside(*i)).or(at.checked_sub(1)).or((!self.letters.is_empty()).then_some(0))
    }

    /// The word (2 clicks) or the row (3) at a point.
    pub fn piece(&self, p: [f32; 2], clicks: u32) -> Range<usize> {
        let Some(at) = self.under(p) else { return 0..0 };
        let row = &self.rows[self.letters[at].row as usize].letters;
        if clicks >= 3 {
            return row.clone();
        }
        let said = |i: usize| &self.text[self.letters[i].text.start as usize..self.letters[i].text.end as usize];
        let is_word = |i: usize| said(i).chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '\'' | '’'));
        if !is_word(at) {
            return at..at + 1;
        }
        let joined = |a: usize, b: usize| self.letters[a].text.end == self.letters[b].text.start;
        let (mut from, mut to) = (at, at + 1);
        while from > row.start && is_word(from - 1) && joined(from - 1, from) {
            from -= 1;
        }
        while to < row.end && is_word(to) && joined(to - 1, to) {
            to += 1;
        }
        from..to
    }

    /// The area of each row that some letters are on.
    pub fn areas(&self, letters: Range<usize>) -> Vec<[f32; 4]> {
        let mut out: Vec<(u32, [f32; 4])> = Vec::new();
        for l in &self.letters[letters.start.min(self.letters.len())..letters.end.min(self.letters.len())] {
            match out.last_mut() {
                Some((row, area)) if *row == l.row => *area = around(*area, l.place),
                _ => out.push((l.row, l.place)),
            }
        }
        out.into_iter().map(|(_, a)| a).collect()
    }

    pub fn said(&self, letters: Range<usize>) -> &str {
        let end = letters.end.min(self.letters.len());
        if letters.start >= end {
            return "";
        }
        &self.text[self.letters[letters.start].text.start as usize..self.letters[end - 1].text.end as usize]
    }
}
