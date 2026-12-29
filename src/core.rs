//! The Blood core: works out what a file is and serves its rows. See `core/abi.blood`.

use std::borrow::Cow;
use std::ffi::{CStr, c_char};
use std::ops::Deref;
use std::path::Path;
use std::sync::{Arc, Mutex, TryLockError};
use std::{fs, io};

unsafe extern "C" {
    fn ev_open(file: *const u8, file_len: usize, name: *const u8, name_len: usize, sheet: u64, mode: u32) -> u64;
    fn ev_own(doc: u64, out: *mut u8, out_len: usize) -> u64;
    fn ev_close(doc: u64);
    fn ev_info(doc: u64, file: *const u8, file_len: usize, out: *mut u8, out_len: usize) -> u64;
    fn ev_rows(doc: u64, file: *const u8, file_len: usize, first: u64, count: u64, out: *mut u8, out_len: usize) -> u64;
    fn ev_cell(doc: u64, file: *const u8, file_len: usize, row: u64, column: u64, out: *mut u8, out_len: usize) -> u64;
    fn ev_arrange(doc: u64, file: *const u8, file_len: usize, needle: *const u8, needle_len: usize, by: u64, dir: u32) -> u64;
    fn ev_header(doc: u64, file: *const u8, file_len: usize, on: u32);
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
        const MAP_FROM: u64 = 64 << 20;
        let file = fs::File::open(path)?;
        if file.metadata()?.len() >= MAP_FROM {
            // SAFETY: the map is read-only. Truncating a mapped file while it is open can still
            // fault, which is the price of opening files larger than memory.
            return Ok(Bytes::Mapped(unsafe { memmap2::Mmap::map(&file)? }));
        }
        Ok(Bytes::Owned(to_utf8(fs::read(path)?)))
    }
}

/// UTF-16 files, which Excel exports as "Unicode text", become UTF-8. The rest stay as they are.
fn to_utf8(bytes: Vec<u8>) -> Vec<u8> {
    let unit: fn([u8; 2]) -> u16 = match bytes.get(..2) {
        Some([0xff, 0xfe]) => u16::from_le_bytes,
        Some([0xfe, 0xff]) => u16::from_be_bytes,
        _ => return bytes,
    };
    let units = bytes[2..].chunks_exact(2).map(|c| unit([c[0], c[1]]));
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

    /// Listed rows from `first`, or `None` while a worker holds the document.
    pub fn rows(&self, first: usize, count: usize) -> Option<Vec<Row>> {
        let doc = match self.handle.try_lock() {
            Ok(d) => d,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => return None,
        };
        let (f, n) = (self.file.as_ptr(), self.file.len());
        let packed = fill(|out, len| unsafe { ev_rows(*doc, f, n, first as u64, count as u64, out, len) }).unwrap_or_default();
        let mut r = Reader(&packed);
        let mut rows = Vec::with_capacity(count);
        while !r.0.is_empty() {
            let source = r.u64();
            let cells = (0..r.u32()).map(|_| r.text()).collect();
            rows.push(Row { source, cells });
        }
        Some(rows)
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
        let left = unsafe {
            ev_arrange(*doc, self.file.as_ptr(), self.file.len(), needle.as_ptr(), needle.len(), by as u64, dir)
        };
        trapped()?;
        Ok(left as usize)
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
            ("dot.png", Image), ("text.svg", Image), ("page.pdf", Pdf), ("notes.md", Markdown), ("dot.tiff", ForeignImage),
            ("dot.heic", ForeignImage), ("letter.docx", ForeignText), ("letter.rtf", ForeignText), ("raw.bin", Text),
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
