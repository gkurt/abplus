//! Reads files for a search: text as it is on disk, block by block, and everything else through the readers that show it.

use std::collections::HashMap;
use std::fmt;
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::ops::ControlFlow;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::matcher::{Found, Matcher, Query};
use crate::archive::{refusal, through_bsdtar};
use crate::book::{epub, markup};
use crate::compare::folders::{in_cloud, open_plain};
use crate::convert::page;
use crate::core::{Bytes, Doc, Kind, Listing, MemberKind, Mode, Tree, unpack, unpack_start};
use crate::load::file_name;
use crate::viewer::{Source, Viewer, extension, plain_name};
use crate::{data, font, notebook, office, picture, web};

/// Text is read in blocks of this size. A line that is longer makes them grow, up to `LONGEST`, and is cut there.
const BLOCK: usize = 256 << 10;
const LONGEST: usize = 4 << 20;
/// A file with a zero in its first bytes is not text.
const START: usize = 8 << 10;
const LARGEST_TEXT: u64 = 4 << 30;
/// Files that are read whole into memory, and what may come out of a compressed one.
const LARGEST: u64 = 256 << 20;
/// `xz` can't be unpacked in part, so its files have to be small enough to hold no more than memory has.
const LARGEST_XZ: usize = 4 << 20;
/// Data is read again by its values when its text has other characters written in codes.
const LARGEST_DATA: usize = 16 << 20;
/// Of an archive.
const LARGEST_MEMBER: u64 = 64 << 20;
const LARGEST_ARCHIVE: u64 = 1 << 30;
const MOST_CELLS: usize = 50_000_000;
const MOST_SHEETS: usize = 1000;

/// Where in a file a match is. Numbers of lines and rows are from 0, those of pages and slides from 1.
#[derive(Clone, PartialEq, Debug)]
pub enum Place {
    Line(u64),
    Page(u32),
    Slide(u32),
    /// A part of a document that has a name, such as a paragraph or a cell of a notebook.
    Part(String),
    Chapter {
        index: usize,
        name: String,
    },
    /// Without a row it is the name of the column.
    Cell {
        sheet: usize,
        name: Option<Arc<str>>,
        row: Option<u64>,
        column: Arc<str>,
    },
    /// Data by its keys.
    Value {
        node: usize,
        path: String,
    },
    /// A line of a file in an archive.
    Member {
        path: Arc<str>,
        line: u64,
    },
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Place::Line(n) => write!(f, "{}", n + 1),
            Place::Page(n) => write!(f, "page {n}"),
            Place::Slide(n) => write!(f, "slide {n}"),
            Place::Part(name) | Place::Chapter { name, .. } => f.write_str(name),
            Place::Cell { name, row, column, .. } => {
                if let Some(name) = name {
                    write!(f, "{name}, ")?;
                }
                match row {
                    Some(row) => write!(f, "row {}, {column}", row + 1),
                    None => f.write_str("column name"),
                }
            }
            Place::Value { path, .. } => f.write_str(path),
            Place::Member { path, line } => write!(f, "{path}:{}", line + 1),
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Hit {
    pub place: Place,
    pub text: String,
    /// Places in `text`.
    pub marks: Vec<(u32, u32)>,
    /// What the find field of the viewer gets.
    pub needle: String,
    /// How often that is in the same page, slide or chapter before this one.
    pub before: u32,
}

/// Why a file was not searched.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Trouble {
    NoText,
    TooLarge,
    Locked,
    Unreadable,
    /// It is only in iCloud, and reading it would download it.
    Cloud,
    Stopped,
}

impl Trouble {
    fn of(why: &str) -> Trouble {
        if why.contains("password") || why.contains("protect") {
            Trouble::Locked
        } else if why.contains("too large") || why.contains("over the limit") {
            Trouble::TooLarge
        } else {
            Trouble::Unreadable
        }
    }
}

fn trouble(why: impl AsRef<str>) -> Trouble {
    Trouble::of(why.as_ref())
}

/// How a file is read, from its name.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum How {
    Text,
    /// Text in UTF-16.
    Wide,
    /// Text in a compressed file.
    Packed,
    /// Data by its keys and values.
    Values,
    Pdf,
    /// Word, slides and the like.
    Office,
    Book,
    Notebook,
    /// A mail, or a page with its pictures in one file.
    Web,
    Table,
    Archive,
    Picture,
    /// It has no text.
    Nothing,
}

pub fn how(name: &str) -> How {
    let ext = extension(name);
    match &*ext {
        "pdf" | "pages" => How::Pdf,
        "epub" => How::Book,
        "ipynb" => How::Notebook,
        "eml" | "mhtml" | "mht" | "webarchive" => How::Web,
        "csv" | "tsv" | "tab" | "psv" | "xlsx" | "xlsm" | "xltx" | "xls" | "ods" | "sqlite" | "sqlite3" | "db" | "db3" | "parquet" => How::Table,
        "zip" | "jar" | "war" | "ear" | "aar" | "apk" | "ipa" | "whl" | "egg" | "xpi" | "vsix" | "nupkg" | "cbz" | "tar" | "tgz" | "txz" | "7z"
        | "rar" => How::Archive,
        "svg" => How::Text,
        _ if office::viewer(&ext).is_some() => How::Office,
        _ if picture::shows(name) => How::Picture,
        _ if font::shows(&ext) => How::Nothing,
        _ if plain_name(name) != name => How::Packed,
        _ => How::Text,
    }
}

/// What a file has, as far as it has been read.
pub struct Sink<'a> {
    pub matcher: &'a Matcher,
    pub query: &'a Query,
    /// Hears of each result that is kept, and says whether to go on.
    pub kept: &'a dyn Fn() -> bool,
    pub stop: &'a dyn Fn() -> bool,
    /// Results kept of one file. The rest are counted.
    pub most: usize,
    pub hits: Vec<Hit>,
    pub count: u64,
    /// The file was not searched to its end.
    pub partly: bool,
    pub ocr: bool,
    /// The page, slide or chapter so far, in small letters, and how often it has each needle.
    seen: String,
    had: HashMap<String, (u32, usize)>,
}

impl<'a> Sink<'a> {
    pub fn new(matcher: &'a Matcher, query: &'a Query, most: usize, kept: &'a dyn Fn() -> bool, stop: &'a dyn Fn() -> bool) -> Sink<'a> {
        Sink { ocr: false, matcher, query, kept, stop, most, hits: Vec::new(), count: 0, partly: false, seen: String::new(), had: HashMap::new() }
    }

    /// Searches a text whose first line has the number `line`. Returns whether to go on.
    fn text(&mut self, text: &[u8], line: u64, place: &dyn Fn(u64) -> Place) -> bool {
        let (hits, most, kept) = (&mut self.hits, self.most, self.kept);
        let mut each = |f: Found| {
            if hits.len() >= most {
                return ControlFlow::Continue(());
            }
            hits.push(Hit { place: place(f.line), text: f.text, marks: f.marks, needle: f.needle, before: 0 });
            if kept() { ControlFlow::Continue(()) } else { ControlFlow::Break(()) }
        };
        let (count, whole) = self.matcher.scan(text, line, &mut each, &|| !(self.stop)());
        self.count += count;
        whole && !(self.stop)()
    }

    /// A page, slide or chapter begins, where a viewer starts to search.
    fn begin(&mut self) {
        self.seen.clear();
        self.had.clear();
    }

    /// The same as `text` for one paragraph of a document. Viewers find those by how often the match came before.
    fn paragraph(&mut self, text: &str, place: &dyn Fn() -> Place) -> bool {
        let first = self.hits.len();
        let go_on = self.text(text.as_bytes(), 0, &|_| place());
        let mut here: HashMap<String, u32> = HashMap::new();
        for hit in &mut self.hits[first..] {
            let low = hit.needle.to_lowercase();
            let (count, upto) = self.had.entry(low.clone()).or_default();
            *count += self.seen[*upto..].matches(&low).count() as u32;
            *upto = self.seen.len();
            let own = here.entry(low).or_default();
            hit.before = *count + *own;
            *own += hit.marks.len() as u32;
        }
        self.seen.push('\n');
        self.seen += &text.to_lowercase();
        go_on
    }
}

/// Opens a file that may be read.
fn open(path: &Path, most: u64) -> Result<File, Trouble> {
    let data = path.symlink_metadata().map_err(|_| Trouble::Unreadable)?;
    if in_cloud(&data) {
        return Err(Trouble::Cloud);
    }
    if data.len() > most {
        return Err(Trouble::TooLarge);
    }
    open_plain(path).map_err(|_| Trouble::Unreadable)
}

fn whole(path: &Path, most: u64) -> Result<Vec<u8>, Trouble> {
    let mut out = Vec::new();
    // It can have grown since.
    open(path, most)?.take(most + 1).read_to_end(&mut out).map_err(|_| Trouble::Unreadable)?;
    if out.len() as u64 > most { Err(Trouble::TooLarge) } else { Ok(out) }
}

/// Searches a file of text. `Err` with a way to read it says that it is something else.
pub fn text(path: &Path, buffer: &mut Vec<u8>, sink: &mut Sink) -> Result<Option<How>, Trouble> {
    let mut file = open(path, LARGEST_TEXT)?;
    buffer.resize(BLOCK, 0);
    let (mut have, mut line, mut started) = (0, 0, false);
    let name = file_name(path);
    let mut coded = false;
    loop {
        let read = match file.read(&mut buffer[have..]) {
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return Err(Trouble::Unreadable),
        };
        have += read;
        if !started && (have >= START || read == 0) {
            started = true;
            if let Some(other) = other(&buffer[..have.min(START)]) {
                return Ok(Some(other));
            }
        }
        if !started {
            continue;
        }
        let last = buffer[..have].iter().rposition(|b| *b == b'\n').map(|i| i + 1);
        let end = match last {
            _ if read == 0 => have,
            Some(end) => end,
            None if have < buffer.len() => continue,
            None if buffer.len() < LONGEST => {
                buffer.resize(buffer.len() * 2, 0);
                continue;
            }
            None => have,
        };
        let part = &buffer[..end];
        if !sink.text(part, line, &Place::Line) {
            return Err(Trouble::Stopped);
        }
        coded |= sink.count == 0 && data::reads_file(&name) && part.iter().any(|b| matches!(b, b'\\' | b'&'));
        if read == 0 {
            break;
        }
        line += part.iter().filter(|b| **b == b'\n').count() as u64;
        buffer.copy_within(end..have, 0);
        have -= end;
    }
    let small = file.metadata().is_ok_and(|m| m.len() <= LARGEST_DATA as u64);
    Ok((coded && sink.count == 0 && small).then_some(How::Values))
}

/// What a file is when it isn't plain text, from how it starts.
fn other(start: &[u8]) -> Option<How> {
    if start.starts_with(b"%PDF-") {
        return Some(How::Pdf);
    }
    if start.starts_with(b"\xff\xfe") || start.starts_with(b"\xfe\xff") {
        return Some(How::Wide);
    }
    if !start.contains(&0) {
        return None;
    }
    Some(match start {
        [b'S', b'Q', b'L', b'i', b't', b'e', b' ', b'f', b'o', b'r', b'm', b'a', b't', ..] => How::Table,
        [b'b', b'p', b'l', b'i', b's', b't', b'0', ..] => How::Values,
        _ => How::Nothing,
    })
}

/// Searches a file that needs a reader of its own.
pub fn special(path: &Path, how: How, sink: &mut Sink) -> Result<(), Trouble> {
    let full = file_name(path);
    let name = plain_name(&full).to_owned();
    let mut bytes = whole(path, LARGEST)?;
    if name != full || matches!(&*extension(&full), "tgz" | "txz") {
        bytes = unpacked(bytes)?;
    }
    match how {
        How::Text | How::Packed => plain(&bytes, sink, &Place::Line),
        How::Wide => plain(markup::text(&bytes).as_bytes(), sink, &Place::Line),
        How::Values => values(&bytes, &name, sink),
        How::Pdf => pdf(bytes, &name, sink),
        How::Picture if sink.ocr => {
            let lines = crate::details::words::on_picture(&bytes).map_err(trouble)?;
            for line in lines {
                if !sink.text(line.said.as_bytes(), 0, &|_| Place::Part("Picture".into())) {
                    break;
                }
            }
            Ok(())
        }
        How::Picture => Err(Trouble::NoText),
        How::Office => document(path, bytes, name, sink),
        How::Book => book(&bytes, sink),
        How::Notebook => {
            for (i, cell) in notebook::cells(&bytes).map_err(trouble)?.iter().enumerate() {
                let place = || Place::Part(format!("cell {}", i + 1));
                if !cell.lines().all(|l| sink.paragraph(l, &place)) {
                    return Err(Trouble::Stopped);
                }
            }
            Ok(())
        }
        How::Web => web_page(&bytes, &extension(&name), sink),
        How::Table => table(path, bytes, &name, sink),
        How::Archive => archive(path, bytes, sink),
        How::Nothing => Err(Trouble::NoText),
    }
}

fn unpacked(bytes: Vec<u8>) -> Result<Vec<u8>, Trouble> {
    if bytes.starts_with(b"\xfd7zXZ\0") {
        if bytes.len() > LARGEST_XZ {
            return Err(Trouble::TooLarge);
        }
        let out = Doc::open(Bytes::Owned(bytes), "a.txt.xz", 0, Mode::Text).and_then(|d| d.text().map(|t| t.into_owned())).map_err(trouble)?;
        return if out.len() as u64 > LARGEST { Err(Trouble::TooLarge) } else { Ok(out) };
    }
    let most = LARGEST as usize + 1;
    // Most files are small, and need no room for the largest.
    let mut room = bytes.len().saturating_mul(12).clamp(1 << 20, most);
    loop {
        let out = unpack_start(&bytes, room).map_err(trouble)?;
        if out.len() == most {
            return Err(Trouble::TooLarge);
        }
        if out.len() < room {
            return if out.is_empty() { Err(Trouble::Unreadable) } else { Ok(out) };
        }
        room = room.saturating_mul(8).min(most);
    }
}

fn is_text(bytes: &[u8]) -> bool {
    !bytes[..bytes.len().min(START)].contains(&0)
}

fn plain(bytes: &[u8], sink: &mut Sink, place: &dyn Fn(u64) -> Place) -> Result<(), Trouble> {
    if !is_text(bytes) {
        return Err(Trouble::NoText);
    }
    // In blocks, as from the disk, so that no expression has to go through more at once.
    let (mut at, mut line) = (0, 0);
    while at < bytes.len() {
        let rest = &bytes[at..];
        let end = if rest.len() <= BLOCK {
            rest.len()
        } else {
            let last = rest[..BLOCK].iter().rposition(|b| *b == b'\n');
            last.or_else(|| Some(BLOCK + rest[BLOCK..rest.len().min(LONGEST)].iter().position(|b| *b == b'\n')?))
                .map_or(rest.len().min(LONGEST), |i| i + 1)
        };
        if !sink.text(&rest[..end], line, place) {
            return Err(Trouble::Stopped);
        }
        line += rest[..end].iter().filter(|b| **b == b'\n').count() as u64;
        at += end;
    }
    Ok(())
}

fn values(text: &[u8], name: &str, sink: &mut Sink) -> Result<(), Trouble> {
    let tree = match Tree::read(text, name) {
        Ok(tree) => tree,
        // It has been searched as text already.
        Err(_) if is_text(text) => return Ok(()),
        Err(why) => return Err(trouble(why)),
    };
    sink.partly |= !is_text(text) && (tree.error.is_some() || tree.cut);
    let first = usize::from(tree.nodes.first().is_some_and(|n| n.count() == 1));
    let mut above: Vec<usize> = Vec::new();
    for (i, n) in tree.nodes.iter().enumerate().skip(first) {
        while above.last().is_some_and(|&a| tree.nodes[a].end as usize <= i) {
            above.pop();
        }
        let place = |_| {
            let mut path = String::new();
            for &a in above.iter().chain([&i]).filter(|a| **a != first) {
                data::step(&mut path, &tree.nodes[a], &String::from_utf8_lossy(tree.key(text, &tree.nodes[a])));
            }
            Place::Value { node: i, path }
        };
        for part in [tree.key(text, n), tree.value(text, n)] {
            if !part.is_empty() && !sink.text(part, 0, &place) {
                return Err(Trouble::Stopped);
            }
        }
        if n.holds() {
            above.push(i);
        }
    }
    Ok(())
}

fn pdf(bytes: Vec<u8>, name: &str, sink: &mut Sink) -> Result<(), Trouble> {
    let bytes = if bytes.starts_with(b"PK") {
        // Apple's own documents have a PDF in them to look at.
        let doc = Doc::open(Bytes::Owned(bytes), name, 0, Mode::Auto).map_err(trouble)?;
        if doc.info().map_err(trouble)?.kind != Kind::Pdf {
            return Err(Trouble::NoText);
        }
        doc.text().map_err(trouble)?.into_owned()
    } else {
        bytes
    };
    let (mut stopped, mut said) = (false, false);
    crate::pdf::make::each_page(&bytes, |n, text| {
        said |= !text.trim().is_empty();
        sink.begin();
        stopped = !text.lines().all(|l| sink.paragraph(l, &|| Place::Page(n)));
        // A scanned page may already have a page number or a stamp.
        if sink.ocr && !stopped && !(sink.stop)() && text.trim().chars().take(201).count() <= 200 {
            if n > 50 {
                sink.partly = true;
            } else if let Ok(lines) = crate::details::words::on_page(&bytes, n as usize) {
                said |= !lines.is_empty();
                stopped = !lines.iter().all(|l| sink.paragraph(&l.said, &|| Place::Page(n)));
            } else {
                sink.partly = true;
            }
        }
        !stopped && !(sink.stop)()
    })
    .map_err(trouble)?;
    match (stopped, said) {
        (true, _) => Err(Trouble::Stopped),
        // Only pictures of pages.
        (_, false) => Err(Trouble::NoText),
        _ => Ok(()),
    }
}

/// The text of a page of HTML, with its paragraphs on lines of their own.
fn said(html: &str) -> String {
    page::read(html, &mut |_| None).text()
}

/// Searches a document line by line. `kind` is what a line of it is called.
fn paragraphs(text: &str, sink: &mut Sink, kind: &str) -> Result<(), Trouble> {
    for (i, line) in text.lines().filter(|l| !l.trim().is_empty()).enumerate() {
        if !sink.paragraph(line, &|| Place::Part(format!("{kind} {}", i + 1))) {
            return Err(Trouble::Stopped);
        }
    }
    Ok(())
}

fn document(path: &Path, bytes: Vec<u8>, name: String, sink: &mut Sink) -> Result<(), Trouble> {
    let slides = office::viewer(&extension(&name)) == Some(Viewer::Slides);
    let doc = Doc::open(Bytes::Owned(bytes), &name, 0, Mode::Hex).map_err(trouble)?;
    let read = office::read(&Source { path: path.to_owned(), name, doc }).map_err(trouble)?;
    let html = read.parts.first().map(|p| String::from_utf8_lossy(&p.bytes)).ok_or(Trouble::Unreadable)?;
    if !slides {
        return paragraphs(&said(&html), sink, "paragraph");
    }
    for (i, one) in html.split("<section class=slide").skip(1).enumerate() {
        sink.begin();
        let place = || Place::Slide(i as u32 + 1);
        let text = said(&format!("<section{one}"));
        let notes = read.slides.get(i).map_or("", |s| &s.notes);
        if !text.lines().chain(notes.lines()).all(|l| sink.paragraph(l, &place)) {
            return Err(Trouble::Stopped);
        }
    }
    Ok(())
}

fn book(bytes: &[u8], sink: &mut Sink) -> Result<(), Trouble> {
    let book = epub::read(bytes).map_err(trouble)?;
    for (i, c) in book.chapters.iter().enumerate() {
        let Some(part) = book.parts.iter().find(|p| p.url == c.url) else { continue };
        let name = book.entries.iter().rev().find(|e| e.chapter <= i).map_or_else(|| format!("section {}", i + 1), |e| e.name.clone());
        sink.begin();
        if !said(&markup::text(&part.bytes)).lines().all(|l| sink.paragraph(l, &|| Place::Chapter { index: i, name: name.clone() })) {
            return Err(Trouble::Stopped);
        }
    }
    Ok(())
}

fn web_page(bytes: &[u8], ending: &str, sink: &mut Sink) -> Result<(), Trouble> {
    let parts = match ending {
        "eml" => {
            let (parts, mail) = web::archive::mail(bytes).map_err(trouble)?;
            let head = [("Subject", &mail.subject)].into_iter().chain(mail.fields.iter().map(|(n, v)| (*n, v)));
            let head = head.chain(mail.attachments.iter().map(|(name, _)| ("Attached", name)));
            for (name, value) in head {
                if !sink.text(value.as_bytes(), 0, &|_| Place::Part(name.to_owned())) {
                    return Err(Trouble::Stopped);
                }
            }
            parts
        }
        "webarchive" => web::archive::webarchive(bytes).map_err(trouble)?,
        _ => web::archive::mhtml(bytes).map_err(trouble)?,
    };
    let Some(first) = parts.first() else { return Ok(()) };
    paragraphs(&said(&markup::text(&first.bytes)), sink, "paragraph")
}

fn table(path: &Path, bytes: Vec<u8>, name: &str, sink: &mut Sink) -> Result<(), Trouble> {
    const ROWS: usize = 512;
    let delimited = matches!(&*extension(name), "csv" | "tsv" | "tab" | "psv");
    let query = sink.query;
    // Most files don't have it at all, which is quick to see in their text. Quotes can be written otherwise there.
    let simple = !query.regex && !query.text.contains('"') && is_text(&bytes);
    if delimited && simple && !has(&bytes, sink) {
        return if (sink.stop)() { Err(Trouble::Stopped) } else { Ok(()) };
    }
    let bytes = if delimited && !is_text(&bytes) { markup::text(&bytes).into_bytes() } else { bytes };
    let mut next = Some(bytes);
    let mut cells = 0;
    for sheet in 0.. {
        let bytes = match next.take() {
            Some(b) => b,
            None => whole(path, LARGEST)?,
        };
        let doc = Doc::open(Bytes::Owned(bytes), name, sheet, Mode::Auto).map_err(trouble)?;
        let info = doc.info().map_err(trouble)?;
        if info.kind != Kind::Table || info.format.contains("archive") {
            // A name can say what isn't there.
            let text = doc.text().map_err(trouble)?;
            return if info.note.is_empty() { plain(&text, sink, &Place::Line) } else { Err(Trouble::of(&info.note)) };
        }
        if info.columns.is_empty() && !info.note.is_empty() {
            return Err(Trouble::of(&info.note));
        }
        sink.partly |= !info.note.is_empty();
        let title: Option<Arc<str>> = info.sheets.get(sheet).filter(|_| info.sheets.len() > 1).map(|s| s.as_str().into());
        let columns: Vec<Arc<str>> = info.columns.iter().map(|c| c.name.as_str().into()).collect();
        let at = |row, column: usize| {
            let column = columns.get(column).cloned().unwrap_or_else(|| format!("column {}", column + 1).into());
            Place::Cell { sheet, name: title.clone(), row, column }
        };
        // Letters and numbers that stand in for names are not in the file.
        let named = info.header || ["SQLite", "Parquet"].iter().any(|f| info.format.starts_with(f));
        for (c, name) in columns.iter().enumerate().filter(|_| named) {
            if !sink.text(name.as_bytes(), 0, &|_| at(None, c)) {
                return Err(Trouble::Stopped);
            }
        }
        let mut first = 0;
        while first < info.total {
            let rows = doc.whole_rows(first, ROWS).map_err(trouble)?;
            if rows.is_empty() {
                break;
            }
            for row in &rows {
                for (c, cell) in row.cells.iter().enumerate().filter(|(_, c)| !c.is_empty()) {
                    if !sink.text(cell.as_bytes(), 0, &|_| at(Some(row.source), c)) {
                        return Err(Trouble::Stopped);
                    }
                }
            }
            first += rows.len();
            cells += rows.len() * columns.len();
            if cells > MOST_CELLS || (sink.stop)() {
                sink.partly = true;
                return Ok(());
            }
        }
        if sheet + 1 >= info.sheets.len().min(MOST_SHEETS) {
            sink.partly |= info.sheets.len() > MOST_SHEETS;
            return Ok(());
        }
    }
    Ok(())
}

fn has(bytes: &[u8], sink: &Sink) -> bool {
    let found = AtomicBool::new(false);
    let mut each = |_| {
        found.store(true, Ordering::Relaxed);
        ControlFlow::Break(())
    };
    sink.matcher.scan(bytes, 0, &mut each, &|| !(sink.stop)());
    found.into_inner()
}

fn archive(path: &Path, bytes: Vec<u8>, sink: &mut Sink) -> Result<(), Trouble> {
    let bytes = match through_bsdtar(path, &bytes) {
        Some(converted) => converted.map_err(trouble)?.tar,
        None => bytes,
    };
    let list = Listing::read(&bytes).map_err(trouble)?;
    let (mut left, mut locked, mut files) = (LARGEST_ARCHIVE, 0, 0);
    for m in list.members.iter().filter(|m| m.kind == MemberKind::File && how(&m.path) == How::Text) {
        files += 1;
        locked += usize::from(m.locked());
        if refusal(m).is_some() || m.size > LARGEST_MEMBER.min(left) {
            sink.partly |= !m.locked();
            continue;
        }
        left -= m.size;
        let mut inside = Vec::new();
        if unpack(&bytes, list.zip, m, &mut inside).is_err() {
            sink.partly = true;
            continue;
        }
        let inside = if inside.starts_with(b"\xff\xfe") || inside.starts_with(b"\xfe\xff") { markup::text(&inside).into_bytes() } else { inside };
        let name: Arc<str> = m.path.as_str().into();
        match plain(&inside, sink, &|line| Place::Member { path: name.clone(), line }) {
            Err(Trouble::Stopped) => return Err(Trouble::Stopped),
            _ if (sink.stop)() => return Err(Trouble::Stopped),
            _ => {}
        }
    }
    if locked > 0 && locked == files { Err(Trouble::Locked) } else { Ok(()) }
}
