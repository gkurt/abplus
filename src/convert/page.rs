//! Documents of any origin as blocks of text, read from HTML, and the files that those can become.

use std::collections::HashMap;
use std::fmt::Write;

use super::pack::Zip;
use super::tree::xml_text;
use crate::book::markup::{Piece, attribute, pieces, plain};
use crate::html::escape;
use crate::web::Part;

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Run {
    pub text: String,
    pub look: Look,
    pub link: Option<String>,
    /// A picture in the line. `text` then says what it shows.
    pub picture: Option<usize>,
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Look {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
    pub under: bool,
    /// 1 for above the line, -1 for below.
    pub raised: i8,
    /// A formula, as TeX between dollar signs.
    pub math: bool,
}

pub type Line = Vec<Run>;

#[derive(Clone, PartialEq, Debug)]
pub enum Block {
    Heading(u8, Line),
    Text(Line),
    /// How deep it is, its number when it has one, and its text.
    Item(usize, Option<usize>, Line),
    Quote(Line),
    Code(String),
    /// Rows of cells. The first is the header.
    Table(Vec<Vec<Line>>),
    Rule,
}

#[derive(Default)]
pub struct Document {
    pub title: String,
    pub author: String,
    pub blocks: Vec<Block>,
    pub pictures: Vec<Picture>,
}

#[derive(Clone)]
pub struct Picture {
    pub mime: String,
    pub bytes: Vec<u8>,
}

impl Picture {
    fn ending(&self) -> &'static str {
        match &*self.mime {
            "image/jpeg" | "image/jpg" => "jpg",
            "image/gif" => "gif",
            "image/svg+xml" => "svg",
            "image/webp" => "webp",
            _ => "png",
        }
    }
}

/// What a class or a style says that matters here.
#[derive(Clone, Copy, Default)]
struct Style {
    bold: Option<bool>,
    italic: Option<bool>,
    strike: bool,
    under: bool,
    raised: i8,
    hidden: bool,
    /// From the left, in points.
    indent: f32,
}

fn style(text: &str) -> Style {
    let mut s = Style::default();
    for (key, value) in text.split(';').filter_map(|d| d.split_once(':')) {
        let value = value.trim().to_ascii_lowercase();
        let heavy = |v: &str| v.split_whitespace().any(|w| w == "bold" || w == "bolder" || w.parse::<u32>().is_ok_and(|n| (600..=1000).contains(&n)));
        match key.trim() {
            "font-weight" => s.bold = Some(heavy(&value)),
            "font-style" => s.italic = Some(value.starts_with("italic") || value.starts_with("oblique")),
            "text-decoration" | "text-decoration-line" => (s.strike, s.under) = (value.contains("line-through"), value.contains("underline")),
            "vertical-align" => {
                s.raised = if value.starts_with("super") {
                    1
                } else if value.starts_with("sub") {
                    -1
                } else {
                    0
                }
            }
            "display" => s.hidden = value == "none",
            "margin-left" | "padding-left" | "margin-inline-start" | "padding-inline-start" => {
                let end = value.find(|c: char| !c.is_ascii_digit() && c != '.' && c != '-').unwrap_or(value.len());
                let n: f32 = value[..end].parse().unwrap_or(0.0);
                s.indent += if value.ends_with("px") { n * 0.75 } else { n };
            }
            _ => {}
        }
    }
    s
}

/// The rules for single classes, such as `.a1{…}` and `span.s1 {…}`.
fn classes(page: &str) -> HashMap<String, Style> {
    let mut out = HashMap::new();
    let mut rest = page;
    while let Some(i) = rest.find("<style") {
        let inside = &rest[i..];
        let from = inside.find('>').map_or(inside.len(), |p| p + 1);
        let end = inside.find("</style").unwrap_or(inside.len()).max(from);
        for (names, rule) in inside[from..end].split('}').filter_map(|r| r.split_once('{')) {
            for name in names.split(',') {
                let Some((tag, class)) = name.trim().split_once('.') else { continue };
                if tag.chars().all(char::is_alphanumeric) && !class.contains([' ', '.', ':', '>', '[']) {
                    out.insert(class.to_owned(), style(rule));
                }
            }
        }
        rest = &inside[end.max(1)..];
    }
    out
}

struct Reader<'a> {
    find: &'a mut dyn FnMut(&str) -> Option<Picture>,
    classes: HashMap<String, Style>,
    /// What each open tag changed, to undo when it closes.
    open: Vec<(&'a str, Look, Option<String>, Kind)>,
    look: Look,
    link: Option<String>,
    out: Document,
    had: HashMap<String, Option<usize>>,
    line: Line,
    kind: Kind,
    lists: Vec<Option<usize>>,
    /// The tables that are open. Those inside a cell are part of its text.
    tables: Vec<Vec<Vec<Line>>>,
    hidden: usize,
    code: Option<String>,
    /// How far each level of a list without tags is from the left.
    steps: Vec<f32>,
    /// How far the open paragraph is.
    indent: f32,
    /// Inside a drawing, of which only the pictures are taken.
    drawing: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Text,
    Heading(u8),
    Item(usize, Option<usize>),
    Quote,
}

const BLOCKS: [&str; 26] = [
    "p",
    "div",
    "section",
    "article",
    "main",
    "header",
    "footer",
    "aside",
    "figure",
    "figcaption",
    "dl",
    "dt",
    "dd",
    "ul",
    "ol",
    "li",
    "blockquote",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "address",
    "details",
    "summary",
];
const ALONE: [&str; 11] = ["br", "hr", "img", "meta", "link", "input", "col", "wbr", "source", "area", "base"];
const HIDDEN: [&str; 10] = ["head", "style", "script", "noscript", "nav", "svg", "annotation", "iframe", "object", "button"];

/// Reads a page. `find` gives the picture that an address means.
pub fn read(page: &str, find: &mut dyn FnMut(&str) -> Option<Picture>) -> Document {
    let mut r = Reader {
        find,
        classes: classes(page),
        open: Vec::new(),
        look: Look::default(),
        link: None,
        out: Document::default(),
        had: HashMap::new(),
        line: Vec::new(),
        kind: Kind::Text,
        lists: Vec::new(),
        tables: Vec::new(),
        steps: Vec::new(),
        indent: 0.0,
        drawing: false,
        hidden: 0,
        code: None,
    };
    let mut in_title = false;
    for p in pieces(page) {
        match p {
            Piece::Open("title", ..) => in_title = r.out.title.is_empty(),
            Piece::Close("title") => in_title = false,
            Piece::Text(t) if in_title => r.out.title.push_str(&crate::book::markup::tidy(&plain(t))),
            Piece::Open(name, a, alone) => r.begin(name, a, alone || ALONE.contains(&&*name.to_ascii_lowercase())),
            Piece::Close(name) => r.end(name),
            Piece::Text(t) if r.hidden == 0 => r.text(&plain(t)),
            Piece::Text(_) => {}
        }
    }
    r.finish_line();
    while !r.tables.is_empty() {
        r.finish_table();
    }
    r.out
}

impl<'a> Reader<'a> {
    fn begin(&mut self, name: &'a str, a: &str, alone: bool) {
        let low = name.to_ascii_lowercase();
        let tag = &*low;
        if self.hidden > 0 {
            if self.drawing && tag == "image" {
                self.picture(a);
            }
            if !alone {
                self.hidden += 1;
                self.open.push((name, self.look, self.link.clone(), self.kind));
            }
            return;
        }
        if self.code.is_some() && tag != "br" && !alone {
            self.open.push((name, self.look, self.link.clone(), self.kind));
            return;
        }
        if BLOCKS.contains(&tag) && self.tables.is_empty() {
            self.indent = 0.0;
        }
        let class = attribute(a, "class").unwrap_or_default();
        let named: Vec<Style> = class.split_whitespace().filter_map(|c| self.classes.get(c)).copied().collect();
        let own = attribute(a, "style").map(|s| style(&s));
        let styles: Vec<Style> = named.into_iter().chain(own).collect();
        // The mark of an item in a list of Word, which has only this to tell it from other text.
        let mark = tag == "span" && class.split_whitespace().next() == Some("b");
        let out_of_sight =
            HIDDEN.contains(&tag) || styles.iter().any(|s| s.hidden) || attribute(a, "aria-hidden").is_some_and(|h| h == "true" && tag != "img");
        let formula = if tag == "math" { attribute(a, "alttext") } else { None };
        if let Some(tex) = &formula {
            let marks = if attribute(a, "display").is_some_and(|d| d == "block") { "$$" } else { "$" };
            let look = Look { math: true, ..self.look };
            self.line.push(Run { text: format!("{marks}{}{marks}", tex.trim()), look, link: None, picture: None });
        }
        if (out_of_sight || formula.is_some()) && !alone {
            self.drawing = tag == "svg";
            self.hidden = 1;
            self.open.push((name, self.look, self.link.clone(), self.kind));
            return;
        }
        if BLOCKS.contains(&tag) {
            self.finish_line();
        }
        if !alone {
            self.open.push((name, self.look, self.link.clone(), self.kind));
        }
        match tag {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => self.kind = Kind::Heading(tag.as_bytes()[1] - b'0'),
            "b" | "strong" => self.look.bold = true,
            "i" | "em" | "cite" | "var" => self.look.italic = true,
            "code" | "kbd" | "samp" | "tt" => self.look.code = true,
            "s" | "del" | "strike" => self.look.strike = true,
            "u" | "ins" => self.look.under = true,
            "sup" => self.look.raised = 1,
            "sub" => self.look.raised = -1,
            "a" => {
                // Places in the same file are gone in the new one.
                self.link = attribute(a, "href").filter(|h| ["http://", "https://", "mailto:"].iter().any(|s| h.starts_with(s)));
            }
            "blockquote" => self.kind = Kind::Quote,
            "ul" => self.lists.push(None),
            "ol" => self.lists.push(Some(attribute(a, "start").and_then(|s| s.parse().ok()).unwrap_or(1usize).saturating_sub(1))),
            "li" => {
                let number = self.lists.last_mut().and_then(|l| {
                    if let Some(n) = l {
                        *n += 1;
                    }
                    *l
                });
                self.kind = Kind::Item(self.lists.len().saturating_sub(1), number);
            }
            "br" => match &mut self.code {
                Some(c) => c.push('\n'),
                None => self.push("\n".into()),
            },
            "hr" => {
                self.finish_line();
                if self.tables.is_empty() && !class.contains("page") {
                    self.out.blocks.push(Block::Rule);
                }
            }
            "pre" => {
                self.finish_line();
                self.code = Some(String::new());
            }
            "img" | "image" => {
                self.picture(a);
            }
            "table" => {
                self.finish_line();
                self.tables.push(Vec::new());
            }
            "tr" => {
                self.finish_line();
                if let Some(t) = self.tables.last_mut() {
                    t.push(Vec::new());
                }
            }
            "td" | "th" => {
                self.finish_line();
                self.kind = Kind::Text;
                let wide = attribute(a, "colspan").and_then(|c| c.parse().ok()).unwrap_or(1usize).clamp(1, 200);
                if let Some(t) = self.tables.last_mut() {
                    if t.is_empty() {
                        t.push(Vec::new());
                    }
                    if let Some(row) = t.last_mut() {
                        // The text goes in the last of the cells, so the empty ones come after it is done.
                        row.push(Vec::new());
                        if wide > 1 {
                            self.had.insert(format!("\0span{}", row.len()), Some(wide - 1));
                        }
                    }
                }
            }
            _ => {}
        }
        for s in styles {
            if let Some(b) = s.bold {
                self.look.bold = b && !matches!(self.kind, Kind::Heading(_));
            }
            if let Some(i) = s.italic {
                self.look.italic = i;
            }
            self.look.strike |= s.strike;
            self.look.under |= s.under && self.link.is_none();
            if s.raised != 0 {
                self.look.raised = s.raised;
            }
            if BLOCKS.contains(&tag) {
                self.indent += s.indent;
            }
        }
        if mark {
            while self.steps.last().is_some_and(|s| *s > self.indent + 0.1) {
                self.steps.pop();
            }
            if self.steps.last().is_none_or(|s| *s < self.indent - 0.1) {
                self.steps.push(self.indent);
            }
            self.kind = Kind::Item((self.steps.len() - 1).min(8), None);
            self.look = Look { raised: 9, ..Look::default() };
        }
    }

    fn picture(&mut self, a: &str) {
        let Some(url) = attribute(a, "src").or_else(|| attribute(a, "href")).or_else(|| attribute(a, "xlink:href")) else { return };
        let at = match self.had.get(&url) {
            Some(at) => *at,
            None => {
                let at = (self.find)(&url).map(|p| {
                    self.out.pictures.push(p);
                    self.out.pictures.len() - 1
                });
                self.had.insert(url, at);
                at
            }
        };
        let says = attribute(a, "alt").unwrap_or_default();
        if at.is_some() || !says.is_empty() {
            self.line.push(Run { text: says, look: Look::default(), link: self.link.clone(), picture: at });
        }
    }

    fn end(&mut self, name: &str) {
        let Some(at) = self.open.iter().rposition(|o| o.0.eq_ignore_ascii_case(name)) else { return };
        if self.hidden > 0 {
            let gone = self.open.len() - at;
            self.hidden = self.hidden.saturating_sub(gone);
            if self.hidden > 0 {
                self.open.truncate(at);
                return;
            }
        }
        let low = name.to_ascii_lowercase();
        let tag = &*low;
        if self.code.is_some() && tag != "pre" {
            self.open.truncate(at);
            return;
        }
        let mark = self.look.raised == 9;
        match tag {
            "pre" => {
                if let Some(c) = self.code.take() {
                    let c = c.trim_end_matches('\n').trim_start_matches('\n').to_owned();
                    if !self.tables.is_empty() {
                        self.push(c);
                    } else if !c.is_empty() {
                        self.out.blocks.push(Block::Code(c));
                    }
                }
            }
            "td" | "th" | "tr" => {
                self.finish_line();
                if tag != "tr"
                    && let Some(row) = self.tables.last_mut().and_then(|t| t.last_mut())
                    && let Some(Some(more)) = self.had.remove(&format!("\0span{}", row.len()))
                {
                    row.extend(std::iter::repeat_n(Vec::new(), more));
                }
            }
            "table" => {
                self.finish_line();
                self.finish_table();
            }
            _ if BLOCKS.contains(&tag) => self.finish_line(),
            _ => {}
        }
        if matches!(tag, "ul" | "ol") {
            self.lists.pop();
        }
        let (_, look, link, kind) = self.open.swap_remove(at);
        self.open.truncate(at);
        (self.look, self.link) = (look, link);
        // The mark says what the rest of its paragraph is.
        if !(mark && tag == "span") {
            // Another paragraph of the same item has no mark either.
            let goes_on = tag != "li" && matches!((self.kind, kind), (Kind::Item(a, GOES_ON), Kind::Item(b, _)) if a == b);
            if !goes_on {
                self.kind = kind;
            }
        }
    }

    fn text(&mut self, t: &str) {
        if let Some(c) = &mut self.code {
            c.push_str(t);
            return;
        }
        if self.look.raised == 9 {
            // `3.` counts, and a dot doesn't.
            if let (Kind::Item(deep, None), Some(n)) = (self.kind, number(t)) {
                self.kind = Kind::Item(deep, Some(n));
            }
            return;
        }
        // Spaces in a row are one, and none starts a line.
        let mut out = String::with_capacity(t.len());
        let after = self.line.last().is_none_or(|r| r.picture.is_none() && r.text.ends_with([' ', '\n']));
        let mut space = after;
        for c in t.chars() {
            let blank = matches!(c, ' ' | '\n' | '\t' | '\r');
            if !blank {
                out.push(c);
            } else if !space {
                out.push(' ');
            }
            space = blank;
        }
        self.push(out);
    }

    fn push(&mut self, text: String) {
        if text.is_empty() {
            return;
        }
        match self.line.last_mut().filter(|r| r.picture.is_none() && r.look == self.look && r.link == self.link) {
            Some(r) => r.text.push_str(&text),
            None => self.line.push(Run { text, look: self.look, link: self.link.clone(), picture: None }),
        }
    }

    fn finish_line(&mut self) {
        let mut line = std::mem::take(&mut self.line);
        while let Some(last) = line.last_mut().filter(|r| r.picture.is_none()) {
            last.text.truncate(last.text.trim_end().len());
            if !last.text.is_empty() {
                break;
            }
            line.pop();
        }
        if let Some(cell) = self.tables.last_mut().and_then(|t| t.last_mut()).and_then(|r| r.last_mut()) {
            if !line.is_empty() {
                if !cell.is_empty() {
                    cell.push(Run { text: "\n".into(), ..Run::default() });
                }
                cell.extend(line);
            }
            return;
        }
        if line.is_empty() {
            return;
        }
        if !matches!(self.kind, Kind::Item(..)) {
            self.steps.clear();
        }
        self.out.blocks.push(match self.kind {
            Kind::Text => Block::Text(line),
            Kind::Heading(n) => Block::Heading(n, line),
            Kind::Item(deep, n) => Block::Item(deep, n, line),
            Kind::Quote => Block::Quote(line),
        });
        // What follows in the same item belongs to it, without a mark of its own.
        if let Kind::Item(deep, _) = self.kind
            && !self.lists.is_empty()
        {
            self.kind = Kind::Item(deep, Some(usize::MAX));
        }
    }

    fn finish_table(&mut self) {
        let Some(mut rows) = self.tables.pop() else { return };
        rows.retain(|r| r.iter().any(|c| !c.is_empty()));
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        rows.iter_mut().for_each(|r| r.resize(width, Vec::new()));
        if rows.is_empty() {
            return;
        }
        if !self.tables.is_empty() || width == 1 {
            // A table in a cell, or one that is only a frame, gives its text.
            for cell in rows.into_iter().flatten() {
                self.line.extend(cell);
                self.finish_line();
            }
            return;
        }
        self.out.blocks.push(Block::Table(rows));
    }
}

/// What a mark such as `3.`, `2.1` or `1.b)` counts to.
fn number(mark: &str) -> Option<usize> {
    let last = mark.trim().trim_matches(['.', ')', '(']).rsplit(['.', '-']).next()?;
    match last.as_bytes() {
        [c] if c.is_ascii_alphabetic() => Some(usize::from(c.to_ascii_lowercase() - b'a') + 1),
        _ => last.parse().ok(),
    }
}

/// The text of a line, on one line or as many as it has.
fn words(line: &[Run]) -> String {
    line.iter().map(|r| if r.picture.is_some() { "" } else { &*r.text }).collect()
}

/// An item that goes on in a paragraph of its own.
const GOES_ON: Option<usize> = Some(usize::MAX);

impl Document {
    pub fn add(&mut self, other: Document) {
        let from = self.pictures.len();
        let shift = |line: &mut Line| line.iter_mut().for_each(|r| r.picture = r.picture.map(|p| p + from));
        for mut b in other.blocks {
            match &mut b {
                Block::Heading(_, l) | Block::Text(l) | Block::Item(.., l) | Block::Quote(l) => shift(l),
                Block::Table(rows) => rows.iter_mut().flatten().for_each(shift),
                Block::Code(_) | Block::Rule => {}
            }
            self.blocks.push(b);
        }
        self.pictures.extend(other.pictures);
    }

    pub fn text(&self) -> String {
        let mut out = String::new();
        let mut listed = false;
        for b in &self.blocks {
            let item = matches!(b, Block::Item(..));
            if !out.is_empty() && !(item && listed) {
                out.push('\n');
            }
            listed = item;
            match b {
                Block::Heading(_, l) | Block::Text(l) | Block::Quote(l) => _ = writeln!(out, "{}", words(l)),
                Block::Item(deep, n, l) => {
                    let mark = match n {
                        &GOES_ON => "  ".into(),
                        Some(n) => format!("{n}. "),
                        None => "• ".into(),
                    };
                    let _ = writeln!(out, "{}{mark}{}", "  ".repeat(*deep), words(l).replace('\n', " "));
                }
                Block::Code(c) => _ = writeln!(out, "{c}"),
                Block::Table(rows) => rows
                    .iter()
                    .for_each(|r| _ = writeln!(out, "{}", r.iter().map(|c| words(c).replace(['\n', '\t'], " ")).collect::<Vec<_>>().join("\t"))),
                Block::Rule => out.push_str("----------\n"),
            }
        }
        out
    }

    /// Markdown, with the pictures as files in `folder`.
    pub fn markdown(&self, folder: &str) -> String {
        let mut out = String::new();
        let mut listed = false;
        for b in &self.blocks {
            let item = matches!(b, Block::Item(..));
            if !out.is_empty() && !(item && listed) {
                out.push('\n');
            }
            listed = item;
            let line = |l: &[Run], flat: bool| self.markdown_line(l, folder, flat);
            match b {
                Block::Heading(n, l) => _ = writeln!(out, "{} {}", "#".repeat(usize::from(*n)), line(l, true)),
                Block::Text(l) => _ = writeln!(out, "{}", guarded(&line(l, false))),
                Block::Quote(l) => line(l, false).split('\n').for_each(|l| _ = writeln!(out, "> {l}")),
                Block::Item(deep, n, l) => {
                    // Four spaces are deep enough under a number too.
                    let pad = "    ".repeat(*deep);
                    match n {
                        &GOES_ON => _ = writeln!(out, "\n{pad}    {}", line(l, true)),
                        Some(n) => _ = writeln!(out, "{pad}{n}. {}", line(l, true)),
                        None => _ = writeln!(out, "{pad}- {}", line(l, true)),
                    }
                }
                Block::Code(c) => {
                    let most = c.split(|x| x != '`').map(str::len).max().unwrap_or(0);
                    let fence = "`".repeat((most + 1).max(3));
                    let _ = writeln!(out, "{fence}\n{c}\n{fence}");
                }
                Block::Table(rows) => {
                    for (i, r) in rows.iter().enumerate() {
                        let cells: Vec<String> =
                            r.iter().map(|c| line(c, false).replace("  \n", "<br>").replace('\n', "<br>").replace('|', "\\|")).collect();
                        let _ = writeln!(out, "| {} |", cells.join(" | "));
                        if i == 0 {
                            let _ = writeln!(out, "| {} |", vec!["---"; r.len()].join(" | "));
                        }
                    }
                }
                Block::Rule => out.push_str("---\n"),
            }
        }
        out
    }

    fn markdown_line(&self, line: &[Run], folder: &str, flat: bool) -> String {
        let mut out = String::new();
        for r in line {
            if let Some(p) = r.picture {
                let name = format!("{folder}/{}", self.picture_name(p)).replace(' ', "%20");
                let _ = write!(out, "![{}]({name})", r.text.replace(['[', ']', '\n'], " "));
                continue;
            }
            // Marks don't hold spaces at their edges.
            let (start, end) = (r.text.len() - r.text.trim_start().len(), r.text.trim_end().len());
            if start >= end {
                out.push_str(&if flat { r.text.replace('\n', " ") } else { r.text.replace('\n', "  \n") });
                continue;
            }
            let body = &r.text[start..end];
            let mut text = if r.look.math {
                body.to_owned()
            } else if r.look.code {
                let ticks = if body.contains('`') { "``" } else { "`" };
                let room = if body.starts_with('`') || body.ends_with('`') { " " } else { "" };
                format!("{ticks}{room}{body}{room}{ticks}")
            } else {
                let mut t = String::with_capacity(body.len());
                for c in body.chars() {
                    if matches!(c, '\\' | '*' | '_' | '`' | '[' | ']' | '<') {
                        t.push('\\');
                    }
                    t.push(c);
                }
                t
            };
            let l = r.look;
            for (on, mark) in [(l.strike, "~~"), (l.italic, "*"), (l.bold, "**")] {
                if on {
                    text = format!("{mark}{text}{mark}");
                }
            }
            text = match l.raised {
                1 => format!("<sup>{text}</sup>"),
                -1 => format!("<sub>{text}</sub>"),
                _ => text,
            };
            if let Some(url) = &r.link {
                text = format!("[{text}](<{}>)", url.replace(['<', '>', '\n'], ""));
            }
            let text = format!("{}{text}{}", &r.text[..start], &r.text[end..]);
            out.push_str(&if flat { text.replace('\n', " ") } else { text.replace('\n', "  \n") });
        }
        out
    }

    pub fn picture_name(&self, i: usize) -> String {
        format!("picture-{}.{}", i + 1, self.pictures[i].ending())
    }

    fn html_line(&self, line: &[Run], address: &dyn Fn(usize) -> String) -> String {
        let mut out = String::new();
        for r in line {
            if let Some(p) = r.picture {
                let _ = write!(out, "<img src=\"{}\" alt=\"{}\"/>", address(p), xml_text(&r.text));
                continue;
            }
            let mut t = xml_text(&r.text).replace('\n', "<br/>");
            let l = r.look;
            for (on, tag) in [
                (l.code, "code"),
                (l.strike, "s"),
                (l.under, "u"),
                (l.italic, "em"),
                (l.bold, "strong"),
                (l.raised == 1, "sup"),
                (l.raised == -1, "sub"),
            ] {
                if on {
                    t = format!("<{tag}>{t}</{tag}>");
                }
            }
            if let Some(url) = &r.link {
                t = format!("<a href=\"{}\">{t}</a>", xml_text(url));
            }
            out += &t;
        }
        out
    }

    /// The blocks as HTML that is XML too.
    pub fn html_blocks(&self, blocks: &[Block], address: &dyn Fn(usize) -> String) -> String {
        let mut out = String::new();
        let line = |l: &[Run]| self.html_line(l, address);
        // The tags of the lists that are open.
        let mut lists: Vec<&str> = Vec::new();
        let close = |lists: &mut Vec<&str>, to: usize, out: &mut String| {
            while lists.len() > to {
                let _ = writeln!(out, "</li></{}>", lists.pop().unwrap_or("ul"));
            }
        };
        for b in blocks {
            if let Block::Item(deep, n, l) = b {
                if *n == GOES_ON && !lists.is_empty() {
                    let _ = write!(out, "<p>{}</p>", line(l));
                    continue;
                }
                let tag = if n.is_some() { "ol" } else { "ul" };
                let deep = (*deep).min(lists.len());
                close(&mut lists, deep + 1, &mut out);
                if lists.len() == deep + 1 && lists[deep] != tag {
                    close(&mut lists, deep, &mut out);
                }
                if lists.len() == deep + 1 {
                    out += "</li>\n";
                } else {
                    let start = n.filter(|n| *n > 1).map_or(String::new(), |n| format!(" start=\"{n}\""));
                    let _ = writeln!(out, "<{tag}{start}>");
                    lists.push(tag);
                }
                let _ = write!(out, "<li>{}", line(l));
                continue;
            }
            close(&mut lists, 0, &mut out);
            match b {
                Block::Heading(n, l) => _ = writeln!(out, "<h{n}>{}</h{n}>", line(l)),
                Block::Text(l) => _ = writeln!(out, "<p>{}</p>", line(l)),
                Block::Quote(l) => _ = writeln!(out, "<blockquote><p>{}</p></blockquote>", line(l)),
                Block::Code(c) => _ = writeln!(out, "<pre><code>{}</code></pre>", xml_text(c)),
                Block::Rule => out += "<hr/>\n",
                Block::Table(rows) => {
                    out += "<table>\n";
                    for (i, r) in rows.iter().enumerate() {
                        let tag = if i == 0 { "th" } else { "td" };
                        out += "<tr>";
                        for c in r {
                            let _ = write!(out, "<{tag}>{}</{tag}>", line(c));
                        }
                        out += "</tr>\n";
                    }
                    out += "</table>\n";
                }
                Block::Item(..) => {}
            }
        }
        close(&mut lists, 0, &mut out);
        out
    }

    /// A book: a part for each heading of the highest level that there is more than one of.
    pub fn epub(&self, name: &str) -> Result<Vec<u8>, String> {
        const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\">";
        let title = xml_text(if self.title.is_empty() { name } else { &self.title });
        let count = |n: u8| self.blocks.iter().filter(|b| matches!(b, Block::Heading(l, _) if *l == n)).count();
        let level = (1..=3).find(|n| count(*n) > 1).unwrap_or(1);
        let mut chapters: Vec<(String, usize, usize)> = Vec::new();
        let mut from = 0;
        let mut called = title.clone();
        for (i, b) in self.blocks.iter().enumerate() {
            let Block::Heading(n, l) = b else { continue };
            if *n == level {
                if i > from {
                    chapters.push((called, from, i));
                }
                (from, called) = (i, xml_text(&words(l).replace('\n', " ")));
            }
        }
        chapters.push((called, from, self.blocks.len()));
        let mut zip = Zip::default();
        zip.store("mimetype", b"application/epub+zip")?;
        zip.add(
            "META-INF/container.xml",
            b"<?xml version=\"1.0\"?>\n<container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\"><rootfiles>\
              <rootfile full-path=\"OEBPS/book.opf\" media-type=\"application/oebps-package+xml\"/></rootfiles></container>",
        )?;
        zip.add(
            "OEBPS/style.css",
            b"body{line-height:1.5;margin:1em}img{max-width:100%}pre{white-space:pre-wrap;font-size:.85em}table{border-collapse:collapse}\
              td,th{border:1px solid #999;padding:.3em .6em;text-align:left}blockquote{margin:1em 1.5em;font-style:italic}",
        )?;
        let (mut items, mut spine, mut list) = (String::new(), String::new(), String::new());
        for (i, (called, from, to)) in chapters.iter().enumerate() {
            let body = self.html_blocks(&self.blocks[*from..*to], &|p| self.picture_name(p));
            let page = format!(
                "{HEAD}<head><title>{called}</title><link rel=\"stylesheet\" type=\"text/css\" href=\"style.css\"/></head><body>\n{body}</body></html>"
            );
            zip.add(&format!("OEBPS/part-{i}.xhtml"), page.as_bytes())?;
            let _ = write!(items, "<item id=\"part-{i}\" href=\"part-{i}.xhtml\" media-type=\"application/xhtml+xml\"/>");
            let _ = write!(spine, "<itemref idref=\"part-{i}\"/>");
            let _ = write!(list, "<li><a href=\"part-{i}.xhtml\">{called}</a></li>");
        }
        for (i, p) in self.pictures.iter().enumerate() {
            let name = self.picture_name(i);
            zip.add(&format!("OEBPS/{name}"), &p.bytes)?;
            let mime = match p.ending() {
                "jpg" => "image/jpeg".to_owned(),
                "svg" => "image/svg+xml".to_owned(),
                e => format!("image/{e}"),
            };
            let _ = write!(items, "<item id=\"picture-{i}\" href=\"{name}\" media-type=\"{mime}\"/>");
        }
        zip.add(
            "OEBPS/contents.xhtml",
            format!("{HEAD}<head><title>{title}</title></head><body><nav epub:type=\"toc\"><ol>{list}</ol></nav></body></html>").as_bytes(),
        )?;
        let author = if self.author.is_empty() { String::new() } else { format!("<dc:creator>{}</dc:creator>", xml_text(&self.author)) };
        let id = super::pack::crc(self.text().as_bytes());
        let now = crate::git::now();
        let (y, m, d) = crate::logs::parse::date(now.div_euclid(86400));
        let opf = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"id\">\
             <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:identifier id=\"id\">abplus-{id:08x}-{now}</dc:identifier><dc:title>{title}</dc:title>{author}\
             <dc:language>und</dc:language><meta property=\"dcterms:modified\">{y:04}-{m:02}-{d:02}T00:00:00Z</meta></metadata>\
             <manifest><item id=\"nav\" href=\"contents.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/><item id=\"css\" href=\"style.css\" media-type=\"text/css\"/>{items}</manifest>\
             <spine>{spine}</spine></package>"
        );
        zip.add("OEBPS/book.opf", opf.as_bytes())?;
        Ok(zip.finish())
    }

    /// A Word document.
    pub fn word(&self) -> Result<Vec<u8>, String> {
        let mut w = Word { doc: self, links: String::new(), next: 10, shown: 0, media: HashMap::new(), zip: Zip::default() };
        let mut body = String::new();
        // Each list that has numbers counts by itself.
        let (mut numbered, mut in_list) = (0usize, false);
        for b in &self.blocks {
            let item = matches!(b, Block::Item(..));
            if let Block::Item(0, Some(1), _) = b {
                numbered += 1;
            } else if let (Block::Item(_, Some(n), _), false) = (b, in_list) {
                numbered += usize::from(*n != usize::MAX);
            }
            in_list = item;
            match b {
                Block::Heading(n, l) => _ = write!(body, "<w:p><w:pPr><w:pStyle w:val=\"Heading{n}\"/></w:pPr>{}</w:p>", w.line(l)),
                Block::Text(l) => _ = write!(body, "<w:p>{}</w:p>", w.line(l)),
                Block::Quote(l) => _ = write!(body, "<w:p><w:pPr><w:pStyle w:val=\"Quote\"/></w:pPr>{}</w:p>", w.line(l)),
                Block::Item(deep, n, l) => {
                    let deep = (*deep).min(8);
                    let how = match n {
                        &GOES_ON => format!("<w:ind w:left=\"{}\"/>", (deep + 1) * 720),
                        n => {
                            let list = if n.is_some() { numbered.max(1) + 1 } else { 1 };
                            format!("<w:pStyle w:val=\"ListParagraph\"/><w:numPr><w:ilvl w:val=\"{deep}\"/><w:numId w:val=\"{list}\"/></w:numPr>")
                        }
                    };
                    let _ = write!(body, "<w:p><w:pPr>{how}</w:pPr>{}</w:p>", w.line(l));
                }
                Block::Code(c) => {
                    for l in c.split('\n') {
                        let _ = write!(
                            body,
                            "<w:p><w:pPr><w:pStyle w:val=\"Code\"/></w:pPr><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>",
                            xml_text(l).replace('\t', "    ")
                        );
                    }
                }
                Block::Rule => {
                    body += "<w:p><w:pPr><w:pBdr><w:bottom w:val=\"single\" w:sz=\"6\" w:space=\"1\" w:color=\"999999\"/></w:pBdr></w:pPr></w:p>"
                }
                Block::Table(rows) => {
                    let width = rows.first().map_or(1, Vec::len).max(1);
                    body += "<w:tbl><w:tblPr><w:tblStyle w:val=\"TableGrid\"/><w:tblW w:w=\"0\" w:type=\"auto\"/></w:tblPr><w:tblGrid>";
                    body += &format!("<w:gridCol w:w=\"{}\"/>", 9000 / width).repeat(width);
                    body += "</w:tblGrid>";
                    for (i, r) in rows.iter().enumerate() {
                        body += if i == 0 { "<w:tr><w:trPr><w:tblHeader/></w:trPr>" } else { "<w:tr>" };
                        for c in r {
                            let mut c = c.clone();
                            if i == 0 {
                                c.iter_mut().for_each(|r| r.look.bold = true);
                            }
                            let _ = write!(
                                body,
                                "<w:tc><w:tcPr><w:tcW w:w=\"{}\" w:type=\"dxa\"/></w:tcPr><w:p>{}</w:p></w:tc>",
                                9000 / width,
                                w.line(&c)
                            );
                        }
                        body += "</w:tr>";
                    }
                    // Word joins tables that follow each other.
                    body += "</w:tbl><w:p/>";
                }
            }
        }
        let Word { links, zip, .. } = w;
        word_file(zip, &body, &links, numbered, &self.title, &self.author)
    }
}

/// The parts of a Word document around its `body`. `links` are the addresses and files that it names, and `numbered` is how many lists count.
pub fn word_file(mut zip: Zip, body: &str, links: &str, numbered: usize, title: &str, author: &str) -> Result<Vec<u8>, String> {
    const XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006";
    zip.add("word/document.xml", format!(
            "{XML}<w:document xmlns:w=\"{W}\" xmlns:r=\"{OFFICE}\" xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" \
             xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><w:body>{body}\
             <w:sectPr><w:pgSz w:w=\"11906\" w:h=\"16838\"/><w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" w:header=\"708\" w:footer=\"708\" w:gutter=\"0\"/></w:sectPr></w:body></w:document>").as_bytes())?;
    zip.add(
        "word/_rels/document.xml.rels",
        format!(
            "{XML}<Relationships xmlns=\"{PACKAGE}/relationships\"><Relationship Id=\"rId1\" Type=\"{OFFICE}/styles\" Target=\"styles.xml\"/>\
             <Relationship Id=\"rId2\" Type=\"{OFFICE}/numbering\" Target=\"numbering.xml\"/>{links}</Relationships>"
        )
        .as_bytes(),
    )?;
    zip.add("word/styles.xml", format!("{XML}<w:styles xmlns:w=\"{W}\">{}</w:styles>", word_styles()).as_bytes())?;
    let mut lists = String::new();
    for (id, number) in [(0, false), (1, true)] {
        let _ = write!(lists, "<w:abstractNum w:abstractNumId=\"{id}\"><w:multiLevelType w:val=\"hybridMultilevel\"/>");
        for deep in 0..9 {
            let (kind, text) = if number { ("decimal", format!("%{}.", deep + 1)) } else { ("bullet", ["•", "◦", "▪"][deep % 3].to_owned()) };
            let _ = write!(
                lists,
                "<w:lvl w:ilvl=\"{deep}\"><w:start w:val=\"1\"/><w:numFmt w:val=\"{kind}\"/><w:lvlText w:val=\"{text}\"/><w:lvlJc w:val=\"left\"/><w:pPr><w:ind w:left=\"{}\" w:hanging=\"360\"/></w:pPr></w:lvl>",
                (deep + 1) * 720
            );
        }
        lists += "</w:abstractNum>";
    }
    lists += "<w:num w:numId=\"1\"><w:abstractNumId w:val=\"0\"/></w:num>";
    for n in 0..numbered.max(1) {
        let _ = write!(
            lists,
            "<w:num w:numId=\"{}\"><w:abstractNumId w:val=\"1\"/><w:lvlOverride w:ilvl=\"0\"><w:startOverride w:val=\"1\"/></w:lvlOverride></w:num>",
            n + 2
        );
    }
    zip.add("word/numbering.xml", format!("{XML}<w:numbering xmlns:w=\"{W}\">{lists}</w:numbering>").as_bytes())?;
    zip.add("_rels/.rels", format!(
            "{XML}<Relationships xmlns=\"{PACKAGE}/relationships\"><Relationship Id=\"rId1\" Type=\"{OFFICE}/officeDocument\" Target=\"word/document.xml\"/>\
             <Relationship Id=\"rId2\" Type=\"{PACKAGE}/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/></Relationships>").as_bytes())?;
    zip.add("docProps/core.xml", format!(
            "{XML}<cp:coreProperties xmlns:cp=\"{PACKAGE}/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>{}</dc:title><dc:creator>{}</dc:creator></cp:coreProperties>",
            xml_text(title), xml_text(author)).as_bytes())?;
    const WORD: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    zip.add("[Content_Types].xml", format!(
            "{XML}<Types xmlns=\"{PACKAGE}/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/>\
             <Default Extension=\"png\" ContentType=\"image/png\"/><Default Extension=\"jpg\" ContentType=\"image/jpeg\"/><Default Extension=\"gif\" ContentType=\"image/gif\"/>\
             <Override PartName=\"/word/document.xml\" ContentType=\"{WORD}.document.main+xml\"/><Override PartName=\"/word/styles.xml\" ContentType=\"{WORD}.styles+xml\"/>\
             <Override PartName=\"/word/numbering.xml\" ContentType=\"{WORD}.numbering+xml\"/><Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/></Types>").as_bytes())?;
    Ok(zip.finish())
}

struct Word<'a> {
    doc: &'a Document,
    links: String,
    next: usize,
    shown: usize,
    /// The link and the size in pixels of each picture that is in the file.
    media: HashMap<usize, Option<(usize, u32, u32)>>,
    zip: Zip,
}

impl Word<'_> {
    fn add_link(&mut self, kind: &str, target: &str, more: &str) -> usize {
        self.next += 1;
        let _ = write!(
            self.links,
            "<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}\" Target=\"{}\"{more}/>",
            self.next,
            xml_text(target)
        );
        self.next
    }

    fn picture(&mut self, i: usize) -> Option<(usize, u32, u32)> {
        if let Some(m) = self.media.get(&i) {
            return *m;
        }
        let p = &self.doc.pictures[i];
        // Word reads few kinds of pictures.
        let made = if matches!(p.ending(), "png" | "jpg" | "gif") && !p.mime.contains("bmp") {
            super::native::picture_size(&p.bytes).map(|s| (p.ending(), p.bytes.clone(), s))
        } else {
            super::native::as_png(&p.bytes, p.ending() == "svg").and_then(|b| super::native::picture_size(&b).map(|s| ("png", b, s)))
        };
        let made = made.and_then(|(ending, bytes, (w, h))| {
            let name = format!("media/picture-{}.{ending}", i + 1);
            self.zip.add(&format!("word/{name}"), &bytes).ok()?;
            Some((self.add_link("image", &name, ""), w, h))
        });
        self.media.insert(i, made);
        made
    }

    fn line(&mut self, line: &[Run]) -> String {
        let mut out = String::new();
        for r in line {
            if let Some(p) = r.picture {
                let Some((id, w, h)) = self.picture(p) else { continue };
                self.shown += 1;
                // At 96 pixels to an inch, as wide as the page at most.
                let scale = (5_730_000.0 / (f64::from(w) * 9525.0)).min(8_000_000.0 / (f64::from(h) * 9525.0)).min(1.0) * 9525.0;
                let (cx, cy, n) = ((f64::from(w) * scale) as u64, (f64::from(h) * scale) as u64, self.shown);
                let _ = write!(
                    out,
                    "<w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\"><wp:extent cx=\"{cx}\" cy=\"{cy}\"/><wp:docPr id=\"{n}\" name=\"Picture {n}\" descr=\"{}\"/>\
                     <a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><pic:pic><pic:nvPicPr><pic:cNvPr id=\"{n}\" name=\"Picture {n}\"/><pic:cNvPicPr/></pic:nvPicPr>\
                     <pic:blipFill><a:blip r:embed=\"rId{id}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm>\
                     <a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>",
                    xml_text(&r.text)
                );
                continue;
            }
            let l = r.look;
            let mut look = String::new();
            for (on, what) in [
                (r.link.is_some(), "<w:rStyle w:val=\"Hyperlink\"/>"),
                (l.code, "<w:rFonts w:ascii=\"Menlo\" w:hAnsi=\"Menlo\" w:cs=\"Menlo\"/>"),
                (l.bold, "<w:b/>"),
                (l.italic, "<w:i/>"),
                (l.strike, "<w:strike/>"),
                (l.under, "<w:u w:val=\"single\"/>"),
                (l.raised == 1, "<w:vertAlign w:val=\"superscript\"/>"),
                (l.raised == -1, "<w:vertAlign w:val=\"subscript\"/>"),
            ] {
                if on {
                    look += what;
                }
            }
            let text = xml_text(&r.text)
                .replace('\n', "</w:t><w:br/><w:t xml:space=\"preserve\">")
                .replace('\t', "</w:t><w:tab/><w:t xml:space=\"preserve\">");
            let run = format!("<w:r><w:rPr>{look}</w:rPr><w:t xml:space=\"preserve\">{text}</w:t></w:r>");
            match &r.link {
                Some(url) => {
                    let id = self.add_link("hyperlink", url, " TargetMode=\"External\"");
                    let _ = write!(out, "<w:hyperlink r:id=\"rId{id}\">{run}</w:hyperlink>");
                }
                None => out += &run,
            }
        }
        out
    }
}

fn word_styles() -> String {
    let mut out = String::from(
        "<w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii=\"Calibri\" w:hAnsi=\"Calibri\" w:cs=\"Calibri\"/><w:sz w:val=\"22\"/></w:rPr></w:rPrDefault>\
         <w:pPrDefault><w:pPr><w:spacing w:after=\"160\" w:line=\"259\" w:lineRule=\"auto\"/></w:pPr></w:pPrDefault></w:docDefaults>\
         <w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/></w:style>\
         <w:style w:type=\"character\" w:styleId=\"Hyperlink\"><w:name w:val=\"Hyperlink\"/><w:rPr><w:color w:val=\"0563C1\"/><w:u w:val=\"single\"/></w:rPr></w:style>\
         <w:style w:type=\"paragraph\" w:styleId=\"ListParagraph\"><w:name w:val=\"List Paragraph\"/><w:basedOn w:val=\"Normal\"/><w:pPr><w:spacing w:after=\"60\"/></w:pPr></w:style>\
         <w:style w:type=\"paragraph\" w:styleId=\"Quote\"><w:name w:val=\"Quote\"/><w:basedOn w:val=\"Normal\"/><w:pPr><w:ind w:left=\"720\" w:right=\"720\"/></w:pPr><w:rPr><w:i/></w:rPr></w:style>\
         <w:style w:type=\"paragraph\" w:styleId=\"Code\"><w:name w:val=\"Code\"/><w:basedOn w:val=\"Normal\"/><w:pPr><w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"F3F3F5\"/><w:spacing w:after=\"0\" w:line=\"240\" w:lineRule=\"auto\"/></w:pPr>\
         <w:rPr><w:rFonts w:ascii=\"Menlo\" w:hAnsi=\"Menlo\" w:cs=\"Menlo\"/><w:sz w:val=\"18\"/></w:rPr></w:style>\
         <w:style w:type=\"table\" w:styleId=\"TableGrid\"><w:name w:val=\"Table Grid\"/><w:pPr><w:spacing w:after=\"0\" w:line=\"240\" w:lineRule=\"auto\"/></w:pPr><w:tblPr><w:tblBorders>",
    );
    for side in ["top", "left", "bottom", "right", "insideH", "insideV"] {
        let _ = write!(out, "<w:{side} w:val=\"single\" w:sz=\"4\" w:space=\"0\" w:color=\"999999\"/>");
    }
    out +=
        "</w:tblBorders><w:tblCellMar><w:left w:w=\"108\" w:type=\"dxa\"/><w:right w:w=\"108\" w:type=\"dxa\"/></w:tblCellMar></w:tblPr></w:style>";
    for (n, size) in [36, 30, 26, 24, 22, 22].into_iter().enumerate() {
        let n = n + 1;
        let _ = write!(
            out,
            "<w:style w:type=\"paragraph\" w:styleId=\"Heading{n}\"><w:name w:val=\"heading {n}\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/>\
             <w:pPr><w:keepNext/><w:spacing w:before=\"240\" w:after=\"80\"/><w:outlineLvl w:val=\"{}\"/></w:pPr><w:rPr><w:b/><w:sz w:val=\"{size}\"/></w:rPr></w:style>",
            n - 1
        );
    }
    out
}

/// Keeps a paragraph from turning into something else by how it starts.
fn guarded(line: &str) -> String {
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 && line[digits..].starts_with(['.', ')']) {
        return format!("{}\\{}", &line[..digits], &line[digits..]);
    }
    if line.starts_with(['#', '>', '+', '-', '=', '|', '~']) { format!("\\{line}") } else { line.to_owned() }
}

/// A picture as an address that has the picture in it.
pub fn data_url(mime: &str, bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = format!("data:{};base64,", escape(mime));
    out.reserve(bytes.len() * 4 / 3 + 4);
    for c in bytes.chunks(3) {
        let n = u32::from(c[0]) << 16 | u32::from(*c.get(1).unwrap_or(&0)) << 8 | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i <= c.len() { LETTERS[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// The address that `link` means in the page at `base`.
pub fn resolved(base: &str, link: &str) -> String {
    let link = plain(link);
    let link = link.split('#').next().unwrap_or_default();
    if link.is_empty() || link.starts_with("data:") || link.contains("://") {
        return link.to_owned();
    }
    let scheme = base.find("://").map_or(0, |i| i + 3);
    let host = base[scheme..].find('/').map_or(base.len(), |i| scheme + i);
    if let Some(rest) = link.strip_prefix("//") {
        return format!("{}{rest}", &base[..scheme]);
    }
    let folder = if link.starts_with('/') { "" } else { base[host..].split('?').next().and_then(|p| p.rsplit_once('/')).map_or("", |(f, _)| f) };
    let (path, query) = link.split_once('?').map_or((link, String::new()), |(p, q)| (p, format!("?{q}")));
    let mut parts: Vec<&str> = folder.split('/').filter(|p| !p.is_empty()).collect();
    for p in path.split('/') {
        match p {
            "" | "." => {}
            ".." => _ = parts.pop(),
            p => parts.push(p),
        }
    }
    format!("{}/{}{query}", &base[..host], parts.join("/"))
}

/// A page and what it loads as one file.
pub fn single(parts: &[Part]) -> String {
    let Some(page) = parts.first() else { return String::new() };
    let html = String::from_utf8_lossy(&page.bytes).replace("abplus-part:;", "data:;").replace("abplus-part: data:", "data:");
    held(&html, &page.url, parts, 0)
}

/// `text`, a page or its styles, with the files that it names in it.
fn held(text: &str, base: &str, parts: &[Part], deep: usize) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    let mut rest = text;
    while let Some((at, mark)) = ["src=", "href=", "url(", "background="].iter().filter_map(|m| Some((rest.find(m)?, *m))).min() {
        let (before, after) = rest.split_at(at + mark.len());
        out += before;
        let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''));
        let inside = &after[quote.map_or(0, |_| 1)..];
        let end = match quote {
            Some(q) => inside.find(q),
            None => inside.find([' ', '>', ')', '\n']),
        };
        let Some(link) = end.map(|e| &inside[..e]) else {
            rest = after;
            continue;
        };
        let url = resolved(base, link.trim());
        let found = parts.iter().find(|p| p.url == url && !p.mime.starts_with("text/html")).filter(|_| deep < 4);
        match found {
            Some(p) => {
                let mime = p.mime.split(';').next().unwrap_or_default();
                let data = if mime == "text/css" {
                    data_url(mime, held(&String::from_utf8_lossy(&p.bytes), &p.url, parts, deep + 1).as_bytes())
                } else {
                    data_url(mime, &p.bytes)
                };
                let q = quote.unwrap_or('"');
                // A style in an attribute has quotes around it.
                let q = if mark == "url(" && quote.is_none() { String::new() } else { q.to_string() };
                let _ = write!(out, "{q}{data}{q}");
            }
            None => out += &after[..link.len() + quote.map_or(0, |_| 2)],
        }
        rest = &after[link.len() + quote.map_or(0, |_| 2)..];
        // Files that are named again and again can't grow without end.
        if out.len() > 1 << 30 {
            break;
        }
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "<html><head><title>A &amp; B</title><style>.x1{font-weight:700}</style></head><body><h1>One</h1><p>Some <b>bold</b>, <span class='x1'>heavy</span> and \
        <em>slanted <a href='https://a.b/?c=1&amp;d'>link</a></em>.<br>Next * line</p><ul><li>First<ol><li>Deep</li><li><p>Two</p><p>more</p></li></ol></li><li>Last</li></ul>\
        <script>no()</script><table><tr><th>N</th><th>V|W</th></tr><tr><td>a</td><td><p>1</p><p>2</p></td></tr></table><pre>x &lt; y\n  z</pre><blockquote><p>Said</p></blockquote>\
        <p>1. not a list <img src=p0 alt='dot'></p><h1>Two</h1><p>End</p></body></html>";

    fn sample() -> Document {
        let dot = std::fs::read(format!("{}/samples/dot.png", env!("CARGO_MANIFEST_DIR"))).unwrap();
        read(PAGE, &mut |u| (u == "p0").then(|| Picture { mime: "image/png".into(), bytes: dot.clone() }))
    }

    #[test]
    fn a_page_becomes_markdown() {
        let d = sample();
        assert_eq!(d.title, "A & B");
        assert_eq!(
            d.markdown("p"),
            "# One\n\nSome **bold**, **heavy** and *slanted* [*link*](<https://a.b/?c=1&d>).  \nNext \\* line\n\n- First\n    1. Deep\n    2. Two\n\n        more\n- Last\n\n\
             | N | V\\|W |\n| --- | --- |\n| a | 1<br>2 |\n\n```\nx < y\n  z\n```\n\n> Said\n\n1\\. not a list ![dot](p/picture-1.png)\n\n# Two\n\nEnd\n"
        );
        let html = d.html_blocks(&d.blocks, &|p| format!("p{p}"));
        assert!(html.contains("<li>First<ol>\n<li>Deep</li>\n<li>Two<p>more</p></li></ol>\n</li>\n<li>Last</li></ul>"), "{html}");
        // What is written reads back as the same.
        assert_eq!(read(&html, &mut |_| Some(d.pictures[0].clone())).markdown("p"), d.markdown("p"));
    }

    #[test]
    fn a_page_becomes_a_word_document_and_a_book() {
        let d = sample();
        let word = crate::core::Office::read(&d.word().unwrap(), "a.docx").unwrap();
        let html = &word.pages[0].html;
        assert!(html.contains("One") && html.contains("Deep") && html.contains("https://a.b/?c=1&amp;d") && word.pictures.len() == 1, "{html}");
        let page = format!("<style>{}</style>{html}", word.css);
        let back = read(&page, &mut |_| Some(d.pictures[0].clone()));
        assert!(back.markdown("p").contains("**bold**, **heavy** and *slanted"), "{}", back.markdown("p"));
        assert!(back.blocks.iter().any(|b| matches!(b, Block::Item(1, Some(1), _))), "{:?}", back.blocks);
        let book = crate::book::epub::read(&d.epub("x").unwrap()).unwrap();
        assert_eq!((book.chapters.len(), &*book.title), (2, "A & B"));
        assert_eq!(book.entries.iter().map(|e| &*e.name).collect::<Vec<_>>(), ["One", "Two"]);
        assert!(book.parts.iter().any(|p| p.mime == "image/png"));
    }

    #[test]
    fn links_find_their_files() {
        let base = "abplus-part://a.b/x/y?q=/z";
        for (link, url) in [
            ("../dot.png", "abplus-part://a.b/dot.png"),
            ("p0", "abplus-part://a.b/x/p0"),
            ("/c?d&amp;e#f", "abplus-part://a.b/c?d&e"),
            ("//h/i", "abplus-part://h/i"),
        ] {
            assert_eq!(resolved(base, link), url);
        }
        let part = |url: &str, mime: &str, bytes: &str| Part { url: url.into(), mime: mime.into(), bytes: bytes.into() };
        let parts = [
            part("s://a/", "text/html", "<img src=p0> <link href='c.css'>"),
            part("s://a/p0", "image/png", "x"),
            part("s://a/c.css", "text/css", "a{b:url(p0)}"),
        ];
        let style = data_url("text/css", b"a{b:url(data:image/png;base64,eA==)}");
        assert_eq!(single(&parts), format!("<img src=\"data:image/png;base64,eA==\"> <link href='{style}'>"));
    }

    #[test]
    fn formulas_stay_tex() {
        let html = crate::html::markdown("A $x_1 < 2$ b\n\n$$\\frac{1}{2}$$\n", &mut |_| None);
        assert_eq!(read(&html, &mut |_| None).markdown("p"), "A $x_1 < 2$ b\n\n$$\\frac{1}{2}$$\n");
    }

    #[test]
    fn odd_pages_do_no_harm() {
        for page in [
            "<table><td>a<table><tr><td>b",
            "</p></div>x",
            "<ul><li><li></ul></ul><li>y",
            "<span class=b>",
            "<pre><pre>",
            "<td>z</td>",
            "<style>.a{",
            "<nav><p>x</nav>y",
        ] {
            let d = read(page, &mut |_| None);
            let _ = (d.markdown("p"), d.text(), d.word().unwrap(), d.epub("n").unwrap());
        }
        assert_eq!(read("<nav><p>x</p></nav>y", &mut |_| None).text(), "y\n");
    }
}
