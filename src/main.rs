//! Opens any file and shows what is in it. The Blood core reads the file, this draws it with Rune.

mod core;
mod load;
mod view;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;
use std::time::Duration;

use rune::{
    App, AppSpec, FileDialogOptions, Image, ImageCache, Key, KeyEvent, MenuItem, PageImage, PdfPreview, Pixels, TextEdit, Tx, Waker,
};
use rune_kit::{SortDir, TableState};

use crate::core::{Doc, Info, Kind, Row, Sort};
use crate::load::Loaded;

/// Rows are fetched from the core and kept in blocks of this many.
const BLOCK: usize = 64;
/// Blocks kept before the cache starts over.
const MAX_BLOCKS: usize = 64;

/// What a worker has finished.
enum Done {
    Loaded { ticket: u64, path: PathBuf, result: Result<Loaded, String> },
    Arranged { ticket: u64, shown: Result<usize, String> },
    Page { version: u64, index: usize, page: Option<PageImage> },
}

/// A PDF whose pages are drawn by a worker when they come into view.
pub struct Pdf {
    pub count: usize,
    /// `None` for a page that can't be drawn.
    pages: RefCell<HashMap<usize, Option<Pixels>>>,
    asked: RefCell<HashSet<usize>>,
    ask: Sender<usize>,
}

/// A drawn page takes about 8 MB, so only this many stay.
const MAX_PAGES: usize = 24;
const PAGE_EDGE: u32 = 1800;

impl Pdf {
    fn new(pdf: PdfPreview, version: u64, send: Sender<Done>, waker: Waker) -> Pdf {
        let (ask, asked) = channel::<usize>();
        let count = pdf.page_count();
        thread::spawn(move || {
            for index in asked {
                let page = pdf.rasterize(index, PAGE_EDGE).ok();
                if send.send(Done::Page { version, index, page }).is_err() {
                    break;
                }
                waker();
            }
        });
        Pdf { count, pages: RefCell::default(), asked: RefCell::default(), ask }
    }

    /// The page if it is drawn. Asks for it otherwise.
    pub fn page(&self, index: usize) -> Option<Pixels> {
        if let Some(p) = self.pages.borrow().get(&index) {
            return p.clone();
        }
        if self.asked.borrow_mut().insert(index) {
            let _ = self.ask.send(index);
        }
        None
    }

    fn arrived(&mut self, index: usize, page: Option<Pixels>) {
        let pages = self.pages.get_mut();
        if pages.len() >= MAX_PAGES {
            // The one furthest away is the least likely to be needed.
            let far = *pages.keys().max_by_key(|k| k.abs_diff(index)).unwrap();
            pages.remove(&far);
        }
        pages.insert(index, page);
        self.asked.get_mut().remove(&index);
    }

    fn waiting(&self) -> bool {
        !self.asked.borrow().is_empty()
    }
}

pub struct Open {
    pub path: PathBuf,
    pub doc: Arc<Doc>,
    pub info: Info,
    /// Rows left after filtering.
    pub shown: usize,
    pub image: Option<Image>,
    pub pdf: Option<Pdf>,
    pub size: usize,
    /// The source of a Markdown file.
    pub markdown: Option<String>,
    blocks: RefCell<HashMap<usize, Vec<Row>>>,
    /// Differs for every list of rows shown, so the table knows when to read them again.
    pub version: u64,
}

fn next_version() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl Open {
    /// Listed row `i`, or `None` while a worker is sorting.
    pub fn row(&self, i: usize) -> Option<Row> {
        let mut blocks = self.blocks.borrow_mut();
        let b = i / BLOCK;
        if !blocks.contains_key(&b) {
            let rows = self.doc.rows(b * BLOCK, BLOCK)?;
            if blocks.len() >= MAX_BLOCKS {
                blocks.clear();
            }
            blocks.insert(b, rows);
        }
        blocks[&b].get(i % BLOCK).cloned()
    }

    pub fn cell(&self, i: usize, column: usize) -> Option<String> {
        self.row(i).map(|r| r.cells.get(column).cloned().unwrap_or_default())
    }

    fn relist(&mut self, shown: usize) {
        self.shown = shown;
        self.blocks.get_mut().clear();
        self.version = next_version();
    }
}

pub struct State {
    waker: Waker,
    send: Sender<Done>,
    receive: Receiver<Done>,
    images: ImageCache,
    pub open: Option<Open>,
    pub error: Option<String>,
    /// The file being read.
    pub loading: Option<PathBuf>,
    pub arranging: bool,
    /// Work started later has a higher ticket. Older results are dropped.
    ticket: u64,
    pub filter: TextEdit,
    applied: String,
    sort: Sort,
    pub table: TableState,
    pub picked: Option<usize>,
    pub dropping: bool,
}

/// Files named on the command line, for `setup`, which can't capture anything.
static FIRST: LazyLock<Mutex<Option<PathBuf>>> = LazyLock::new(|| Mutex::new(None));

impl State {
    fn new() -> State {
        let (send, receive) = channel();
        let waker: Waker = Arc::new(|| {});
        State {
            images: ImageCache::new(waker.clone()),
            waker,
            send,
            receive,
            open: None,
            error: None,
            loading: None,
            arranging: false,
            ticket: 0,
            filter: TextEdit::new(""),
            applied: String::new(),
            sort: Sort::None,
            table: TableState::new(),
            picked: None,
            dropping: false,
        }
    }

    fn next_ticket(&mut self) -> u64 {
        self.ticket += 1;
        self.ticket
    }

    pub fn load(&mut self, path: &Path) {
        self.load_sheet(path, 0);
    }

    pub fn load_sheet(&mut self, path: &Path, sheet: usize) {
        let ticket = self.next_ticket();
        self.loading = Some(path.to_owned());
        self.error = None;
        self.arranging = false;
        let (path, send, waker) = (path.to_owned(), self.send.clone(), self.waker.clone());
        thread::spawn(move || {
            let result = load::load(&path, sheet);
            let _ = send.send(Done::Loaded { ticket, path, result });
            waker();
        });
    }

    /// Filters and sorts on a worker.
    fn arrange(&mut self) {
        let Some(open) = &self.open else { return };
        let (doc, needle, sort) = (open.doc.clone(), self.filter.text.to_owned(), self.sort);
        self.applied = needle.clone();
        self.arranging = true;
        let ticket = self.next_ticket();
        let (send, waker) = (self.send.clone(), self.waker.clone());
        thread::spawn(move || {
            let shown = doc.arrange(&needle, sort);
            let _ = send.send(Done::Arranged { ticket, shown });
            waker();
        });
    }

    /// A header click: up, then down, then back to the file's order.
    pub fn sort_by(&mut self, column: usize, dir: SortDir) {
        self.sort = match (self.sort, dir) {
            (Sort::Down(c), SortDir::Ascending) if c == column => {
                self.table.clear_sort();
                Sort::None
            }
            (_, SortDir::Ascending) => Sort::Up(column),
            (_, SortDir::Descending) => Sort::Down(column),
        };
        self.arrange();
    }

    pub fn toggle_header(&mut self) {
        let Some(open) = &mut self.open else { return };
        let result = open.doc.set_header(!open.info.header).and_then(|()| open.doc.info());
        match result {
            Ok(info) => {
                open.relist(info.total);
                open.info = info;
                self.table = view::table_state(self.open.as_ref().unwrap());
                self.picked = None;
                self.sort = Sort::None;
                self.arrange();
            }
            Err(e) => self.error = Some(e),
        }
    }

    fn finish(&mut self, done: Done, tx: &mut Tx) {
        match done {
            Done::Loaded { ticket, path, result } if ticket == self.ticket => {
                self.loading = None;
                match result {
                    Ok(l) => {
                        tx.set_title(load::file_name(&path));
                        tx.set_represented_file(Some(path.clone()));
                        let image = l.image(&self.images);
                        let shown = l.info.total;
                        let version = next_version();
                        // Laying out more than this at once would be slow, so it is shown as text.
                        let markdown = (l.info.kind == Kind::Markdown && l.doc.file().len() < 1 << 20)
                            .then(|| String::from_utf8_lossy(l.doc.file()).into_owned());
                        let pdf = l.pdf.map(|p| Pdf::new(p, version, self.send.clone(), self.waker.clone()));
                        let open = Open { path, doc: l.doc, info: l.info, shown, image, pdf, size: l.size, markdown, blocks: RefCell::default(), version };
                        self.table = view::table_state(&open);
                        self.open = Some(open);
                        self.filter = TextEdit::new("");
                        self.applied.clear();
                        self.sort = Sort::None;
                        self.picked = None;
                    }
                    Err(e) => self.error = Some(format!("Can't open {}: {e}", load::file_name(&path))),
                }
            }
            Done::Arranged { ticket, shown } if ticket == self.ticket => {
                self.arranging = false;
                match (shown, &mut self.open) {
                    (Ok(n), Some(open)) => {
                        open.relist(n);
                        self.table.reset_selection();
                        self.picked = None;
                    }
                    (Err(e), _) => self.error = Some(e),
                    _ => {}
                }
            }
            Done::Page { version, index, page } => {
                if let Some(Open { pdf: Some(pdf), .. }) = self.open.as_mut().filter(|o| o.version == version) {
                    let page = page.map(|p| Pixels::from_rgba(p.width, p.height, p.rgba));
                    pdf.arrived(index, page);
                }
            }
            _ => {}
        }
    }

    pub fn choose(&mut self, tx: &mut Tx) {
        tx.open_file(FileDialogOptions { title: "Open".into(), ..Default::default() }, |s: &mut State, result, _| match result {
            Ok(Some(path)) => s.load(&path),
            Ok(None) => {}
            Err(e) => s.error = Some(e.to_string()),
        });
    }

    fn next_done(&self) -> Option<Done> {
        // Headless frames don't take real time, so there the window waits for its workers.
        let page = self.open.as_ref().and_then(|o| o.pdf.as_ref()).is_some_and(Pdf::waiting);
        if cfg!(feature = "tooling") && (self.loading.is_some() || self.arranging || page) {
            return self.receive.recv_timeout(Duration::from_secs(20)).ok();
        }
        self.receive.try_recv().ok()
    }

    /// The filter runs once typing has reached the state, and again when it changed meanwhile.
    fn poll(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        while let Some(done) = self.next_done() {
            self.finish(done, tx);
            changed = true;
        }
        if self.open.is_some() && self.loading.is_none() && !self.arranging && self.filter.text != self.applied {
            self.arrange();
            changed = true;
        }
        changed
    }

    /// Moves to the file before or after this one in its folder.
    fn step(&mut self, by: isize) {
        let Some(open) = &self.open else { return };
        if let Some(next) = load::neighbour(&open.path, by) {
            self.load(&next);
        }
    }
}

fn on_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    match &ev.key {
        Key::Escape if !s.filter.text.is_empty() => s.filter = TextEdit::new(""),
        Key::Escape if s.picked.is_some() => {
            s.picked = None;
            s.table.reset_selection();
        }
        Key::Text(t) if ev.mods.cmd && t == "f" => tx.focus("filter", true),
        _ => return false,
    }
    true
}

fn menu(title: &str, keys: &str, action: fn(&mut State, &mut Tx)) -> MenuItem<State> {
    MenuItem::new(title, action).menu("File").key_equivalent(keys.parse().expect("a valid shortcut"))
}

fn main() {
    // `viewer data.csv`, or `viewer --snap out.png -- data.csv` with Rune's own flags first.
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let at = args.iter().position(|a| a == "--").map_or(0, |i| i + 1);
    *FIRST.lock().unwrap() = args.get(at).filter(|a| !a.to_string_lossy().starts_with('-')).map(PathBuf::from);
    let spec = AppSpec {
        min_size: Some((480.0, 320.0)),
        setup: Some(|s: &mut State, waker: Waker| {
            s.images = ImageCache::new(waker.clone());
            s.waker = waker;
            if let Some(p) = FIRST.lock().unwrap().take() {
                s.load(&p);
            }
        }),
        poll: Some(|s: &mut State, _, tx: &mut Tx| s.poll(tx)),
        on_key: Some(on_key),
        ..AppSpec::new("Viewer", (1100.0, 720.0), State::new, view::view)
    };
    App::new(spec)
        .on_open_files(|s, files, _| {
            if let Some(f) = files.first() {
                s.load(f);
            }
        })
        .menu_item(menu("Open…", "cmd+o", |s, tx| s.choose(tx)))
        .menu_item(menu("Next File in Folder", "cmd+]", |s, _| s.step(1)))
        .menu_item(menu("Previous File in Folder", "cmd+[", |s, _| s.step(-1)))
        .run();
}
