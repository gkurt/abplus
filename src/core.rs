//! The Blood core: works out what a file is and serves its rows. See `core/abi.blood`.

use std::borrow::Cow;
use std::ffi::{CStr, c_char};
use std::fs;
use std::io::{self, Write};
use std::ops::Deref;
use std::path::Path;
use std::sync::{Arc, Mutex, TryLockError};

use crate::media::film::{self, Chapter, Film, Track};
use crate::media::subtitles::Line;
use crate::system;

// Blood makes no static library for Windows, so there it is a DLL beside the program.
#[cfg_attr(windows, link(name = "viewcore", kind = "raw-dylib"))]
unsafe extern "C" {
    fn ev_open(file: *const u8, file_len: usize, name: *const u8, name_len: usize, sheet: u64, mode: u32) -> u64;
    fn ev_own(doc: u64, out: *mut u8, out_len: usize) -> u64;
    fn ev_close(doc: u64);
    fn ev_info(doc: u64, file: *const u8, file_len: usize, out: *mut u8, out_len: usize) -> u64;
    fn ev_rows(doc: u64, file: *const u8, file_len: usize, first: u64, count: u64, whole: u32, out: *mut u8, out_len: usize) -> u64;
    fn ev_cell(doc: u64, file: *const u8, file_len: usize, row: u64, column: u64, out: *mut u8, out_len: usize) -> u64;
    fn ev_arrange(doc: u64, file: *const u8, file_len: usize, needle: *const u8, needle_len: usize, by: u64, dir: u32) -> u64;
    fn ev_header(doc: u64, file: *const u8, file_len: usize, on: u32);
    fn ev_tree(text: *const u8, text_len: usize, name: *const u8, name_len: usize) -> u64;
    fn ev_tree_close(tree: u64);
    fn ev_tree_info(tree: u64, out: *mut u8, out_len: usize) -> u64;
    #[allow(clippy::too_many_arguments)]
    fn ev_tree_take(tree: u64, nodes: *mut Node, node_count: usize, marks: *mut Mark, mark_count: usize, extra: *mut u8, extra_len: usize);
    fn ev_unpack_start(file: *const u8, file_len: usize, out: *mut u8, out_len: usize) -> u64;
    fn ev_archive(file: *const u8, file_len: usize) -> u64;
    fn ev_archive_take(list: u64, out: *mut u8, out_len: usize) -> u64;
    #[allow(clippy::too_many_arguments)]
    fn ev_unpack(file: *const u8, file_len: usize, zip: u32, at: u64, packed: u64, size: u64, method: u32, crc: u32) -> u64;
    fn ev_unpacked_info(one: u64, out: *mut u8, out_len: usize) -> u64;
    fn ev_unpacked_part(one: u64, from: u64, out: *mut u8, out_len: usize);
    fn ev_unpacked_close(one: u64);
    fn ev_movie(file: *const u8, file_len: usize, vorbis: u32, sound: u64) -> u64;
    fn ev_film(file: *const u8, file_len: usize, track: u64) -> u64;
    fn ev_movie_close(movie: u64);
    fn ev_movie_info(movie: u64, out: *mut u8, out_len: usize) -> u64;
    fn ev_movie_take(movie: u64, pieces: *mut Piece, piece_count: usize, extra: *mut u8, extra_len: usize);
    fn ev_office(file: *const u8, file_len: usize, name: *const u8, name_len: usize) -> u64;
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    fn ev_brotli(bytes: *const u8, length: usize) -> u64;
    #[cfg(not(target_os = "macos"))]
    fn ev_stream(file: *const u8, file_len: usize, name: *const u8, name_len: usize) -> u64;
    fn ev_office_size(doc: u64) -> u64;
    fn ev_office_take(doc: u64, out: *mut u8, out_len: usize);
    fn blood_last_trap_code() -> i32;
    fn blood_last_trap_msg() -> *const c_char;
}

/// A file's bytes, mapped or read.
pub enum Bytes {
    Mapped(memmap2::Mmap),
    Owned(Vec<u8>),
}

impl Deref for Bytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Bytes::Mapped(m) => m,
            Bytes::Owned(v) => v,
        }
    }
}

impl Bytes {
    /// Small files are read, so that an editor saving over one can't change it under the parser.
    pub fn read(path: &Path) -> io::Result<Bytes> {
        Ok(match Bytes::as_is(path)? {
            Bytes::Owned(v) => Bytes::Owned(to_utf8(v)),
            mapped => mapped,
        })
    }

    /// Without turning UTF-16 into UTF-8.
    pub fn as_is(path: &Path) -> io::Result<Bytes> {
        const MAP_FROM: u64 = 64 << 20;
        let file = fs::File::open(path)?;
        let size = file.metadata()?.len();
        // Reading past the new end of a mapped file that was cut short ends the app, so a copy is mapped instead.
        let copy = if size >= MAP_FROM { system::snapshot(path) } else { None };
        if copy.is_some() || size >= system::MAPPED {
            let file = copy.unwrap_or(file);
            // SAFETY: the map is read-only, and nothing else can reach the copy.
            return Ok(Bytes::Mapped(unsafe { memmap2::Mmap::map(&file)? }));
        }
        Ok(Bytes::Owned(fs::read(path)?))
    }
}

/// UTF-16 files, which Excel exports as "Unicode text", become UTF-8. The rest stay as they are.
fn to_utf8(bytes: Vec<u8>) -> Vec<u8> {
    let unit: fn([u8; 2]) -> u16 = match bytes.get(..2) {
        Some([0xff, 0xfe]) => u16::from_le_bytes,
        Some([0xfe, 0xff]) => u16::from_be_bytes,
        _ => return bytes,
    };
    let units = bytes[2..].as_chunks::<2>().0.iter().map(|c| unit([c[0], c[1]]));
    char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)).collect::<String>().into_bytes()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Table,
    Text,
    Image,
    Pdf,
    Markdown,
    /// Turned into something we can show by the system's own tools.
    ForeignImage,
    ForeignText,
}

#[derive(Clone, Debug)]
pub struct Column {
    pub name: String,
    pub numeric: bool,
}

#[derive(Clone, Debug)]
pub struct Info {
    pub kind: Kind,
    pub header: bool,
    pub total: usize,
    pub format: String,
    pub note: String,
    pub columns: Vec<Column>,
    /// Tables in a database or sheets in a workbook, and the one shown.
    pub sheets: Vec<String>,
    pub sheet: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// The row's place in the file, which stays the same when the list is sorted or filtered.
    pub source: u64,
    pub cells: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Sort {
    #[default]
    None,
    Up(usize),
    Down(usize),
}

/// How to read a file.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mode {
    /// By its format.
    #[default]
    Auto,
    Text,
    Hex,
}

/// An open document. The lock keeps the window from reading rows while a worker sorts them.
pub struct Doc {
    file: Bytes,
    handle: Mutex<u64>,
}

impl Doc {
    pub fn open(file: Bytes, name: &str, sheet: usize, mode: Mode) -> Result<Arc<Doc>, String> {
        let handle = unsafe { ev_open(file.as_ptr(), file.len(), name.as_ptr(), name.len(), sheet as u64, mode as u32) };
        trapped()?;
        Ok(Arc::new(Doc { file, handle: Mutex::new(handle) }))
    }

    pub fn file(&self) -> &[u8] {
        &self.file
    }

    /// The unpacked bytes of a compressed file, or the file's own.
    pub fn text(&self) -> Result<Cow<'_, [u8]>, String> {
        let doc = self.lock();
        let own = fill(|out, len| unsafe { ev_own(*doc, out, len) })?;
        Ok(if own.is_empty() { Cow::Borrowed(&self.file) } else { Cow::Owned(own) })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, u64> {
        self.handle.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn info(&self) -> Result<Info, String> {
        let doc = self.lock();
        let (f, n) = (self.file.as_ptr(), self.file.len());
        let packed = fill(|out, len| unsafe { ev_info(*doc, f, n, out, len) })?;
        let mut r = Reader(&packed);
        let kind = match r.byte() {
            0 => Kind::Table,
            1 => Kind::Text,
            2 => Kind::Image,
            3 => Kind::Pdf,
            4 => Kind::Markdown,
            5 => Kind::ForeignImage,
            _ => Kind::ForeignText,
        };
        let header = r.byte() != 0;
        let total = r.u64() as usize;
        let (format, note) = (r.text(), r.text());
        let columns = (0..r.u32()).map(|_| Column { name: r.text(), numeric: r.byte() != 0 }).collect();
        let sheet = r.u32() as usize;
        let sheets = (0..r.u32()).map(|_| r.text()).collect();
        Ok(Info { kind, header, total, format, note, columns, sheets, sheet })
    }

    /// Listed rows from `first` with long cells cut, or `None` while a worker holds the document.
    pub fn rows(&self, first: usize, count: usize) -> Option<Vec<Row>> {
        let doc = match self.handle.try_lock() {
            Ok(d) => d,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => return None,
        };
        Some(self.read_rows(*doc, first, count, false).unwrap_or_default())
    }

    /// Listed rows with their whole cells, for a worker.
    pub fn whole_rows(&self, first: usize, count: usize) -> Result<Vec<Row>, String> {
        self.read_rows(*self.lock(), first, count, true)
    }

    fn read_rows(&self, doc: u64, first: usize, count: usize, whole: bool) -> Result<Vec<Row>, String> {
        let (f, n) = (self.file.as_ptr(), self.file.len());
        let packed = fill(|out, len| unsafe { ev_rows(doc, f, n, first as u64, count as u64, whole as u32, out, len) })?;
        let mut r = Reader(&packed);
        let mut rows = Vec::with_capacity(count);
        while !r.0.is_empty() {
            let source = r.u64();
            let cells = (0..r.u32()).map(|_| r.text()).collect();
            rows.push(Row { source, cells });
        }
        Ok(rows)
    }

    /// The whole of one cell, however long.
    pub fn cell(&self, source: u64, column: usize) -> String {
        let doc = self.lock();
        let (f, n) = (self.file.as_ptr(), self.file.len());
        let bytes = fill(|out, len| unsafe { ev_cell(*doc, f, n, source, column as u64, out, len) }).unwrap_or_default();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// Filters and sorts, and returns how many rows are left. Slow for large files.
    pub fn arrange(&self, needle: &str, sort: Sort) -> Result<usize, String> {
        let doc = self.lock();
        let (by, dir) = match sort {
            Sort::None => (0, 0),
            Sort::Up(c) => (c, 1),
            Sort::Down(c) => (c, 2),
        };
        let left = unsafe { ev_arrange(*doc, self.file.as_ptr(), self.file.len(), needle.as_ptr(), needle.len(), by as u64, dir) };
        trapped()?;
        Ok(left as usize)
    }

    /// Where the row with the place `source` is among the first `shown` that are listed, which have to be in the order of the file.
    pub fn listed(&self, source: u64, shown: usize) -> Option<usize> {
        let at = |i: usize| self.whole_rows(i, 1).ok()?.first().map(|r| r.source);
        let (mut from, mut to) = (0, shown);
        while from < to {
            let middle = from + (to - from) / 2;
            if at(middle)? < source { from = middle + 1 } else { to = middle }
        }
        (from < shown && at(from)? == source).then_some(from)
    }

    pub fn set_header(&self, on: bool) -> Result<(), String> {
        let doc = self.lock();
        unsafe { ev_header(*doc, self.file.as_ptr(), self.file.len(), on as u32) };
        trapped()
    }
}

impl Drop for Doc {
    fn drop(&mut self) {
        unsafe { ev_close(*self.lock()) }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NodeKind {
    Map,
    List,
    Text,
    Number,
    Bool,
    Null,
    Date,
    /// A name that stands for a value elsewhere in the file.
    Alias,
    /// Bytes, written in base64.
    Data,
}

/// A key and its value. Places are read by `Tree::text`.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Node {
    /// The index, for an item in a list.
    pub key_at: u32,
    key_len: u32,
    value_at: u32,
    value_len: u32,
    /// The node after this one and all it holds.
    pub end: u32,
    shape: u32,
}

impl Node {
    pub fn kind(&self) -> NodeKind {
        use NodeKind::*;
        [Map, List, Text, Number, Bool, Null, Date, Alias, Data][(self.shape & 127).min(8) as usize]
    }
    pub fn holds(&self) -> bool {
        self.shape & 127 < 2
    }
    pub fn count(&self) -> usize {
        if self.holds() { self.value_len as usize } else { 0 }
    }
    pub fn depth(&self) -> usize {
        (self.shape >> 8) as usize
    }
    pub fn in_list(&self) -> bool {
        self.key_len == u32::MAX
    }
    /// The key is the name of an XML attribute.
    pub fn attribute(&self) -> bool {
        self.shape & 128 != 0
    }
}

/// An anchor or a tag before a YAML value.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Mark {
    pub node: u32,
    at: u32,
    len: u32,
}

/// A data file as a flat list of keys and values, in the order of the file.
#[derive(Debug)]
pub struct Tree {
    pub format: String,
    /// Node 0 is the list of documents in the file.
    pub nodes: Vec<Node>,
    marks: Vec<Mark>,
    extra: Vec<u8>,
    text_len: usize,
    /// Where the file can't be read, and why.
    pub error: Option<(usize, String)>,
    /// The file has more than a tree can hold, so its end is missing.
    pub cut: bool,
}

impl Tree {
    pub fn read(text: &[u8], name: &str) -> Result<Tree, String> {
        let handle = unsafe { ev_tree(text.as_ptr(), text.len(), name.as_ptr(), name.len()) };
        trapped()?;
        let packed = match fill(|out, len| unsafe { ev_tree_info(handle, out, len) }) {
            Ok(p) => p,
            Err(e) => {
                unsafe { ev_tree_close(handle) };
                return Err(e);
            }
        };
        let mut r = Reader(&packed);
        let mut nodes = vec![Node::default(); r.u64() as usize];
        let mut marks = vec![Mark::default(); r.u64() as usize];
        let mut extra = vec![0; r.u64() as usize];
        let cut = r.byte() != 0;
        let at = r.u64() as usize;
        let (why, format) = (r.text(), r.text());
        unsafe { ev_tree_take(handle, nodes.as_mut_ptr(), nodes.len(), marks.as_mut_ptr(), marks.len(), extra.as_mut_ptr(), extra.len()) };
        trapped()?;
        marks.sort_unstable_by_key(|m| m.node);
        Ok(Tree { format, nodes, marks, extra, text_len: text.len(), error: (!why.is_empty()).then_some((at, why)), cut })
    }

    fn at<'a>(&'a self, text: &'a [u8], at: u32, len: u32) -> &'a [u8] {
        let (at, len) = (at as usize, len as usize);
        let (from, at) = if at >= self.text_len && len > 0 { (&self.extra[..], at - self.text_len) } else { (text, at) };
        from.get(at..at + len).unwrap_or_default()
    }

    /// The key's name. Empty in a list. `text` is what the tree was read from.
    pub fn key<'a>(&'a self, text: &'a [u8], n: &Node) -> &'a [u8] {
        if n.in_list() { &[] } else { self.at(text, n.key_at, n.key_len) }
    }

    /// The value, for a node that holds no others.
    pub fn value<'a>(&'a self, text: &'a [u8], n: &Node) -> &'a [u8] {
        if n.holds() { &[] } else { self.at(text, n.value_at, n.value_len) }
    }

    /// The anchors and tags of node `i`, as in the file.
    pub fn mark<'a>(&'a self, text: &'a [u8], i: usize) -> Option<&'a [u8]> {
        let at = self.marks.binary_search_by_key(&(i as u32), |m| m.node).ok()?;
        Some(self.at(text, self.marks[at].at, self.marks[at].len))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MemberKind {
    File,
    Folder,
    Link,
    HardLink,
}

/// A file in an archive, as the archive describes it. None of it can be trusted.
#[derive(Clone, Debug)]
pub struct Member {
    pub path: String,
    pub link: String,
    pub kind: MemberKind,
    pub size: u64,
    pub packed: u64,
    at: u64,
    method: u32,
    /// Seconds since 1970, or 0. In a ZIP they count on the clock on the wall.
    pub time: i64,
    crc: u32,
}

impl Member {
    /// A password protects it.
    pub fn locked(&self) -> bool {
        self.method == 65_536
    }
}

/// The files in a ZIP or TAR archive.
#[derive(Debug)]
pub struct Listing {
    pub members: Vec<Member>,
    pub zip: bool,
}

impl Listing {
    pub fn read(file: &[u8]) -> Result<Listing, String> {
        let list = unsafe { ev_archive(file.as_ptr(), file.len()) };
        trapped()?;
        let packed = fill(|out, len| unsafe { ev_archive_take(list, out, len) })?;
        let mut r = Reader(&packed);
        let why = r.text();
        if !why.is_empty() {
            return Err(why);
        }
        let zip = r.byte() != 0;
        let members = (0..r.u64())
            .map(|_| Member {
                path: r.text(),
                link: r.text(),
                kind: [MemberKind::File, MemberKind::Folder, MemberKind::Link, MemberKind::HardLink][r.byte().min(3) as usize],
                size: r.u64(),
                packed: r.u64(),
                at: r.u64(),
                method: r.u32(),
                time: r.u64() as i64,
                crc: r.u32(),
            })
            .collect();
        Ok(Listing { members, zip })
    }
}

/// Unpacks one file of an archive into `out`. Never makes more than `m.size` bytes, but does take that much memory.
pub fn unpack(file: &[u8], zip: bool, m: &Member, out: &mut impl Write) -> Result<(), String> {
    struct Unpacked(u64);
    impl Drop for Unpacked {
        fn drop(&mut self) {
            unsafe { ev_unpacked_close(self.0) }
        }
    }
    let one = Unpacked(unsafe { ev_unpack(file.as_ptr(), file.len(), zip as u32, m.at, m.packed, m.size, m.method, m.crc) });
    trapped()?;
    let packed = fill(|out, len| unsafe { ev_unpacked_info(one.0, out, len) })?;
    let mut r = Reader(&packed);
    let why = r.text();
    if !why.is_empty() {
        return Err(why);
    }
    let (apart, at, len) = (r.byte() != 0, r.u64() as usize, r.u64() as usize);
    if !apart {
        let part = at.checked_add(len).and_then(|end| file.get(at..end)).ok_or("the archive is cut off before its end")?;
        return out.write_all(part).map_err(|e| e.to_string());
    }
    let mut buf = vec![0; 1 << 20];
    for from in (0..len).step_by(buf.len()) {
        let part = &mut buf[..(1 << 20).min(len - from)];
        unsafe { ev_unpacked_part(one.0, from as u64, part.as_mut_ptr(), part.len()) };
        trapped()?;
        out.write_all(part).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The first bytes of what a gzip or zstd file holds, up to `most`. Nothing for other files.
pub fn unpack_start(file: &[u8], most: usize) -> Result<Vec<u8>, String> {
    let mut out = vec![0; most];
    let made = unsafe { ev_unpack_start(file.as_ptr(), file.len(), out.as_mut_ptr(), most) } as usize;
    trapped()?;
    out.truncate(made);
    Ok(out)
}

pub struct OfficePage {
    pub title: String,
    pub notes: String,
    pub hidden: bool,
    pub html: String,
}

/// A presentation or a Word document as HTML. Its pictures are `p0`, `p1` and so on in there.
pub struct Office {
    pub note: String,
    pub css: String,
    /// Of a slide or a page, in points.
    pub width: u32,
    pub height: u32,
    pub slides: bool,
    /// One for each slide, or a single one.
    pub pages: Vec<OfficePage>,
    pub pictures: Vec<(String, Vec<u8>)>,
}

/// What `ev_office` or `ev_brotli` made.
fn take_bytes(handle: u64) -> Result<Vec<u8>, String> {
    let mut packed = vec![0; unsafe { ev_office_size(handle) } as usize];
    unsafe { ev_office_take(handle, packed.as_mut_ptr(), packed.len()) };
    trapped()?;
    Ok(packed)
}

#[cfg(not(target_os = "macos"))]
pub fn brotli(bytes: &[u8]) -> Option<Vec<u8>> {
    let handle = unsafe { ev_brotli(bytes.as_ptr(), bytes.len()) };
    trapped().ok()?;
    take_bytes(handle).ok()
}

impl Office {
    pub fn read(file: &[u8], name: &str) -> Result<Office, String> {
        let handle = unsafe { ev_office(file.as_ptr(), file.len(), name.as_ptr(), name.len()) };
        trapped()?;
        let packed = take_bytes(handle)?;
        let mut r = Reader(&packed);
        let error = r.text();
        if !error.is_empty() {
            return Err(error);
        }
        let (note, css) = (r.text(), r.text());
        let (width, height, slides) = (r.u32(), r.u32(), r.byte() != 0);
        let pages = (0..r.u32()).map(|_| OfficePage { title: r.text(), notes: r.text(), hidden: r.byte() != 0, html: r.text() }).collect();
        let pictures = (0..r.u32())
            .map(|_| {
                let mime = r.text();
                let size = r.u32() as usize;
                (mime, r.take(size).to_vec())
            })
            .collect();
        Ok(Office { note, css, width, height, slides, pages, pictures })
    }
}

/// One of the streams in an old Office file, or nothing when it has none of this name.
#[cfg(not(target_os = "macos"))]
pub fn stream(file: &[u8], name: &str) -> Result<Vec<u8>, String> {
    let handle = unsafe { ev_stream(file.as_ptr(), file.len(), name.as_ptr(), name.len()) };
    trapped()?;
    take_bytes(handle)
}

/// The error of the last call on this thread, if it stopped early.
fn trapped() -> Result<(), String> {
    unsafe {
        if blood_last_trap_code() == 0 {
            return Ok(());
        }
        let msg = blood_last_trap_msg();
        Err(if msg.is_null() { "the parser stopped".into() } else { CStr::from_ptr(msg).to_string_lossy().into_owned() })
    }
}

/// Calls `f` with a buffer, and again with a larger one if the result did not fit.
fn fill(f: impl Fn(*mut u8, usize) -> u64) -> Result<Vec<u8>, String> {
    let mut buf = vec![0u8; 64 << 10];
    loop {
        let need = f(buf.as_mut_ptr(), buf.len()) as usize;
        trapped()?;
        if need <= buf.len() {
            buf.truncate(need);
            return Ok(buf);
        }
        buf.resize(need, 0);
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        a
    }
    fn byte(&mut self) -> u8 {
        self.take(1)[0]
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn u64(&mut self) -> u64 {
        u64::from_le_bytes(self.take(8).try_into().unwrap())
    }
    fn text(&mut self) -> String {
        let n = self.u32() as usize;
        let b = self.take(n);
        String::from_utf8_lossy(b).into_owned()
    }
}

/// Where the bytes of a movie from `at` on are, up to the next piece. See `core/movie.blood`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Piece {
    at: u64,
    from: u64,
}

/// A Matroska, WebM or AVI file as an MP4 that macOS can read. Only its header is new: the frames stay in the file.
pub struct Movie {
    doc: Arc<Doc>,
    pieces: Vec<Piece>,
    extra: Vec<u8>,
    pub size: u64,
    /// The sound's.
    pub rate: u32,
    #[cfg_attr(target_os = "linux", expect(dead_code, reason = "GStreamer says it there"))]
    pub channels: u32,
    /// Of the kind `.mov`, not `.mp4`.
    pub quicktime: bool,
    /// The names of the codecs, empty without such a track. A video that macOS has no decoder for has no frames.
    pub video: String,
    pub sound: String,
    /// What to say about a file that plays.
    pub note: String,
    /// The number of the track with the sound, or 0.
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    pub heard: u64,
}

impl Movie {
    /// `vorbis` is whether macOS can decode that kind of sound. `sound` is the track to hear, or 0 for the one that the file prefers.
    pub fn read(doc: Arc<Doc>, vorbis: bool, sound: u64) -> Result<Movie, String> {
        let file = doc.file();
        let handle = unsafe { ev_movie(file.as_ptr(), file.len(), vorbis as u32, sound) };
        trapped()?;
        let packed = match fill(|out, len| unsafe { ev_movie_info(handle, out, len) }) {
            Ok(p) => p,
            Err(e) => {
                unsafe { ev_movie_close(handle) };
                return Err(e);
            }
        };
        let mut r = Reader(&packed);
        let mut pieces = vec![Piece::default(); r.u64() as usize];
        let mut extra = vec![0; r.u64() as usize];
        let size = r.u64();
        let (rate, channels, quicktime) = (r.u32(), r.u32(), r.byte() != 0);
        let (video, sound, note, error, heard) = (r.text(), r.text(), r.text(), r.text(), r.u64());
        unsafe { ev_movie_take(handle, pieces.as_mut_ptr(), pieces.len(), extra.as_mut_ptr(), extra.len()) };
        trapped()?;
        if error.is_empty() { Ok(Movie { doc, pieces, extra, size, rate, channels, quicktime, video, sound, note, heard }) } else { Err(error) }
    }

    /// Whether there are frames to play, and not just names of codecs.
    pub fn plays(&self) -> bool {
        self.pieces.len() > 1
    }

    /// Fills as much of `out` as there is from `at` on, and returns how much that was.
    pub fn copy(&self, at: u64, out: &mut [u8]) -> usize {
        let mut piece = self.pieces.partition_point(|p| p.at <= at);
        let mut done = 0;
        while done < out.len() && piece > 0 {
            let here = at + done as u64;
            let end = self.pieces.get(piece).map_or(self.size, |p| p.at);
            let from = (self.pieces[piece - 1].from + here - self.pieces[piece - 1].at) as usize;
            let count = (end.saturating_sub(here) as usize).min(out.len() - done);
            let file = self.doc.file();
            let source = if from >= file.len() { self.extra.get(from - file.len()..) } else { file.get(from..) };
            let Some(bytes) = source.and_then(|s| s.get(..count)).filter(|b| !b.is_empty()) else { break };
            out[done..done + count].copy_from_slice(bytes);
            done += count;
            piece = if piece < self.pieces.len() { piece + 1 } else { 0 };
        }
        done
    }
}

/// What a Matroska, WebM or AVI file says about itself.
pub fn film(file: &[u8]) -> Result<Film, String> {
    let packed = film_part(file, 0)?;
    let mut r = Reader(&packed);
    let (title, program, made) = (r.text(), r.text(), r.u64() as i64);
    let seconds = r.u64() as f64 / 1000.0;
    let avi = !crate::media::film::is_matroska(file);
    let track = |r: &mut Reader| {
        let id = r.u64();
        let mut t = Track::new(
            id,
            match r.byte() {
                1 => film::Kind::Video,
                2 => film::Kind::Sound,
                0x11 => film::Kind::Text,
                _ => film::Kind::Other,
            },
        );
        let codec = r.text();
        (t.codec, t.words) = if avi { (codec, film::Words::Unknown) } else { film::matroska_codec(&codec) };
        (t.language, t.name) = (r.text(), r.text());
        let flags = r.byte();
        (t.preferred, t.forced, t.sealed) = (flags & 1 != 0, flags & 2 != 0, flags & 4 != 0);
        t.size = (r.u32(), r.u32());
        let each = r.u64();
        if each > 0 && t.kind == film::Kind::Video {
            t.fps = 1e9 / each as f64;
        }
        (t.rate, t.channels, t.bits) = (r.u32(), r.u32(), r.u32());
        t.colour = [r.byte(), r.byte(), r.byte()];
        let styles = r.u32() as usize;
        t.setup = r.take(styles).to_vec();
        t
    };
    let tracks = (0..r.u32()).map(|_| track(&mut r)).collect();
    let chapters = (0..r.u32()).map(|_| Chapter { at: r.u64() as f64 / 1000.0, name: r.text() }).collect();
    let mut tags = vec![("TITLE".to_owned(), title), ("ENCODER".to_owned(), program)];
    tags.extend((0..r.u32()).map(|_| (r.text(), r.text())));
    let files: Vec<_> = (0..r.u32()).map(|_| (r.text(), r.text(), r.u64() as usize, r.u64() as usize)).collect();
    let cover = files.iter().find(|f| f.1.starts_with("image/")).map(|f| f.2..f.2 + f.3);
    // Nanoseconds since 2001.
    let date = (made != 0).then(|| made / 1_000_000_000 + 978_307_200);
    let fonts = files
        .iter()
        .filter_map(|(_, _, at, len)| {
            let range = *at..at.checked_add(*len)?;
            let bytes = file.get(range.clone())?;
            matches!(bytes.get(..4)?, b"OTTO" | b"ttcf" | b"true" | b"\0\x01\0\0").then_some(range)
        })
        .collect();
    Ok(Film { seconds, tracks, chapters, tags, date, place: None, cover, fonts })
}

/// The text of a track of a Matroska file.
pub fn film_text(file: &[u8], track: u64) -> Result<Vec<Line>, String> {
    let packed = film_part(file, track)?;
    let mut r = Reader(&packed);
    let mut out = Vec::new();
    while !r.0.is_empty() {
        let (from, lasts, size) = (r.u64(), r.u64(), r.u32() as usize);
        out.push(Line { from, lasts: (lasts != u64::MAX).then_some(lasts), said: r.take(size).to_vec() });
    }
    Ok(out)
}

fn film_part(file: &[u8], track: u64) -> Result<Vec<u8>, String> {
    let handle = unsafe { ev_film(file.as_ptr(), file.len(), track) };
    trapped()?;
    let mut out = vec![0; unsafe { ev_office_size(handle) } as usize];
    unsafe { ev_office_take(handle, out.as_mut_ptr(), out.len()) };
    trapped()?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(text: &str) -> Arc<Doc> {
        Doc::open(Bytes::Owned(text.into()), "t.csv", 0, Mode::Auto).unwrap()
    }

    #[test]
    fn rows_cross_the_boundary() {
        let d = open("name,n\n\"a, b\",2\nç,10\n");
        let info = d.info().unwrap();
        assert_eq!((info.kind, info.total, info.header), (Kind::Table, 2, true));
        assert!(info.columns[1].numeric);
        assert_eq!(d.rows(0, 9).unwrap()[0].cells, ["a, b", "2"]);
        assert_eq!(d.arrange("", Sort::Down(1)).unwrap(), 2);
        let top = &d.rows(0, 1).unwrap()[0];
        assert_eq!((top.source, top.cells[0].as_str()), (1, "ç"));
        assert_eq!(d.arrange("a,", Sort::None).unwrap(), 1);
    }

    #[test]
    fn results_larger_than_the_buffer_arrive_whole() {
        let long = "x".repeat(200_000);
        let d = open(&format!("a,b\n1,{long}\n"));
        assert_eq!(d.cell(0, 1), long);
        assert!(d.rows(0, 1).unwrap()[0].cells[1].len() < 1000);
    }

    #[test]
    fn utf16_exports_are_read() {
        let mut b = vec![0xff, 0xfe];
        b.extend("a\tb\n1\té\n".encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(to_utf8(b), "a\tb\n1\té\n".as_bytes());
    }

    fn sample(name: &str, sheet: usize) -> (Arc<Doc>, Info) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples").join(name);
        let doc = Doc::open(Bytes::read(&path).unwrap(), name, sheet, Mode::Auto).unwrap();
        let info = doc.info().unwrap();
        assert_eq!(info.note, "", "{name}");
        (doc, info)
    }

    fn names(info: &Info) -> Vec<&str> {
        info.columns.iter().map(|c| c.name.as_str()).collect()
    }

    /// The samples were written by Python and macOS, not by this app.
    #[test]
    fn sqlite_lists_its_tables() {
        let (d, i) = sample("shop.sqlite", 0);
        assert_eq!((i.format.as_str(), i.total, i.sheets.join(" ")), ("SQLite", 3, "items orders".into()));
        assert_eq!(names(&i), ["id", "name", "price"]);
        assert_eq!(d.rows(1, 1).unwrap()[0].cells, ["2", "çay", "2.5"]);
        let (d, i) = sample("shop.sqlite", 1);
        assert_eq!((i.sheet, i.total), (1, 2));
        assert_eq!(d.rows(0, 1).unwrap()[0].cells, ["1", "", "3 bytes"]);
    }

    #[test]
    fn excel_shows_strings_dates_and_gaps() {
        let (d, i) = sample("book.xlsx", 0);
        assert_eq!((i.sheets.join(" "), i.header), ("People Second".into(), true));
        assert_eq!(names(&i), ["name", "born", "score", "ok"]);
        let rows = d.rows(0, 9).unwrap();
        assert_eq!(rows[0].cells, ["Ada & Co", "2026-12-29", "9.5", "TRUE"]);
        assert_eq!(rows[1].cells, ["Çelik", "2024-02-29 14:30:00", "", "FALSE"]);
        assert_eq!(rows[2].cells, ["", "", "", ""]);
        assert_eq!(rows[3].cells, ["last", "", "-3", ""]);
        assert_eq!(sample("book.xlsx", 1).0.rows(0, 1).unwrap()[0].cells, ["only"]);
    }

    /// Written by xlwt and odfpy.
    #[test]
    fn older_and_open_spreadsheets_show_the_same_kinds_of_cells() {
        let (d, i) = sample("book.xls", 0);
        assert_eq!((i.format.as_str(), i.sheets.join(" "), i.header), ("Excel 97", "People Second Totals".into(), true));
        assert_eq!(names(&i), ["name", "born", "score", "ok", "note"]);
        let rows = d.rows(0, 9).unwrap();
        assert_eq!(rows[0].cells, ["Ada & Co", "2026-12-29", "9.5", "TRUE", "bold and plain"]);
        assert_eq!(rows[1].cells, ["Çelik 日本 😀", "2024-02-29 14:30:00", "0.125", "FALSE", ""]);
        assert_eq!(rows[2].cells, ["", "", "", "", ""]);
        assert_eq!(rows[3].cells, ["last", "18:00:00", "-3", "", "1234567.891"]);
        assert_eq!(sample("book.xls", 1).0.rows(0, 1).unwrap()[0].cells, ["only"]);
        assert_eq!(sample("book.xls", 2).0.rows(2, 1).unwrap()[0].cells[..2], ["", "#DIV/0!"]);

        let (d, i) = sample("book.ods", 0);
        // The file ends in a row that is there a million times, and rows in a thousand cells.
        assert_eq!((i.format.as_str(), i.sheets.join(" "), i.total), ("OpenDocument table", "People Second".into(), 8));
        assert_eq!(names(&i), ["name", "born", "score", "ok", "share"]);
        let rows = d.rows(0, 9).unwrap();
        assert_eq!(rows[0].cells, ["Ada & Co", "2026-12-29", "9.5", "TRUE", "12.5%"]);
        assert_eq!(rows[1].cells, ["Çelik  two\nlines", "2024-02-29 14:30:00", "12:30:05", "FALSE", ""]);
        assert_eq!(rows[6].cells, ["same", "7", "7", "", ""]);
        assert_eq!(rows[7].cells, ["merged", "", "1234.5", "", ""]);
    }

    #[test]
    fn apples_documents_show_their_preview() {
        for (name, kind, format, start) in
            [("letter.pages", Kind::Pdf, "Pages", &b"%PDF-"[..]), ("book.numbers", Kind::Image, "Numbers", b"\xff\xd8\xff")]
        {
            let bytes = Bytes::read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("samples").join(name)).unwrap();
            let d = Doc::open(bytes, name, 0, Mode::Auto).unwrap();
            let i = d.info().unwrap();
            assert_eq!((i.kind, i.format.as_str()), (kind, format));
            assert!(i.note.starts_with("Only the preview") && d.text().unwrap().starts_with(start));
        }
        assert_eq!(sample("deck.key", 0).1.format, "ZIP archive");
    }

    #[test]
    fn damaged_spreadsheets_end_in_a_message() {
        for name in ["book.xls", "book.ods"] {
            let whole = fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("samples").join(name)).unwrap();
            for n in 0..200 {
                let mut bytes = whole.clone();
                match n {
                    0..40 => bytes.truncate(whole.len() * n / 40),
                    40..120 => bytes.iter_mut().skip(n).step_by(97 + n * 31).for_each(|b| *b ^= 0x55),
                    // Counts, lengths and links to other sectors, all as large as they can be.
                    _ => (0..4).for_each(|i| bytes[whole.len() * (n - 120) / 80 + i] = 0xff),
                }
                let i = Doc::open(Bytes::Owned(bytes), name, 0, Mode::Auto).unwrap().info().unwrap();
                // Without its first bytes a file is no longer known as what it was.
                assert!(i.kind == Kind::Table || !i.note.is_empty() || i.format == "Binary" || n == 0, "{name} {n}");
            }
        }
    }

    #[test]
    fn parquet_shows_its_values() {
        let (d, i) = sample("orders.parquet", 0);
        assert_eq!((i.format.as_str(), i.total, i.columns[2].numeric), ("Parquet", 3, true));
        let rows = d.rows(0, 9).unwrap();
        assert_eq!(rows[0].cells[1..5], ["Ada", "12.50", "2026-12-29", "2026-12-29 14:30:00.500 UTC"]);
        assert_eq!(rows[1].cells[11..14], ["[]", r#"{"city":null,"zip":null}"#, "{}"]);
        // The third row is in the second group.
        assert_eq!(rows[2].cells[..3], ["3", "", ""]);
        assert_eq!(d.arrange("", Sort::Up(2)).unwrap(), 3);
        assert_eq!(d.rows(0, 1).unwrap()[0].cells[2], "-0.05");
        assert_eq!(d.cell(0, 12), r#"{"city":"İzmir","zip":[35,null]}"#);
    }

    #[test]
    fn json_lists_become_tables_and_the_rest_is_indented() {
        let (d, i) = sample("list.json", 0);
        assert_eq!((i.kind, names(&i)), (Kind::Table, vec!["id", "tags", "who"]));
        assert_eq!(d.rows(0, 2).unwrap()[0].cells, ["1", r#"["a","b"]"#, ""]);
        assert_eq!(d.rows(1, 1).unwrap()[0].cells, ["2", "", "Zoë \"Z\""]);
        assert_eq!(sample("log.jsonl", 0).1.total, 2);
        let (_, i) = sample("object.json", 0);
        assert_eq!((i.kind, i.total > 3), (Kind::Text, true));
    }

    #[test]
    fn archives_and_compressed_files() {
        for (name, format) in [("files.zip", "ZIP archive"), ("files.tar", "TAR archive"), ("files.tgz", "TAR archive in gzip")] {
            let (d, i) = sample(name, 0);
            assert_eq!(i.format, format);
            let all: Vec<_> = d.rows(0, 9).unwrap().into_iter().map(|r| r.cells[..2].join("=")).collect();
            assert!(all.contains(&"data/a.txt=5".to_string()), "{name}: {all:?}");
        }
        for name in ["people.csv.gz", "people.csv.xz"] {
            let (d, i) = sample(name, 0);
            assert_eq!((i.kind, i.total), (Kind::Table, 2), "{name}");
            assert_eq!(d.arrange("bob", Sort::None).unwrap(), 1);
            assert_eq!(d.rows(0, 1).unwrap()[0].cells[0], "Bob");
        }
    }

    #[test]
    fn any_file_opens_as_text_or_hex() {
        let packed = fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/people.csv.gz")).unwrap();
        let d = Doc::open(Bytes::Owned(packed.clone()), "people.csv.gz", 0, Mode::Text).unwrap();
        assert_eq!((d.info().unwrap().total, d.rows(1, 1).unwrap()[0].cells[0].as_str()), (3, "Ada,36"));
        assert!(d.text().unwrap().starts_with(b"name,age"));
        let d = Doc::open(Bytes::Owned(packed), "people.csv.gz", 0, Mode::Hex).unwrap();
        assert!(d.rows(0, 1).unwrap()[0].cells[0].contains("1f 8b"));
    }

    #[test]
    fn every_kind_is_recognised() {
        use Kind::*;
        for (name, kind) in [
            ("dot.png", Image),
            ("text.svg", Image),
            ("page.pdf", Pdf),
            ("notes.md", Markdown),
            ("dot.tiff", ForeignImage),
            ("dot.heic", ForeignImage),
            ("dot.avif", ForeignImage),
            ("dot.icns", ForeignImage),
            ("dot.jp2", ForeignImage),
            ("dot.jxl", ForeignImage),
            ("dot.psd", ForeignImage),
            ("letter.docx", ForeignText),
            ("letter.rtf", ForeignText),
            ("raw.bin", Text),
        ] {
            assert_eq!(sample(name, 0).1.kind, kind, "{name}");
        }
    }

    /// Damaged files must end in a note or an error, never in a crash.
    #[test]
    fn cut_off_samples_do_not_crash() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples");
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let whole = fs::read(&path).unwrap();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            for part in [1, 3, 5, 7, 9] {
                let cut = whole[..whole.len() * part / 10].to_vec();
                if let Ok(d) = Doc::open(Bytes::Owned(cut), &name, 0, Mode::Auto) {
                    let info = d.info().unwrap();
                    d.rows(0, 20).unwrap();
                    d.arrange("a", Sort::Up(0)).unwrap_or_else(|e| panic!("{name} {info:?}: {e}"));
                }
            }
        }
    }
}
