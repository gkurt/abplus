//! Sets text in a font: which glyphs, where, and where the text cursor can be between them.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use rune::{ExternalFont, ExternalGlyph};
use rune_font::{
    Direction, F2Dot14, Feature, FontRef, GlyphId, ShapeOptions, ShaperData, ShaperInstance, Tag, UnicodeBuffer, guess_script_direction,
};
use rune_unicode::Script;

/// A face with the axes and features that are set.
pub struct Set {
    pub font: ExternalFont,
    pub face: u32,
    pub coords: Arc<[i16]>,
    axes: Vec<F2Dot14>,
    features: Vec<Feature>,
    shaper: ShaperData,
    /// As parts of the size.
    pub ascent: f32,
    pub descent: f32,
    gap: f32,
}

/// What stands for some letters of the text, which can't be taken apart.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    /// Bytes of the text.
    pub from: usize,
    pub to: usize,
    pub x: f32,
    pub wide: f32,
    pub back: bool,
}

pub struct Line {
    pub top: f32,
    pub high: f32,
    pub from: usize,
    pub to: usize,
    pub glyphs: Arc<[ExternalGlyph]>,
    /// In the order of the text.
    pub spots: Vec<Spot>,
}

pub struct Layout {
    pub lines: Vec<Line>,
    pub high: f32,
}

/// The letters of a spot, before it has a place.
struct Piece {
    from: usize,
    to: usize,
    wide: f32,
    back: bool,
    /// A line can end after it.
    ends: bool,
    space: bool,
    glyphs: Vec<(u16, f32, f32)>,
}

fn script_of(c: char) -> Option<Script> {
    Some(rune_unicode::lookup(c).script()).filter(|s| !s.is_neutral())
}

fn is_cjk(c: char) -> bool {
    script_of(c).is_some_and(Script::is_cjk)
}

/// Parts of a paragraph that are of one script and go one way.
fn runs(text: &str) -> Vec<(usize, usize, Tag, bool)> {
    let mut out: Vec<(usize, usize, Tag, bool)> = Vec::new();
    let (first, way) = guess_script_direction(text);
    let mut now = (first, way == Direction::Rtl);
    for (i, c) in text.char_indices() {
        let mut own = now;
        if let Some(s) = script_of(c) {
            let tag = guess_script_direction(c.encode_utf8(&mut [0; 4]));
            own = (Tag::new(s.iso15924_tag().map(|b| b.to_ascii_lowercase())), tag.1 == Direction::Rtl);
            if tag.0 != Tag::new(*b"latn") || s == Script::Latin {
                own.0 = tag.0;
            }
            now = own;
        } else if c.is_numeric() {
            // Numbers go from left to right in every script.
            own.1 = false;
        }
        match out.last_mut() {
            Some(r) if (r.2, r.3) == own => r.1 = i + c.len_utf8(),
            _ => out.push((i, i + c.len_utf8(), own.0, own.1)),
        }
    }
    out
}

impl Set {
    pub fn new(font: ExternalFont, face: u32, axes: &[(u32, f32)], features: &[(String, bool)]) -> Option<Set> {
        let bytes = font.data();
        let f = FontRef::from_index(bytes, face).ok()?;
        let mut coords = Vec::new();
        let set: Vec<(Tag, f32)> = axes.iter().map(|(t, v)| (Tag::from_u32(*t), *v)).collect();
        let _ = f.normalize_coords(&set, &mut coords);
        let m = f.scaled_metrics(None, &coords);
        let em = f32::from(m.units_per_em.max(1));
        let part = |v: f32| if v.is_finite() { (v / em).clamp(-4.0, 4.0) } else { 0.0 };
        let tag = |t: &str| t.as_bytes().first_chunk::<4>().map(|t| Tag::new(*t));
        Some(Set {
            coords: coords.iter().map(|c| c.to_raw()).collect(),
            shaper: ShaperData::new(&f),
            features: features.iter().filter_map(|(t, on)| Some(Feature::new(tag(t)?, u32::from(*on)))).collect(),
            axes: coords,
            ascent: part(m.ascent),
            descent: part(m.descent).abs(),
            gap: part(m.leading).max(0.0),
            font,
            face,
        })
    }

    pub fn file(&self) -> Option<FontRef<'_>> {
        FontRef::from_index(self.font.data(), self.face).ok()
    }

    /// How wide a glyph is, as a part of the size.
    pub fn wide(&self, glyph: u16) -> f32 {
        let wide = self.file().and_then(|f| {
            let em = f32::from(f.head().ok()?.units_per_em.max(1));
            f.advance_width(GlyphId::new(glyph), Some(em), &self.axes).map(|w| w / em)
        });
        wide.filter(|w| w.is_finite()).unwrap_or(0.0)
    }

    fn pieces(&self, text: &str, start: usize, size: f32) -> Vec<Piece> {
        let Some(f) = self.file() else { return Vec::new() };
        let em = f32::from(f.head().map_or(1000, |h| h.units_per_em).max(1));
        let by = size / em;
        let instance = ShaperInstance::from_coords(&f, &self.axes);
        let shaper = self.shaper.shaper(&f).instance(Some(&instance)).build();
        let mut out = Vec::new();
        for (from, to, script, back) in runs(text) {
            let part = &text[from..to];
            let mut buffer = UnicodeBuffer::new();
            // Tabs and the like have no glyph.
            part.char_indices().for_each(|(i, c)| buffer.add(if c.is_control() { ' ' } else { c }, i as u32));
            buffer.set_script(script);
            buffer.set_direction(if back { Direction::Rtl } else { Direction::Ltr });
            let options = ShapeOptions::new().features(&self.features);
            // A damaged font can have rules that make no sense.
            let shaped = catch_unwind(AssertUnwindSafe(|| shaper.try_shape(buffer, options).ok())).ok().flatten();
            let Some(shaped) = shaped else { continue };
            let mut glyphs: Vec<_> = shaped.glyph_infos().iter().zip(shaped.glyph_positions()).collect();
            // They come as they are seen.
            if back {
                glyphs.reverse();
            }
            let first = out.len();
            for same in glyphs.chunk_by(|a, b| a.0.cluster == b.0.cluster) {
                let at = from + (same[0].0.cluster as usize).min(part.len());
                let mut piece = Piece { from: start + at, to: 0, wide: 0.0, back, ends: false, space: false, glyphs: Vec::new() };
                let seen: Vec<_> = if back { same.iter().rev().collect() } else { same.iter().collect() };
                for (info, p) in seen {
                    let x = piece.wide + p.x_offset as f32 * by;
                    piece.glyphs.push((info.glyph_id as u16, x, -(p.y_offset as f32) * by));
                    piece.wide += p.x_advance as f32 * by;
                }
                out.push(piece);
            }
            for i in first..out.len() {
                out[i].to = out.get(i + 1).map_or(start + to, |p| p.from).max(out[i].from);
            }
        }
        out.retain(|p| p.to > p.from && p.wide.is_finite());
        for p in &mut out {
            let own = &text[p.from - start..p.to - start];
            p.space = own.chars().all(char::is_whitespace);
            p.ends = p.space || own.ends_with(['-', '–', '—']) || own.chars().next_back().is_some_and(is_cjk);
        }
        out
    }

    pub fn lay_out(&self, text: &str, size: f32, wide: f32) -> Layout {
        let high = ((self.ascent + self.descent + self.gap) * size).max(size * 0.5);
        let mut out = Layout { lines: Vec::new(), high: 0.0 };
        let mut start = 0;
        for paragraph in text.split('\n') {
            let back = guess_script_direction(paragraph).1 == Direction::Rtl;
            let mut pieces = self.pieces(paragraph, start, size);
            let end = start + paragraph.len();
            loop {
                // As many as fit, up to the last place where a line can end.
                let (mut x, mut count, mut last) = (0.0, 0, 0);
                for p in &pieces {
                    if x + p.wide > wide && !p.space && count > 0 {
                        break;
                    }
                    x += p.wide;
                    count += 1;
                    if p.ends {
                        last = count;
                    }
                }
                let whole = count == pieces.len();
                let rest = pieces.split_off(if whole || last == 0 { count } else { last });
                let to = rest.first().map_or(end, |p| p.from);
                let from = pieces.first().map_or(end, |p| p.from);
                out.lines.push(self.line(pieces, [from, to], back, wide, out.high, high, size));
                out.high += high;
                if rest.is_empty() {
                    break;
                }
                pieces = rest;
            }
            out.high += size * 0.35;
            start = end + 1;
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn line(&self, pieces: Vec<Piece>, [from, to]: [usize; 2], back: bool, wide: f32, top: f32, high: f32, size: f32) -> Line {
        let base = (self.ascent + self.gap / 2.0) * size;
        // Parts that go the same way stay together, and are put beside each other the way that the paragraph goes.
        let mut parts: Vec<Vec<Piece>> = Vec::new();
        for p in pieces {
            match parts.last_mut() {
                Some(l) if l[0].back == p.back => l.push(p),
                _ => parts.push(vec![p]),
            }
        }
        if back {
            parts.reverse();
        }
        for p in parts.iter_mut().filter(|p| p[0].back) {
            p.reverse();
        }
        let all: f32 = parts.iter().flatten().map(|p| p.wide).sum();
        let mut x = if back { (wide - all).max(0.0) } else { 0.0 };
        let (mut glyphs, mut spots) = (Vec::new(), Vec::new());
        for p in parts.into_iter().flatten() {
            glyphs.extend(p.glyphs.iter().map(|(id, dx, dy)| ExternalGlyph { glyph_id: *id, pos: [x + dx, base + dy] }));
            spots.push(Spot { from: p.from, to: p.to, x, wide: p.wide, back: p.back });
            x += p.wide;
        }
        spots.sort_by_key(|s| s.from);
        Line { top, high, from, to, glyphs: glyphs.into(), spots }
    }
}

impl Layout {
    fn line_of(&self, at: usize) -> usize {
        self.lines.partition_point(|l| l.from <= at).saturating_sub(1)
    }

    /// The line and the place across of the text cursor before a byte of the text.
    pub fn place(&self, at: usize) -> (usize, f32) {
        let n = self.line_of(at);
        let Some(line) = self.lines.get(n) else { return (0, 0.0) };
        let edge = |s: &Spot, end: bool| s.x + if end != s.back { s.wide } else { 0.0 };
        let x = match (line.spots.iter().find(|s| s.to > at), line.spots.last()) {
            (Some(s), _) => edge(s, false),
            (None, Some(s)) => edge(s, true),
            _ => 0.0,
        };
        (n, x)
    }

    /// The byte of the text that is nearest to a place.
    pub fn at(&self, x: f32, y: f32) -> usize {
        let n = self.lines.partition_point(|l| l.top + l.high <= y).min(self.lines.len().saturating_sub(1));
        let Some(line) = self.lines.get(n) else { return 0 };
        let far = |s: &&Spot| if x < s.x { s.x - x } else { (x - s.x - s.wide).max(0.0) };
        let Some(s) = line.spots.iter().min_by(|a, b| far(a).total_cmp(&far(b))) else { return line.from };
        let after = (x > s.x + s.wide / 2.0) != s.back;
        // The space at the end of a line that goes on belongs to this line.
        let last = s.to == line.to && self.lines.get(n + 1).is_some_and(|l| l.from == line.to);
        if after && !last { s.to } else { s.from }
    }

    /// The boxes that cover a part of the text: left, top, width and height.
    pub fn boxes(&self, from: usize, to: usize) -> Vec<[f32; 4]> {
        let mut out: Vec<[f32; 4]> = Vec::new();
        for l in self.lines.iter().filter(|l| l.from < to && l.to >= from) {
            let mut on: Vec<&Spot> = l.spots.iter().filter(|s| s.from < to && s.to > from).collect();
            on.sort_by(|a, b| a.x.total_cmp(&b.x));
            for s in on {
                match out.last_mut() {
                    Some(b) if b[1] == l.top && (b[0] + b[2] - s.x).abs() < 0.5 => b[2] = s.x + s.wide - b[0],
                    _ => out.push([s.x, l.top, s.wide, l.high]),
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set() -> Set {
        // Inter, which Rune brings, has many letters and features.
        Set::new(ExternalFont::from_arc_slice(rune_text_fonts::fonts::default_fonts::native_inter_bytes(0).clone()), 0, &[], &[]).unwrap()
    }

    #[test]
    fn text_is_set_in_lines() {
        let s = set();
        let text = "one two three\n\nfour";
        let one = s.lay_out(text, 20.0, 1000.0);
        assert_eq!(one.lines.iter().map(|l| (l.from, l.to)).collect::<Vec<_>>(), [(0, 13), (14, 14), (15, 19)]);
        let narrow = s.lay_out(text, 20.0, one.place(8).1 - 6.0);
        let ends: Vec<usize> = narrow.lines.iter().map(|l| l.to).collect();
        assert_eq!(&text[..ends[0]], "one ");
        assert_eq!(*ends.last().unwrap(), text.len());
        // Everything has a place, and each place leads back to it.
        for at in 0..=text.len() {
            let (n, x) = narrow.place(at);
            let l = &narrow.lines[n];
            assert_eq!(narrow.at(x + 0.01, l.top + 1.0), at, "{at}");
        }
        // Less room than a letter needs.
        assert_eq!(s.lay_out("abc", 20.0, 1.0).lines.len(), 3);
        assert_eq!(s.lay_out("", 20.0, 100.0).lines.len(), 1);
        assert_eq!(narrow.boxes(0, 3).len(), 1);
    }

    #[test]
    fn some_scripts_go_the_other_way() {
        let text = "אבג 12";
        let l = set().lay_out(text, 20.0, 500.0);
        let spots = &l.lines[0].spots;
        assert!(spots[0].x > spots[1].x && spots[1].x > spots[2].x, "{spots:?}");
        let digits = &spots[spots.len() - 2..];
        assert!(digits[0].x < digits[1].x && digits[1].x < spots[2].x, "{spots:?}");
        assert!((spots[0].x + spots[0].wide - 500.0).abs() < 0.1);
    }
}
