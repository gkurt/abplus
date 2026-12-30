//! Reads `.doc`, from Microsoft's description of the format ([MS-DOC]). The core takes its streams out of the file.

use std::rc::Rc;

use super::{Align, Count, DAMAGED, Flow, Item, LOCKED, Look, Paper, Para, dot, encoded, link, stream};

fn part(b: &[u8], at: usize, length: usize) -> Option<&[u8]> {
    b.get(at..at.checked_add(length)?)
}

fn u16_at(b: &[u8], at: usize) -> Option<usize> {
    Some(usize::from(u16::from_le_bytes(part(b, at, 2)?.try_into().ok()?)))
}

fn u32_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(part(b, at, 4)?.try_into().ok()?) as usize)
}

/// Text of two bytes for each unit.
fn wide(b: &[u8]) -> String {
    let units: Vec<u16> = b.as_chunks::<2>().0.iter().map(|u| u16::from_le_bytes(*u)).collect();
    String::from_utf16_lossy(&units)
}

/// The changes in a list of properties: what each changes, and to what.
struct Changes<'a>(&'a [u8]);

impl<'a> Iterator for Changes<'a> {
    type Item = (u16, &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        let code = u16_at(self.0, 0)? as u16;
        let first = usize::from(*self.0.get(2)?);
        let (from, length) = match code >> 13 {
            0 | 1 => (2, 1),
            2 | 4 | 5 => (2, 2),
            3 => (2, 4),
            7 => (2, 3),
            _ if code == 0xd608 => (4, u16_at(self.0, 2)?.saturating_sub(1)),
            // Tabs can be longer than a byte says, and nothing here needs what follows them.
            _ if code == 0xc615 && first == 255 => return None,
            _ => (3, first),
        };
        let out = (code, part(self.0, from, length)?);
        self.0 = &self.0[from + length..];
        Some(out)
    }
}

/// Part of the bytes of the text, and what is said about it.
struct Range<'a> {
    from: usize,
    to: usize,
    /// The style, for a paragraph.
    style: usize,
    changes: &'a [u8],
}

struct Style<'a> {
    base: usize,
    level: u8,
    para: &'a [u8],
    text: &'a [u8],
}

struct Level {
    /// None for a dot.
    count: Option<Count>,
    from: usize,
    /// Characters below nine stand for the numbers of the levels.
    text: Vec<char>,
    para: Vec<u8>,
}

#[derive(Default)]
struct Lists {
    all: Vec<(usize, Vec<Level>)>,
    /// Which list each paragraph's number means, from 1.
    used: Vec<usize>,
    counts: Vec<[usize; 9]>,
}

struct Doc<'a> {
    styles: Vec<Option<Style<'a>>>,
    fonts: Vec<Rc<str>>,
    lists: Lists,
}

pub fn read(b: &[u8]) -> Result<Paper, String> {
    let main = stream(b, "WordDocument")?;
    let flags = u16_at(&main, 10).filter(|_| u16_at(&main, 0) == Some(0xa5ec)).ok_or(DAMAGED)?;
    if flags & 0x100 != 0 {
        return Err(LOCKED.into());
    }
    if u16_at(&main, 2).is_some_and(|v| v < 0xc1) {
        return Err("This document is from Word 95 or older, which can't be read".into());
    }
    let table = stream(b, if flags & 0x200 != 0 { "1Table" } else { "0Table" })?;
    text(&main, &table).ok_or_else(|| DAMAGED.into())
}

/// One of the parts that the start of the file lists by number.
fn listed<'a>(main: &[u8], table: &'a [u8], n: usize) -> Option<&'a [u8]> {
    part(table, u32_at(main, 154 + n * 8)?, u32_at(main, 158 + n * 8)?)
}

/// The ranges of characters or paragraphs, which are in pages of 512 bytes.
fn ranges<'a>(main: &'a [u8], pages: &[u8], paragraphs: bool) -> Vec<Range<'a>> {
    let mut out = Vec::new();
    let count = pages.len().saturating_sub(4) / 8;
    for i in 0..count {
        let Some(page) = u32_at(pages, (count + 1 + i) * 4).and_then(|p| part(main, (p & 0x3f_ffff) * 512, 512)) else { continue };
        let many = usize::from(page[511]);
        for k in 0..many {
            let each = if paragraphs { 13 } else { 1 };
            let (Some(from), Some(to), Some(at)) =
                (u32_at(page, k * 4), u32_at(page, k * 4 + 4), page.get((many + 1) * 4 + k * each).map(|w| usize::from(*w) * 2))
            else {
                break;
            };
            let first = page.get(at).map_or(0, |n| usize::from(*n));
            let changes = match (at, paragraphs) {
                (0, _) => None,
                (_, false) => part(page, at + 1, first),
                (_, true) if first == 0 => page.get(at + 1).and_then(|n| part(page, at + 2, usize::from(*n) * 2)),
                (_, true) => part(page, at + 1, first * 2 - 1),
            };
            let changes = changes.unwrap_or_default();
            let (style, changes) = if paragraphs { (u16_at(changes, 0).unwrap_or(0), changes.get(2..).unwrap_or_default()) } else { (0, changes) };
            if from < to {
                out.push(Range { from, to, style, changes });
            }
        }
    }
    out.sort_by_key(|r| r.from);
    out
}

fn found<'a, 'b>(all: &'a [Range<'b>], at: usize) -> Option<&'a Range<'b>> {
    all.get(all.partition_point(|r| r.from <= at).checked_sub(1)?).filter(|r| at < r.to)
}

fn styles(b: &[u8]) -> Option<Vec<Option<Style<'_>>>> {
    let head = u16_at(b, 0)?;
    let (count, first) = (u16_at(b, 2)?, u16_at(b, 4)?);
    let mut at = 2 + head;
    let mut out = Vec::new();
    for _ in 0..count.min(4096) {
        let Some(length) = u16_at(b, at) else { break };
        let whole = part(b, at + 2, length).unwrap_or_default();
        at += 2 + length + length % 2;
        let read = || {
            let (sti, kind, parts) = (u16_at(whole, 0)? & 0xfff, u16_at(whole, 2)?, u16_at(whole, 4)? & 15);
            let mut s = Style { base: kind >> 4, level: if (1..=9).contains(&sti) { sti.min(6) as u8 } else { 0 }, para: &[], text: &[] };
            let mut at = first + 2 + u16_at(whole, first)? * 2 + 2;
            let mut next = || {
                at += at % 2;
                let length = u16_at(whole, at)?;
                at += 2 + length;
                part(whole, at - length, length)
            };
            match kind & 15 {
                1 if parts >= 2 => {
                    s.para = next()?.get(2..).unwrap_or_default();
                    s.text = next()?;
                }
                2 => s.text = next()?,
                _ => {}
            }
            Some(s)
        };
        out.push(read());
    }
    Some(out)
}

fn fonts(b: &[u8]) -> Option<Vec<Rc<str>>> {
    let mut at = 4;
    let mut out = Vec::new();
    for _ in 0..u16_at(b, 0)? {
        let Some(length) = b.get(at).map(|n| usize::from(*n)) else { break };
        let name = wide(part(b, at + 40, length.saturating_sub(39)).unwrap_or_default());
        out.push(name.split('\0').next().unwrap_or_default().into());
        at += 1 + length;
    }
    Some(out)
}

/// `after` is what follows the list of lists: their levels.
fn lists(b: &[u8], after: &[u8], used: &[u8]) -> Option<Lists> {
    let mut out = Lists::default();
    let mut at = 0;
    for i in 0..u16_at(b, 0)? {
        let Some(head) = part(b, 2 + i * 28, 28) else { break };
        let mut levels = Vec::new();
        for _ in 0..if head[26] & 1 != 0 { 1 } else { 9 } {
            let Some(l) = part(after, at, 28) else { break };
            let (text, para) = (usize::from(l[24]), usize::from(l[25]));
            let name = at + 28 + para + text;
            let long = u16_at(after, name)?;
            let count = match l[4] {
                0 | 22 => Some(Count::Digits),
                1 => Some(Count::Roman { large: true }),
                2 => Some(Count::Roman { large: false }),
                3 => Some(Count::Letters { large: true }),
                4 => Some(Count::Letters { large: false }),
                _ => None,
            };
            let said = part(after, name + 2, long * 2)?;
            levels.push(Level {
                count,
                from: u32_at(l, 0)?.min(1 << 24),
                text: wide(said).chars().collect(),
                para: part(after, at + 28, para)?.to_vec(),
            });
            at = name + 2 + long * 2;
        }
        out.all.push((u32_at(head, 0)?, levels));
    }
    for i in 0..u32_at(used, 0)?.min(used.len() / 16) {
        let id = u32_at(used, 4 + i * 16)?;
        out.used.push(out.all.iter().position(|l| l.0 == id).unwrap_or(usize::MAX));
    }
    out.counts = vec![[0; 9]; out.all.len()];
    Some(out)
}

impl Lists {
    /// The mark of the next item, and the place of its paragraph.
    fn next(&mut self, list: usize, deep: usize) -> Option<(Item, &[u8])> {
        let i = *self.used.get(list.checked_sub(1)?)?;
        let levels = &self.all.get(i)?.1;
        let deep = deep.min(levels.len().checked_sub(1)?);
        let (level, counts) = (&levels[deep], &mut self.counts[i]);
        counts[deep] = if counts[deep] == 0 { level.from.max(1) } else { counts[deep] + 1 };
        counts[deep + 1..].fill(0);
        let Some(count) = level.count else {
            let mark = level.text.first().map(|c| dot(*c).to_string())?;
            return Some((Item { deep, number: None, mark }, &level.para));
        };
        let mut mark = String::new();
        for c in &level.text {
            match *c as usize {
                n @ 0..=8 => mark += &levels.get(n).and_then(|l| l.count).unwrap_or(count).say(counts[n].max(1)),
                _ => mark.push(*c),
            }
        }
        Some((Item { deep, number: Some(counts[deep]), mark }, &level.para))
    }
}

/// What is said of a paragraph besides how it looks.
#[derive(Clone, Copy, Default)]
struct Place {
    in_table: bool,
    row_ends: bool,
    /// The number of a list, or 0.
    list: usize,
    deep: usize,
}

fn short(b: &[u8]) -> i16 {
    b.first_chunk().map_or(0, |b| i16::from_le_bytes(*b))
}

fn place(changes: &[u8], p: &mut Para, at: &mut Place) {
    for (code, v) in Changes(changes) {
        let (n, points) = (v.first().copied().unwrap_or(0), f32::from(short(v)) / 20.0);
        match code {
            0x2403 | 0x2461 => p.align = [Align::Start, Align::Centre, Align::End, Align::Both].get(usize::from(n)).copied().unwrap_or_default(),
            0x840f | 0x845e => p.left = points,
            0x840e | 0x845d => p.right = points,
            0x8411 | 0x8460 => p.first = points,
            0xa413 => p.before = points,
            0xa414 => p.after = points,
            0x2640 => p.level = if n < 9 { (n + 1).min(6) } else { 0 },
            0x2416 => at.in_table = n != 0,
            0x2417 | 0x244c => at.row_ends = n != 0,
            0x260a => at.deep = usize::from(n.min(8)),
            0x460b => at.list = usize::from(short(v) as u16),
            _ => {}
        }
    }
}

impl Doc<'_> {
    /// A style's own changes after those of the styles that it builds on.
    fn chain(&self, mut style: usize) -> Vec<&Style<'_>> {
        let mut out = Vec::new();
        while let Some(s) = self.styles.get(style).and_then(Option::as_ref).filter(|_| out.len() < 16) {
            out.push(s);
            style = s.base;
        }
        out.reverse();
        out
    }

    fn change(&self, changes: &[u8], look: &mut Look) {
        let base = look.clone();
        for (code, v) in Changes(changes) {
            let n = v.first().copied().unwrap_or(0);
            // 128 is as in the style, and 129 the opposite.
            let on = |was: bool| if n & 0x80 != 0 { was ^ (n & 1 != 0) } else { n != 0 };
            match code {
                0x4a30 => {
                    let style = usize::from(short(v) as u16);
                    self.chain(style).iter().for_each(|s| self.change(s.text, look));
                }
                0x0835 => look.bold = on(base.bold),
                0x0836 => look.italic = on(base.italic),
                0x0837 | 0x2a53 => look.strike = on(base.strike),
                0x083b => look.capitals = on(base.capitals),
                0x083c => look.hidden = on(base.hidden),
                0x2a3e => look.under = n != 0,
                0x4a43 => look.size = (f32::from(short(v)) / 2.0).clamp(1.0, 1000.0),
                0x4a4f => look.font = self.fonts.get(usize::from(short(v) as u16)).filter(|f| !f.is_empty()).cloned(),
                0x2a48 => look.raised = [0, 1, -1].get(usize::from(n)).copied().unwrap_or(0),
                0x2a42 => look.colour = of_number(n),
                0x2a0c => look.back = of_number(n),
                // Letters, what is behind them, and a pattern.
                0xca71 => look.back = v.get(4..8).filter(|c| c[3] == 0).map(|c| [c[0], c[1], c[2]]),
                0x6870 => look.colour = v.first_chunk::<4>().filter(|c| c[3] == 0).map(|c| [c[0], c[1], c[2]]),
                _ => {}
            }
        }
    }
}

/// The 16 colours of older versions.
fn of_number(n: u8) -> Option<[u8; 3]> {
    const ALL: [u32; 16] = [
        0, 0xff, 0xffff, 0xff00, 0xff_00ff, 0xff_0000, 0xff_ff00, 0xff_ffff, 0x80, 0x8080, 0x8000, 0x80_0080, 0x80_0000, 0x80_8000, 0x80_8080,
        0xc0_c0c0,
    ];
    let c = ALL.get(usize::from(n.checked_sub(1)?))?;
    Some([(c >> 16) as u8, (c >> 8) as u8, *c as u8])
}

/// Text, what is changed of how it looks, and where it leads.
type Said<'a> = (String, &'a [u8], Option<Rc<str>>);

fn text(main: &[u8], table: &[u8]) -> Option<Paper> {
    let part_of = |n| listed(main, table, n).unwrap_or_default();
    let all = part_of(73);
    let after = u32_at(main, 154 + 73 * 8).and_then(|at| table.get(at + all.len()..)).unwrap_or_default();
    let mut doc = Doc {
        styles: styles(part_of(1)).unwrap_or_default(),
        fonts: fonts(part_of(15)).unwrap_or_default(),
        lists: lists(all, after, part_of(74)).unwrap_or_default(),
    };
    let (letters, paragraphs) = (ranges(main, part_of(12), false), ranges(main, part_of(13), true));
    let end = u32_at(main, 76)?;
    let pieces = pieces(listed(main, table, 33)?)?;

    let mut flow = Flow::default();
    // The text of the paragraph so far. How it looks depends on the end of the paragraph too.
    let mut line: Vec<Said> = Vec::new();
    // Fields that are open: what they do, and whether what they show has begun.
    let mut fields: Vec<(String, bool, Option<Rc<str>>)> = Vec::new();
    for (from, to, at, small) in pieces {
        let each = if small { 1 } else { 2 };
        let (mut at, stop) = (at, at + to.min(end).saturating_sub(from) * each);
        while at < stop {
            let run = found(&letters, at);
            let next = letters.get(letters.partition_point(|r| r.from <= at)).map_or(stop, |r| r.from);
            let to = run.map_or(next, |r| r.to).min(stop);
            // A range can end inside a unit in a damaged file.
            let to = (at + (to - at).div_ceil(each) * each).min(stop);
            let bytes = part(main, at, to - at)?;
            let changes = run.map_or(&[][..], |r| r.changes);
            let said = if small { encoded(bytes, 1252) } else { wide(bytes) };
            let mut open = String::new();
            // Where each character is in the file, to find the paragraph that it ends.
            let mut place_of = at;
            for c in said.chars() {
                let here = place_of;
                place_of += if small { 1 } else { c.len_utf16() * 2 };
                let shown = fields.iter().all(|f| f.1);
                let to = fields.iter().rev().find_map(|f| f.2.clone());
                let mut keep = |open: &mut String| {
                    if !open.is_empty() {
                        line.push((std::mem::take(open), changes, to.clone()));
                    }
                };
                match c {
                    '\u{13}' => {
                        keep(&mut open);
                        fields.push((String::new(), false, None));
                        if fields.len() > super::DEEPEST {
                            return None;
                        }
                    }
                    '\u{14}' => {
                        if let Some(f) = fields.last_mut() {
                            let to = f.0.trim_start().strip_prefix("HYPERLINK").and_then(|t| t.split('"').nth(1));
                            (f.1, f.2) = (true, to.and_then(link));
                        }
                    }
                    '\u{15}' => {
                        keep(&mut open);
                        fields.pop();
                    }
                    _ if !shown => {
                        if let Some(f) = fields.last_mut().filter(|f| f.0.len() < 4096) {
                            f.0.push(c);
                        }
                    }
                    '\r' | '\u{7}' | '\u{c}' => {
                        let p = found(&paragraphs, here);
                        if c == '\u{c}' && p.is_some_and(|p| p.to != place_of) {
                            // A new page inside a paragraph.
                            open.push('\n');
                            continue;
                        }
                        keep(&mut open);
                        doc.end(std::mem::take(&mut line), p, c == '\u{7}', &mut flow);
                    }
                    '\u{b}' => open.push('\n'),
                    '\u{1e}' => open.push('\u{2011}'),
                    '\u{1f}' => open.push('\u{ad}'),
                    '\t' => open.push('\t'),
                    // Pictures, notes and drawings have such a place in the text.
                    '\0'..='\u{1f}' => {}
                    c => open.push(c),
                }
            }
            if !open.is_empty() {
                line.push((open, changes, fields.iter().rev().find_map(|f| f.2.clone())));
            }
            at = to;
        }
    }
    if !line.is_empty() {
        doc.end(line, None, false, &mut flow);
    }
    Some(flow.done())
}

/// Where the text is: the first and last character of each piece, its place in the file, and whether a character takes one byte.
fn pieces(b: &[u8]) -> Option<Vec<(usize, usize, usize, bool)>> {
    let mut at = 0;
    while b.get(at) == Some(&1) {
        at += 3 + u16_at(b, at + 1)?;
    }
    let list = part(b, at + 5, u32_at(b, at + 1).filter(|_| b.get(at) == Some(&2))?)?;
    let count = list.len().checked_sub(4)? / 12;
    let one = |i: usize| {
        let (from, to) = (u32_at(list, i * 4)?, u32_at(list, i * 4 + 4)?);
        let place = u32_at(list, (count + 1) * 4 + i * 8 + 2)?;
        let small = place & 0x4000_0000 != 0;
        let place = place & 0x3fff_ffff;
        (from <= to).then_some((from, to, if small { place / 2 } else { place }, small))
    };
    (0..count).map(one).collect()
}

impl Doc<'_> {
    fn end(&mut self, line: Vec<Said>, range: Option<&Range>, cell: bool, flow: &mut Flow) {
        let (mut p, mut at) = (Para::default(), Place::default());
        let (style, changes) = range.map_or((0, &[][..]), |r| (r.style, r.changes));
        let mut base = Look { size: 10.0, ..Look::default() };
        for s in self.chain(style) {
            place(s.para, &mut p, &mut at);
            self.change(s.text, &mut base);
        }
        p.level = p.level.max(self.styles.get(style).and_then(Option::as_ref).map_or(0, |s| s.level));
        let own = Changes(changes).any(|c| matches!(c.0, 0x840f | 0x845e));
        place(changes, &mut p, &mut at);
        if at.row_ends {
            flow.end_row();
            return;
        }
        for (text, changes, to) in line {
            let mut look = base.clone();
            self.change(changes, &mut look);
            look.link = to;
            p.push(&text, &look);
        }
        if !p.runs.is_empty()
            && let Some((item, changes)) = self.lists.next(at.list, at.deep)
        {
            let changes = changes.to_vec();
            p.item = Some(item);
            // The list says where its items are, unless the paragraph does.
            if !own {
                place(&changes, &mut p, &mut Place::default());
            }
        }
        flow.add(p, at.in_table || cell);
        if cell {
            flow.end_cell();
        }
    }
}
