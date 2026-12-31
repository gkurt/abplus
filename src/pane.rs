//! One panel: an open file with its own filter, sort order and selection.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rune::{Image, TextEdit};
use rune_kit::{SortDir, TableState};

use crate::code::LINE;
use crate::core::{Doc, Info, Kind, Row, Sort};
use crate::preferences::Page;
use crate::search::Seek;
use crate::viewer::{Body, Viewer};

pub type PaneId = u64;

/// Rows are fetched from the core and kept in blocks of this many.
const BLOCK: usize = 64;
/// Blocks kept before the cache starts over.
const MAX_BLOCKS: usize = 64;

pub struct Open {
    pub path: PathBuf,
    pub doc: Arc<Doc>,
    pub info: Info,
    /// Rows left after filtering.
    pub shown: usize,
    pub image: Option<Image>,
    pub size: usize,
    /// The source of a Markdown file.
    pub markdown: Option<String>,
    pub viewer: Viewer,
    pub choices: Vec<Viewer>,
    /// The viewer, when it is one that draws itself.
    pub body: Option<Box<dyn Body>>,
    /// There is a picture, video or sound before and after this one in its folder.
    pub beside: [bool; 2],
    /// How the lines of a text file end.
    pub endings: Option<&'static str>,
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

/// Files and folders with their viewers, where those matter.
pub type Past = Vec<(PathBuf, Option<Viewer>)>;

pub struct Pane {
    pub id: PaneId,
    pub open: Option<Open>,
    pub error: Option<String>,
    /// Why what is shown is older than the file.
    pub stale: Option<String>,
    /// The file being read.
    pub loading: Option<PathBuf>,
    /// The second of two files that are compared.
    pub with: Option<PathBuf>,
    /// The name of a saved search, empty while choosing its rules.
    pub smart: Option<String>,
    /// A comparison with the edits of another panel. It lasts only as long as this view.
    pub snapshot: Option<Arc<crate::edit::Snapshot>>,
    /// It shows the settings and never a file.
    pub settings: bool,
    /// Which page of them.
    pub page: Page,
    /// `loading` has not been started.
    pub later: Option<Later>,
    pub arranging: bool,
    /// Work started later has a higher ticket. Older results are dropped.
    pub ticket: u64,
    pub filter: TextEdit,
    /// The field for `filter` shows.
    pub finding: bool,
    pub applied: String,
    pub sort: Sort,
    pub table: TableState,
    pub picked: Option<usize>,
    /// The lines are scrolled down to their end.
    pub at_end: bool,
    /// The viewer picker is open.
    pub picking: bool,
    /// The viewer that was in use before the editor.
    pub before: Option<Viewer>,
    /// A worker writes the file.
    pub saving: bool,
    pub pending_save: Option<crate::edit::file::Target>,
    /// The person has given up the edits.
    pub discard: bool,
    /// How far down its text is scrolled.
    pub scrolled: f32,
    /// How far down formatted text is, from 0 to 1.
    pub part: f32,
    /// Where to scroll formatted text once its height is known.
    pub go_part: Option<f32>,
    /// Where to scroll once it is drawn, with a number of its own.
    pub scroll_to: Option<(u64, f32)>,
    /// The next file starts to play.
    pub start: bool,
    /// What it showed before, the last one at the end. A folder can be there in one of two viewers.
    pub history: Past,
    /// What it showed before going back.
    pub ahead: Past,
    /// How wide its title was drawn last.
    pub title_width: f32,
    /// Where to go in the file that is being read.
    pub seek: Option<Seek>,
    /// The row or line to go to once the filter has been applied.
    pub wanted: Option<u64>,
    /// The first name of its path, after a click on one of them.
    pub shown_from: Option<PathBuf>,
}

impl Pane {
    /// What the find field looks for. Nothing when there is no text to search.
    pub fn find_hint(&self) -> Option<&'static str> {
        let o = self.open.as_ref()?;
        match &o.body {
            Some(b) => b.search_hint(),
            None if matches!(o.viewer, Viewer::Picture | Viewer::Pages) => None,
            None => Some(if o.info.kind == Kind::Table { "Filter rows" } else { "Filter lines" }),
        }
    }

    pub fn is_finding(&self) -> bool {
        (self.finding || !self.filter.text.is_empty()) && self.find_hint().is_some()
    }

    pub fn stop_finding(&mut self) {
        self.finding = false;
        self.filter = TextEdit::new("");
    }

    /// What it shows, for going back to it.
    pub fn entry(&self) -> Option<(PathBuf, Option<Viewer>)> {
        let path = self.path().filter(|_| self.with.is_none())?.clone();
        Some((path, self.viewer().filter(|v| matches!(v, Viewer::Folder | Viewer::Repo | Viewer::Search))))
    }

    pub fn new(id: PaneId) -> Pane {
        Pane {
            id,
            open: None,
            error: None,
            stale: None,
            loading: None,
            with: None,
            smart: None,
            snapshot: None,
            settings: false,
            page: Page::Main,
            later: None,
            arranging: false,
            ticket: 0,
            filter: TextEdit::new(""),
            finding: false,
            applied: String::new(),
            sort: Sort::None,
            table: TableState::new(),
            picked: None,
            at_end: false,
            picking: false,
            before: None,
            saving: false,
            pending_save: None,
            discard: false,
            scrolled: 0.0,
            part: 0.0,
            go_part: None,
            scroll_to: None,
            start: false,
            history: Vec::new(),
            ahead: Vec::new(),
            title_width: 0.0,
            seek: None,
            wanted: None,
            shown_from: None,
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

    /// The name of what is shown.
    pub fn name(&self) -> Option<String> {
        if self.settings {
            return Some("Settings".into());
        }
        if let Some(name) = &self.smart {
            return Some(if name.is_empty() { "New Smart Folder".into() } else { name.clone() });
        }
        let first = crate::load::file_name(self.path()?);
        Some(match &self.with {
            Some(_) if self.snapshot.is_some() => format!("{first} ↔ My Edits"),
            Some(b) => format!("{first} ↔ {}", crate::load::file_name(b)),
            None if self.viewer() == Some(Viewer::Search) => format!("Search in {first}"),
            None => first,
        })
    }

    /// The page that the one in view belongs to, when it is one of the settings.
    pub fn above(&self) -> Option<&'static str> {
        (self.settings && self.page != Page::Main).then(|| Page::Main.name())
    }

    /// The viewer in use, or the one that a file which is not read yet will get.
    pub fn viewer(&self) -> Option<Viewer> {
        self.open.as_ref().map(|o| o.viewer).or(self.later.as_ref().and_then(|l| l.viewer))
    }

    /// Picks a row of the list, and scrolls there once it is drawn.
    pub fn show_row(&mut self, at: usize) {
        if self.viewer() == Some(Viewer::Table) {
            self.picked = Some(at);
            self.table.select(at.to_string());
        }
        // Some lines above it stay in view.
        self.scroll_to = Some((next_version(), at.saturating_sub(4) as f32 * LINE));
    }

    /// Waits for a worker.
    pub fn busy(&self) -> bool {
        let body = self.open.as_ref().and_then(|o| o.body.as_ref());
        (self.loading.is_some() && self.later.is_none()) || self.arranging || body.is_some_and(|b| b.busy())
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
