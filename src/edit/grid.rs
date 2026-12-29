//! An editor for the cells of delimited text.

use std::any::Any;
use std::cell::Cell;

use rune::{Align, El, Icon, Key, KeyEvent, PointerPress, TextEdit, Tx, col, el, row, text};
use rune_kit::{
    Button, ButtonVariant, Cell as TableCell, Dialog, IconButton, IconButtonVariant, Kit, MenuItem, Table, TableColumn, TableState, TableStyle,
    TextArea, TextInput, context_menu,
};

use super::file::{Kept, read};
use super::sheet::{Sheet, copied, copy};
use super::{Job, Saved};
use crate::State;
use crate::core::{Info, Kind};
use crate::pane::{Pane, PaneId, next_version};
use crate::view::{count, message, one_line, thousands};
use crate::viewer::{Body, Make, Source};

const MOST: u64 = 200 << 20;
/// More cells than this are not pasted or copied at once.
const MOST_CELLS: usize = 2_000_000;
/// A cell on screen shows no more of its text.
const SHOWN: usize = 300;

/// What is between the cells of a file, when it is delimited text that was read without trouble.
pub fn delimiter(info: &Info) -> Option<u8> {
    if info.kind != Kind::Table || !info.note.is_empty() {
        return None;
    }
    match &*info.format {
        "CSV" => Some(b','),
        "TSV" => Some(b'\t'),
        "CSV (semicolons)" => Some(b';'),
        "CSV (pipes)" => Some(b'|'),
        _ => None,
    }
}

/// A cell by its place in the list of rows, and its column.
type Place = [usize; 2];

pub struct Grid {
    kept: Kept,
    sheet: Sheet,
    /// The state of the sheet that is on disk.
    on_disk: u64,
    /// The first row names the columns.
    header: bool,
    numeric: Vec<bool>,
    /// The cell in use, and the other corner of the cells that are picked.
    at: Place,
    from: Place,
    /// What is being typed in the cell in use.
    typing: Option<TextEdit>,
    needle: String,
    /// The rows that match, or all.
    shown: Option<Vec<u32>>,
    table: TableState,
    version: u64,
    menu: Option<PointerPress>,
    go: Cell<Option<u64>>,
}

pub fn prepare(source: Source) -> Result<Make, String> {
    use crate::core::{Doc, Mode};
    let (kept, all) = read(&source.path, MOST)?;
    // The table on screen came from the core, and this one must be the same.
    let doc = Doc::open(crate::core::Bytes::Owned(all.clone().into_bytes()), &source.name, 0, Mode::Auto)?;
    let info = doc.info()?;
    let delimiter = delimiter(&info).ok_or("This table can't be edited by its cells. Editing it as text works")?;
    doc.set_header(false)?;
    let sheet = Sheet::new(all, delimiter);
    let total = doc.info()?.total;
    let mut same = total == sheet.len();
    let mut at = 0;
    while same && at < total {
        let rows = doc.whole_rows(at, 4000)?;
        same = !rows.is_empty() && rows.iter().enumerate().all(|(i, r)| sheet.values(at + i).iter().eq(r.cells.iter()));
        at += rows.len();
    }
    if !same {
        return Err("The quotes in this table are unusual, so AB+ doesn't edit its cells. Editing it as text works".into());
    }
    let numeric = info.columns.iter().map(|c| c.numeric).collect();
    let header = info.header;
    Ok(Box::new(move |_| {
        let first = [usize::from(header && sheet.len() > 1), 0];
        Box::new(Grid {
            kept,
            on_disk: sheet.state(),
            header,
            numeric,
            at: first,
            from: first,
            typing: None,
            needle: String::new(),
            shown: None,
            table: widths(&sheet),
            version: next_version(),
            menu: None,
            go: Cell::new(None),
            sheet,
        })
    }))
}

fn widths(sheet: &Sheet) -> TableState {
    let mut t = TableState::new();
    let rows: Vec<_> = (0..sheet.len().min(60)).map(|i| sheet.values(i)).collect();
    for c in 0..sheet.width() {
        let chars = rows.iter().filter_map(|r| r.get(c)).map(|v| v.lines().next().unwrap_or("").chars().count()).max().unwrap_or(0);
        t.set_column_width(c.to_string(), (chars as f32 * 7.8 + 30.0).clamp(72.0, 360.0));
    }
    t
}

/// A, B, … Z, AA: as in spreadsheets.
fn letters(mut n: usize) -> String {
    let mut out = String::new();
    loop {
        out.insert(0, char::from(b'A' + (n % 26) as u8));
        if n < 26 {
            return out;
        }
        n = n / 26 - 1;
    }
}

fn on(s: &mut State, id: PaneId, f: impl FnOnce(&mut Grid)) {
    if let Some(g) = s.body_mut::<Grid>(id) {
        f(g);
    }
}

impl Grid {
    fn rows(&self) -> usize {
        self.shown.as_ref().map_or(self.sheet.len(), Vec::len)
    }

    /// The row of the sheet at a place in the list.
    fn row(&self, i: usize) -> Option<usize> {
        match &self.shown {
            Some(rows) => rows.get(i).map(|r| *r as usize),
            None => (i < self.sheet.len()).then_some(i),
        }
    }

    /// The picked cells: rows and columns, the ends included.
    fn picked(&self) -> [[usize; 2]; 2] {
        [0, 1].map(|i| [self.at[i].min(self.from[i]), self.at[i].max(self.from[i])])
    }

    fn is_picked(&self, at: Place) -> bool {
        self.picked().iter().zip(at).all(|([a, b], x)| (*a..=*b).contains(&x))
    }

    fn changed(&mut self) {
        self.version = next_version();
    }

    fn go_to(&mut self, at: Place, extend: bool) {
        self.commit();
        self.at = [at[0].min(self.rows().saturating_sub(1)), at[1].min(self.sheet.width() - 1)];
        if !extend {
            self.from = self.at;
        }
        self.menu = None;
        self.go.set(Some(next_version()));
        self.changed();
    }

    fn step(&mut self, by: [isize; 2], extend: bool) {
        let to = [0, 1].map(|i| self.at[i].saturating_add_signed(by[i]));
        self.go_to(to, extend);
    }

    fn filter(&mut self) {
        let row = self.row(self.at[0]);
        let has = |i: &usize| (self.header && *i == 0) || self.sheet.values(*i).iter().any(|v| v.to_lowercase().contains(&self.needle));
        self.shown = (!self.needle.is_empty()).then(|| (0..self.sheet.len()).filter(has).map(|i| i as u32).collect());
        let at = row.and_then(|r| self.place(r)).unwrap_or(0);
        self.go_to([at, self.at[1]], false);
    }

    /// Where a row of the sheet is in the list.
    fn place(&self, row: usize) -> Option<usize> {
        match &self.shown {
            Some(rows) => rows.binary_search(&(row as u32)).ok(),
            None => (row < self.sheet.len()).then_some(row),
        }
    }

    fn begin(&mut self, with: Option<&str>) {
        let Some(row) = self.row(self.at[0]) else { return };
        let now = self.sheet.cell(row, self.at[1]).into_owned();
        let mut edit = TextEdit::new(with.map_or(now, str::to_owned));
        edit.focused = true;
        self.typing = Some(edit);
        self.from = self.at;
        self.changed();
    }

    /// Takes what was typed.
    fn commit(&mut self) {
        let Some(edit) = self.typing.take() else { return };
        if let Some(row) = self.row(self.at[0]) {
            self.sheet.set(&[(row, self.at[1], &edit.text)]);
        }
        self.changed();
    }

    fn copy(&self) -> Option<String> {
        let [[top, bottom], [left, right]] = self.picked();
        if (bottom - top + 1).saturating_mul(right - left + 1) > MOST_CELLS {
            return None;
        }
        let rows: Vec<Vec<_>> = (top..=bottom)
            .filter_map(|i| self.row(i))
            .map(|r| {
                let mut all = self.sheet.values(r);
                all.resize(all.len().max(right + 1), "".into());
                all.drain(left..=right).collect()
            })
            .collect();
        Some(copy(&rows))
    }

    fn clear(&mut self) {
        let [[top, bottom], [left, right]] = self.picked();
        let cells: Vec<(usize, usize, &str)> =
            (top..=bottom).filter_map(|i| self.row(i)).flat_map(|r| (left..=right).map(move |c| (r, c, ""))).take(MOST_CELLS).collect();
        self.sheet.set(&cells);
        self.changed();
    }

    fn put(&mut self, pasted: &str) {
        let rows = copied(pasted);
        let [[top, bottom], [left, right]] = self.picked();
        let mut cells = Vec::new();
        if let [only] = &rows[..]
            && let [value] = &only[..]
        {
            // One value goes in all the picked cells.
            for r in (top..=bottom).filter_map(|i| self.row(i)) {
                cells.extend((left..=right).map(|c| (r, c, value.as_str())));
            }
            self.sheet.set(&cells);
            return self.changed();
        }
        for (i, values) in rows.iter().enumerate() {
            // Below the last row new ones are made, but not while only some are listed.
            let Some(r) = self.row(top + i).or((self.shown.is_none()).then_some(top + i)) else { break };
            cells.extend(values.iter().enumerate().map(|(c, v)| (r, left + c, v.as_str())));
        }
        if cells.is_empty() || cells.len() > MOST_CELLS {
            return;
        }
        let wide = rows.iter().map(Vec::len).max().unwrap_or(1);
        self.sheet.set(&cells);
        self.from = [top, left];
        self.at = [(top + rows.len() - 1).min(self.rows() - 1), (left + wide - 1).min(self.sheet.width() - 1)];
        self.changed();
    }

    fn insert_rows(&mut self, below: bool) {
        self.commit();
        let [[top, bottom], _] = self.picked();
        let at = match self.row(if below { bottom } else { top }) {
            Some(r) => r + usize::from(below),
            None => self.sheet.len(),
        };
        let count = if self.sheet.len() == 0 { 1 } else { bottom - top + 1 };
        self.sheet.insert_rows(at, count);
        if let Some(rows) = &mut self.shown {
            let place = rows.partition_point(|r| (*r as usize) < at);
            rows[place..].iter_mut().for_each(|r| *r += count as u32);
            rows.splice(place..place, (at..at + count).map(|r| r as u32));
        }
        let place = self.place(at).unwrap_or(0);
        self.go_to([place, self.at[1]], false);
        self.from = [place + count - 1, self.at[1]];
    }

    fn remove_rows(&mut self) {
        self.commit();
        let [[top, bottom], _] = self.picked();
        let rows: Vec<usize> = (top..=bottom).filter_map(|i| self.row(i)).collect();
        self.sheet.remove_listed(&rows);
        if self.shown.is_some() {
            self.relist();
        }
        self.go_to([top, self.at[1]], false);
    }

    fn insert_columns(&mut self, after: bool) {
        self.commit();
        let [_, [left, right]] = self.picked();
        let (at, count) = (if after { right + 1 } else { left }, right - left + 1);
        self.sheet.insert_columns(at, count);
        self.move_widths(at, count as isize);
        self.go_to([self.at[0], at], false);
    }

    fn remove_columns(&mut self) {
        self.commit();
        let [_, [left, right]] = self.picked();
        if right - left + 1 < self.sheet.width() {
            self.sheet.remove_columns(left..right + 1);
            self.move_widths(left, -((right - left + 1) as isize));
        }
        self.go_to([self.at[0], left], false);
    }

    /// Columns keep their widths when others come or go before them.
    fn move_widths(&mut self, at: usize, by: isize) {
        let old: Vec<Option<f32>> = (0..self.sheet.width() + by.unsigned_abs()).map(|c| self.table.column_width(&c.to_string())).collect();
        for c in at..self.sheet.width() {
            let from = if by > 0 && c < at + by as usize { None } else { c.checked_add_signed(-by) };
            self.table.set_column_width(c.to_string(), from.and_then(|f| *old.get(f)?).unwrap_or(120.0));
        }
        if by > 0 {
            self.numeric.splice(at.min(self.numeric.len())..at.min(self.numeric.len()), vec![false; by as usize]);
        } else {
            let end = (at + by.unsigned_abs()).min(self.numeric.len());
            self.numeric.drain(at.min(end)..end);
        }
    }

    /// Filters again, as rows have come or gone.
    fn relist(&mut self) {
        let at = self.at;
        self.filter();
        self.at = at;
    }

    fn back(&mut self, redo: bool) {
        // The first step back is out of the cell that is being typed in.
        if self.typing.take().is_some() && !redo {
            return self.changed();
        }
        let Some([row, column]) = self.sheet.back(redo) else { return };
        if self.shown.is_some() {
            self.relist();
        }
        self.go_to([self.place(row).unwrap_or(0), column], false);
    }

    fn press(&mut self, at: Place, extend: bool) {
        if self.typing.is_some() && at == self.at {
            return;
        }
        self.commit();
        self.at = at;
        if !extend {
            self.from = at;
        }
        self.menu = None;
        self.changed();
    }

    /// A key while a cell is typed in.
    fn typing_key(&mut self, ev: &KeyEvent) -> bool {
        match ev.key {
            Key::Escape => {
                self.typing = None;
                self.changed();
            }
            Key::Enter => self.step([if ev.mods.shift { -1 } else { 1 }, 0], false),
            Key::Tab => self.step([0, if ev.mods.shift { -1 } else { 1 }], false),
            Key::Up => self.step([-1, 0], false),
            Key::Down => self.step([1, 0], false),
            _ => return false,
        }
        true
    }

    fn cell(&self, i: usize, column: usize, id: PaneId, look: &Look) -> El {
        let at = [i, column];
        let here = at == self.at;
        let mut out = row().w_full().h_full().center_y().px(8.0);
        if here && let Some(edit) = self.typing.as_ref().filter(|e| !e.text.contains('\n')) {
            let input = TextInput::new(edit)
                .label("Cell")
                .plain()
                .width(None)
                .autofocus()
                .on_edit_opt(move |s: &mut State| s.body_mut::<Grid>(id)?.typing.as_mut())
                .on_key_preview(move |s: &mut State, ev: &KeyEvent, _| s.body_mut::<Grid>(id).is_some_and(|g| g.typing_key(ev)))
                .on_blur(move |s: &mut State, _| on(s, id, Grid::commit));
            return out.px(0.0).fill(look.page).outline(2.0, -2.0, look.accent).child(input.build(&look.kit).key(format!("cell-{id}")).w_full());
        }
        let Some(r) = self.row(i) else { return out };
        let full = self.sheet.cell(r, column);
        let cut = full.char_indices().nth(SHOWN).map_or(full.len(), |(i, _)| i);
        let mut value = text(one_line(&full[..cut])).font(look.kit.ty.text_small).color(look.ink).truncate().w_full().min_w(0.0);
        if self.header && r == 0 {
            value = value.font(look.kit.ty.text_small_medium);
        } else if self.numeric.get(column) == Some(&true) {
            value = value.align(Align::End);
        }
        if self.is_picked(at) && self.at != self.from {
            out = out.fill(look.accent.alpha(0.16));
        }
        if here {
            out = out.outline(2.0, -2.0, look.accent);
        }
        out.child(value)
            .on_press(move |s: &mut State, tx: &mut Tx| {
                let extend = tx.mods().shift;
                // The keys come here once no field has them.
                tx.blur();
                on(s, id, |g| g.press(at, extend));
            })
            .on_double_press(move |s: &mut State| {
                on(s, id, |g| {
                    g.press(at, false);
                    g.begin(None);
                });
            })
            .on_secondary_press(move |s: &mut State, p, _| {
                on(s, id, |g| {
                    if !g.is_picked(at) {
                        g.press(at, false);
                    }
                    g.commit();
                    g.menu = Some(p);
                    g.changed();
                });
            })
    }
}

/// What every cell shares.
struct Look {
    kit: Kit,
    ink: rune::Color,
    page: rune::Color,
    accent: rune::Color,
}

impl Body for Grid {
    fn view(&self, s: &State, pane: &Pane, k: &Kit) -> El {
        let id = pane.id;
        let mut out = col().key("cells").w_full().grow(1.0).min_h(0.0).fill(k.c.bg_base);
        if self.rows() == 0 {
            return out.child(message("This table is empty. The button with the row and the plus starts it.", k));
        }
        let look = Look { kit: k.clone(), ink: k.c.text_base, page: k.c.bg_base, accent: k.c.text_accent };
        let (faint, font) = (k.c.text_muted, k.ty.text_small);
        let digits = thousands(self.sheet.len()).len().max(2) as f32;
        let mut t = Table::new_opt(
            move |s: &State| s.body::<Grid>(id).map(|g| &g.table),
            move |s: &mut State| s.body_mut::<Grid>(id).map(|g| &mut g.table),
            move |s: &State| s.body::<Grid>(id).map_or(0, Grid::rows),
            |_: &State, i| format!("row-{i}").into(),
        )
        .name("Cells")
        // The arrow keys are for cells here, and not for rows.
        .role(rune_headless::table::TableRole::Table)
        .key(format!("cells-{id}"))
        .style(TableStyle { cell_pad: 0.0, ..TableStyle::from_kit(k) })
        .version(self.version)
        .column(TableColumn::new("#", "#").width(digits * 7.4 + 24.0).min(30.0).resizable(false));
        let names = if self.header { self.sheet.values(0) } else { Vec::new() };
        for c in 0..self.sheet.width() {
            let name = names.get(c).map(|n| one_line(n)).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| letters(c));
            t = t.column(TableColumn::new(c.to_string(), name).width(120.0).min(48.0).max(1200.0));
        }
        let header = self.header;
        let grid = t
            .header_cell(move |s: &State, column, k: &Kit| {
                let g = s.body::<Grid>(id)?;
                let words = |t: String| text(t).font(k.ty.text_small_medium).color(k.c.text_muted).truncate();
                let Ok(c) = column.parse::<usize>() else { return Some(words(String::new())) };
                let name = if g.header { g.sheet.cell(0, c).into_owned() } else { String::new() };
                let name = if name.trim().is_empty() { letters(c) } else { one_line(&name) };
                Some(row().w_full().h_full().center_y().px(8.0).child(words(name)).on_press(move |s: &mut State, tx: &mut Tx| {
                    tx.blur();
                    on(s, id, |g| {
                        g.press([0, c], false);
                        g.from[0] = g.rows().saturating_sub(1);
                    });
                }))
            })
            .cell(move |s: &State, i, column| {
                let Some(g) = s.body::<Grid>(id) else { return TableCell::text("") };
                if let Ok(c) = column.parse::<usize>() {
                    return TableCell::el(g.cell(i, c, id, &look));
                }
                let number = match g.row(i) {
                    Some(0) if header => String::new(),
                    Some(r) => thousands(r + usize::from(!header)),
                    None => String::new(),
                };
                let number = text(number).font(font).color(faint).unselectable();
                TableCell::el(row().w_full().h_full().center().child(number).on_press(move |s: &mut State, tx: &mut Tx| {
                    let extend = tx.mods().shift;
                    tx.blur();
                    on(s, id, |g| {
                        let from = if extend { g.from[0] } else { i };
                        g.press([i, 0], false);
                        g.from = [from, g.sheet.width() - 1];
                    });
                }))
            })
            .scroll_wide(true)
            .virtual_columns(true)
            .build(s, k)
            .grow(1.0)
            .min_h(0.0)
            .min_w(0.0);
        out = out.child(grid);
        if let Some(go) = self.go.get() {
            let [r, c] = self.at;
            out = out.child(el().key(format!("go-{go}")).size(0.0, 0.0).on_mount(move |s: &mut State, tx: &mut Tx| {
                tx.scroll_into_view_in(format!("cells-{id}"), format!("row-{r}"));
                tx.scroll_into_view_in(format!("row-{r}"), c.to_string());
                on(s, id, |g| g.go.set(None));
            }));
        }
        out
    }

    fn over(&self, pane: &Pane, k: &Kit, layer: &mut Vec<El>) {
        let id = pane.id;
        if let Some(at) = self.menu {
            let [[top, bottom], [left, right]] = self.picked();
            let many = |n: usize, what: &str| if n == 1 { what.to_owned() } else { format!("{} {what}s", thousands(n)) };
            let (rows, columns) = (many(bottom - top + 1, "Row"), many(right - left + 1, "Column"));
            let item = |name: String, f: fn(&mut Grid)| {
                MenuItem::new(name).on_select_tx(move |s: &mut State, _: &mut Tx| {
                    on(s, id, |g| {
                        g.menu = None;
                        f(g);
                    });
                })
            };
            let copies = |name: &str, cut: bool| {
                MenuItem::new(name).on_select_tx(move |s: &mut State, tx: &mut Tx| {
                    on(s, id, |g| {
                        g.menu = None;
                        g.take(cut, tx);
                    });
                })
            };
            let menu = context_menu("cells-menu", el(), Some(at))
                .label("Actions")
                .on_close(move |s: &mut State| on(s, id, |g| g.menu = None))
                .item(item("Edit".into(), |g| g.begin(None)))
                .item(copies("Cut", true))
                .item(copies("Copy", false))
                .item(item("Clear".into(), Grid::clear))
                .separator()
                .item(item(format!("Insert {rows} Above"), |g| g.insert_rows(false)))
                .item(item(format!("Insert {rows} Below"), |g| g.insert_rows(true)))
                .item(item(format!("Delete {rows}"), Grid::remove_rows).danger(true))
                .separator()
                .item(item(format!("Insert {columns} Before"), |g| g.insert_columns(false)))
                .item(item(format!("Insert {columns} After"), |g| g.insert_columns(true)))
                .item(item(format!("Delete {columns}"), Grid::remove_columns).danger(true));
            let trigger = menu.build(k, layer);
            layer.push(trigger);
        }
        // A field in the table has one line, so cells with more get a window.
        let Some(edit) = self.typing.as_ref().filter(|e| e.text.contains('\n')) else { return };
        let cancel = move |s: &mut State| {
            on(s, id, |g| {
                g.typing = None;
                g.changed();
            });
        };
        let done = move |s: &mut State, _: &mut Tx| on(s, id, Grid::commit);
        let area = TextArea::new(edit)
            .label("Text of the cell")
            .rows(10)
            .autofocus()
            .on_edit_opt(move |s: &mut State| s.body_mut::<Grid>(id)?.typing.as_mut());
        let foot = row()
            .w_full()
            .gap(8.0)
            .child(el().grow(1.0))
            .child(Button::new("Cancel").variant(ButtonVariant::Neutral).on_press(cancel).build(k).key("cancel"))
            .child(Button::new("Done").variant(ButtonVariant::Submit).on_press(done).build(k).key("done"));
        Dialog::new(format!("cell-text-{id}"), "Edit cell")
            .open(true)
            .width(520.0)
            .fit()
            .body_padded(true)
            .on_close(cancel)
            .child(area.build(k).w_full())
            .footer(foot)
            .build(k, layer);
    }

    fn summary(&self) -> String {
        let data = self.sheet.len() - usize::from(self.header && self.sheet.len() > 0);
        let mut out = format!("{}  ·  {}", count(data, "row"), count(self.sheet.width(), "column"));
        if let Some(shown) = &self.shown {
            let found = shown.len() - usize::from(self.header && !shown.is_empty());
            out = format!("{} of {out}", thousands(found));
        }
        let [[top, bottom], [left, right]] = self.picked();
        if self.at != self.from {
            out += &format!("  ·  {} picked", count((bottom - top + 1) * (right - left + 1), "cell"));
        }
        out
    }

    fn tools(&self, pane: &Pane, width: f32, k: &Kit) -> Vec<El> {
        let id = pane.id;
        let icon = |i: &'static Icon, help: &str, keys: &str, able: bool, f: fn(&mut Grid)| {
            let b = IconButton::new(i).variant(IconButtonVariant::Ghost).help(help).disabled(!able);
            let b = if keys.is_empty() { b } else { b.shortcut(keys) };
            b.on_press(move |s: &mut State| on(s, id, f)).build(k).key(format!("{help}-{id}"))
        };
        let mut out = vec![
            icon(&UNDO, "Undo", "cmd+z", self.sheet.can(false) || self.typing.is_some(), |g| g.back(false)),
            icon(&REDO, "Redo", "cmd+shift+z", self.sheet.can(true), |g| g.back(true)),
        ];
        if width > 460.0 {
            out.push(icon(&ADD_ROW, "Add row", "", true, |g| g.insert_rows(true)));
            out.push(icon(&ADD_COLUMN, "Add column", "", true, |g| g.insert_columns(true)));
        }
        let header = Button::new("Header row").pressed(self.header).on_press(move |s: &mut State| {
            on(s, id, |g| {
                g.header ^= true;
                g.changed();
            });
        });
        if width > 1000.0 {
            out.push(header.build(k).key(format!("header-{id}")));
        }
        out
    }

    fn search_hint(&self) -> Option<&'static str> {
        Some("Filter rows")
    }

    fn search(&mut self, needle: &str) {
        self.commit();
        self.needle = needle.trim().to_lowercase();
        self.filter();
    }

    fn on_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        // The field of the cell gets the keys once it is drawn. A fast typist is ahead of that.
        if self.typing.is_some() {
            let took = self.typing_key(ev);
            if let Some(edit) = self.typing.as_mut().filter(|_| !took) {
                edit.key(ev, None);
                self.changed();
            }
            return true;
        }
        let (shift, jump) = (ev.mods.shift, ev.mods.cmd);
        let last = [self.rows().saturating_sub(1), self.sheet.width() - 1];
        match &ev.key {
            Key::Command('z') => self.back(shift),
            Key::Command('c') => self.take(false, tx),
            Key::Command('x') => self.take(true, tx),
            Key::Command('a') => {
                self.go_to([0, 0], false);
                self.from = last;
            }
            Key::Command(_) => return false,
            Key::Up => self.step([if jump { isize::MIN } else { -1 }, 0], shift),
            Key::Down if jump => self.go_to([last[0], self.at[1]], shift),
            Key::Down => self.step([1, 0], shift),
            Key::Left => self.step([0, if jump { isize::MIN } else { -1 }], shift),
            Key::Right if jump => self.go_to([self.at[0], last[1]], shift),
            Key::Right => self.step([0, 1], shift),
            Key::PageUp => self.step([-20, 0], shift),
            Key::PageDown => self.step([20, 0], shift),
            Key::Home => self.go_to([self.at[0], 0], shift),
            Key::End => self.go_to([self.at[0], last[1]], shift),
            Key::Tab => self.step([0, if shift { -1 } else { 1 }], false),
            Key::Enter | Key::Function(2) => self.begin(None),
            Key::Backspace | Key::Delete => self.clear(),
            Key::Escape if self.at != self.from => {
                self.from = self.at;
                self.changed();
            }
            Key::Text(t) if !ev.mods.cmd && !ev.mods.ctrl && !t.chars().any(char::is_control) => self.begin(Some(t)),
            _ => return false,
        }
        true
    }

    fn paste(&mut self, text: &str) -> bool {
        self.commit();
        self.put(text);
        true
    }

    fn resume(&mut self, old: &mut dyn Any) {
        let Some(old) = old.downcast_mut::<Grid>() else { return };
        std::mem::swap(&mut self.table, &mut old.table);
        self.header = old.header;
        if self.kept.same_bytes(&old.kept) {
            // Nothing is new but the date, so what can be undone stays.
            std::mem::swap(&mut self.sheet, &mut old.sheet);
            std::mem::swap(&mut self.numeric, &mut old.numeric);
            self.on_disk = self.sheet.state();
        }
        self.needle = std::mem::take(&mut old.needle);
        self.filter();
        self.go_to(old.at, false);
    }

    fn unsaved(&self) -> bool {
        let typed = || self.typing.as_ref().zip(self.row(self.at[0])).is_some_and(|(e, r)| self.sheet.cell(r, self.at[1]) != e.text);
        self.sheet.state() != self.on_disk || typed()
    }

    fn save(&mut self) -> Option<Job> {
        self.commit();
        let (kept, text, mark) = (self.kept.clone(), self.sheet.text(), self.sheet.state());
        Some(Box::new(move |over| Ok(Saved { kept: kept.save(&text, over)?, mark, text: None })))
    }

    fn saved(&mut self, saved: Saved) {
        self.kept = saved.kept;
        self.on_disk = saved.mark;
    }
}

impl Grid {
    /// Copies the picked cells.
    fn take(&mut self, cut: bool, tx: &mut Tx) {
        let Some(text) = self.copy() else { return };
        tx.copy(text);
        if cut {
            self.clear();
        }
    }
}

static ADD_ROW: Icon = Icon {
    name: "ab-add-row",
    view: 16.0,
    body: r#"<path d="M2.5 3H13.5V7.5H2.5ZM8 9.5V14M5.75 11.75H10.25" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
static ADD_COLUMN: Icon = Icon {
    name: "ab-add-column",
    view: 16.0,
    body: r#"<path d="M3 2.5V13.5H7.5V2.5ZM9.5 8H14M11.75 5.75V10.25" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
pub static UNDO: Icon = Icon {
    name: "ab-undo",
    view: 16.0,
    body: r#"<path d="M5.5 3L2.5 6L5.5 9M2.5 6H9.5A3.75 3.75 0 0 1 9.5 13.5H6" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
pub static REDO: Icon = Icon {
    name: "ab-redo",
    view: 16.0,
    body: r#"<path d="M10.5 3L13.5 6L10.5 9M13.5 6H6.5A3.75 3.75 0 0 0 6.5 13.5H10" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn grid(text: &str) -> Grid {
        let f = crate::convert::Folder::new(&std::env::temp_dir()).unwrap();
        let path = f.path().join("a.csv");
        std::fs::write(&path, text).unwrap();
        open(&path).unwrap()
    }

    fn open(path: &Path) -> Result<Grid, String> {
        let bytes = crate::core::Bytes::read(path).map_err(|e| e.to_string())?;
        let doc = crate::core::Doc::open(bytes, "a.csv", 0, crate::core::Mode::Hex)?;
        let make = prepare(Source { path: path.to_owned(), name: "a.csv".into(), doc })?;
        let body: Box<dyn Any> = make(std::sync::Arc::new(|| {}));
        Ok(*body.downcast::<Grid>().unwrap())
    }

    #[test]
    fn cells_are_typed_pasted_and_cleared() {
        let mut g = grid("name,n\nann,1\nbob,2\n");
        assert_eq!((g.at, g.header, g.unsaved()), ([1, 0], true, false));
        g.begin(Some("a"));
        assert!(g.unsaved());
        g.typing.as_mut().unwrap().insert("da");
        g.step([1, 0], false);
        assert_eq!((g.sheet.text(), g.at), ("name,n\nada,1\nbob,2\n".to_owned(), [2, 0]));
        g.put("x\ty\tz\nq\t\"1\n2\"\n");
        assert_eq!(g.sheet.text(), "name,n\nada,1\nx,y,z\nq,\"1\n2\"\n");
        assert_eq!((g.from, g.at), ([2, 0], [3, 2]));
        assert_eq!(g.copy().unwrap(), "x\ty\tz\nq\t\"1\n2\"\t");
        g.clear();
        assert_eq!(g.sheet.text(), "name,n\nada,1\n,,\n,\"\"\n");
        g.put("7");
        assert_eq!(g.sheet.text(), "name,n\nada,1\n7,7,7\n7,\"7\",7\n");
        while g.sheet.can(false) {
            g.back(false);
        }
        assert!(!g.unsaved());
    }

    #[test]
    fn a_filtered_list_edits_the_rows_it_shows() {
        let mut g = grid("name,n\nann,1\nbob,2\nanna,3\nbo,4\n");
        g.search("BO");
        assert_eq!(g.shown, Some(vec![0, 2, 4]));
        g.go_to([2, 1], false);
        g.begin(Some("40"));
        g.go_to([1, 0], false);
        assert_eq!(g.sheet.cell(4, 1), "40");
        g.insert_rows(true);
        assert_eq!((g.shown.clone(), g.at), (Some(vec![0, 2, 3, 5]), [2, 0]));
        g.back(false);
        g.go_to([1, 0], false);
        g.go_to([2, 0], true);
        g.remove_rows();
        assert_eq!(g.sheet.text(), "name,n\nann,1\nanna,3\n");
        g.search("");
        assert_eq!(g.rows(), 3);
    }

    #[test]
    fn unusual_tables_are_left_alone() {
        let f = crate::convert::Folder::new(&std::env::temp_dir()).unwrap();
        let path = f.path().join("a.csv");
        for (text, good) in [("a,b\n\"x,1\n2,3\n", false), ("a,b\nx\"y,2\n", true), ("a,\"b\"\"\"\r\n1,\"\n\"\r\n", true), ("a;b\n1;2\n", true)] {
            std::fs::write(&path, text).unwrap();
            assert_eq!(open(&path).is_ok(), good, "{text:?}");
        }
    }

    #[test]
    fn columns_are_named_like_in_spreadsheets() {
        assert_eq!([0, 25, 26, 51, 52, 701, 702].map(letters), ["A", "Z", "AA", "AZ", "BA", "ZZ", "AAA"]);
    }
}
