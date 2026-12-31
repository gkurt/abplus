//! Two files or folders beside each other, with what differs. `diff.rs` finds it, on a worker.

pub mod diff;
pub mod folders;

use std::any::Any;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use rune::{Align, Color, El, FileDialogOptions, Icon, Key, KeyEvent, Pixels, SurfaceFit, TextStyle, Tx, Waker, col, el, row, text};
use rune_kit::diff::{DiffMode, DiffState, DiffView, FileDiff};
use rune_kit::{
    Button, Cell as TableCell, IconButton, IconButtonVariant, ImageZoom, Kit, Preview, SegmentedControl, Select, SelectAppearance, Slider,
    Table as Grid, TableColumn, TableState,
};

use crate::core::{Bytes, Doc, Info, Mode};
use crate::edit::Snapshot;
use crate::load::{Loaded, file_name};
use crate::pane::{Pane, PaneId, next_version};
use crate::view::{count, message, thousands};
use crate::viewer::{Body, Make, Viewer};
use crate::window::WinId;
use crate::{State, checkouts, repo};
use diff::{Found, How, Key as RowKey, Row, Shot, Table, What, Wish};

/// Rows of a table with this many columns fit twice beside each other.
const FEW: usize = 8;
const MARK_W: f32 = 48.0;
/// The size and the date of a changed file, before and after.
const SIZE_W: f32 = 170.0;
const DATE_W: f32 = 256.0;

/// Reads both files and says what differs. Runs on a worker.
pub fn load(a: &Path, b: &Path, snapshot: Option<Arc<Snapshot>>) -> Result<Loaded, String> {
    let found = diff::find(a, b, &Wish::default())?;
    let doc = Doc::open(Bytes::Owned(Vec::new()), "a.txt", 0, Mode::Hex)?;
    let info = Info { format: "Comparison".into(), note: String::new(), ..doc.info()? };
    let files = [a.to_owned(), b.to_owned()];
    let make: Make = Box::new(move |waker| Box::new(Compare::new(files, found, waker, snapshot)));
    Ok(Loaded::made(doc, info, Viewer::Compare, make))
}

/// What is shown, made for drawing.
enum Shown {
    Lines(Box<DiffState>),
    Table { table: Table, rows: Vec<u32>, state: Box<TableState> },
    Picture { left: Pixels, right: Pixels, marked: Pixels, frame: [u32; 2], changed: usize, slight: usize },
}

#[derive(Clone, Copy, PartialEq)]
enum Look {
    Beside,
    Fade,
    Marked,
}

enum News {
    Found(Box<Result<Found, String>>),
    /// Whether some files of two folders are the same, or nothing for those that can't be read.
    Read(Vec<(u32, Option<bool>)>),
}

/// Files of two folders that a worker reads. It stops when this goes.
struct Reading {
    stop: Arc<AtomicBool>,
    done: usize,
    of: usize,
}

impl Drop for Reading {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The menu that is open.
#[derive(Clone, Copy, PartialEq)]
enum Menu {
    Sheet,
    Key,
}

pub struct Compare {
    snapshot: Option<Arc<Snapshot>>,
    files: [PathBuf; 2],
    wish: Wish,
    how: How,
    ways: Vec<How>,
    sheets: Vec<String>,
    sheet: usize,
    same: bool,
    note: String,
    shown: Shown,
    /// Old and new side by side, and not one over the other. `None` leaves it to the room there is.
    beside: Option<bool>,
    wrap: bool,
    /// Only the rows that differ.
    only: bool,
    needle: String,
    look: Look,
    /// How much of the right picture shows through.
    fade: f32,
    zoom: ImageZoom,
    menu: Option<Menu>,
    /// The row of the table that "next" went to last.
    at: Option<u32>,
    version: u64,
    width: Cell<f32>,
    /// The width that the columns of a table were made for.
    fitted: f32,
    ticket: u64,
    waiting: bool,
    reading: Option<Reading>,
    error: Option<String>,
    waker: Waker,
    send: Sender<(u64, News)>,
    receive: Receiver<(u64, News)>,
}

impl Compare {
    fn new(files: [PathBuf; 2], found: Found, waker: Waker, snapshot: Option<Arc<Snapshot>>) -> Compare {
        let (send, receive) = channel();
        let mut out = Compare {
            snapshot,
            files,
            wish: Wish::default(),
            how: found.how,
            ways: Vec::new(),
            sheets: Vec::new(),
            sheet: 0,
            same: false,
            note: String::new(),
            shown: Shown::Lines(Box::default()),
            beside: None,
            wrap: true,
            only: true,
            needle: String::new(),
            look: Look::Beside,
            fade: 0.5,
            zoom: ImageZoom::new(),
            menu: None,
            at: None,
            version: 0,
            width: Cell::new(900.0),
            fitted: 0.0,
            ticket: 0,
            waiting: false,
            reading: None,
            error: None,
            waker,
            send,
            receive,
        };
        out.take(found);
        out
    }

    fn take(&mut self, found: Found) {
        self.how = found.how;
        self.ways = found.ways;
        self.sheets = found.sheets;
        self.sheet = found.sheet;
        self.same = found.same;
        self.note = found.note;
        self.error = None;
        self.at = None;
        self.shown = match found.what {
            What::Lines(file) => {
                let mut state = DiffState::new(vec![*file]);
                state.set_wrap(self.wrap);
                Shown::Lines(Box::new(state))
            }
            What::Table(table) => {
                self.read(&table, &found.pending);
                let mut state = Box::new(widths(&table));
                if self.how == How::Folders {
                    state.set_column_width("b1", SIZE_W);
                    state.set_column_width("b2", DATE_W);
                }
                self.fitted = 0.0;
                Shown::Table { table, rows: Vec::new(), state }
            }
            What::Picture(p) => {
                let frame = p.marked.size;
                let (left, right) = (placed(p.left, frame), placed(p.right, frame));
                Shown::Picture { left, right, marked: placed(p.marked, frame), frame, changed: p.changed, slight: p.slight }
            }
        };
        self.list();
    }

    /// Reads the files of two folders that may differ, on workers.
    fn read(&mut self, table: &Table, pending: &[u32]) {
        self.reading = None;
        if pending.is_empty() {
            return;
        }
        let path = |r: &u32| Some((*r, PathBuf::from(table.cell(*table.rows.get(*r as usize)?, 0, false)?)));
        let files: Vec<(u32, PathBuf)> = pending.iter().filter_map(path).collect();
        let stop = Arc::new(AtomicBool::new(false));
        self.reading = Some(Reading { stop: stop.clone(), done: 0, of: files.len() });
        self.ticket = next_version();
        let (roots, ticket, send, waker) = (self.files.clone(), self.ticket, self.send.clone(), self.waker.clone());
        thread::spawn(move || {
            folders::read(&roots, &files, &stop, |read| {
                let _ = send.send((ticket, News::Read(read)));
                waker();
            });
        });
    }

    /// Starts over with what is listed.
    fn list(&mut self) {
        if let Shown::Table { state, .. } = &mut self.shown {
            state.reset_selection();
        }
        self.at = None;
        self.relist();
    }

    /// Finds the rows to show.
    fn relist(&mut self) {
        self.version = next_version();
        let Shown::Table { table, rows, .. } = &mut self.shown else { return };
        let has = |r: Row| {
            let in_cell =
                |c: usize| [false, true].iter().any(|side| table.cell(r, c, *side).is_some_and(|v| v.to_lowercase().contains(&self.needle)));
            self.needle.is_empty() || (0..table.columns.len()).any(in_cell)
        };
        let listed = |r: &Row| !(self.only && matches!(r, Row::Same(..))) && has(*r);
        *rows = table.rows.iter().enumerate().filter(|(_, r)| listed(r)).map(|(i, _)| i as u32).collect();
    }

    fn is_beside(&self) -> bool {
        self.beside.unwrap_or(match &self.shown {
            // Two folders are mostly the same names.
            Shown::Table { .. } if self.how == How::Folders => false,
            Shown::Table { table, .. } => table.columns.len() <= FEW && self.width.get() > 620.0,
            _ => self.width.get() > 620.0,
        })
    }

    /// Compares in another way.
    fn ask(&mut self, change: impl FnOnce(&mut Wish)) {
        change(&mut self.wish);
        self.menu = None;
        self.ticket = next_version();
        self.waiting = true;
        let ([a, b], wish, ticket) = (self.files.clone(), self.wish.clone(), self.ticket);
        let (send, waker) = (self.send.clone(), self.waker.clone());
        let snapshot = self.snapshot.clone();
        thread::spawn(move || {
            let _keep = snapshot;
            let _ = send.send((ticket, News::Found(Box::new(diff::find(&a, &b, &wish)))));
            waker();
        });
    }

    /// Goes to the next difference, or back to the one before.
    fn step(&mut self, on: bool, tx: &mut Tx) {
        match &mut self.shown {
            Shown::Lines(d) => _ = d.next_hunk(on, tx),
            Shown::Table { table, rows, state } => {
                let differs = |r: &&u32| !matches!(table.rows[**r as usize], Row::Same(..));
                let next = match on {
                    true => rows.iter().filter(differs).find(|r| self.at.is_none_or(|at| **r > at)),
                    false => rows.iter().rev().filter(differs).find(|r| self.at.is_none_or(|at| **r < at)),
                };
                if let Some(r) = next {
                    self.at = Some(*r);
                    state.select(r.to_string());
                    state.reveal(r.to_string(), tx);
                }
            }
            Shown::Picture { .. } => {}
        }
    }

    /// What differs, in a few words.
    fn said(&self) -> String {
        if let Some(r) = &self.reading {
            return format!("Comparing… {} of {}", thousands(r.done), count(r.of, "file"));
        }
        if self.same {
            return "The same, byte for byte".into();
        }
        match &self.shown {
            Shown::Lines(d) => {
                let (gone, new) = d.files().first().map_or((0, 0), |f| (f.deletions(), f.additions()));
                if gone + new == 0 { "No differences".into() } else { format!("{} removed, {} added", count(gone, "line"), thousands(new)) }
            }
            Shown::Table { table, .. } => {
                let [changed, left, right] = table.counts;
                let what = match self.how {
                    How::Files => "file",
                    // A folder that only one has is one of them.
                    How::Folders => "item",
                    _ => "row",
                };
                let alone = table.columns.iter().filter(|c| c.alone().is_some()).count();
                let mut out = if changed + left + right == 0 {
                    format!("All {} are the same", count(table.rows.len() - table.unread, what))
                } else {
                    format!("{} changed, {} removed, {} added", count(changed, what), thousands(left), thousands(right))
                };
                if alone > 0 {
                    out += &format!(", {} in only one file", count(alone, "column"));
                }
                if table.unread > 0 {
                    out += &format!(", {} can't be compared", thousands(table.unread));
                }
                out
            }
            Shown::Picture { frame, changed, slight, .. } => {
                let all = f64::from(frame[0]) * f64::from(frame[1]);
                let share = *changed as f64 * 100.0 / all.max(1.0);
                let little = if *slight > 0 { format!(", {} too little to see", thousands(*slight)) } else { String::new() };
                let out = match changed {
                    0 if *slight > 0 => return format!("{} differ, but too little to see", count(*slight, "pixel")),
                    0 => return "All pixels are the same".into(),
                    n if share < 0.1 => format!("{} differ, less than 0.1%", count(*n, "pixel")),
                    n => format!("{} differ, {share:.1}%", count(*n, "pixel")),
                };
                out + &little
            }
        }
    }

    fn select(&self, id: PaneId, menu: Menu) -> Option<Select> {
        let Shown::Table { table, .. } = &self.shown else { return None };
        const BEST: &str = "Best match";
        const PLACE: &str = "Position";
        let (names, now, label) = match menu {
            Menu::Sheet if self.sheets.len() > 1 => (self.sheets.clone(), self.sheets[self.sheet].clone(), "Table"),
            Menu::Key if self.how == How::Table => {
                let mut names = vec![BEST.to_owned(), PLACE.into()];
                names.extend(table.columns.iter().filter(|c| c.alone().is_none()).map(|c| c.name.clone()));
                let now = match (&self.wish.key, table.key) {
                    (RowKey::Place, _) | (_, None) => PLACE.into(),
                    (_, Some(c)) => table.columns[c].name.clone(),
                };
                (names, now, "Match rows by")
            }
            _ => return None,
        };
        let select = Select::new(format!("compare-{}-{id}", if menu == Menu::Sheet { "sheet" } else { "key" }), &names)
            .current(Some(&*now))
            .label(label)
            .appearance(SelectAppearance::Inline)
            .open(self.menu == Some(menu))
            .on_toggle(move |s: &mut State| on(s, id, |c| c.menu = if c.menu == Some(menu) { None } else { Some(menu) }))
            .on_close(move |s: &mut State| on(s, id, |c| c.menu = None))
            .on_choose(move |s: &mut State, name: &str, _: &mut Tx| {
                on(s, id, |c| match menu {
                    Menu::Sheet => {
                        let at = c.sheets.iter().position(|n| n == name).unwrap_or(0);
                        c.ask(|w| *w = Wish { how: w.how, sheet: at, key: RowKey::Best });
                    }
                    Menu::Key => {
                        let key = match name {
                            BEST => RowKey::Best,
                            PLACE => RowKey::Place,
                            n => RowKey::Column(n.to_owned()),
                        };
                        c.ask(|w| w.key = key);
                    }
                });
            });
        Some(select)
    }

    /// The names of both files, over their sides.
    fn names(&self, id: PaneId, k: &Kit) -> El {
        if let Some(snapshot) = &self.snapshot {
            let editor = snapshot.editor;
            let label = |name: &str, right: bool| {
                row()
                    .grow(1.0)
                    .flex_basis(0.0)
                    .min_w(0.0)
                    .center_y()
                    .gap(8.0)
                    .px(12.0)
                    .child(el().size(8.0, 8.0).radius(2.0).fill(tone(right, k)))
                    .child(text(name).font(k.ty.text_small_medium).color(k.c.text_base).truncate())
            };
            let back = Button::new("Back to Editor")
                .variant(rune_kit::ButtonVariant::Ghost)
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    let w = s.window_of(tx.window_key());
                    if !s.show_pane_with(w, |p| p.id == editor) {
                        s.tell(w, "The editor has closed.".into());
                    }
                })
                .build(k)
                .key("back-to-editor");
            return row()
                .key("sides")
                .w_full()
                .h(34.0)
                .center_y()
                .fill(k.c.page)
                .child(label("On Disk", false))
                .child(el().w(1.0).h_full().fill(k.c.border_base))
                .child(label("My Edits", true).child(el().grow(1.0)).child(back));
        }
        let one = |i: usize| {
            let path = self.files[i].clone();
            let place = path.parent().map(checkouts::short).unwrap_or_default();
            let mark = el().size(8.0, 8.0).radius(2.0).fill(tone(i == 1, k)).shrink_by(0.0);
            row()
                .key(format!("side-{i}"))
                .grow(1.0)
                .flex_basis(0.0)
                .min_w(0.0)
                .px(12.0)
                .gap(8.0)
                .center_y()
                .child(mark)
                .child(text(file_name(&path)).font(k.ty.text_small_medium).color(k.c.text_base).truncate_middle().min_w(0.0))
                .child(text(place).font(k.ty.text_xsmall).color(k.c.text_muted).truncate().min_w(0.0).grow(1.0))
                .child(
                    Button::new("Open")
                        .variant(rune_kit::ButtonVariant::Ghost)
                        .on_press(move |s: &mut State, tx: &mut Tx| {
                            let w = s.window_of(tx.window_key());
                            s.go_to(w, &path);
                        })
                        .build(k)
                        .key(format!("open-{i}-{id}")),
                )
        };
        row().key("sides").w_full().h(34.0).center_y().fill(k.c.page).child(one(0)).child(el().w(1.0).h_full().fill(k.c.border_base)).child(one(1))
    }

    /// How it is compared, and what came out.
    fn band(&self, id: PaneId, k: &Kit) -> El {
        let mut out = row().key("compare-band").w_full().px(12.0).pb(8.0).gap(10.0).center_y().fill(k.c.page);
        if self.ways.len() > 1 {
            let names: Vec<&str> = self.ways.iter().map(|w| w.name()).collect();
            out = out.child(
                SegmentedControl::new(&names, self.ways.iter().position(|w| *w == self.how))
                    .label("Compare as")
                    .fit()
                    .on_pick(move |s: &mut State, i, _| {
                        on(s, id, |c| {
                            if let Some(how) = c.ways.get(i).copied() {
                                c.ask(|w| w.how = Some(how));
                            }
                        });
                    })
                    .build(k),
            );
        }
        if let Shown::Picture { .. } = &self.shown {
            const LOOKS: [Look; 3] = [Look::Beside, Look::Fade, Look::Marked];
            out = out.child(
                SegmentedControl::new(&["Side by side", "Fade", "Differences"], LOOKS.iter().position(|l| *l == self.look))
                    .label("Show pictures")
                    .key("looks")
                    .fit()
                    .on_pick(move |s: &mut State, i, _| on(s, id, |c| c.look = LOOKS[i]))
                    .build(k),
            );
            if self.look == Look::Fade {
                let slider = Slider::new("fade", self.fade).on_change(move |s: &mut State, v, _| on(s, id, |c| c.fade = v));
                out = out.child(el().w(140.0).child(slider.build(k).label("From the left picture to the right one")));
            }
        }
        for menu in [Menu::Sheet, Menu::Key] {
            if let Some(select) = self.select(id, menu) {
                let label = if menu == Menu::Key { "Match rows by" } else { "Table" };
                let name = text(label).font(k.ty.text_small).color(k.c.text_muted).a11y_hidden();
                out = out.child(row().shrink_by(0.0).gap(4.0).center_y().child(name).child(select.build_trigger(k)));
            }
        }
        let said = if self.waiting { "Comparing…".to_owned() } else { self.said() };
        out.child(text(said).key("said").font(k.ty.text_small).color(k.c.text_muted).grow(1.0).min_w(0.0).truncate().align(Align::End).role("status"))
    }

    fn table(&self, s: &State, id: PaneId, k: &Kit) -> El {
        let Shown::Table { table, rows, .. } = &self.shown else { return el() };
        if rows.is_empty() {
            let why = if !self.needle.is_empty() {
                "No rows match."
            } else if self.reading.is_some() {
                "No differences so far."
            } else if table.rows.is_empty() {
                if self.how == How::Folders { "Both folders are empty." } else { "Both tables are empty." }
            } else {
                "No differences."
            };
            return message(why, k);
        }
        let beside = self.is_beside();
        let mut t = Grid::new_opt(
            move |s: &State| match &s.body::<Compare>(id)?.shown {
                Shown::Table { state, .. } => Some(&**state),
                _ => None,
            },
            move |s: &mut State| match &mut s.body_mut::<Compare>(id)?.shown {
                Shown::Table { state, .. } => Some(&mut **state),
                _ => None,
            },
            move |s: &State| s.body::<Compare>(id).map_or(0, |c| if let Shown::Table { rows, .. } = &c.shown { rows.len() } else { 0 }),
            move |s: &State, i| match s.body::<Compare>(id).map(|c| &c.shown) {
                Some(Shown::Table { rows, .. }) => rows.get(i).map_or(String::new(), u32::to_string).into(),
                _ => "".into(),
            },
        )
        .name("Differences")
        .key(format!("compare-{id}-{beside}"))
        .version(self.version)
        .column(TableColumn::new("mark", "").width(MARK_W).align(Align::Center).resizable(false));
        for side in if beside { &["l", "r"][..] } else { &["b"][..] } {
            for (i, c) in table.columns.iter().enumerate() {
                if c.alone() == Some(true) && *side == "r" || c.alone() == Some(false) && *side == "l" {
                    continue;
                }
                let align = if c.numeric { Align::End } else { Align::Start };
                t = t.column(TableColumn::new(format!("{side}{i}"), &c.name).width(140.0).min(48.0).max(1200.0).align(align));
            }
        }
        let (gone, new) = (tone(false, k), tone(true, k));
        let (soft, faint) = (k.dark, k.c.text_faint);
        let (gone_back, new_back) = (k.alpha(gone, if soft { 0.24 } else { 0.14 }), k.alpha(new, if soft { 0.24 } else { 0.16 }));
        let (font, ink) = (k.ty.text_small, k.c.text_base);
        if self.how == How::Folders {
            t = t.on_open(move |s: &mut State, row, tx| {
                if let Ok(row) = row.parse() {
                    s.open_compared(s.window_of(tx.window_key()), id, row);
                }
            });
        }
        let folders = self.how == How::Folders;
        let grid = t
            .cell(move |s: &State, i, col| {
                let Some(Shown::Table { table, rows, .. }) = s.body::<Compare>(id).map(|c| &c.shown) else { return TableCell::text("") };
                let Some(r) = rows.get(i).and_then(|r| table.rows.get(*r as usize)).copied() else { return TableCell::text("") };
                if col == "mark" {
                    let (sign, name, colour) = match r {
                        Row::Same(..) => ("", "Same", faint),
                        Row::Changed(..) => ("≠", "Changed", ink),
                        Row::Left(_) => ("−", "Removed", gone),
                        Row::Right(_) => ("+", "Added", new),
                        Row::Unread(..) => ("?", "Can't be read", faint),
                    };
                    return TableCell::el(text(sign).font(font).color(colour).unselectable()).label(name);
                }
                let (side, c) = col.split_at(1);
                let Ok(c) = c.parse::<usize>() else { return TableCell::text("") };
                let short = |right: bool| table.cell(r, c, right).map(crate::view::one_line);
                let numeric = table.columns[c].numeric;
                // The end of a path says the most.
                let cut = move |e: El| if folders && c == 0 { e.truncate_middle() } else { e.truncate() };
                let plain = |t: String| {
                    if !folders || c > 0 {
                        return TableCell::text(t);
                    }
                    TableCell::el(cut(text(t.clone()).font(font).color(ink)).w_full().min_w(0.0)).label(t)
                };
                let backed = |t: String, back: Color| {
                    let shown = cut(text(t.clone()).font(font).color(ink)).w_full().min_w(0.0);
                    let shown = if numeric { shown.align(Align::End) } else { shown };
                    TableCell::el(row().w_full().h_full().center_y().px(4.0).radius(3.0).fill(back).child(shown)).label(t)
                };
                let differs = table.differs(r, c);
                let alone = table.columns[c].alone();
                match (side, r) {
                    ("b", Row::Changed(..)) if differs => {
                        let old = short(false).unwrap_or_default();
                        let was = text(old.clone()).strike(0, old.len(), None).font(font).color(gone).truncate();
                        let is = text(short(true).unwrap_or_default()).font(font).color(new).truncate();
                        let label = format!("{} became {}", short(false).unwrap_or_default(), short(true).unwrap_or_default());
                        TableCell::el(row().w_full().gap(6.0).center_y().child(was.min_w(0.0)).child(is.min_w(0.0))).label(label)
                    }
                    ("b", Row::Left(_)) => backed(short(false).unwrap_or_default(), gone_back),
                    ("b", Row::Right(_)) => backed(short(true).unwrap_or_default(), new_back),
                    ("b", _) if alone.is_some() => {
                        let right = alone == Some(false);
                        backed(short(right).unwrap_or_default(), if right { new_back } else { gone_back })
                    }
                    ("b", _) => plain(short(true).unwrap_or_default()),
                    (side, _) => {
                        let right = side == "r";
                        let Some(v) = short(right) else { return TableCell::text("") };
                        let marked = differs || alone.is_some() || matches!(r, Row::Left(_) | Row::Right(_));
                        if marked { backed(v, if right { new_back } else { gone_back }) } else { plain(v) }
                    }
                }
            })
            .scroll_wide(true)
            .virtual_columns(true)
            .build(s, k)
            .grow(1.0)
            .min_h(0.0)
            .min_w(0.0);
        col().key("grid").w_full().grow(1.0).min_h(0.0).fill(k.c.bg_base).clip_rounded(0.0).child(grid)
    }

    fn picture(&self, s: &State, id: PaneId, k: &Kit) -> El {
        let Shown::Picture { left, right, marked, frame, .. } = &self.shown else { return el() };
        let still = |p: &Pixels| el().pixels_fit(p, SurfaceFit::Fit);
        // Both have one zoom, so that they always show the same part.
        let pane = |key: &str, face: El| {
            let shown = Preview::pane(move |s: &mut State| zoom(s, id), frame.map(|v| v.max(1) as f32), face)
                .key(format!("{key}-{id}"))
                .padding(16.0)
                .label("Picture")
                .on_key(move |s: &mut State, ev, tx| crate::picture::zoom_key(zoom(s, id), ev, tx))
                .build_auto(&self.zoom, k, s.still.get());
            col().key(key.to_owned()).grow(1.0).flex_basis(0.0).min_w(0.0).h_full().child(shown)
        };
        let all = row().key("pictures").w_full().grow(1.0).min_h(0.0);
        match self.look {
            Look::Beside => {
                let line = el().w(1.0).h_full().fill(k.c.border_base);
                all.child(pane("left", still(left))).child(line).child(pane("right", still(right)))
            }
            Look::Fade => {
                let over = |p: &Pixels, much: f32| still(p).absolute(0.0, 0.0).w_full().h_full().opacity(much);
                all.child(pane("both", el().child(over(left, 1.0 - self.fade)).child(over(right, self.fade))))
            }
            Look::Marked => all.child(pane("marked", still(marked))),
        }
    }
}

/// A picture in the corner of a frame that has room for the larger one, so that both have one scale.
fn placed(s: Shot, frame: [u32; 2]) -> Pixels {
    if s.size == frame {
        return Pixels::from_rgba(frame[0], frame[1], s.rgba);
    }
    let (from, to) = (s.size[0] as usize * 4, frame[0] as usize * 4);
    let mut rgba = vec![0; to * frame[1] as usize];
    for (row, line) in rgba.chunks_exact_mut(to).zip(s.rgba.chunks_exact(from)) {
        row[..from].copy_from_slice(line);
    }
    Pixels::from_rgba(frame[0], frame[1], rgba)
}

/// Red for what is gone, green for what is new.
fn tone(new: bool, k: &Kit) -> Color {
    if new { k.c.success.icon } else { k.c.danger.icon }
}

fn widths(table: &Table) -> TableState {
    let mut t = TableState::new();
    for (i, c) in table.columns.iter().enumerate() {
        let of = |r: &Row, right| table.cell(*r, i, right).map_or(0, |v| v.lines().next().unwrap_or("").chars().count());
        let (mut one, mut both) = (c.name.chars().count(), 0);
        for r in table.rows.iter().take(200) {
            let (l, n) = (of(r, false), of(r, true));
            one = one.max(l).max(n);
            both = both.max(if table.differs(*r, i) { l + n + 2 } else { 0 });
        }
        let wide = |chars: usize| (chars as f32 * 7.8 + 38.0).clamp(64.0, 360.0);
        t.set_column_width(format!("l{i}"), wide(one));
        t.set_column_width(format!("r{i}"), wide(one));
        t.set_column_width(format!("b{i}"), wide(one.max(both)));
    }
    t
}

/// Makes each file's columns as wide as half of the panel, so that they are under the file's name.
fn halve(table: &Table, state: &mut TableState, width: f32) {
    for (side, hidden, room) in [("l", false, width / 2.0 - MARK_W), ("r", true, width / 2.0)] {
        let mine: Vec<String> =
            (0..table.columns.len()).filter(|c| table.columns[*c].alone() != Some(hidden)).map(|c| format!("{side}{c}")).collect();
        let wide: Vec<f32> = mine.iter().map(|c| state.column_width(c).unwrap_or(140.0)).collect();
        let scale = room / wide.iter().sum::<f32>().max(1.0);
        for (c, w) in mine.into_iter().zip(wide) {
            state.set_column_width(c, (w * scale).max(48.0));
        }
    }
}

fn on(s: &mut State, id: PaneId, f: impl FnOnce(&mut Compare)) {
    if let Some(c) = s.body_mut::<Compare>(id) {
        f(c);
    }
}

fn zoom(s: &mut State, id: PaneId) -> &mut ImageZoom {
    if s.body::<Compare>(id).is_none() {
        return &mut s.no_zoom;
    }
    &mut s.body_mut::<Compare>(id).expect("just seen").zoom
}

fn seen_lines(s: &State, id: PaneId) -> &DiffState {
    match s.body::<Compare>(id).map(|c| &c.shown) {
        Some(Shown::Lines(d)) => d,
        _ => &s.no_diff,
    }
}

fn lines_of(s: &mut State, id: PaneId) -> &mut DiffState {
    if !s.body::<Compare>(id).is_some_and(|c| matches!(c.shown, Shown::Lines(_))) {
        return &mut s.no_diff;
    }
    match &mut s.body_mut::<Compare>(id).expect("just seen").shown {
        Shown::Lines(d) => d,
        _ => unreachable!("just seen"),
    }
}

impl Body for Compare {
    fn view(&self, s: &State, pane: &Pane, k: &Kit) -> El {
        let id = pane.id;
        let out = col().key("compare").w_full().grow(1.0).min_h(0.0).child(self.band(id, k)).child(self.names(id, k));
        if let Some(e) = &self.error {
            return out.child(message(e, k));
        }
        let note = (!self.note.is_empty()).then(|| {
            let t = text(format!("{}.", self.note.trim_end_matches('.'))).font(k.ty.text_small).color(k.c.text_muted).wrap().w_full();
            row().key("compare-note").w_full().px(12.0).py(6.0).child(t)
        });
        let out = out.children(note);
        match &self.shown {
            _ if self.same && !matches!(self.shown, Shown::Picture { .. }) => out.child(message(
                if self.how == How::Folders {
                    "Both sides are the same folder."
                } else if self.files[0] == self.files[1] {
                    "Both sides are the same file."
                } else {
                    "These files are the same, byte for byte."
                },
                k,
            )),
            Shown::Lines(d) if d.files().first().is_none_or(|f| f.hunks.is_empty()) => out.child(message("Nothing differs here.", k)),
            Shown::Lines(_) => {
                let view = DiffView::new(move |s: &State| seen_lines(s, id), move |s: &mut State| lines_of(s, id))
                    .syntax_theme(crate::theme::syntax(k))
                    .header_height(0.0)
                    .file_header(|_, _, _| el())
                    .decorate_row(move |s: &State, row, line| narrow_numbers(seen_lines(s, id).files().get(row.file), line));
                out.child(col().key("lines").w_full().grow(1.0).min_h(0.0).child(view.key(format!("compare-lines-{id}")).build(s, k)))
            }
            Shown::Table { .. } => out.child(self.table(s, id, k)),
            Shown::Picture { .. } => out.child(self.picture(s, id, k)),
        }
    }

    fn over(&self, pane: &Pane, k: &Kit, layer: &mut Vec<El>) {
        for menu in [Menu::Sheet, Menu::Key] {
            if let Some(select) = self.select(pane.id, menu) {
                select.build_overlay(k, layer);
            }
        }
    }

    fn tools(&self, pane: &Pane, width: f32, k: &Kit) -> Vec<El> {
        self.width.set(width);
        let id = pane.id;
        let button =
            |key: &str, i: &'static Icon, help: &str| (IconButton::new(i).variant(IconButtonVariant::Ghost).help(help), format!("{key}-{id}"));
        let mut out = Vec::new();
        let mut add = |(b, key): (IconButton, String), f: fn(&mut Compare, &mut Tx)| {
            let press = move |s: &mut State, tx: &mut Tx| {
                if let Some(c) = s.body_mut::<Compare>(id) {
                    f(c, tx);
                }
            };
            out.push(b.on_press(press).build(k).key(key));
        };
        if !matches!(self.shown, Shown::Picture { .. }) {
            let (b, key) = button("previous", &UP, "Previous difference");
            add((b.shortcut("shift+n"), key), |c, tx| c.step(false, tx));
            let (b, key) = button("next", &DOWN, "Next difference");
            add((b.shortcut("n"), key), |c, tx| c.step(true, tx));
            let (b, key) = button("split", &repo::SPLIT, "Side by side");
            add((b.pressed(self.is_beside()), key), |c, _| c.set_beside(!c.is_beside()));
        }
        match &self.shown {
            Shown::Lines(_) => {
                let (b, key) = button("wrap", &crate::code::WRAPS, "Wrap lines");
                add((b.pressed(self.wrap), key), |c, _| {
                    c.wrap ^= true;
                    if let Shown::Lines(d) = &mut c.shown {
                        d.set_wrap(c.wrap);
                    }
                });
            }
            Shown::Table { .. } => {
                let (b, key) = button(
                    "only",
                    &ALL,
                    if self.how == How::Folders { "Show files that are the same too" } else { "Show rows that are the same too" },
                );
                add((b.pressed(!self.only), key), |c, _| {
                    c.only ^= true;
                    c.list();
                });
            }
            Shown::Picture { .. } => {}
        }
        if self.how == How::Folders {
            let again = button("again", &AGAIN, "Compare again").0.on_press(move |s: &mut State| s.reload(id)).build(k);
            out.push(again.key(format!("again-{id}")));
        }
        if self.snapshot.is_some() {
            return out;
        }
        let what = if self.how == How::Folders { "Swap the two folders" } else { "Swap the two files" };
        let swap = button("swap", &SWAP, what).0.on_press(move |s: &mut State| s.swap_compared(id)).build(k);
        out.push(swap.key(format!("swap-{id}")));
        out
    }

    fn search_hint(&self) -> Option<&'static str> {
        matches!(self.shown, Shown::Table { .. }).then_some(if self.how == How::Folders { "Filter files" } else { "Filter rows" })
    }

    fn search(&mut self, needle: &str) {
        self.needle = needle.trim().to_lowercase();
        self.list();
    }

    fn on_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        match &ev.key {
            Key::Text(t) if t == "n" || t == "N" => self.step(t == "n", tx),
            _ => return false,
        }
        true
    }

    fn poll(&mut self) -> bool {
        let mut changed = false;
        let wait = self.busy() && cfg!(feature = "tooling");
        let mut next = if wait { self.receive.recv().ok() } else { self.receive.try_recv().ok() };
        while let Some((ticket, news)) = next {
            if ticket == self.ticket {
                self.hear(news);
                self.fit();
                changed = true;
            }
            next = self.receive.try_recv().ok();
        }
        changed
    }

    fn frame(&mut self, _: f64, _: &mut Tx) -> bool {
        self.fit()
    }

    fn busy(&self) -> bool {
        self.waiting || self.reading.is_some()
    }

    fn resume(&mut self, old: &mut dyn Any) {
        let Some(old) = old.downcast_mut::<Compare>() else { return };
        (self.beside, self.wrap, self.only, self.look, self.fade) = (old.beside, old.wrap, old.only, old.look, old.fade);
        self.needle = std::mem::take(&mut old.needle);
        std::mem::swap(&mut self.zoom, &mut old.zoom);
        if let Shown::Lines(d) = &mut self.shown {
            d.set_wrap(self.wrap);
        }
        self.list();
        if old.wish != Wish::default() {
            let wish = old.wish.clone();
            self.ask(|w| *w = wish);
        }
    }
}

impl Compare {
    fn hear(&mut self, news: News) {
        match news {
            News::Found(found) => {
                self.waiting = false;
                match *found {
                    Ok(f) => self.take(f),
                    Err(e) => {
                        self.how = self.wish.how.unwrap_or(self.how);
                        self.error = Some(e);
                    }
                }
            }
            News::Read(read) => {
                if let Some(r) = &mut self.reading {
                    r.done += read.len();
                }
                self.reading.take_if(|r| r.done >= r.of);
                if let Shown::Table { table, .. } = &mut self.shown {
                    table.told(&read);
                }
                if read.iter().any(|(_, same)| *same != Some(true)) {
                    self.relist();
                }
            }
        }
    }

    fn set_beside(&mut self, on: bool) {
        self.beside = Some(on);
        self.version = next_version();
        self.fitted = 0.0;
        self.fit();
    }

    /// Lines go beside each other when there is room. Returns whether that changed.
    fn fit(&mut self) -> bool {
        let (beside, width) = (self.is_beside(), self.width.get());
        let mode = if beside { DiffMode::Split } else { DiffMode::Unified };
        if let Shown::Table { table, state, .. } = &mut self.shown {
            let again = (beside || self.how == How::Folders) && (self.fitted - width).abs() > 1.0;
            if again {
                self.fitted = width;
                match (beside, self.how == How::Folders) {
                    (true, false) => halve(table, state, width),
                    // The names get what the sizes and dates leave.
                    (true, true) => {
                        for (side, room) in [("l", width / 2.0 - MARK_W), ("r", width / 2.0)] {
                            let [size, date] = [SIZE_W / 2.0, DATE_W / 2.0 + 10.0];
                            state.set_column_width(format!("{side}0"), (room - size - date).max(120.0));
                            state.set_column_width(format!("{side}1"), size);
                            state.set_column_width(format!("{side}2"), date);
                        }
                    }
                    (false, _) => state.set_column_width("b0", (width - MARK_W - SIZE_W - DATE_W).max(200.0)),
                }
            }
            return again;
        }
        let Shown::Lines(d) = &mut self.shown else { return false };
        let changes = d.mode() != mode;
        d.set_mode(mode);
        changes
    }
}

/// Rune keeps room for three digits in a diff. This gives back one in files that need only two.
pub fn narrow_numbers(file: Option<&FileDiff>, line: El) -> El {
    const MOST: u32 = 99;
    let short = |f: &FileDiff| {
        f.old_len().max(f.new_len()).is_none_or(|n| n <= MOST) && !f.hunks.iter().flat_map(|h| &h.lines).any(|l| l.old.max(l.new) > Some(MOST))
    };
    if !file.is_some_and(short) {
        return line;
    }
    let style = TextStyle::new(13.0, 400.0).mono();
    narrowed(line, (rune::text::measure("88", &[], style, None).0 + 16.0).ceil())
}

fn narrowed(mut line: El, width: f32) -> El {
    for part in &mut line.children {
        let key = part.key.as_deref();
        let number = matches!(key, Some("n" | "no" | "nn"));
        if !number && !matches!(key, Some("gutter" | "old" | "new")) {
            continue;
        }
        let old = std::mem::replace(part, el());
        *part = if number { old.w(width) } else { narrowed(old, width) };
    }
    line
}

impl State {
    /// Shows two files or folders beside each other, in a new tab unless they are open.
    pub fn compare(&mut self, w: WinId, a: &Path, b: &Path) {
        let whole = |p: &Path| std::path::absolute(p).unwrap_or_else(|_| p.to_owned());
        let (a, b) = (whole(a), whole(b));
        if self.show_pane_with(w, |p| p.path() == Some(&a) && p.with.as_ref() == Some(&b)) {
            return;
        }
        if self.pane(self.focused(w)).is_some() {
            self.win_mut(w).add_tab();
        }
        let id = self.add_pane();
        self.win_mut(w).show_pane(id);
        if let Some(p) = self.pane_mut(id) {
            p.with = Some(b);
        }
        self.load_as(id, &a, 0, Some(Viewer::Compare));
    }

    /// Opens a row of two folders: both files, or the one that there is.
    fn open_compared(&mut self, w: WinId, id: PaneId, row: u32) {
        let Some(c) = self.body::<Compare>(id) else { return };
        let Shown::Table { table, .. } = &c.shown else { return };
        let Some(r) = table.rows.get(row as usize).copied() else { return };
        let path = |right: bool| table.cell(r, 0, right).map(|name| c.files[usize::from(right)].join(name));
        match (path(false), path(true)) {
            (Some(a), Some(b)) => self.compare(w, &a, &b),
            (Some(one), None) | (None, Some(one)) => self.go_to(w, &one),
            (None, None) => {}
        }
    }

    fn swap_compared(&mut self, id: PaneId) {
        let Some(p) = self.pane_mut(id) else { return };
        let Some((a, b)) = p.path().cloned().zip(p.with.take()) else { return };
        p.with = Some(a);
        self.load_as(id, &b, 0, Some(Viewer::Compare));
    }

    /// The file in use, when it can be one of two.
    pub fn comparable(&self, w: WinId) -> Option<&PathBuf> {
        let p = self.pane(self.focused(w)).filter(|p| p.with.is_none())?;
        p.path().filter(|p| !p.is_dir())
    }

    /// Compares the two files that are beside each other, or the file in use with one that the person picks.
    pub fn compare_open(&mut self, w: WinId, tx: &mut Tx) {
        let files: Vec<PathBuf> = self.win(w).tab().map_or(Vec::new(), |t| {
            let of = |id: &PaneId| self.pane(*id).filter(|p| p.with.is_none()).and_then(Pane::path).filter(|p| !p.is_dir()).cloned();
            t.layout.panes().into_iter().filter_map(of).collect()
        });
        if let [a, b] = &files[..] {
            return self.compare(w, a, b);
        }
        let first = self.comparable(w).cloned();
        self.choose_compare(w, first, tx);
    }

    pub fn choose_compare(&mut self, w: WinId, first: Option<PathBuf>, tx: &mut Tx) {
        let Some(first) = first else {
            let options = FileDialogOptions { title: "Choose the first file".into(), ..Default::default() };
            return tx.open_files(options, move |s: &mut State, result, tx| match result.ok().flatten().as_deref() {
                Some([a, b, ..]) => s.compare(w, a, b),
                Some([a]) => s.choose_compare(w, Some(a.clone()), tx),
                _ => {}
            });
        };
        if first.is_dir() {
            return self.choose_folders(w, Some(first), tx);
        }
        let options = FileDialogOptions { title: format!("Compare {} with", file_name(&first)), ..Default::default() };
        tx.open_file(options, move |s: &mut State, result, _| {
            if let Ok(Some(b)) = result {
                s.compare(w, &first, &b);
            }
        });
    }
}

impl State {
    pub fn choose_folders(&mut self, w: WinId, first: Option<PathBuf>, tx: &mut Tx) {
        let title = first.as_ref().map_or("Choose the first folder".into(), |a| format!("Compare {} with", file_name(a)));
        let near = first.as_ref().and_then(|a| a.parent()).map_or_else(|| self.win(w).files.root.clone(), Path::to_owned);
        let options = FileDialogOptions { title, directory: Some(near), ..Default::default() };
        tx.open_folder(options, move |s: &mut State, result, tx| match (first, result) {
            (Some(a), Ok(Some(b))) => s.compare(w, &a, &b),
            (None, Ok(Some(a))) => s.choose_folders(w, Some(a), tx),
            _ => {}
        });
    }
}

/// The first word of the command that compares files.
pub const COMMAND: &str = "--compare";

/// The two files or folders of `abp --compare A B`.
pub fn named(args: &[std::ffi::OsString]) -> Result<[PathBuf; 2], String> {
    let [a, b] = args else { return Err("abp --compare FILE FILE, or two folders".into()) };
    let whole = [a, b].map(|f| std::path::absolute(f).unwrap_or_else(|_| f.into()));
    match whole.iter().find(|p| !p.exists()) {
        Some(p) => Err(format!("{}: there is no such file", p.display())),
        None => Ok(whole),
    }
}

/// Hands both to the app that is running, which shows them. Only macOS sends such addresses to it.
pub fn hand_over(both: &[PathBuf; 2]) -> i32 {
    let mut url = String::from("abplus:compare?");
    for (i, path) in both.iter().enumerate() {
        url += if i == 0 { "file=" } else { "&file=" };
        for b in path.as_os_str().as_encoded_bytes() {
            if b.is_ascii_alphanumeric() || b"/-._~".contains(b) { url.push(*b as char) } else { url += &format!("%{b:02X}") }
        }
    }
    let app = std::env::current_exe().ok().and_then(|e| e.ancestors().find(|a| a.extension().is_some_and(|e| e == "app")).map(Path::to_owned));
    let mut open = std::process::Command::new("/usr/bin/open");
    if let Some(app) = app {
        open.arg("-a").arg(app);
    }
    i32::from(!open.arg(url).status().is_ok_and(|s| s.success()))
}

static UP: Icon = Icon {
    name: "ab-previous-difference",
    view: 16.0,
    body: r#"<path d="M8 13V3.5M4 7.5L8 3.5L12 7.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
static DOWN: Icon = Icon {
    name: "ab-next-difference",
    view: 16.0,
    body: r#"<path d="M8 3V12.5M4 8.5L8 12.5L12 8.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
static ALL: Icon = Icon {
    name: "ab-all-rows",
    view: 16.0,
    body: r#"<path d="M2.5 4H13.5M2.5 8H13.5M2.5 12H13.5" stroke="currentColor" stroke-linecap="round" fill="none"/>"#,
};
static AGAIN: Icon = Icon {
    name: "ab-compare-again",
    view: 16.0,
    body: r#"<path d="M13 8A5 5 0 1 1 11.4 4.3M13 2.5V5H10.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
static SWAP: Icon = Icon {
    name: "ab-swap",
    view: 16.0,
    body: r#"<path d="M5 3L2.5 5.5L5 8M2.5 5.5H13.5M11 8L13.5 10.5L11 13M13.5 10.5H2.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
