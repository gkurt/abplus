//! What differs between two files. Each way of comparing first makes both files the same kind of thing, so that a CSV file can be
//! compared with a workbook and JSON with YAML.

use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::Arc;
use std::{env, fs};

use rune_kit::diff::{DiffOptions, FileDiff, LineKind};

use crate::convert::tree::{self, Value};
use crate::convert::{Class, Folder, Source, Work, native, paper, records};
use crate::core::{Bytes, Doc, Kind, Listing, MemberKind, Mode, unpack};
use crate::data::is_json_number;
use crate::load::file_name;
use crate::system::NAME;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum How {
    Table,
    /// The files in two archives.
    Files,
    /// The files in two folders.
    Folders,
    /// Data by its names and values, however it is written.
    Values,
    Picture,
    /// What a document says, without how it looks.
    Words,
    Text,
    Bytes,
}

impl How {
    pub fn name(self) -> &'static str {
        match self {
            How::Table => "Table",
            How::Files | How::Folders => "Files",
            How::Values => "Values",
            How::Picture => "Picture",
            How::Words => "Words",
            How::Text => "Text",
            How::Bytes => "Bytes",
        }
    }
}

/// How to compare, as far as the person has picked it.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Wish {
    pub how: Option<How>,
    /// The place of a table in `Found::sheets`.
    pub sheet: usize,
    pub key: Key,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub enum Key {
    #[default]
    Best,
    /// Rows belong together by where they are.
    Place,
    Column(String),
}

pub struct Found {
    pub how: How,
    pub ways: Vec<How>,
    pub sheets: Vec<String>,
    pub sheet: usize,
    /// Every byte is the same.
    pub same: bool,
    /// Something to know about this comparison.
    pub note: String,
    pub what: What,
    /// Rows of files that still have to be read to know whether they differ.
    pub pending: Vec<u32>,
}

pub enum What {
    Lines(Box<FileDiff>),
    Table(Table),
    Picture(Picture),
}

const LARGEST_TEXT: usize = 64 << 20;
const MOST_CELLS: usize = 20_000_000;
/// How much of two binary files is shown.
const HEX: usize = 64 << 10;
/// Archives are unpacked in memory to compare what is in them.
const LARGEST_FILE: u64 = 256 << 20;
const LARGEST_ARCHIVE: u64 = 2 << 30;
/// How far apart two colours can be, of 255, before a person sees it.
const SLIGHT: u8 = 10;
const LARGEST_SIDE: u32 = 8192;

struct Side {
    name: String,
    doc: Arc<Doc>,
    /// The file as it is on disk.
    bytes: Bytes,
    source: Option<Source>,
}

impl Side {
    fn open(path: &Path) -> Result<Side, String> {
        let name = file_name(path);
        let said = |e: String| format!("{name} can't be read: {e}");
        let read = || Bytes::read(path).map_err(|e| said(e.to_string()));
        let source = Source::open(path).ok();
        let doc = match &source {
            Some(s) => s.doc.clone(),
            None => Doc::open(read()?, &name, 0, Mode::Auto).map_err(said)?,
        };
        Ok(Side { bytes: read()?, name, doc, source })
    }

    fn class(&self) -> Option<Class> {
        self.source.as_ref().map(|s| s.class)
    }

    fn is_text(&self) -> bool {
        let Ok(text) = self.doc.text() else { return false };
        let start = &text[..text.len().min(8 << 10)];
        let whole = match std::str::from_utf8(start) {
            Ok(_) => true,
            Err(e) => e.error_len().is_none() && start.len() < text.len(),
        };
        whole && !start.contains(&0) && !matches!(self.class(), Some(Class::Pdf))
    }

    fn text(&self) -> Result<String, String> {
        let text = self.doc.text()?;
        if text.len() > LARGEST_TEXT {
            return Err(format!("{} is larger than 64 MB, which is too much to compare as text", self.name));
        }
        let text = String::from_utf8_lossy(&text);
        // Files of Windows end their lines in another way, which no one means by a difference.
        Ok(text.strip_prefix('\u{feff}').unwrap_or(&text).replace("\r\n", "\n"))
    }

    fn source(&self) -> Result<&Source, String> {
        self.source.as_ref().ok_or_else(|| format!("{} can't be compared this way", self.name))
    }

    fn sheets(&self) -> &[String] {
        self.source.as_ref().filter(|s| s.class == Class::Table).map_or(&[], |s| &s.info.sheets)
    }

    fn words(&self) -> Result<String, String> {
        let s = self.source()?;
        if s.class != Class::Pdf {
            return Ok(paper::document(s)?.0.markdown("pictures"));
        }
        let folder = Folder::new(&env::temp_dir())?;
        let out = folder.path().join("a.txt");
        native::pdf_text(s.bytes(), false, &out, &Work::default())?;
        fs::read_to_string(out).map_err(|e| e.to_string())
    }

    /// Names of the columns, and the rows.
    fn table(&self, sheet: Option<usize>) -> Result<Grid, String> {
        let s = self.source()?;
        let doc = match s.class {
            Class::Records => {
                let value = tree::read(&s.doc.text()?, &s.name)?;
                let rows = records(&value).ok_or("There is no table in this file")?.json();
                Doc::open(Bytes::Owned(rows.into_bytes()), "a.json", 0, Mode::Auto)?
            }
            _ => match sheet {
                Some(n) if n != s.info.sheet => Doc::open(Bytes::read(&s.path).map_err(|e| e.to_string())?, &file_name(&s.path), n, Mode::Auto)?,
                _ => s.doc.clone(),
            },
        };
        let info = doc.info()?;
        if info.total * info.columns.len().max(1) > MOST_CELLS {
            return Err(format!("{} has more than 20 million cells, which is too much to compare", self.name));
        }
        let mut rows = Vec::with_capacity(info.total);
        while rows.len() < info.total {
            let some = doc.whole_rows(rows.len(), 4000)?;
            if some.is_empty() {
                break;
            }
            rows.extend(some.into_iter().map(|r| r.cells));
        }
        Ok(Grid { columns: info.columns.into_iter().map(|c| c.name).collect(), named: info.header || info.kind != Kind::Table, rows })
    }

    /// The files in an archive as rows.
    fn files(&self) -> Result<Grid, String> {
        let bytes = self.doc.text()?;
        let list = Listing::read(&bytes)?;
        let files: Vec<_> = list.members.iter().filter(|m| m.kind != MemberKind::Folder).collect();
        let whole = files.iter().map(|m| m.size).fold(0, u64::saturating_add);
        let mut rows = Vec::with_capacity(files.len());
        for m in files {
            let mut inside = Vec::new();
            let mark = if m.locked() || m.size > LARGEST_FILE || whole > LARGEST_ARCHIVE || unpack(&bytes, list.zip, m, &mut inside).is_err() {
                String::new()
            } else {
                format!("{:08x}", crate::convert::crc(&inside))
            };
            rows.push(vec![m.path.clone(), m.size.to_string(), mark]);
        }
        Ok(Grid { columns: ["Name", "Size", "Checksum"].map(String::from).to_vec(), named: true, rows })
    }
}

/// The ways that suit these two, the best one first.
fn ways(a: &Side, b: &Side) -> Vec<How> {
    use Class::{Archive, Book, Data, Markdown, Notebook, Pdf, Records, Slides, Svg, Text, Web, Word};
    let both = |f: fn(Class) -> bool| a.class().zip(b.class()).is_some_and(|(a, b)| f(a) && f(b));
    let rich = |c: Class| matches!(c, Word | Slides | Book | Notebook | Web | Pdf);
    let mut out = Vec::new();
    if both(|c| matches!(c, Class::Table | Records)) {
        out.push(How::Table);
    }
    let holds = |s: &Side| matches!(s.class(), Some(Data | Records)) || s.source.as_ref().is_some_and(|s| crate::data::reads_file(&s.name));
    if holds(a) && holds(b) && both(|c| matches!(c, Class::Table | Data | Records)) {
        out.push(How::Values);
    }
    if both(|c| matches!(c, Class::Picture | Svg)) {
        out.push(How::Picture);
    }
    if both(|c| c == Archive) {
        out.push(How::Files);
    }
    let text = a.is_text() && b.is_text();
    if both(|c| matches!(c, Word | Slides | Book | Notebook | Web | Pdf | Markdown | Text)) && [a, b].iter().any(|s| s.class().is_some_and(rich)) {
        out.push(How::Words);
    }
    if text {
        out.push(How::Text);
    }
    out.push(How::Bytes);
    out
}

pub fn find(a: &Path, b: &Path, wish: &Wish) -> Result<Found, String> {
    match (a.is_dir(), b.is_dir()) {
        (true, true) => return super::folders::find(a, b),
        (false, false) => {}
        (folder, _) => return Err(format!("{} is a folder and the other is a file", file_name(if folder { a } else { b }))),
    }
    let (a, b) = std::thread::scope(|s| {
        let other = s.spawn(|| Side::open(b));
        (Side::open(a), other.join().unwrap_or_else(|_| Err("The second file can't be read".into())))
    });
    let (a, b) = (a?, b?);
    let ways = ways(&a, &b);
    let same = *a.bytes == *b.bytes;
    if let Some(how) = wish.how.filter(|h| ways.contains(h)) {
        return one(&a, &b, how, ways, same, wish);
    }
    // A way that fails, for example for a damaged file, leaves the simpler ones.
    let mut why = String::new();
    for how in ways.clone() {
        match one(&a, &b, how, ways.clone(), same, wish) {
            Ok(mut f) => {
                if f.note.is_empty() && !why.is_empty() {
                    f.note = format!("{why}. This compares them more simply");
                }
                return Ok(f);
            }
            Err(e) if why.is_empty() => why = e.trim_end_matches('.').to_owned(),
            Err(_) => {}
        }
    }
    Err(why)
}

fn one(a: &Side, b: &Side, how: How, ways: Vec<How>, same: bool, wish: &Wish) -> Result<Found, String> {
    let mut found =
        Found { how, ways, sheets: Vec::new(), sheet: 0, same, note: String::new(), what: What::Table(Table::default()), pending: Vec::new() };
    let lines = |name: &str, old: &str, new: &str| What::Lines(Box::new(FileDiff::from_texts_with(name, old, new, DiffOptions::new())));
    found.what = match how {
        How::Table => {
            let (left, right) = (a.sheets(), b.sheets());
            // With only one table on a side, that is the one that is meant.
            let (l, r) = if left.len().max(right.len()) < 2 {
                (Some(None), Some(None))
            } else {
                found.sheets = left.iter().chain(right.iter().filter(|r| !left.contains(r))).cloned().collect();
                found.sheet = wish.sheet.min(found.sheets.len() - 1);
                let name = &found.sheets[found.sheet];
                let of = |s: &[String]| if s.len() < 2 { Some(None) } else { s.iter().position(|x| x == name).map(Some) };
                (of(left), of(right))
            };
            let (l, r) = (l.map(|n| a.table(n)).transpose()?, r.map(|n| b.table(n)).transpose()?);
            if let (true, Some(name)) = (l.is_none() || r.is_none(), found.sheets.get(found.sheet)) {
                found.note = format!("Only {} has the table “{name}”", if l.is_none() { &b.name } else { &a.name });
            }
            let empty = |like: &Option<Grid>| {
                like.as_ref().map(|g| Grid { columns: g.columns.clone(), named: g.named, rows: Vec::new() }).unwrap_or_default()
            };
            let (left, right) = (l.unwrap_or_else(|| empty(&None)), r);
            let right = right.unwrap_or_else(|| Grid { columns: left.columns.clone(), named: left.named, rows: Vec::new() });
            let left = if left.columns.is_empty() { Grid { columns: right.columns.clone(), named: right.named, rows: left.rows } } else { left };
            What::Table(Table::new(left, right, &wish.key))
        }
        How::Folders => return Err("Only folders can be compared this way".into()),
        How::Files => What::Table(Table::new(a.files()?, b.files()?, &Key::Column("Name".into()))),
        How::Values => {
            let (old, new) = (value(a)?, value(b)?);
            let new = like(&old, new);
            lines("a.json", &(old.json() + "\n"), &(new.json() + "\n"))
        }
        How::Picture => What::Picture(Picture::new(a, b)?),
        How::Words => lines("a.txt", &a.words()?, &b.words()?),
        How::Text => lines(&b.name, &a.text()?, &b.text()?),
        How::Bytes => {
            let (x, y) = (&*a.bytes, &*b.bytes);
            let first = x.iter().zip(y).position(|(a, b)| a != b).unwrap_or(x.len().min(y.len()));
            let from = if same { 0 } else { (first / 16).saturating_sub(4) * 16 };
            if !same {
                found.note = format!("The first difference is at byte {}", crate::view::thousands(first + 1));
            }
            if x.len().max(y.len()) - from > HEX {
                found.note +=
                    &format!("{}Only 64 KB from {} are shown", if same { "" } else { ". " }, if same { "the start" } else { "just before it" });
            }
            lines("a.hex", &hex(x, from), &hex(y, from))
        }
    };
    if let (What::Lines(f), false, true) = (&found.what, same, found.note.is_empty())
        && f.hunks.is_empty()
    {
        found.note = match how {
            How::Text => "Only the ends of lines or the mark at the start differ",
            How::Words => "The text is the same. Only the formatting or other content differs",
            _ => "The values are the same. Only the notation differs",
        }
        .into();
    }
    Ok(found)
}

fn hex(bytes: &[u8], from: usize) -> String {
    let mut out = String::new();
    let from = from.min(bytes.len());
    for (i, row) in bytes[from..].chunks(16).take(HEX / 16).enumerate() {
        let shown: Vec<String> = row.iter().map(|b| format!("{b:02x}")).collect();
        let text: String = row.iter().map(|b| if (32..127).contains(b) { *b as char } else { '.' }).collect();
        out += &format!("{:08x}  {:<47}  {text}\n", from + i * 16, shown.join(" "));
    }
    out
}

fn value(s: &Side) -> Result<Value, String> {
    tree::read(&s.doc.text()?, &s.source()?.name).map_err(|e| format!("{}: {e}", s.name))
}

/// `new` with its names in the order that `old` has them, because their order means nothing.
fn like(old: &Value, new: Value) -> Value {
    match (old, new) {
        (Value::Map(old), Value::Map(new)) => {
            let mut left: Vec<Option<(String, Value)>> = new.into_iter().map(Some).collect();
            let at: HashMap<String, usize> = left.iter().enumerate().rev().filter_map(|(i, v)| Some((v.as_ref()?.0.clone(), i))).collect();
            let mut out = Vec::with_capacity(left.len());
            for (k, v) in old {
                if let Some((name, mine)) = at.get(k).and_then(|i| left[*i].take()) {
                    out.push((name, like(v, mine)));
                }
            }
            out.extend(left.into_iter().flatten());
            Value::Map(out)
        }
        (Value::List(old), Value::List(new)) => {
            let mut old = old.iter();
            Value::List(new.into_iter().map(|v| if let Some(o) = old.next() { like(o, v) } else { v }).collect())
        }
        // `1.0` and `1` are one number, and YAML's dates are only text in JSON.
        (Value::Number(a), Value::Number(b)) if canonical(a) == canonical(&b) => Value::Number(a.clone()),
        (Value::Date(a) | Value::Text(a), Value::Date(b) | Value::Text(b)) if *a == b => old.clone(),
        (_, new) => new,
    }
}

#[derive(Default)]
struct Grid {
    columns: Vec<String>,
    /// The names are the file's own.
    named: bool,
    rows: Vec<Vec<String>>,
}

/// What a cell says, whatever type of file it is from: numbers, days and yes or no are written in more than one way.
fn canonical(cell: &str) -> Cow<'_, str> {
    let cell = cell.trim_end();
    if is_json_number(cell) && cell.bytes().filter(u8::is_ascii_digit).count() <= 15 {
        let Ok(n) = cell.parse::<f64>() else { return cell.into() };
        // There is only one zero.
        return format!("{}", if n == 0.0 { 0.0 } else { n }).into();
    }
    if cell.eq_ignore_ascii_case("true") || cell.eq_ignore_ascii_case("false") {
        return cell.to_ascii_lowercase().into();
    }
    cell.strip_suffix(" 00:00:00").or_else(|| cell.strip_suffix("T00:00:00")).filter(|d| d.len() == 10).unwrap_or(cell).into()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Row {
    Same(u32, u32),
    Changed(u32, u32),
    Left(u32),
    Right(u32),
    /// Both have it, but it can't be read.
    Unread(u32, u32),
}

pub struct TableColumn {
    pub name: String,
    pub left: Option<usize>,
    pub right: Option<usize>,
    pub numeric: bool,
}

impl TableColumn {
    /// Whether only one of the files has it: the left, or the right.
    pub fn alone(&self) -> Option<bool> {
        match (self.left, self.right) {
            (Some(_), None) => Some(true),
            (None, Some(_)) => Some(false),
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct Table {
    pub columns: Vec<TableColumn>,
    pub left: Vec<Vec<String>>,
    pub right: Vec<Vec<String>>,
    pub rows: Vec<Row>,
    /// The column that says which rows belong together.
    pub key: Option<usize>,
    /// Changed, only on the left, only on the right.
    pub counts: [usize; 3],
    pub unread: usize,
}

impl Table {
    fn new(left: Grid, right: Grid, key: &Key) -> Table {
        let mut columns: Vec<TableColumn> = Vec::new();
        let by_name = left.named && right.named;
        let mut free: Vec<bool> = vec![true; right.columns.len()];
        for (i, name) in left.columns.iter().enumerate() {
            let to = if by_name {
                right.columns.iter().enumerate().position(|(j, n)| free[j] && n.trim().eq_ignore_ascii_case(name.trim()))
            } else {
                (i < right.columns.len()).then_some(i)
            };
            if let Some(j) = to {
                free[j] = false;
            }
            let name = if left.named { name } else { to.map_or(name, |j| &right.columns[j]) };
            columns.push(TableColumn { name: name.clone(), left: Some(i), right: to, numeric: false });
        }
        for (j, name) in right.columns.iter().enumerate().filter(|(j, _)| free[*j]) {
            columns.push(TableColumn { name: name.clone(), left: None, right: Some(j), numeric: false });
        }
        for c in &mut columns {
            let of = |rows: &[Vec<String>], at: Option<usize>| {
                at.is_none_or(|at| rows.iter().filter_map(|r| r.get(at)).filter(|v| !v.is_empty()).take(200).all(|v| is_json_number(v)))
            };
            c.numeric = of(&left.rows, c.left) && of(&right.rows, c.right);
        }
        let mut t = Table { columns, left: left.rows, right: right.rows, ..Table::default() };
        t.key = match key {
            Key::Place => None,
            Key::Column(name) => t.columns.iter().position(|c| c.alone().is_none() && c.name == *name),
            Key::Best => t.best_key(),
        };
        t.rows = match t.key {
            Some(c) => t.by_key(c),
            None => t.by_place(),
        };
        t.count();
        t
    }

    pub fn count(&mut self) {
        (self.counts, self.unread) = ([0; 3], 0);
        for r in &self.rows {
            match r {
                Row::Same(..) => {}
                Row::Changed(..) => self.counts[0] += 1,
                Row::Left(_) => self.counts[1] += 1,
                Row::Right(_) => self.counts[2] += 1,
                Row::Unread(..) => self.unread += 1,
            }
        }
    }

    /// Files were read since: whether each is the same, or nothing when it could not be read.
    pub fn told(&mut self, read: &[(u32, Option<bool>)]) {
        for (row, same) in read {
            let Some(r) = self.rows.get_mut(*row as usize) else { continue };
            *r = match (*r, same) {
                (Row::Same(i, j), Some(false)) => Row::Changed(i, j),
                (Row::Same(i, j), None) => Row::Unread(i, j),
                (r, _) => r,
            };
        }
        self.count();
    }

    pub fn cell(&self, row: Row, column: usize, right: bool) -> Option<&str> {
        let c = &self.columns[column];
        let (rows, at, of) = match (row, right) {
            (Row::Same(i, _) | Row::Changed(i, _) | Row::Unread(i, _) | Row::Left(i), false) => (&self.left, i, c.left),
            (Row::Same(_, i) | Row::Changed(_, i) | Row::Unread(_, i) | Row::Right(i), true) => (&self.right, i, c.right),
            _ => return None,
        };
        rows[at as usize].get(of?).map(String::as_str)
    }

    /// Whether the two files say something else in this cell.
    pub fn differs(&self, row: Row, column: usize) -> bool {
        matches!(row, Row::Changed(..)) && self.columns[column].alone().is_none() && {
            let of = |right| canonical(self.cell(row, column, right).unwrap_or(""));
            of(false) != of(true)
        }
    }

    fn pair(&self, l: u32, r: u32) -> Row {
        let row = Row::Changed(l, r);
        if (0..self.columns.len()).any(|c| self.differs(row, c)) { row } else { Row::Same(l, r) }
    }

    /// The first column that names each row in both files, and names some of the same rows.
    fn best_key(&self) -> Option<usize> {
        if self.left.is_empty() || self.right.is_empty() {
            return None;
        }
        self.columns.iter().enumerate().filter(|(_, c)| c.alone().is_none()).map(|(i, _)| i).find(|c| {
            let names = |right: bool, rows: usize| {
                let mut out = std::collections::HashSet::with_capacity(rows);
                (0..rows as u32)
                    .all(|i| {
                        let row = if right { Row::Right(i) } else { Row::Left(i) };
                        self.cell(row, *c, right).is_some_and(|v| !v.trim().is_empty() && out.insert(canonical(v)))
                    })
                    .then_some(out)
            };
            let (Some(a), Some(b)) = (names(false, self.left.len()), names(true, self.right.len())) else { return false };
            a.intersection(&b).count() * 2 >= a.len().min(b.len())
        })
    }

    /// Rows in the order of the right file, with those that are gone where they were.
    fn by_key(&self, column: usize) -> Vec<Row> {
        let mut at: HashMap<Cow<str>, VecDeque<u32>> = HashMap::with_capacity(self.left.len());
        for i in 0..self.left.len() as u32 {
            at.entry(canonical(self.cell(Row::Left(i), column, false).unwrap_or(""))).or_default().push_back(i);
        }
        let to: Vec<Option<u32>> =
            (0..self.right.len() as u32).map(|j| at.get_mut(&canonical(self.cell(Row::Right(j), column, true).unwrap_or("")))?.pop_front()).collect();
        let mut gone = vec![true; self.left.len()];
        to.iter().flatten().for_each(|i| gone[*i as usize] = false);
        let mut out = Vec::with_capacity(self.right.len());
        let mut next = 0;
        for (j, to) in to.into_iter().enumerate() {
            let Some(i) = to else {
                out.push(Row::Right(j as u32));
                continue;
            };
            while next < i {
                if gone[next as usize] {
                    out.push(Row::Left(next));
                }
                next += 1;
            }
            out.push(self.pair(i, j as u32));
        }
        out.extend((next..self.left.len() as u32).filter(|i| gone[*i as usize]).map(Row::Left));
        out
    }

    /// Finds the rows that both have, as is done for lines of text, and pairs what is between them.
    fn by_place(&self) -> Vec<Row> {
        let lines = |right: bool, rows: usize| {
            let mut out = String::with_capacity(rows * 17);
            for i in 0..rows as u32 {
                let row = if right { Row::Right(i) } else { Row::Left(i) };
                let mut h = std::hash::DefaultHasher::new();
                for c in (0..self.columns.len()).filter(|c| self.columns[*c].alone().is_none()) {
                    std::hash::Hash::hash(&*canonical(self.cell(row, c, right).unwrap_or("")), &mut h);
                }
                out += &format!("{:016x}\n", std::hash::Hasher::finish(&h));
            }
            out
        };
        let (l, r) = (lines(false, self.left.len()), lines(true, self.right.len()));
        let diff = FileDiff::from_texts_with("rows", &l, &r, DiffOptions::new().context(0));
        let mut out = Vec::with_capacity(self.right.len());
        let (mut i, mut j) = (0u32, 0u32);
        for hunk in &diff.hunks {
            let (mut gone, mut new) = (Vec::new(), Vec::new());
            for line in &hunk.lines {
                match (line.kind, line.old, line.new) {
                    (LineKind::Removed, Some(n), _) => gone.push(n - 1),
                    (LineKind::Added, _, Some(n)) => new.push(n - 1),
                    _ => {}
                }
            }
            let start = gone.first().copied().unwrap_or_else(|| i + (new.first().copied().unwrap_or(j) - j));
            while i < start {
                out.push(self.pair(i, j));
                (i, j) = (i + 1, j + 1);
            }
            let both = gone.len().min(new.len());
            out.extend(gone.iter().zip(&new).map(|(l, r)| self.pair(*l, *r)));
            out.extend(gone[both..].iter().map(|l| Row::Left(*l)));
            out.extend(new[both..].iter().map(|r| Row::Right(*r)));
            (i, j) = (i + gone.len() as u32, j + new.len() as u32);
        }
        while (i as usize) < self.left.len() && (j as usize) < self.right.len() {
            out.push(self.pair(i, j));
            (i, j) = (i + 1, j + 1);
        }
        out
    }
}

pub struct Shot {
    pub size: [u32; 2],
    pub rgba: Vec<u8>,
}

pub struct Picture {
    pub left: Shot,
    pub right: Shot,
    /// The right picture, faded, with what differs in red.
    pub marked: Shot,
    pub changed: usize,
    /// Pixels that differ too little to see, as after saving a picture as JPEG or HEIC.
    pub slight: usize,
}

impl Picture {
    fn new(a: &Side, b: &Side) -> Result<Picture, String> {
        let read = |s: &Side| {
            let source = s.source()?;
            let (w, h, rgba) =
                native::pixels(source.bytes(), source.class == Class::Svg, None).ok_or_else(|| format!("{NAME} can't read {}", s.name))?;
            if w.max(h) > LARGEST_SIDE {
                return Err(format!("{} is larger than 8,192 pixels on a side, which is too much to compare", s.name));
            }
            Ok(Shot { size: [w, h], rgba })
        };
        Ok(Picture::of(read(a)?, read(b)?))
    }

    fn of(left: Shot, right: Shot) -> Picture {
        let size = [left.size[0].max(right.size[0]), left.size[1].max(right.size[1])];
        let mut rgba = Vec::with_capacity(size[0] as usize * size[1] as usize * 4);
        let (mut changed, mut slight) = (0, 0);
        let at = |s: &Shot, x: u32, y: u32| {
            let i = (y as usize * s.size[0] as usize + x as usize) * 4;
            (x < s.size[0] && y < s.size[1]).then(|| [s.rgba[i], s.rgba[i + 1], s.rgba[i + 2], s.rgba[i + 3]])
        };
        for y in 0..size[1] {
            for x in 0..size[0] {
                let (l, r) = (at(&left, x, y), at(&right, x, y));
                // What can't be seen has no colour.
                let same = l == r || l.zip(r).is_some_and(|(l, r)| l[3] == 0 && r[3] == 0);
                if !same {
                    let far = l.zip(r).is_none_or(|(l, r)| l.iter().zip(r).any(|(l, r)| l.abs_diff(r) > SLIGHT));
                    if far {
                        changed += 1
                    } else {
                        slight += 1
                    }
                    rgba.extend(if far { [235, 40, 60, 255] } else { [250, 205, 210, 255] });
                    continue;
                }
                let [r, g, b, a] = r.unwrap_or_default();
                let grey = (u32::from(r) * 30 + u32::from(g) * 59 + u32::from(b) * 11) / 100;
                // On white, and pale, so that the red is easy to see.
                let on_white = (grey * u32::from(a) + 255 * (255 - u32::from(a))) / 255;
                let pale = (190 + on_white / 4) as u8;
                rgba.extend([pale, pale, pale, 255]);
            }
        }
        Picture { left, right, marked: Shot { size, rgba }, changed, slight }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn sample(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("samples").join(name)
    }

    struct Files(Folder);

    impl Files {
        fn new() -> Files {
            Files(Folder::new(&env::temp_dir()).unwrap())
        }

        fn put(&self, name: &str, text: impl AsRef<[u8]>) -> PathBuf {
            let path = self.0.path().join(name);
            fs::write(&path, text).unwrap();
            path
        }
    }

    fn table(a: &Path, b: &Path, wish: &Wish) -> (Table, Found) {
        let mut f = find(a, b, wish).unwrap();
        let What::Table(t) = std::mem::replace(&mut f.what, What::Table(Table::default())) else { panic!("{:?}", f.how) };
        (t, f)
    }

    fn lines(f: &Found) -> (usize, usize) {
        let What::Lines(d) = &f.what else { panic!("{:?}", f.how) };
        (d.deletions(), d.additions())
    }

    #[test]
    fn rows_are_matched_by_what_names_them() {
        let f = Files::new();
        let a = f.put("a.csv", "id,name,n\n1,ann,5\n2,bob,6\n3,cid,7\n4,dan,8\n");
        let b = f.put("b.csv", "n,id,name,new\n7,3,cid,x\n5.0,1,ann,x\n9,2,bob,x\n1,9,eve,x\n");
        let (t, found) = table(&a, &b, &Wish::default());
        assert_eq!((t.key, t.counts, found.same), (Some(0), [1, 1, 1], false));
        assert_eq!(t.rows, [Row::Same(2, 0), Row::Same(0, 1), Row::Changed(1, 2), Row::Right(3), Row::Left(3)]);
        let changed: Vec<_> = (0..4).filter(|c| t.differs(t.rows[2], *c)).collect();
        assert_eq!(changed, [2]);
        assert_eq!((t.cell(t.rows[2], 2, false), t.cell(t.rows[2], 2, true)), (Some("6"), Some("9")));
        assert_eq!((t.columns[3].alone(), t.cell(t.rows[2], 3, false)), (Some(false), None));
    }

    #[test]
    fn rows_without_names_are_matched_by_place() {
        let f = Files::new();
        let a = f.put("a.csv", "x,y\n1,1\n1,1\n2,2\n3,3\n4,4\n");
        let b = f.put("b.csv", "x,y\n1,1\n1,1\n9,9\n2,2\n3,5\n4,4\n");
        let (t, _) = table(&a, &b, &Wish::default());
        assert_eq!(t.key, None);
        assert_eq!(t.rows, [Row::Same(0, 0), Row::Same(1, 1), Row::Right(2), Row::Same(2, 3), Row::Changed(3, 4), Row::Same(4, 5)]);
        // The person can say otherwise, also when a name comes twice.
        let (t, _) = table(&a, &b, &Wish { key: Key::Column("x".into()), ..Wish::default() });
        assert_eq!((t.key, t.counts), (Some(0), [1, 0, 1]));
        let (t, _) = table(&b, &a, &Wish { key: Key::Place, ..Wish::default() });
        assert_eq!(t.counts, [1, 1, 0]);
    }

    #[test]
    fn a_table_is_compared_with_other_types_of_file() {
        let f = Files::new();
        let csv = f.put("a.csv", "name,born,score,ok\nAda & Co,2026-12-29,9.50,true\nÇelik,2024-02-29 14:30:00,,false\n,,,\nlast,,-3,\n");
        let (t, found) = table(&sample("book.xlsx"), &csv, &Wish::default());
        assert_eq!((t.counts, &*found.sheets, found.sheet), ([0; 3], &["People".to_owned(), "Second".into()][..], 0), "{:?}", t.rows);
        let (t, found) = table(&sample("book.xlsx"), &sample("book.ods"), &Wish { sheet: 1, ..Wish::default() });
        assert!(!t.columns.is_empty() && found.sheet == 1);
        let json = f.put("p.json", r#"[{"name":"Ada","age":36},{"name":"Bob","age":42}]"#);
        let (t, _) = table(&sample("people.csv"), &json, &Wish::default());
        assert_eq!(t.counts, [1, 0, 0]);
    }

    #[test]
    fn data_is_compared_by_its_values() {
        let f = Files::new();
        let json = f.put("a.json", r#"{"a":1,"b":{"c":[1,2],"d":"x"},"day":"2024-01-02"}"#);
        let yaml = f.put("b.yaml", "b:\n  d: x\n  c: [1, 2.0]\nday: 2024-01-02\na: 1\n");
        let found = find(&json, &yaml, &Wish::default()).unwrap();
        assert_eq!((found.how, lines(&found)), (How::Values, (0, 0)));
        assert!(found.note.starts_with("The values are the same"));
        let found = find(&json, &f.put("c.yaml", "a: 1\nb: {c: [1, 3], d: x}\nday: 2024-01-02\n"), &Wish::default()).unwrap();
        assert_eq!(lines(&found), (1, 1));
        // A damaged file is still text.
        let found = find(&json, &sample("broken.json"), &Wish::default()).unwrap();
        assert_eq!(found.how, How::Text);
    }

    #[test]
    #[cfg_attr(not(target_os = "macos"), ignore = "later: PDFs")]
    fn text_words_and_bytes() {
        let f = Files::new();
        let a = f.put("a.txt", "one\r\ntwo\r\n");
        let found = find(&a, &f.put("b.txt", "one\ntwo\n"), &Wish::default()).unwrap();
        assert_eq!((found.how, lines(&found), found.same), (How::Text, (0, 0), false));
        assert!(found.note.contains("ends of lines"));
        assert!(find(&a, &a, &Wish::default()).unwrap().same);
        let found = find(&sample("letter.docx"), &sample("page.pdf"), &Wish::default()).unwrap();
        assert_eq!((found.how, lines(&found)), (How::Words, (1, 1)));
        let found = find(&sample("letter.docx"), &sample("report.docx"), &Wish::default()).unwrap();
        assert!(lines(&found).1 > 10);
        let mut bytes: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let a = f.put("a.bin", &bytes);
        bytes[100_000] ^= 1;
        let found = find(&a, &f.put("b.bin", bytes), &Wish::default()).unwrap();
        assert_eq!((found.how, lines(&found)), (How::Bytes, (1, 1)));
        assert!(found.note.starts_with("The first difference is at byte 100,001"), "{}", found.note);
        // Files with nothing in common have only their bytes.
        assert_eq!(find(&sample("dot.png"), &sample("notes.md"), &Wish::default()).unwrap().ways, [How::Bytes]);
        assert!(find(&sample("dot.png"), &sample("nothing"), &Wish::default()).is_err());
    }

    #[test]
    fn archives_are_compared_by_their_files() {
        let (t, found) = table(&sample("files.zip"), &sample("files.tar"), &Wish::default());
        assert_eq!((found.how, t.key), (How::Files, Some(0)));
        assert!(t.rows.iter().any(|r| matches!(r, Row::Same(..))), "{:?}", t.rows);
        let (t, _) = table(&sample("files.zip"), &sample("files.zip"), &Wish::default());
        assert_eq!(t.counts, [0; 3]);
    }

    #[test]
    #[cfg_attr(not(target_os = "macos"), ignore = "later: pictures")]
    fn pictures_are_compared_by_their_pixels() {
        let shot = |size: [u32; 2], at: usize| {
            let mut rgba = [10, 20, 30, 255].repeat((size[0] * size[1]) as usize);
            rgba[at * 4] = 99;
            Shot { size, rgba }
        };
        assert_eq!(Picture::of(shot([4, 3], 5), shot([4, 3], 5)).changed, 0);
        let p = Picture::of(shot([4, 3], 5), shot([4, 3], 6));
        assert_eq!((p.changed, &p.marked.rgba[20..24]), (2, &[235, 40, 60, 255][..]));
        let mut near = shot([4, 3], 5);
        near.rgba[0] += 3;
        let p = Picture::of(shot([4, 3], 5), near);
        assert_eq!((p.changed, p.slight), (0, 1));
        let p = Picture::of(shot([4, 3], 0), shot([2, 5], 0));
        assert_eq!((p.marked.size, p.changed), ([4, 5], 10));
        let found = find(&sample("dot.png"), &sample("dot.tiff"), &Wish::default()).unwrap();
        assert_eq!(found.how, How::Picture);
    }
    /// `ABP_TRY` names a file with a pair of paths, with a tab between them, on each line.
    #[test]
    #[ignore = "a tool, not a test"]
    fn try_pairs() {
        let list = fs::read_to_string(env::var("ABP_TRY").unwrap()).unwrap();
        for (a, b) in list.lines().filter_map(|l| l.split_once('\t')) {
            let start = std::time::Instant::now();
            let said = match find(a.as_ref(), b.as_ref(), &Wish::default()) {
                Ok(f) => {
                    let what = match &f.what {
                        What::Lines(d) => format!("-{} +{}", d.deletions(), d.additions()),
                        What::Table(t) => format!("{:?} of {}, key {:?}", t.counts, t.rows.len(), t.key),
                        What::Picture(p) => format!("{} and {} pixels", p.changed, p.slight),
                    };
                    format!("{:?} of {:?}: {what} {}", f.how, f.ways, f.note)
                }
                Err(e) => format!("ERROR {e}"),
            };
            println!("{:>5} ms  {} {}: {said}", start.elapsed().as_millis(), file_name(a.as_ref()), file_name(b.as_ref()));
        }
    }
}
