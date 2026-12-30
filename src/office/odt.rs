//! Reads the text of OpenDocument.

use std::collections::HashMap;
use std::rc::Rc;

use super::{Align, Block, Count, DEEPEST, Item, Look, Paper, Para, Row, dot, link};
use crate::book::markup::{Piece, attribute, pieces, plain};

/// What a style changes. The rest comes from the style that it names.
#[derive(Clone, Default)]
struct Style {
    parent: String,
    list: String,
    level: u8,
    set: Vec<(&'static str, String)>,
}

#[derive(Clone)]
enum Mark {
    Dot(char),
    Number { count: Count, before: String, after: String, from: usize },
}

#[derive(Default)]
struct Styles {
    all: HashMap<String, Style>,
    fonts: HashMap<String, String>,
    lists: HashMap<String, Vec<Mark>>,
}

/// The attributes that matter here.
const SETS: [&str; 20] = [
    "font-name",
    "font-family",
    "font-size",
    "font-weight",
    "font-style",
    "color",
    "background-color",
    "text-underline-style",
    "text-line-through-style",
    "text-line-through-type",
    "text-position",
    "text-transform",
    "display",
    "text-align",
    "margin-left",
    "margin-right",
    "text-indent",
    "margin-top",
    "margin-bottom",
    "margin",
];

/// A length in points.
fn length(v: &str) -> Option<f32> {
    let end = v.find(|c: char| !c.is_ascii_digit() && c != '.' && c != '-')?;
    let n: f32 = v[..end].parse().ok()?;
    let each = match &v[end..] {
        "pt" => 1.0,
        "in" => 72.0,
        "cm" => 72.0 / 2.54,
        "mm" => 72.0 / 25.4,
        "pc" => 12.0,
        "px" => 0.75,
        _ => return None,
    };
    Some((n * each).clamp(-2000.0, 2000.0))
}

fn colour(v: &str) -> Option<[u8; 3]> {
    let n = u32::from_str_radix(v.strip_prefix('#').filter(|h| h.len() == 6)?, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

impl Styles {
    fn read(&mut self, page: &str) {
        let mut now: Option<(String, Style)> = None;
        let mut list = String::new();
        for p in pieces(page) {
            match p {
                Piece::Open("font-face", a, _) => {
                    if let (Some(n), Some(f)) = (attribute(a, "name"), attribute(a, "font-family")) {
                        self.fonts.insert(n, f);
                    }
                }
                Piece::Open(tag @ ("style" | "default-style"), a, alone) => {
                    let family = attribute(a, "family").unwrap_or_default();
                    let name = if tag == "style" { attribute(a, "name").unwrap_or_default() } else { String::new() };
                    let parent = attribute(a, "parent-style-name").unwrap_or_default();
                    let s = Style {
                        parent: if tag == "style" { format!("{family}/{parent}") } else { String::new() },
                        list: attribute(a, "list-style-name").unwrap_or_default(),
                        level: attribute(a, "default-outline-level").and_then(|l| l.parse().ok()).unwrap_or(0),
                        set: Vec::new(),
                    };
                    let key = format!("{family}/{name}");
                    if alone { _ = self.all.insert(key, s) } else { now = Some((key, s)) }
                }
                Piece::Close("style" | "default-style") => {
                    if let Some((key, s)) = now.take() {
                        self.all.insert(key, s);
                    }
                }
                Piece::Open("text-properties" | "paragraph-properties", a, _) => {
                    if let Some((_, s)) = &mut now {
                        s.set.extend(SETS.iter().filter_map(|k| Some((*k, attribute(a, k)?))));
                    }
                }
                Piece::Open("list-style", a, _) => list = attribute(a, "name").unwrap_or_default(),
                Piece::Close("list-style") => list.clear(),
                Piece::Open(tag @ ("list-level-style-bullet" | "list-level-style-number" | "list-level-style-image"), a, _) if !list.is_empty() => {
                    let get = |k| attribute(a, k).unwrap_or_default();
                    let count = match &*get("num-format") {
                        "a" => Some(Count::Letters { large: false }),
                        "A" => Some(Count::Letters { large: true }),
                        "i" => Some(Count::Roman { large: false }),
                        "I" => Some(Count::Roman { large: true }),
                        "1" => Some(Count::Digits),
                        _ => None,
                    };
                    let mark = match count {
                        Some(count) if tag.ends_with("number") => {
                            Mark::Number { count, before: get("num-prefix"), after: get("num-suffix"), from: get("start-value").parse().unwrap_or(1) }
                        }
                        _ => Mark::Dot(get("bullet-char").chars().next().map_or('•', dot)),
                    };
                    let levels = self.lists.entry(list.clone()).or_default();
                    if levels.len() < 10 {
                        levels.push(mark);
                    }
                }
                _ => {}
            }
        }
    }

    /// A style and those that it builds on, the last of them first.
    fn chain(&self, key: &str) -> Vec<&Style> {
        let mut out = Vec::new();
        let mut key = key.to_owned();
        while let Some(s) = self.all.get(&key).filter(|_| out.len() < 32) {
            out.push(s);
            key.clone_from(&s.parent);
        }
        out.reverse();
        out
    }

    fn look(&self, key: &str, look: &mut Look) {
        let around = look.size;
        for (k, v) in self.chain(key).iter().flat_map(|s| &s.set) {
            match *k {
                "font-name" => look.font = Some(Rc::from(self.fonts.get(v).unwrap_or(v).trim_matches(['\'', '"']))),
                "font-family" => look.font = Some(Rc::from(v.trim_matches(['\'', '"']))),
                "font-size" => {
                    let part = v.strip_suffix('%').and_then(|p| p.parse::<f32>().ok()).map(|p| around * p / 100.0);
                    look.size = part.or_else(|| length(v)).unwrap_or(look.size).clamp(1.0, 1000.0);
                }
                "font-weight" => look.bold = v == "bold" || v.parse::<u32>().is_ok_and(|n| n >= 600),
                "font-style" => look.italic = v == "italic" || v == "oblique",
                "color" => look.colour = colour(v),
                "background-color" => look.back = colour(v),
                "text-underline-style" => look.under = v != "none",
                "text-line-through-style" | "text-line-through-type" => look.strike = v != "none",
                "text-position" => {
                    let how = v.split_whitespace().next().unwrap_or_default();
                    let n: f32 = how.trim_end_matches('%').parse().unwrap_or(0.0);
                    look.raised = if how == "super" || n > 0.0 { 1 } else { -i8::from(how == "sub" || n < 0.0) };
                }
                "text-transform" => look.capitals = v == "uppercase",
                "display" => look.hidden = v == "none",
                _ => {}
            }
        }
    }

    fn para(&self, name: &str, p: &mut Para, look: &mut Look) {
        let key = format!("paragraph/{name}");
        for s in [&["paragraph/"][..], &[&key]].concat() {
            // The colour behind a paragraph isn't that behind its letters.
            let back = look.back;
            self.look(s, look);
            look.back = back;
            for (k, v) in self.chain(s).iter().flat_map(|s| &s.set) {
                let n = length(v);
                match (*k, n) {
                    ("text-align", _) => {
                        p.align = match &**v {
                            "center" => Align::Centre,
                            "end" | "right" => Align::End,
                            "justify" => Align::Both,
                            _ => Align::Start,
                        }
                    }
                    ("margin", Some(n)) => (p.left, p.right, p.before, p.after) = (n, n, n, n),
                    ("margin-left", Some(n)) => p.left = n,
                    ("margin-right", Some(n)) => p.right = n,
                    ("text-indent", Some(n)) => p.first = n,
                    ("margin-top", Some(n)) => p.before = n,
                    ("margin-bottom", Some(n)) => p.after = n,
                    _ => {}
                }
            }
        }
    }

    fn list_of(&self, name: &str) -> String {
        self.chain(&format!("paragraph/{name}")).iter().rev().map(|s| &s.list).find(|l| !l.is_empty()).cloned().unwrap_or_default()
    }
}

/// A list that is open.
struct Level {
    style: String,
    at: Option<usize>,
    /// The next paragraph is the first of its item.
    fresh: bool,
}

/// What of the page is left out.
const HIDDEN: [&str; 8] =
    ["note", "annotation", "tracked-changes", "forms", "sequence-decls", "ruby-text", "alphabetical-index-mark", "table-of-content-source"];

pub fn read(page: &str, styles: &str) -> Paper {
    let mut all = Styles::default();
    all.read(styles);
    all.read(page);
    let mut out = Paper::default();
    let mut lists: Vec<Level> = Vec::new();
    // Tables that are open, with their rows.
    let mut tables: Vec<Vec<Row>> = Vec::new();
    // Paragraphs that are open: those of a text box are inside another one.
    let mut open: Vec<(Para, Vec<Look>)> = Vec::new();
    let mut hidden: Option<(&str, usize)> = None;
    let mut body = false;
    for p in pieces(page) {
        if let Some((name, deep)) = &mut hidden {
            match p {
                Piece::Open(n, _, false) if n == *name => *deep += 1,
                Piece::Close(n) if n == *name && *deep == 0 => hidden = None,
                Piece::Close(n) if n == *name => *deep -= 1,
                _ => {}
            }
            continue;
        }
        match p {
            Piece::Open("body", ..) => body = true,
            _ if !body => {}
            Piece::Open(name, _, false) if HIDDEN.contains(&name) => hidden = Some((name, 0)),
            Piece::Open("list", a, false) if lists.len() < DEEPEST => {
                let style = attribute(a, "style-name").or_else(|| lists.last().map(|l| l.style.clone())).unwrap_or_default();
                lists.push(Level { style, at: None, fresh: false });
            }
            Piece::Close("list") => _ = lists.pop(),
            Piece::Open("list-item", a, _) => {
                let deep = lists.len().saturating_sub(1);
                if let Some(l) = lists.last_mut() {
                    let from = match all.lists.get(&l.style).and_then(|s| s.get(deep)) {
                        Some(Mark::Number { from, .. }) => *from,
                        _ => 1,
                    };
                    let told = attribute(a, "start-value").and_then(|v| v.parse().ok());
                    l.at = Some(told.unwrap_or(l.at.map_or(from, |n| n.saturating_add(1))));
                    l.fresh = true;
                }
            }
            Piece::Open("table", _, false) if tables.len() < DEEPEST => tables.push(Vec::new()),
            Piece::Close("table") => {
                let Some(rows) = tables.pop() else { continue };
                match tables.last_mut().and_then(|t| t.last_mut()).and_then(|r| r.last_mut()) {
                    // A table in a cell gives its text.
                    Some(cell) => cell.extend(rows.into_iter().flatten().flatten()),
                    None => out.blocks.push(Block::Table(rows)),
                }
            }
            Piece::Open("table-row", ..) => {
                if let Some(t) = tables.last_mut() {
                    t.push(Vec::new());
                }
            }
            Piece::Open("table-cell" | "covered-table-cell", ..) => {
                if let Some(r) = tables.last_mut().and_then(|t| t.last_mut()) {
                    r.push(Vec::new());
                }
            }
            Piece::Open(tag @ ("p" | "h"), a, alone) => {
                let name = attribute(a, "style-name").unwrap_or_default();
                let (mut p, mut look) = (Para::default(), Look::default());
                all.para(&name, &mut p, &mut look);
                if tag == "h" {
                    let level = attribute(a, "outline-level").and_then(|l| l.parse::<u8>().ok());
                    p.level = level.unwrap_or_else(|| all.chain(&format!("paragraph/{name}")).iter().map(|s| s.level).max().unwrap_or(1)).clamp(1, 6);
                }
                let deep = lists.len();
                if let Some(l) = lists.last_mut() {
                    let style = if l.style.is_empty() { all.list_of(&name) } else { l.style.clone() };
                    let left = 18.0 * (deep + 1).min(10) as f32;
                    (p.left, p.first) = (left, 0.0);
                    if std::mem::take(&mut l.fresh) {
                        p.first = -18.0;
                        p.item = Some(match all.lists.get(&style).and_then(|s| s.get(deep - 1)) {
                            Some(Mark::Number { count, before, after, .. }) => {
                                let n = l.at.unwrap_or(1);
                                Item { deep: deep - 1, number: Some(n), mark: format!("{before}{}{after}", count.say(n)) }
                            }
                            Some(Mark::Dot(c)) => Item { deep: deep - 1, number: None, mark: c.to_string() },
                            None => Item { deep: deep - 1, number: None, mark: "•".into() },
                        });
                    }
                }
                open.push((p, vec![look]));
                if alone {
                    finish(&mut open, &mut tables, &mut out);
                }
            }
            Piece::Close("p" | "h") => finish(&mut open, &mut tables, &mut out),
            Piece::Open(tag, a, alone) => {
                let Some((p, looks)) = open.last_mut() else { continue };
                let look = looks.last().cloned().unwrap_or_default();
                match tag {
                    "s" => p.push(&" ".repeat(attribute(a, "c").and_then(|c| c.parse().ok()).unwrap_or(1usize).min(1000)), &look),
                    "tab" => p.push("\t", &look),
                    "line-break" => p.push("\n", &look),
                    "span" | "a" if !alone && looks.len() < DEEPEST * 10 => {
                        let mut look = look;
                        if let Some(name) = attribute(a, "style-name") {
                            all.look(&format!("text/{name}"), &mut look);
                        }
                        if tag == "a" {
                            look.link = attribute(a, "href").as_deref().and_then(link);
                        }
                        looks.push(look);
                    }
                    _ => {}
                }
            }
            Piece::Close("span" | "a") => {
                if let Some((_, looks)) = open.last_mut().filter(|o| o.1.len() > 1) {
                    looks.pop();
                }
            }
            Piece::Text(t) => {
                let Some((p, looks)) = open.last_mut() else { continue };
                // Spaces in a row are one, and none starts a paragraph.
                let mut space = p.runs.last().is_none_or(|r| r.text.ends_with(' '));
                let mut said = String::new();
                for c in plain(t).chars() {
                    let blank = matches!(c, ' ' | '\n' | '\t' | '\r');
                    if !blank {
                        said.push(c);
                    } else if !space {
                        said.push(' ');
                    }
                    space = blank;
                }
                p.push(&said, looks.last().unwrap_or(&Look::default()));
            }
            _ => {}
        }
    }
    while !open.is_empty() {
        finish(&mut open, &mut tables, &mut out);
    }
    out.blocks.extend(tables.into_iter().filter(|t| !t.is_empty()).map(Block::Table));
    out
}

fn finish(open: &mut Vec<(Para, Vec<Look>)>, tables: &mut [Vec<Row>], out: &mut Paper) {
    let Some((p, _)) = open.pop() else { return };
    match tables.last_mut().and_then(|t| t.last_mut()).and_then(|r| r.last_mut()) {
        Some(cell) => cell.push(p),
        None => out.blocks.push(Block::Text(p)),
    }
}
