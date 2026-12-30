//! DOC, ODT and RTF on Linux and Windows, in place of macOS's `textutil`: the text, its formatting, lists, links and tables. A small reader
//! for each makes a `Paper`, and `write.rs` turns that into a page or a document of another type.

use std::path::Path;
use std::rc::Rc;

use super::Office;
use crate::convert::page::{self, Block as Told, Line};
use crate::core::{Bytes, Listing, stream, unpack};

mod doc;
mod odt;
mod rtf;
mod write;

pub const WORKS: bool = true;

/// The most levels of groups, lists and tables inside each other.
const DEEPEST: usize = 100;
/// The files in a document hold no more than this once they are unpacked.
const LARGEST: u64 = 256 << 20;

/// Lengths are in points.
#[derive(Default)]
struct Paper {
    blocks: Vec<Block>,
}

enum Block {
    Text(Para),
    /// Rows of cells.
    Table(Vec<Row>),
}

type Row = Vec<Vec<Para>>;

#[derive(Clone, Default)]
struct Para {
    /// 1 to 6 for a heading.
    level: u8,
    align: Align,
    left: f32,
    right: f32,
    /// How much further the first line starts.
    first: f32,
    before: f32,
    after: f32,
    item: Option<Item>,
    runs: Vec<Run>,
}

/// What makes a paragraph an item of a list.
#[derive(Clone, Debug, PartialEq)]
struct Item {
    deep: usize,
    /// None for a dot.
    number: Option<usize>,
    mark: String,
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
enum Align {
    #[default]
    Start,
    Centre,
    End,
    Both,
}

#[derive(Clone, Debug, PartialEq)]
struct Run {
    text: String,
    look: Look,
}

#[derive(Clone, Debug, PartialEq)]
struct Look {
    font: Option<Rc<str>>,
    size: f32,
    bold: bool,
    italic: bool,
    under: bool,
    strike: bool,
    /// 1 for above the line, -1 for below.
    raised: i8,
    capitals: bool,
    hidden: bool,
    colour: Option<[u8; 3]>,
    back: Option<[u8; 3]>,
    link: Option<Rc<str>>,
}

impl Default for Look {
    fn default() -> Look {
        Look {
            font: None,
            size: 12.0,
            bold: false,
            italic: false,
            under: false,
            strike: false,
            raised: 0,
            capitals: false,
            hidden: false,
            colour: None,
            back: None,
            link: None,
        }
    }
}

impl Para {
    fn push(&mut self, text: &str, look: &Look) {
        if text.is_empty() || look.hidden {
            return;
        }
        let text = if look.capitals { text.to_uppercase() } else { text.to_owned() };
        match self.runs.last_mut().filter(|r| r.look == *look) {
            Some(r) => r.text.push_str(&text),
            None => self.runs.push(Run { text, look: look.clone() }),
        }
    }

    fn text(&self) -> String {
        self.runs.iter().map(|r| &*r.text).collect()
    }
}

/// Puts paragraphs together to cells, rows and tables, as RTF and DOC say where each ends.
#[derive(Default)]
struct Flow {
    paper: Paper,
    rows: Vec<Row>,
    row: Row,
    cell: Vec<Para>,
}

impl Flow {
    fn add(&mut self, p: Para, in_table: bool) {
        if in_table {
            self.cell.push(p);
            return;
        }
        self.end_table();
        self.paper.blocks.push(Block::Text(p));
    }

    fn end_cell(&mut self) {
        self.row.push(std::mem::take(&mut self.cell));
    }

    fn end_row(&mut self) {
        if !self.cell.is_empty() {
            self.end_cell();
        }
        if !self.row.is_empty() {
            self.rows.push(std::mem::take(&mut self.row));
        }
    }

    fn end_table(&mut self) {
        self.end_row();
        if !self.rows.is_empty() {
            self.paper.blocks.push(Block::Table(std::mem::take(&mut self.rows)));
        }
    }

    fn done(mut self) -> Paper {
        self.end_table();
        self.paper
    }
}

/// Addresses that a document may lead to.
fn link(to: &str) -> Option<Rc<str>> {
    let to = to.trim();
    ["http://", "https://", "mailto:"].iter().any(|s| to.starts_with(s)).then(|| to.into())
}

/// How a list counts.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Count {
    Digits,
    Letters { large: bool },
    Roman { large: bool },
}

impl Count {
    fn say(self, n: usize) -> String {
        let (said, large) = match self {
            Count::Digits => return n.to_string(),
            // After z come aa and bb.
            Count::Letters { large } => {
                (char::from(b'a' + (n.max(1) - 1).rem_euclid(26) as u8).to_string().repeat(((n.max(1) - 1) / 26 + 1).min(20)), large)
            }
            Count::Roman { large } => {
                const PARTS: [(usize, &str); 13] = [
                    (1000, "m"),
                    (900, "cm"),
                    (500, "d"),
                    (400, "cd"),
                    (100, "c"),
                    (90, "xc"),
                    (50, "l"),
                    (40, "xl"),
                    (10, "x"),
                    (9, "ix"),
                    (5, "v"),
                    (4, "iv"),
                    (1, "i"),
                ];
                let (mut left, mut out) = (n.min(20_000), String::new());
                for (value, letters) in PARTS {
                    out += &letters.repeat(left / value);
                    left %= value;
                }
                (out, large)
            }
        };
        if large { said.to_uppercase() } else { said }
    }
}

/// The dot of a list. Symbol fonts have theirs at places that mean nothing elsewhere.
fn dot(c: char) -> char {
    match c {
        '\u{f0a7}' | '\u{f06e}' => '▪',
        'o' => '◦',
        '\u{f0fc}' => '✓',
        '\u{f0d8}' | '\u{f0e0}' => '➢',
        '\u{f000}'..='\u{f0ff}' | '\0'..=' ' => '•',
        c => c,
    }
}

/// Text in one of the encodings that Windows has a number for.
fn encoded(bytes: &[u8], page: u16) -> String {
    use encoding_rs::*;
    let e = match page {
        874 => WINDOWS_874,
        932 => SHIFT_JIS,
        936 => GBK,
        949 => EUC_KR,
        950 => BIG5,
        1250 => WINDOWS_1250,
        1251 => WINDOWS_1251,
        1253 => WINDOWS_1253,
        1254 => WINDOWS_1254,
        1255 => WINDOWS_1255,
        1256 => WINDOWS_1256,
        1257 => WINDOWS_1257,
        1258 => WINDOWS_1258,
        10000 => MACINTOSH,
        65001 => UTF_8,
        _ => WINDOWS_1252,
    };
    e.decode_without_bom_handling(bytes).0.into_owned()
}

/// The encoding of a font's character set.
fn page_of(charset: u8) -> Option<u16> {
    Some(match charset {
        0 => 1252,
        77 => 10000,
        128 => 932,
        129 => 949,
        134 => 936,
        136 => 950,
        161 => 1253,
        162 => 1254,
        163 => 1258,
        177 => 1255,
        178 => 1256,
        186 => 1257,
        204 => 1251,
        222 => 874,
        238 => 1250,
        _ => return None,
    })
}

const DAMAGED: &str = "This document can't be read. It may be damaged";
const LOCKED: &str = "This document is protected with a password";

/// What the file holds counts, not its name: many a `.doc` is RTF.
fn read(b: &[u8]) -> Result<Paper, String> {
    if b.starts_with(b"{\\rtf") {
        return rtf::read(b);
    }
    if b.starts_with(b"\xd0\xcf\x11\xe0") {
        return doc::read(b);
    }
    if !b.starts_with(b"PK") {
        return Err(DAMAGED.into());
    }
    let list = Listing::read(b)?;
    let file = |name: &str| -> Result<Option<String>, String> {
        let Some(m) = list.members.iter().find(|m| m.path == name) else { return Ok(None) };
        if m.locked() {
            return Err(LOCKED.into());
        }
        if m.size > LARGEST {
            return Err("This document is too large".into());
        }
        let mut out = Vec::new();
        unpack(b, list.zip, m, &mut out)?;
        Ok(Some(String::from_utf8_lossy(&out).into_owned()))
    };
    if list.members.iter().any(|m| m.path == "word/document.xml") {
        return word(b);
    }
    if file("META-INF/manifest.xml")?.is_some_and(|m| m.contains("encryption-data")) {
        return Err(LOCKED.into());
    }
    let page = file("content.xml")?.ok_or(DAMAGED)?;
    Ok(odt::read(&page, &file("styles.xml")?.unwrap_or_default()))
}

/// A Word document, by way of the page that the core makes of it.
fn word(b: &[u8]) -> Result<Paper, String> {
    let read = Office::read(b, "a.docx")?;
    let html: String = read.pages.iter().map(|p| &*p.html).collect();
    let told = page::read(&format!("<style>{}</style>{html}", read.css), &mut |_| None);
    let mut flow = Flow::default();
    for b in told.blocks {
        let text = |l: &Line| Para { after: 8.0, ..said(l) };
        match b {
            Told::Heading(level, l) => {
                let mut p = Para { level, before: 12.0, after: 4.0, ..said(&l) };
                let size = [18.0, 15.0, 13.0, 12.0, 11.0, 11.0][usize::from(level.clamp(1, 6)) - 1];
                p.runs.iter_mut().for_each(|r| (r.look.bold, r.look.size) = (true, size));
                flow.add(p, false);
            }
            Told::Text(l) => flow.add(text(&l), false),
            Told::Quote(l) => flow.add(Para { left: 36.0, right: 36.0, ..text(&l) }, false),
            Told::Item(deep, n, l) => {
                let item = match n {
                    Some(usize::MAX) => None,
                    n => Some(Item { deep, number: n, mark: n.map_or("•".into(), |n| format!("{n}.")) }),
                };
                let left = 36.0 * (deep.min(8) + 1) as f32;
                flow.add(Para { left, first: if item.is_some() { -18.0 } else { 0.0 }, after: 3.0, item, ..said(&l) }, false);
            }
            Told::Code(c) => {
                let look = Look { font: Some("Courier New".into()), size: 9.0, ..Look::default() };
                for l in c.split('\n') {
                    let mut p = Para::default();
                    p.push(l, &look);
                    flow.add(p, false);
                }
            }
            Told::Table(rows) => {
                for r in rows {
                    for c in r {
                        flow.add(said(&c), true);
                        flow.end_cell();
                    }
                    flow.end_row();
                }
                flow.end_table();
            }
            Told::Rule => flow.add(Para::default(), false),
        }
    }
    Ok(flow.done())
}

fn said(line: &Line) -> Para {
    let mut p = Para::default();
    for r in line.iter().filter(|r| r.picture.is_none()) {
        let l = r.look;
        let to = r.link.as_deref().and_then(link);
        let look = Look {
            font: Some(if l.code { "Courier New" } else { "Calibri" }.into()),
            size: 11.0,
            bold: l.bold,
            italic: l.italic,
            under: l.under || to.is_some(),
            strike: l.strike,
            raised: l.raised,
            colour: to.is_some().then_some([5, 99, 193]),
            link: to,
            ..Look::default()
        };
        p.push(&r.text, &look);
    }
    p
}

fn open(path: &Path) -> Result<Paper, String> {
    read(&Bytes::as_is(path).map_err(|e| e.to_string())?)
}

/// The document as a page. Its lengths are in points, and are named as those of `textutil`, which `old` expects.
pub fn html(path: &Path, _: &str) -> Result<String, String> {
    Ok(write::html(&open(path)?))
}

/// Only the text of a document.
pub fn plain_text(path: &Path) -> Result<Vec<u8>, String> {
    Ok(write::text(&open(path)?).into_bytes())
}

/// Writes a document as another type, such as `docx`.
pub fn rewrite(from: &Path, kind: &str, to: &Path) -> Result<(), String> {
    let p = open(from)?;
    let out = match kind {
        "docx" => write::docx(&p)?,
        "odt" => write::odt(&p)?,
        "rtf" => write::rtf(&p).into_bytes(),
        _ => return Err(format!("This document can't be written as {kind}")),
    };
    std::fs::write(to, out).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests;
