//! Reads Markdown into blocks, and notes which lines of the file each of them has.
//!
//! Every line belongs to a block or is empty, so that the file can be put together again from its own lines.

use std::fmt::Write as _;
use std::ops::Range;
use std::sync::Arc;

use rune_markdown::{Alignment, BlockQuoteKind, CodeBlockKind, Event, LinkType, Options, Parser, Tag, TagEnd};

use super::tree::{Atom, Block, Image, Kind, Link, Marks, Node, Side, What, runs, tidy};

/// Where the text of a line starts inside a list or a quote.
#[derive(Clone, Copy, Debug)]
struct Cut {
    byte: usize,
    column: usize,
    /// Columns of a tab that belong to the text.
    pad: usize,
}

/// The lines of a block, and in how many lists and quotes it is.
#[derive(Clone, Copy, Debug)]
pub struct Lines {
    pub first: usize,
    /// The line after the last one.
    pub end: usize,
    pub level: usize,
}

/// A Markdown file, read. A block's `id` is its place in `lines`.
pub struct Doc {
    pub text: String,
    pub blocks: Vec<Block>,
    pub lines: Vec<Lines>,
    starts: Vec<usize>,
    cuts: Vec<Vec<Cut>>,
}

/// An atom and where it is in the text.
#[derive(Clone, Debug)]
pub struct Spot {
    pub atom: Atom,
    pub from: usize,
    pub to: usize,
}

fn options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH
        | Options::ENABLE_GFM
}

fn is_blank(line: &str) -> bool {
    line.bytes().all(|b| matches!(b, b' ' | b'\t'))
}

impl Doc {
    /// `text` has plain line endings.
    pub fn read(text: String) -> Doc {
        let start = front(&text);
        read(text, start)
    }

    /// Text that is not the start of a file.
    pub fn part(text: String) -> Doc {
        read(text, 0)
    }

    pub fn line_count(&self) -> usize {
        self.starts.len()
    }

    fn line(&self, at: usize) -> &str {
        let end = self.starts.get(at + 1).map_or(self.text.len(), |n| n - 1);
        &self.text[self.starts[at]..end]
    }

    fn cut(&self, line: usize, level: usize) -> Cut {
        let zero = Cut { byte: 0, column: 0, pad: 0 };
        if level == 0 {
            return zero;
        }
        self.cuts[line].get(level - 1).or(self.cuts[line].last()).copied().unwrap_or(zero)
    }

    /// A line without what the outer `level` lists and quotes put before it.
    pub fn inside(&self, line: usize, level: usize) -> String {
        let cut = self.cut(line, level);
        format!("{}{}", " ".repeat(cut.pad), &self.line(line)[cut.byte..])
    }

    /// What the list or quote around `level` puts before a line.
    pub fn before(&self, line: usize, level: usize) -> String {
        let (outer, inner) = (self.cut(line, level), self.cut(line, level + 1));
        let part = &self.line(line)[outer.byte..inner.byte.max(outer.byte)];
        if outer.pad == 0 && !part.contains('\t') {
            return part.to_owned();
        }
        // Part of a tab can belong to the text.
        let wide = (inner.column - inner.pad).saturating_sub(outer.column - outer.pad);
        let lead = Doc::indent(part, Cut { byte: 0, ..outer });
        let mark = part.trim_matches([' ', '\t']).replace('\t', " ");
        format!("{:wide$}", format!("{}{mark}", " ".repeat(lead)))
    }

    /// The source of a block, without what is around it.
    pub fn source(&self, id: usize) -> String {
        let l = self.lines[id];
        (l.first..l.end).map(|i| self.inside(i, l.level)).collect::<Vec<_>>().join("\n")
    }

    fn line_of(&self, byte: usize) -> usize {
        self.starts.partition_point(|s| *s <= byte).saturating_sub(1)
    }

    /// The lines that a range of bytes has, without empty ones at its ends.
    fn extent(&self, range: &Range<usize>) -> (usize, usize) {
        let part = &self.text[range.clone()];
        let to = range.start + part.trim_end_matches([' ', '\t', '\n']).len();
        let first = self.line_of(range.start);
        (first, self.line_of(to.saturating_sub(1).max(range.start)) + 1)
    }

    /// Source that can go over lines.
    fn slice(&self, range: &Range<usize>, level: usize) -> String {
        let (first, last) = (self.line_of(range.start), self.line_of(range.end));
        if first == last || level == 0 {
            return self.text[range.clone()].to_owned();
        }
        let mut out = self.text[range.start..self.starts[first + 1] - 1].to_owned();
        for l in first + 1..=last {
            let whole = self.inside(l, level);
            let after = (self.starts[l] + self.line(l).len()).saturating_sub(range.end);
            let _ = write!(out, "\n{}", whole.get(..whole.len().saturating_sub(after)).unwrap_or_default());
        }
        out
    }

    /// Moves past up to `most` columns of white space.
    fn skip(line: &str, mut cut: Cut, most: usize) -> Cut {
        let mut left = most;
        while left > 0 {
            if cut.pad > 0 {
                let n = cut.pad.min(left);
                (cut.pad, left) = (cut.pad - n, left - n);
                continue;
            }
            match line.as_bytes().get(cut.byte) {
                Some(b' ') => (cut.byte, cut.column, left) = (cut.byte + 1, cut.column + 1, left - 1),
                Some(b'\t') => {
                    cut.pad = 4 - cut.column % 4;
                    (cut.byte, cut.column) = (cut.byte + 1, cut.column + cut.pad);
                }
                _ => break,
            }
        }
        cut
    }

    /// How many columns of white space there are.
    fn indent(line: &str, cut: Cut) -> usize {
        let mut column = cut.column;
        for b in line.as_bytes()[cut.byte..].iter() {
            match b {
                b' ' => column += 1,
                b'\t' => column += 4 - column % 4,
                _ => break,
            }
        }
        column - cut.column + cut.pad
    }

    fn push_cut(&mut self, line: usize, level: usize, cut: Cut) {
        let outer = self.cut(line, level);
        let all = &mut self.cuts[line];
        all.truncate(level);
        while all.len() < level {
            all.push(outer);
        }
        all.push(cut);
    }

    fn cut_quote(&mut self, first: usize, end: usize, level: usize) {
        for i in first..end {
            let (line, outer) = (self.line(i), self.cut(i, level));
            let mut cut = Doc::skip(line, outer, 3);
            if cut.pad == 0 && line.as_bytes().get(cut.byte) == Some(&b'>') {
                (cut.byte, cut.column) = (cut.byte + 1, cut.column + 1);
                cut = Doc::skip(line, cut, 1);
            } else {
                cut = outer;
            }
            self.push_cut(i, level, cut);
        }
    }

    fn cut_item(&mut self, first: usize, end: usize, level: usize) {
        let (line, outer) = (self.line(first), self.cut(first, level));
        let indent = Doc::indent(line, outer);
        let mut cut = Doc::skip(line, outer, indent);
        let digits = line.as_bytes()[cut.byte..].iter().take_while(|b| b.is_ascii_digit()).count();
        let marker = (digits + 1).min(line.len() - cut.byte);
        (cut.byte, cut.column) = (cut.byte + marker, cut.column + marker);
        let after = Doc::indent(line, cut);
        let gap = if is_blank(&line[cut.byte..]) || after > 4 { 1 } else { after };
        cut = Doc::skip(line, cut, gap);
        self.push_cut(first, level, cut);
        for i in first + 1..end {
            let (line, outer) = (self.line(i), self.cut(i, level));
            let room = Doc::indent(line, outer);
            let own = is_blank(&line[outer.byte..]) || room >= indent + marker + gap;
            let cut = if own { Doc::skip(line, outer, indent + marker + gap) } else { outer };
            self.push_cut(i, level, cut);
        }
    }

    fn note(&mut self, first: usize, end: usize, level: usize) -> Option<usize> {
        self.lines.push(Lines { first, end, level });
        Some(self.lines.len() - 1)
    }
}

/// The end of the facts at the start of a file, which stand between lines of dashes or pluses.
fn front(text: &str) -> usize {
    let Some(fence) = ["---\n", "+++\n"].into_iter().find(|f| text.starts_with(f)) else { return 0 };
    let mut at = fence.len();
    for (i, line) in text[at..].split_inclusive('\n').enumerate() {
        let bare = line.trim_end();
        if i == 0 && bare.is_empty() {
            return 0;
        }
        at += line.len();
        if bare == &fence[..3] || (bare == "..." && fence.starts_with('-')) {
            return if i == 0 { 0 } else { at };
        }
    }
    0
}

fn read(text: String, start: usize) -> Doc {
    let starts: Vec<usize> = std::iter::once(0).chain(text.match_indices('\n').map(|(i, _)| i + 1)).collect();
    let cuts = vec![Vec::new(); starts.len()];
    let mut doc = Doc { text: String::new(), blocks: Vec::new(), lines: Vec::new(), starts, cuts };
    let events: Vec<_> = Parser::new_ext(&text[start..], options()).into_offset_iter().map(|(e, r)| (e, r.start + start..r.end + start)).collect();
    // The events borrow from `text`, so the document has a copy.
    doc.text = text.clone();
    let from = doc.line_of(start);
    let mut out = Vec::new();
    if start > 0 {
        let id = doc.note(0, from, 0);
        out.push(Block { id, node: Node::Source { kind: Kind::Front, text: text[..start].trim_end().to_owned() } });
    }
    let count = doc.line_count();
    let mut r = Reading { doc: &mut doc, events: &events, at: 0, task: None };
    out.extend(r.blocks(0, from, count).0);
    doc.blocks = tidy(out);
    doc
}

struct Reading<'a, 'b> {
    doc: &'b mut Doc,
    events: &'b [(Event<'a>, Range<usize>)],
    at: usize,
    task: Option<bool>,
}

fn is_inline(e: &Event) -> bool {
    match e {
        Event::Start(t) => matches!(t, Tag::Emphasis | Tag::Strong | Tag::Strikethrough | Tag::Link { .. } | Tag::Image { .. }),
        Event::End(_) | Event::Rule | Event::Html(_) => false,
        _ => true,
    }
}

impl<'a> Reading<'a, '_> {
    fn next(&mut self) -> Option<&(Event<'a>, Range<usize>)> {
        self.at += 1;
        self.events.get(self.at - 1)
    }

    /// The blocks between two lines up to the end of what holds them, and whether one was a paragraph of its own.
    fn blocks(&mut self, level: usize, first: usize, end: usize) -> (Vec<Block>, bool) {
        let (mut out, mut loose) = (Vec::new(), false);
        let mut line = first;
        while let Some((event, range)) = self.events.get(self.at) {
            if matches!(event, Event::End(_)) {
                break;
            }
            let (event, range) = (event.clone(), range.clone());
            let (from, mut to) = self.doc.extent(&range);
            let mut from = from.max(line);
            if is_inline(&event) {
                let text = self.inline(level);
                let last = self.events[self.at - 1].1.end;
                to = self.doc.extent(&(range.start..last.max(range.start))).1;
                self.gaps(&mut out, level, line, from);
                line = to.max(from);
                if !text.is_empty() {
                    let id = self.doc.note(from, line, level);
                    out.push(Block { id, node: Node::Text(runs(text.into_iter().map(|s| s.atom))) });
                }
                continue;
            }
            self.at += 1;
            let node = match event {
                Event::Start(Tag::Paragraph | Tag::Heading { .. }) => {
                    let start = self.events.get(self.at).filter(|(e, _)| is_inline(e)).map(|(_, r)| r.start);
                    // Addresses of links can come right before a paragraph.
                    from = start.map_or(from, |s| self.doc.line_of(s)).max(from);
                    let whole = self.events.get(self.at).filter(|(e, r)| matches!(e, Event::DisplayMath(_)) && *r == range).is_some()
                        && matches!(self.events.get(self.at + 1), Some((Event::End(_), _)));
                    let text = runs(self.inline(level).into_iter().map(|s| s.atom));
                    let heading = if let Event::Start(Tag::Heading { level, .. }) = event { Some(level as u8) } else { None };
                    loose |= heading.is_none();
                    match heading {
                        Some(n) => Node::Heading(n, text),
                        None if whole => {
                            let text = (from..to).map(|i| self.doc.inside(i, level)).collect::<Vec<_>>().join("\n");
                            Node::Source { kind: Kind::Math, text }
                        }
                        None => Node::Text(text),
                    }
                }
                Event::Start(Tag::BlockQuote(kind)) => {
                    self.doc.cut_quote(from, to, level);
                    let id = self.doc.note(from, to, level);
                    let alert = kind.map(|k| match k {
                        BlockQuoteKind::Note => 0,
                        BlockQuoteKind::Tip => 1,
                        BlockQuoteKind::Important => 2,
                        BlockQuoteKind::Warning => 3,
                        BlockQuoteKind::Caution => 4,
                    });
                    // Its kind has a line of its own, which can come after empty ones.
                    let head = (from..to).find(|l| !is_blank(&self.doc.inside(*l, level + 1))).filter(|_| alert.is_some());
                    let (all, _) = self.blocks(level + 1, head.map_or(from, |l| l + 1), to);
                    self.at += 1;
                    self.gaps(&mut out, level, line, from);
                    line = to;
                    out.push(Block { id, node: Node::Quote(alert, all) });
                    continue;
                }
                Event::Start(Tag::List(start)) => {
                    let id = self.doc.note(from, to, level);
                    let (mut items, mut apart) = (Vec::new(), false);
                    while let Some((Event::Start(Tag::Item), range)) = self.next().cloned() {
                        let (from, to) = self.doc.extent(&range);
                        self.doc.cut_item(from, to, level);
                        let id = self.doc.note(from, to, level);
                        let outer = self.task.take();
                        let (blocks, loose) = self.blocks(level + 1, from, to);
                        apart |= loose;
                        self.at += 1;
                        items.push(Block { id, node: Node::Item { checked: std::mem::replace(&mut self.task, outer), blocks } });
                    }
                    let shows = |i: &Block| i.node.children().iter().any(|b| matches!(b.node, Node::Text(_)));
                    if !items.iter().any(shows) {
                        apart = (from..to).any(|l| is_blank(&self.doc.inside(l, level)));
                    }
                    self.gaps(&mut out, level, line, from);
                    line = to;
                    out.push(Block { id, node: Node::List { start, tight: !apart, items } });
                    continue;
                }
                Event::Start(Tag::CodeBlock(kind)) => {
                    let mut text = String::new();
                    while let Some((Event::Text(t), _)) = self.events.get(self.at) {
                        text += t;
                        self.at += 1;
                    }
                    let info = if let CodeBlockKind::Fenced(info) = kind { info.into_owned() } else { String::new() };
                    if text.ends_with('\n') {
                        text.pop();
                    }
                    Node::Code { info, text }
                }
                Event::Start(Tag::Table(sides)) => {
                    let sides = sides
                        .iter()
                        .map(|s| match s {
                            Alignment::None => Side::None,
                            Alignment::Left => Side::Left,
                            Alignment::Center => Side::Middle,
                            Alignment::Right => Side::Right,
                        })
                        .collect();
                    let mut rows = Vec::new();
                    while let Some((Event::Start(Tag::TableHead | Tag::TableRow), _)) = self.next() {
                        let mut row = Vec::new();
                        while let Some((Event::Start(Tag::TableCell), _)) = self.next() {
                            row.push(runs(self.inline(level).into_iter().map(|s| s.atom)));
                            self.at += 1;
                        }
                        rows.push(row);
                    }
                    // The end of the table has been taken too.
                    self.at -= 1;
                    Node::Table { sides, rows }
                }
                Event::Rule => {
                    self.at -= 1;
                    Node::Rule
                }
                Event::Start(tag) => {
                    self.pass();
                    self.at -= 1;
                    let kind = if matches!(tag, Tag::FootnoteDefinition(_)) { Kind::Note } else { Kind::Html };
                    let text = (from..to).map(|i| self.doc.inside(i, level)).collect::<Vec<_>>().join("\n");
                    Node::Source { kind, text }
                }
                _ => continue,
            };
            self.at += 1;
            self.gaps(&mut out, level, line, from);
            line = to.max(from);
            let id = self.doc.note(from, line, level);
            out.push(Block { id, node });
        }
        // The empty box of a task is no text.
        let line = if self.task.is_some() && out.is_empty() { first + 1 } else { line };
        self.gaps(&mut out, level, line, end);
        (out, loose)
    }

    /// Goes past the end of what has started.
    fn pass(&mut self) {
        let mut depth = 1;
        while let Some((e, _)) = self.next() {
            match e {
                Event::Start(_) => depth += 1,
                Event::End(_) => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                return;
            }
        }
    }

    /// Lines that the parser says nothing about have the addresses of links.
    fn gaps(&mut self, out: &mut Vec<Block>, level: usize, first: usize, end: usize) {
        let mut at = first;
        while at < end {
            let blank = |l: usize| is_blank(&self.doc.inside(l, level));
            let to = (at..end).find(|l| blank(*l)).unwrap_or(end);
            if to > at {
                let text = (at..to).map(|i| self.doc.inside(i, level)).collect::<Vec<_>>().join("\n");
                let id = self.doc.note(at, to, level);
                out.push(Block { id, node: Node::Source { kind: Kind::Links, text } });
            }
            at = to + 1;
        }
    }

    /// The text up to the end of its block, which stays.
    fn inline(&mut self, level: usize) -> Vec<Spot> {
        let mut out: Vec<Spot> = Vec::new();
        let (mut strong, mut em, mut strike) = (0, 0, 0);
        let mut links: Vec<(Arc<Link>, usize, usize)> = Vec::new();
        while let Some((event, range)) = self.events.get(self.at).filter(|(e, _)| is_inline(e) || !matches!(e, Event::Start(_) | Event::Rule)) {
            let range = range.clone();
            let marks = |code| Marks { strong: strong > 0, em: em > 0, strike: strike > 0, code, link: links.last().map(|l| l.0.clone()) };
            let raw = |doc: &Doc| What::Raw(doc.slice(&range, level).into());
            match event {
                Event::Start(Tag::Strong) => strong += 1,
                Event::Start(Tag::Emphasis) => em += 1,
                Event::Start(Tag::Strikethrough) => strike += 1,
                Event::Start(Tag::Link { link_type, dest_url, title, .. }) => {
                    let bare = *link_type == LinkType::Autolink && !self.doc.text[range.clone()].starts_with('<');
                    let link = Link { href: dest_url.to_string(), title: title.to_string(), bare };
                    links.push((Arc::new(link), range.start, out.len()));
                }
                Event::Start(Tag::Image { dest_url, title, .. }) => {
                    let (mut alt, mut depth) = (String::new(), 1);
                    let (src, title, marks) = (dest_url.to_string(), title.to_string(), marks(false));
                    while depth > 0 {
                        self.at += 1;
                        match self.events.get(self.at) {
                            Some((Event::Text(t) | Event::Code(t) | Event::InlineHtml(t) | Event::InlineMath(t) | Event::DisplayMath(t), _)) => {
                                alt += t
                            }
                            Some((Event::SoftBreak | Event::HardBreak, _)) => alt.push(' '),
                            Some((Event::Start(_), _)) => depth += 1,
                            Some((Event::End(_), _)) => depth -= 1,
                            None => break,
                            _ => {}
                        }
                    }
                    let what = What::Image(Arc::new(Image { src, alt, title }));
                    out.push(Spot { atom: Atom { marks, what }, from: range.start, to: range.end });
                }
                Event::End(TagEnd::Strong) => strong -= 1,
                Event::End(TagEnd::Emphasis) => em -= 1,
                Event::End(TagEnd::Strikethrough) => strike -= 1,
                Event::End(TagEnd::Link) => {
                    if let Some((_, from, count)) = links.pop()
                        && count == out.len()
                    {
                        // A link around nothing.
                        let what = What::Raw(self.doc.slice(&(from..range.end), level).into());
                        let marks = Marks { strong: strong > 0, em: em > 0, strike: strike > 0, ..Marks::default() };
                        out.push(Spot { atom: Atom { marks, what }, from, to: range.end });
                    }
                }
                Event::End(_) => break,
                Event::Text(t) => self.doc.spell(&mut out, t, &range, &marks(false)),
                Event::Code(t) => {
                    let ticks = self.doc.text[range.clone()].bytes().take_while(|b| *b == b'`').count();
                    let inner = range.start + ticks..range.end.saturating_sub(ticks).max(range.start + ticks);
                    let inner = if self.doc.text.get(inner.clone()) == Some(t) { inner } else { range };
                    self.doc.spell(&mut out, t, &inner, &marks(true));
                }
                Event::SoftBreak => out.push(Spot { atom: Atom { marks: marks(false), what: What::Text(' ') }, from: range.start, to: range.end }),
                Event::HardBreak => out.push(Spot { atom: Atom { marks: marks(false), what: What::Break }, from: range.start, to: range.end }),
                Event::TaskListMarker(on) => {
                    self.task = Some(*on);
                    let l = self.doc.line_of(range.start);
                    let line = self.doc.line(l);
                    let mut cut = self.doc.cut(l, level);
                    let to = range.end - self.doc.starts[l];
                    (cut.column, cut.byte, cut.pad) = (cut.column + to - cut.byte, to, 0);
                    let cut = Doc::skip(line, cut, Doc::indent(line, cut));
                    if level > 0 {
                        self.doc.push_cut(l, level - 1, cut);
                    }
                }
                _ => {
                    let atom = Atom { marks: marks(false), what: raw(self.doc) };
                    out.push(Spot { atom, from: range.start, to: range.end });
                }
            }
            self.at += 1;
        }
        out
    }
}

impl Doc {
    /// Adds the characters of `text`, which `range` has as they are or written in another way.
    fn spell(&self, out: &mut Vec<Spot>, text: &str, range: &Range<usize>, marks: &Marks) {
        let mut add = |c, from, to| out.push(Spot { atom: Atom { marks: marks.clone(), what: What::Text(c) }, from, to });
        if &self.text[range.clone()] == text {
            let mut at = range.start;
            for c in text.chars() {
                add(c, at, at + c.len_utf8());
                at += c.len_utf8();
            }
            return;
        }
        // Nothing can come between characters that are written as one.
        text.chars().for_each(|c| add(c, range.start, range.end));
    }
}

/// The characters of a line of text, and the bytes of it.
pub type Line = (Vec<Spot>, Range<usize>);

/// The text of a block by itself, and the bytes that it has. `source` starts with it, and can have the addresses of links after it.
pub fn spots(source: &str) -> Option<Line> {
    cells(source, false)?.into_iter().flatten().next()
}

/// The same for the cells of a table, in rows.
pub fn cells(source: &str, table: bool) -> Option<Vec<Vec<Line>>> {
    let starts: Vec<usize> = std::iter::once(0).chain(source.match_indices('\n').map(|(i, _)| i + 1)).collect();
    let cuts = vec![Vec::new(); starts.len()];
    let mut doc = Doc { text: source.to_owned(), blocks: Vec::new(), lines: Vec::new(), starts, cuts };
    let events: Vec<_> = Parser::new_ext(source, options()).into_offset_iter().collect();
    let mut r = Reading { doc: &mut doc, events: &events, at: 0, task: None };
    let line = |r: &mut Reading, range: Range<usize>| {
        let start = r.events.get(r.at).filter(|(e, _)| is_inline(e)).map(|(_, r)| r.start);
        let text = r.inline(0);
        let end = r.events.get(r.at.wrapping_sub(1)).map(|(_, r)| r.end);
        let range = start.zip(end).map_or(range.start..range.start, |(a, b)| a..b.max(a));
        r.at += 1;
        (text, range)
    };
    match r.next()? {
        (Event::Start(Tag::Table(_)), _) if table => {
            let mut rows = Vec::new();
            while let Some((Event::Start(Tag::TableHead | Tag::TableRow), _)) = r.next() {
                let mut row = Vec::new();
                while let Some((Event::Start(Tag::TableCell), range)) = r.next().cloned() {
                    row.push(line(&mut r, range));
                }
                rows.push(row);
            }
            Some(rows)
        }
        (Event::Start(Tag::Paragraph | Tag::Heading { .. }), range) if !table => {
            let range = range.clone();
            Some(vec![vec![line(&mut r, range)]])
        }
        _ => None,
    }
}
