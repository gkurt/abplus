//! One panel: an open file with its own filter, sort order and selection.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::thread;

use rune::{Image, PdfPreview, Pixels, TextEdit, Waker};
use rune_kit::{SortDir, TableState};

use crate::Done;
use crate::core::{Doc, Info, Row, Sort};
use crate::viewer::{Body, Viewer};

pub type PaneId = u64;

/// Rows are fetched from the core and kept in blocks of this many.
const BLOCK: usize = 64;
/// Blocks kept before the cache starts over.
const MAX_BLOCKS: usize = 64;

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
    pub fn new(pdf: PdfPreview, version: u64, send: Sender<Done>, waker: Waker, pane: PaneId) -> Pdf {
        let (ask, asked) = channel::<usize>();
        let count = pdf.page_count();
        thread::spawn(move || {
            for index in asked {
                let page = pdf.rasterize(index, PAGE_EDGE).ok();
                if send.send(Done::Page { pane, version, index, page }).is_err() {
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

    pub fn arrived(&mut self, index: usize, page: Option<Pixels>) {
        let pages = self.pages.get_mut();
        if pages.len() >= MAX_PAGES {
            // The one furthest away is the least likely to be needed.
            let far = *pages.keys().max_by_key(|k| k.abs_diff(index)).unwrap();
            pages.remove(&far);
        }
        pages.insert(index, page);
        self.asked.get_mut().remove(&index);
    }

    pub fn waiting(&self) -> bool {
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
    pub viewer: Viewer,
    pub choices: Vec<Viewer>,
    /// The viewer, when it is one that draws itself.
    pub body: Option<Box<dyn Body>>,
    /// What `body` was last told.
    pub on_screen: bool,
    pub blocks: RefCell<HashMap<usize, Vec<Row>>>,
    /// Differs for every list of rows shown, so the table knows when to read them again.
    pub version: u64,
}

pub fn next_version() -> u64 {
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

    pub fn relist(&mut self, shown: usize) {
        self.shown = shown;
        self.blocks.get_mut().clear();
        self.version = next_version();
    }
}

/// How to open a file that is read once it is on screen.
pub struct Later {
    pub viewer: Option<Viewer>,
    pub sheet: usize,
}

pub struct Pane {
    pub id: PaneId,
    pub open: Option<Open>,
    pub error: Option<String>,
    /// Why what is shown is older than the file.
    pub stale: Option<String>,
    /// The file being read.
    pub loading: Option<PathBuf>,
    /// `loading` has not been started.
    pub later: Option<Later>,
    pub arranging: bool,
    /// Work started later has a higher ticket. Older results are dropped.
    pub ticket: u64,
    pub filter: TextEdit,
    pub applied: String,
    pub sort: Sort,
    pub table: TableState,
    pub picked: Option<usize>,
    /// The lines are scrolled down to their end.
    pub at_end: bool,
    /// The viewer picker is open.
    pub picking: bool,
}

impl Pane {
    pub fn new(id: PaneId) -> Pane {
        Pane {
            id,
            open: None,
            error: None,
            stale: None,
            loading: None,
            later: None,
            arranging: false,
            ticket: 0,
            filter: TextEdit::new(""),
            applied: String::new(),
            sort: Sort::None,
            table: TableState::new(),
            picked: None,
            at_end: false,
            picking: false,
        }
    }

    pub fn next_ticket(&mut self) -> u64 {
        self.ticket = next_version();
        self.ticket
    }

    /// The file shown, or the one on its way.
    pub fn path(&self) -> Option<&PathBuf> {
        self.loading.as_ref().or(self.open.as_ref().map(|o| &o.path))
    }

    /// Waits for a worker.
    pub fn busy(&self) -> bool {
        let body = self.open.as_ref().and_then(|o| o.body.as_ref());
        (self.loading.is_some() && self.later.is_none())
            || self.arranging
            || body.is_some_and(|b| b.busy())
            || self.open.as_ref().and_then(|o| o.pdf.as_ref()).is_some_and(Pdf::waiting)
    }

    pub fn wants_arranging(&self) -> bool {
        self.open.is_some() && self.loading.is_none() && !self.arranging && self.filter.text != self.applied
    }

    /// The order after a click on the header of `column`: up, then down, then the file's own.
    pub fn sort_clicked(&mut self, column: usize, dir: SortDir) {
        self.sort = match (self.sort, dir) {
            (Sort::Down(c), SortDir::Ascending) if c == column => {
                self.table.clear_sort();
                Sort::None
            }
            (_, SortDir::Ascending) => Sort::Up(column),
            (_, SortDir::Descending) => Sort::Down(column),
        };
    }
}
