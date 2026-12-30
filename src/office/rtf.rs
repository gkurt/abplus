//! Reads RTF.

use std::collections::HashMap;
use std::rc::Rc;

use super::{Align, DAMAGED, DEEPEST, Flow, Item, Look, Paper, Para, encoded, link, page_of};

/// What the text of a group is.
#[derive(Clone, Copy, PartialEq)]
enum To {
    Page,
    Nowhere,
    Fonts,
    Colours,
    Styles,
    /// What a field does, such as `HYPERLINK "…"`.
    Field,
    /// The dot or number of an item in a list.
    Mark,
}

#[derive(Clone)]
struct State {
    to: To,
    look: Look,
    para: Para,
    in_table: bool,
    font: i32,
    /// How many characters after `\u` say the same for old programs.
    skip: usize,
    /// How deep the item of a list is.
    deep: usize,
}

#[derive(Default)]
struct Font {
    name: Rc<str>,
    page: Option<u16>,
}

struct Reader {
    s: State,
    stack: Vec<State>,
    fonts: HashMap<i32, Font>,
    colours: Vec<Option<[u8; 3]>>,
    colour: Option<[u8; 3]>,
    /// The headings among the styles.
    levels: HashMap<i32, u8>,
    style: i32,
    flow: Flow,
    /// The runs of the paragraph that is open.
    line: Para,
    /// Bytes whose encoding is that of the font.
    raw: Vec<u8>,
    /// The first half of a character that takes two.
    high: Option<u16>,
    /// Characters still to leave out after `\u`.
    left: usize,
    /// The text of a group that isn't of the page.
    said: String,
    mark: String,
    page: u16,
}

const HIDDEN: [&str; 24] = [
    "pict",
    "nonshppict",
    "header",
    "headerl",
    "headerr",
    "headerf",
    "footer",
    "footerl",
    "footerr",
    "footerf",
    "footnote",
    "info",
    "xe",
    "tc",
    "nonesttables",
    "listtable",
    "listoverridetable",
    "revtbl",
    "generator",
    "NeXTGraphic",
    "comment",
    "bkmkstart",
    "bkmkend",
    "filetbl",
];

pub fn read(b: &[u8]) -> Result<Paper, String> {
    let first = State { to: To::Page, look: Look::default(), para: Para::default(), in_table: false, font: -1, skip: 1, deep: 0 };
    let mut r = Reader {
        s: first,
        stack: Vec::new(),
        fonts: HashMap::new(),
        colours: Vec::new(),
        colour: None,
        levels: HashMap::new(),
        style: 0,
        flow: Flow::default(),
        line: Para::default(),
        raw: Vec::new(),
        high: None,
        left: 0,
        said: String::new(),
        mark: String::new(),
        page: 1252,
    };
    let mut at = 0;
    // Groups deeper than the limit are only counted.
    let mut deeper = 0usize;
    // `\*` says that a program may leave out what it doesn't know.
    let mut may_skip = false;
    while let Some(c) = b.get(at) {
        at += 1;
        match c {
            b'{' => {
                r.flush();
                if r.stack.len() >= DEEPEST * 10 {
                    deeper += 1;
                    continue;
                }
                r.stack.push(r.s.clone());
                r.left = 0;
            }
            b'}' => {
                r.flush();
                if deeper > 0 {
                    deeper -= 1;
                    continue;
                }
                r.left = 0;
                r.close();
                if r.stack.is_empty() {
                    break;
                }
            }
            b'\r' | b'\n' => {}
            b'\\' => {
                let Some(c) = b.get(at) else { break };
                at += 1;
                if !c.is_ascii_alphabetic() {
                    match c {
                        b'\'' => {
                            let digit = |i: usize| b.get(at + i).and_then(|c| char::from(*c).to_digit(16));
                            if let (Some(h), Some(l)) = (digit(0), digit(1)) {
                                r.byte((h * 16 + l) as u8);
                            }
                            at = (at + 2).min(b.len());
                        }
                        b'*' => may_skip = true,
                        b'~' => r.text("\u{a0}"),
                        b'_' => r.text("\u{2011}"),
                        b'-' => r.text("\u{ad}"),
                        b'\r' | b'\n' => _ = r.word("par", None),
                        b'{' | b'}' | b'\\' => r.byte(*c),
                        _ => {}
                    }
                    continue;
                }
                let start = at - 1;
                while b.get(at).is_some_and(u8::is_ascii_alphabetic) {
                    at += 1;
                }
                let name = std::str::from_utf8(&b[start..at]).unwrap_or_default();
                let from = at;
                at += usize::from(b.get(at) == Some(&b'-'));
                while b.get(at).is_some_and(u8::is_ascii_digit) {
                    at += 1;
                }
                let number = std::str::from_utf8(&b[from..at]).ok().and_then(|n| n.parse::<i64>().ok());
                let number = number.map(|n| n.clamp(-(1 << 31), (1 << 31) - 1) as i32);
                at += usize::from(b.get(at) == Some(&b' '));
                if name == "bin" {
                    at = at.saturating_add(number.unwrap_or(0).max(0) as usize).min(b.len());
                    continue;
                }
                if r.left > 0 && name != "u" {
                    r.left -= 1;
                    continue;
                }
                let known = r.word(name, number);
                if may_skip && !known {
                    r.s.to = To::Nowhere;
                }
                may_skip = false;
            }
            c => r.byte(*c),
        }
        if r.flow.paper.blocks.len() > 2_000_000 {
            return Err("This document is too large".into());
        }
    }
    r.flush();
    if !r.line.runs.is_empty() {
        r.end_line();
    }
    if r.flow.paper.blocks.is_empty() && b.len() < 12 {
        return Err(DAMAGED.into());
    }
    Ok(r.flow.done())
}

impl Reader {
    fn byte(&mut self, c: u8) {
        if self.left > 0 {
            self.left -= 1;
            return;
        }
        if self.s.to != To::Nowhere {
            self.raw.push(c);
        }
    }

    /// Reads the bytes that have come. Their encoding is that of the font.
    fn flush(&mut self) {
        if self.raw.is_empty() {
            return;
        }
        let page = self.fonts.get(&self.s.font).and_then(|f| f.page).unwrap_or(self.page);
        let text = encoded(&std::mem::take(&mut self.raw), page);
        self.put(&text);
    }

    fn text(&mut self, text: &str) {
        self.flush();
        if self.left > 0 {
            self.left -= 1;
            return;
        }
        self.put(text);
    }

    fn put(&mut self, text: &str) {
        match self.s.to {
            To::Nowhere => {}
            To::Page => {
                let look = self.s.look.clone();
                self.line.push(text, &look);
            }
            To::Mark => self.mark.push_str(text),
            To::Colours => {
                for _ in text.matches(';') {
                    self.colours.push(self.colour.take());
                }
            }
            To::Fonts => {
                self.said.push_str(text);
                if let Some((name, _)) = self.said.split_once(';') {
                    let name = name.trim().into();
                    self.fonts.entry(self.s.font).or_default().name = name;
                    self.said.clear();
                }
            }
            To::Styles => {
                self.said.push_str(text);
                if let Some((name, _)) = self.said.split_once(';') {
                    let level = name.trim().to_ascii_lowercase().strip_prefix("heading ").and_then(|n| n.parse::<u8>().ok());
                    if let Some(n) = level.filter(|n| (1..=9).contains(n)) {
                        self.levels.insert(self.style, n.min(6));
                    }
                    self.said.clear();
                }
            }
            To::Field => self.said.push_str(text),
        }
    }

    fn close(&mut self) {
        let Some(before) = self.stack.pop() else { return };
        let was = std::mem::replace(&mut self.s, before);
        if was.to == To::Field && self.s.to != To::Field {
            let said = std::mem::take(&mut self.said);
            let to = said.trim_start().strip_prefix("HYPERLINK").and_then(|t| t.split('"').nth(1).or_else(|| t.split_whitespace().next()));
            // What the field shows is the next group in the one around both.
            self.s.look.link = to.and_then(link);
        }
        if was.to != self.s.to && matches!(was.to, To::Fonts | To::Styles) {
            self.said.clear();
        }
    }

    fn end_line(&mut self) {
        let runs = std::mem::take(&mut self.line).runs;
        let mark = std::mem::take(&mut self.mark);
        let mark = mark.trim();
        let mut p = Para { runs, ..self.s.para.clone() };
        if !mark.is_empty() {
            let number = mark.trim_matches(|c: char| !c.is_ascii_alphanumeric()).rsplit('.').next().filter(|n| !n.is_empty());
            // Letters count too, but only the mark says how.
            let number = number.filter(|_| mark != "o").map(|n| n.parse().unwrap_or(1));
            let mark = if number.is_none() { mark.chars().map(super::dot).take(1).collect() } else { mark.to_owned() };
            p.item = Some(Item { deep: self.s.deep.min(8), number, mark });
        }
        self.flow.add(p, self.s.in_table);
    }

    /// Does what a word says. False for one that isn't known.
    fn word(&mut self, name: &str, number: Option<i32>) -> bool {
        self.flush();
        let on = number != Some(0);
        let n = number.unwrap_or(0);
        let points = n as f32 / 20.0;
        let in_page = self.s.to == To::Page;
        match name {
            "u" => {
                let unit = n as u16;
                let c = match (self.high.take(), unit) {
                    (_, 0xd800..=0xdbff) => {
                        self.high = Some(unit);
                        None
                    }
                    (Some(h), 0xdc00..=0xdfff) => char::from_u32(0x10000 + ((u32::from(h) - 0xd800) << 10) + (u32::from(unit) - 0xdc00)),
                    _ => char::from_u32(unit.into()),
                };
                if let Some(c) = c {
                    self.put(c.encode_utf8(&mut [0; 4]));
                }
                self.left = self.s.skip;
            }
            "uc" => self.s.skip = n.clamp(0, 10) as usize,
            "ansicpg" => self.page = n.clamp(0, 65535) as u16,
            "mac" => self.page = 10000,
            "fonttbl" => self.s.to = To::Fonts,
            "colortbl" => self.s.to = To::Colours,
            "stylesheet" => self.s.to = To::Styles,
            "fldinst" if self.s.to != To::Nowhere => {
                self.said.clear();
                self.s.to = To::Field;
            }
            "listtext" | "pntext" if in_page => {
                self.mark.clear();
                self.s.to = To::Mark;
            }
            _ if HIDDEN.contains(&name) => self.s.to = To::Nowhere,
            "red" | "green" | "blue" if self.s.to == To::Colours => {
                let k = ["red", "green", "blue"].iter().position(|c| *c == name).unwrap_or(0);
                self.colour.get_or_insert([0; 3])[k] = n.clamp(0, 255) as u8;
            }
            "f" => {
                self.s.font = n;
                self.s.look.font = self.fonts.get(&n).map(|f| f.name.clone()).filter(|f| !f.is_empty());
                if self.s.to == To::Fonts {
                    self.fonts.entry(n).or_default();
                    self.said.clear();
                }
            }
            "fcharset" if self.s.to == To::Fonts => self.fonts.entry(self.s.font).or_default().page = page_of(n.clamp(0, 255) as u8),
            "cpg" if self.s.to == To::Fonts => self.fonts.entry(self.s.font).or_default().page = Some(n.clamp(0, 65535) as u16),
            "s" => {
                self.style = n;
                self.s.para.level = self.levels.get(&n).copied().unwrap_or(0);
            }
            "outlinelevel" if self.s.to == To::Styles => _ = self.levels.insert(self.style, (n.clamp(0, 5) + 1) as u8),
            "outlinelevel" if (0..=8).contains(&n) => self.s.para.level = (n.min(5) + 1) as u8,
            "pard" => (self.s.para, self.s.in_table, self.s.deep) = (Para::default(), false, 0),
            "plain" => {
                self.s.look = Look { link: self.s.look.link.clone(), ..Look::default() };
                self.s.font = -1;
            }
            "b" => self.s.look.bold = on,
            "i" => self.s.look.italic = on,
            "strike" | "striked" => self.s.look.strike = on,
            "ulnone" => self.s.look.under = false,
            "ulc" => {}
            "ul" | "uld" | "uldash" | "uldashd" | "uldashdd" | "uldb" | "ulth" | "ulw" | "ulwave" | "ulhwave" => self.s.look.under = on,
            "super" => self.s.look.raised = i8::from(on),
            "sub" => self.s.look.raised = -i8::from(on),
            "nosupersub" => self.s.look.raised = 0,
            "caps" => self.s.look.capitals = on,
            "v" | "deleted" => self.s.look.hidden = on,
            "fs" if n > 0 => self.s.look.size = (n as f32 / 2.0).min(1000.0),
            "cf" => self.s.look.colour = self.colours.get(n.max(0) as usize).copied().flatten(),
            "cb" | "chcbpat" | "highlight" => self.s.look.back = self.colours.get(n.max(0) as usize).copied().flatten(),
            "ql" => self.s.para.align = Align::Start,
            "qc" => self.s.para.align = Align::Centre,
            "qr" => self.s.para.align = Align::End,
            "qj" => self.s.para.align = Align::Both,
            "li" => self.s.para.left = points,
            "ri" => self.s.para.right = points,
            "fi" => self.s.para.first = points,
            "sb" => self.s.para.before = points,
            "sa" => self.s.para.after = points,
            "ilvl" => self.s.deep = n.clamp(0, 8) as usize,
            "intbl" => self.s.in_table = true,
            "par" | "sect" if in_page => self.end_line(),
            // A cell in a table that is itself in a cell only ends a paragraph.
            "nestcell" if in_page => self.end_line(),
            "cell" if in_page => {
                self.s.in_table = true;
                if !self.line.runs.is_empty() || self.flow.cell.is_empty() {
                    self.end_line();
                }
                self.flow.end_cell();
            }
            "row" if in_page => self.flow.end_row(),
            "line" | "softline" => self.put("\n"),
            "tab" => self.put("\t"),
            "emdash" => self.put("—"),
            "endash" => self.put("–"),
            "emspace" | "enspace" | "qmspace" => self.put(" "),
            "bullet" => self.put("•"),
            "lquote" => self.put("‘"),
            "rquote" => self.put("’"),
            "ldblquote" => self.put("“"),
            "rdblquote" => self.put("”"),
            _ => return false,
        }
        true
    }
}
