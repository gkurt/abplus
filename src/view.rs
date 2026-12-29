//! What the window looks like.

use std::borrow::Cow;

use rune::tok::type_;
use rune::{Align, Cx, El, ScrollSpec, SurfaceFit, col, el, row, text};
use rune_kit::{Button, Cell, Kit, Markdown, SegmentedControl, Table, TableColumn, TableState, TextInput};

use crate::core::Kind;
use crate::load::file_name;
use crate::{Open, State};

const LINE: f32 = 18.0;

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let k = Kit::neutral(cx.system_dark());
    let mut root = col().key("root").w_full().h_full().fill(k.c.page);
    if s.open.is_some() {
        root = root.child(toolbar(s, cx.titlebar_inset(), cx.window_size().0, &k));
    }
    if let Some(e) = &s.error {
        root = root.child(notice(e, &k));
    } else if let Some(o) = s.open.as_ref().filter(|o| !o.info.note.is_empty()) {
        root = root.child(notice(&o.info.note, &k));
    }
    let body = match &s.open {
        None => welcome(s, &k),
        Some(o) => match o.info.kind {
            Kind::Table if o.info.columns.is_empty() => message("This file is empty.", &k),
            Kind::Table => table(s, o, &k),
            Kind::Image => picture(o, &k),
            Kind::Pdf => pages(o, &k),
            Kind::Markdown if o.markdown.is_some() && s.filter.text.is_empty() => markdown(o, &k),
            _ => lines(o, &k),
        },
    };
    root.child(body)
        .on_drop_files(|s: &mut State, files, _| {
            s.dropping = false;
            if let Some(f) = files.first() {
                s.load(f);
            }
        })
        .on_drop_hover(|s: &mut State, over, _| s.dropping = over)
}

/// `inset` is the room that the window's own buttons take at the start.
fn toolbar(s: &State, inset: f32, width: f32, k: &Kit) -> El {
    let Some(o) = &s.open else { return el() };
    let mut bar = row().key("toolbar").w_full().h(52.0).pr(12.0).pl(inset + 12.0).gap(10.0).center_y().window_drag();
    // The window draws over its own title bar, so the file's name goes here.
    bar = bar.child(
        col().key("title").grow(1.0).min_w(0.0).gap(1.0)
            .child(text(file_name(&o.path)).key("name").font(k.ty.text_small_medium).color(k.c.text_base).w_full().truncate_middle())
            .child(text(summary(s, o)).key("summary").font(k.ty.text_xsmall).color(k.c.text_muted).w_full().truncate()),
    );
    if o.info.sheets.len() > 1 {
        let names = &o.info.sheets;
        bar = bar.child(
            col().key("sheets").max_w(520.0).min_w(0.0).child(
                SegmentedControl::new(names, Some(o.info.sheet)).label("Sheets").fit().scrolls(true)
                    .on_pick(|s: &mut State, i, _| {
                        if let Some(path) = s.open.as_ref().map(|o| o.path.clone()) {
                            s.load_sheet(&path, i);
                        }
                    })
                    .build(k),
            ),
        );
    }
    if has_lines(o) {
        bar = bar.child(
            TextInput::new(&s.filter)
                .placeholder(if o.info.kind == Kind::Table { "Filter rows" } else { "Filter lines" })
                .width(Some(if width < 760.0 { 110.0 } else { 220.0 }))
                .on_edit(|s: &mut State| &mut s.filter)
                .build(k)
                .key("filter"),
        );
    }
    if o.info.format.starts_with("CSV") || o.info.format == "TSV" {
        bar = bar.child(
            Button::new("Header row").pressed(o.info.header).on_press(|s: &mut State| s.toggle_header()).build(k).key("header-row"),
        );
    }
    bar.child(Button::new("Open").on_press(|s: &mut State, tx: &mut rune::Tx| s.choose(tx)).build(k).key("open"))
}

/// Pictures and PDFs have no rows to count or filter.
fn has_lines(o: &Open) -> bool {
    !matches!(o.info.kind, Kind::Image | Kind::Pdf)
}

fn summary(s: &State, o: &Open) -> String {
    if let Some(p) = &s.loading {
        return format!("Opening {}…", file_name(p));
    }
    let size = bytes(o.size);
    let unit = if o.info.kind == Kind::Table { "row" } else { "line" };
    let mut out = o.info.format.clone();
    if has_lines(o) {
        let total = count(o.info.total, unit);
        out += &if o.shown == o.info.total { format!("  ·  {total}") } else { format!("  ·  {} of {total}", thousands(o.shown)) };
    }
    if o.info.kind == Kind::Table {
        out += &format!("  ·  {}", count(o.info.columns.len(), "column"));
    }
    if let Some(pdf) = &o.pdf {
        out += &format!("  ·  {}", count(pdf.count, "page"));
    }
    if let Some([w, h]) = o.image.as_ref().and_then(|i| i.size()) {
        out += &format!("  ·  {w} × {h}");
    }
    out += &format!("  ·  {size}");
    if s.arranging {
        out += "  ·  Working…";
    }
    out
}

fn notice(message: &str, k: &Kit) -> El {
    row().key("notice").w_full().px(12.0).py(8.0).fill(k.c.surface_raised).child(
        text(message).font(k.ty.text_small).color(k.c.text_base).wrap().role("status"),
    )
}

fn message(what: &str, k: &Kit) -> El {
    col().w_full().grow(1.0).center().child(text(what).font(k.ty.body).color(k.c.text_muted))
}

fn welcome(s: &State, k: &Kit) -> El {
    let (title, hint) = match &s.loading {
        Some(p) => (format!("Opening {}…", file_name(p)), ""),
        None if s.dropping => ("Drop to open".into(), ""),
        None => ("Drop a file here".into(), "CSV, text, images and any other file"),
    };
    let mut c = col().key("welcome").w_full().grow(1.0).center().gap(12.0)
        .child(text(title).font(type_::TITLE).color(k.c.text_base))
        .child(text(hint).font(k.ty.body).color(k.c.text_muted));
    if s.loading.is_none() {
        c = c.child(Button::new("Open a file").on_press(|s: &mut State, tx: &mut rune::Tx| s.choose(tx)).build(k).key("open"));
    }
    c
}

/// Columns as wide as what the first rows hold.
pub fn table_state(o: &Open) -> TableState {
    let mut t = TableState::new();
    let rows: Vec<_> = (0..o.shown.min(60)).filter_map(|i| o.row(i)).collect();
    for (c, column) in o.info.columns.iter().enumerate() {
        let widest = rows.iter().filter_map(|r| r.cells.get(c)).map(|v| v.lines().next().unwrap_or("").chars().count()).max();
        let chars = widest.unwrap_or(0).max(column.name.chars().count() + 3);
        t.set_column_width(c.to_string(), (chars as f32 * 7.8 + 26.0).clamp(64.0, 360.0));
    }
    t
}

fn table(s: &State, o: &Open, k: &Kit) -> El {
    let digits = thousands(o.info.total).len().max(2) as f32;
    let mut t = Table::new(
        |s: &State| &s.table,
        |s: &mut State| &mut s.table,
        |s: &State| s.open.as_ref().map_or(0, |o| o.shown),
        |_: &State, i| Cow::Owned(i.to_string()),
    )
    .name("Rows")
    .version(o.version)
    .column(TableColumn::new("#", "#").width(digits * 7.4 + 24.0).align(Align::End).resizable(false));
    for (i, c) in o.info.columns.iter().enumerate() {
        let align = if c.numeric { Align::End } else { Align::Start };
        t = t.column(TableColumn::new(i.to_string(), &c.name).width(140.0).min(48.0).max(1200.0).align(align).sortable());
    }
    let numeric: Vec<bool> = o.info.columns.iter().map(|c| c.numeric).collect();
    let grid = t
        .cell(move |s: &State, i, col| {
            let Some(o) = &s.open else { return Cell::text("") };
            let Some(r) = o.row(i) else { return Cell::text("") };
            let Ok(c) = col.parse::<usize>() else { return Cell::text(thousands(r.source as usize + 1)).muted() };
            let value = one_line(r.cells.get(c).map_or("", String::as_str));
            if numeric.get(c) == Some(&true) { Cell::text(value).mono() } else { Cell::text(value) }
        })
        .on_sort(|s: &mut State, col, dir, _| {
            if let Ok(c) = col.parse() {
                s.sort_by(c, dir);
            }
        })
        .on_select(|s: &mut State, id, _| s.picked = id.parse().ok())
        .scroll_wide(true)
        .virtual_columns(true)
        .zebra(true)
        .build(s, k)
        .grow(1.0)
        .min_h(0.0)
        .min_w(0.0);
    let mut body = row().key("body").w_full().grow(1.0).min_h(0.0).child(
        col().key("grid").grow(1.0).h_full().min_w(0.0).min_h(0.0).fill(k.c.bg_base).clip_rounded(0.0).child(grid),
    );
    if let Some(r) = s.picked.and_then(|i| o.row(i)) {
        body = body.child(record(o, &r, k));
    }
    body
}

/// Every field of the picked row, in full.
fn record(o: &Open, r: &crate::core::Row, k: &Kit) -> El {
    let mut list = col().key(format!("record-{}", r.source)).w_full().padding(14.0).gap(12.0)
        .child(text(format!("Row {}", thousands(r.source as usize + 1))).font(k.ty.body_medium).color(k.c.text_base));
    for (c, short) in r.cells.iter().enumerate().take(200) {
        let name = o.info.columns.get(c).map_or("", |c| c.name.as_str());
        // The listing cuts long cells, so those are read again whole.
        let full = if short.len() >= 590 { o.doc.cell(r.source, c) } else { short.clone() };
        let value = if full.is_empty() { text("Empty").color(k.c.text_faint) } else { text(full).color(k.c.text_base).selectable(true) };
        list = list.child(
            col().key(format!("f{c}")).w_full().gap(2.0)
                .child(text(name).font(k.ty.text_xsmall).color(k.c.text_muted))
                .child(value.font(k.ty.text_small).wrap_anywhere().w_full()),
        );
    }
    col().key("record").w(300.0).h_full().min_h(0.0).fill(k.c.page).scroll(ScrollSpec::default()).child(list)
}

fn lines(o: &Open, k: &Kit) -> El {
    if o.shown == 0 {
        return message(if o.info.total == 0 { "This file is empty." } else { "No lines match." }, k);
    }
    let gutter = thousands(o.info.total).len().max(2) as f32 * 7.4 + 20.0;
    let hex = o.info.format == "Binary";
    let (mono, ink, faint) = (k.ty.mono, k.c.text_base, k.c.text_faint);
    col().key("lines").w_full().grow(1.0).min_h(0.0).fill(k.c.bg_base).scroll(ScrollSpec::default()).child(
        col().key("rows").w_full().py(8.0).selection_group(true)
            .virtual_rows(
                o.shown,
                LINE,
                |_: &State, i| Cow::Owned(i.to_string()),
                move |s: &State, i| {
                    let r = s.open.as_ref().and_then(|o| o.row(i));
                    let (n, line) = r.map_or((0, String::new()), |r| (r.source + 1, r.cells.into_iter().next().unwrap_or_default()));
                    let mut out = row().w_full().px(8.0).gap(12.0);
                    if !hex {
                        out = out.child(text(thousands(n as usize)).font(mono).color(faint).align(Align::End).w(gutter));
                    }
                    out.child(text(line).font(mono).color(ink).selectable(true).wrap_anywhere().grow(1.0).min_w(0.0))
                },
            )
            .virtual_rows_version(o.version),
    )
}

fn picture(o: &Open, k: &Kit) -> El {
    let Some(image) = &o.image else { return message("This picture can't be shown.", k) };
    if let Some(e) = image.error() {
        return message(&format!("This picture can't be shown: {e}"), k);
    }
    // Small pictures keep their size, large ones shrink to fit.
    let [w, h] = image.size().unwrap_or([1, 1]).map(|v| v as f32);
    col().key("picture").w_full().grow(1.0).min_h(0.0).padding(16.0).center().child(
        el().key("pixels").w_full().h_full().max_w(w).max_h(h).pixels_fit(image.pixels(), SurfaceFit::Fit),
    )
}

fn markdown(o: &Open, k: &Kit) -> El {
    let src = o.markdown.as_deref().unwrap_or_default();
    col().key("markdown").w_full().grow(1.0).min_h(0.0).fill(k.c.bg_base).scroll(ScrollSpec::default()).child(
        col().w_full().items_center().px(24.0).py(28.0).child(
            col().w_full().max_w(720.0).selection_group(true).child(Markdown::new(src).scroll_wide(true).build(k)),
        ),
    )
}

fn pages(o: &Open, k: &Kit) -> El {
    let Some(pdf) = &o.pdf else { return message("This PDF can't be shown.", k) };
    let (paper, edge) = (rune::Color::WHITE, k.c.border_base);
    col().key("pages").w_full().grow(1.0).min_h(0.0).fill(k.c.bg_deep).scroll(ScrollSpec::default()).child(
        col().key("rows").w_full().py(8.0).virtual_rows(
            pdf.count,
            1100.0,
            |_: &State, i| Cow::Owned(i.to_string()),
            move |s: &State, i| {
                let page = s.open.as_ref().and_then(|o| o.pdf.as_ref()).and_then(|p| p.page(i));
                let (w, h) = page.as_ref().map_or((816.0, 1056.0), |p| {
                    let (w, h) = p.size();
                    (816.0, 816.0 * h as f32 / w as f32)
                });
                let sheet = el().key("page").label(format!("Page {}", i + 1)).role("img").size(w, h).fill(paper).border(1.0, edge);
                let sheet = if let Some(p) = &page { sheet.pixels(p) } else { sheet };
                row().w_full().justify_center().py(8.0).child(sheet)
            },
        ),
    )
}

/// Line breaks would hide the rest of a cell, so a row shows them as a mark.
fn one_line(v: &str) -> String {
    if v.contains(['\n', '\r']) { v.replace("\r\n", " ⏎ ").replace(['\n', '\r'], " ⏎ ") } else { v.to_owned() }
}

fn count(n: usize, what: &str) -> String {
    format!("{} {what}{}", thousands(n), if n == 1 { "" } else { "s" })
}

pub fn thousands(n: usize) -> String {
    let d = n.to_string();
    let mut out = String::with_capacity(d.len() + d.len() / 3);
    for (i, ch) in d.chars().enumerate() {
        if i > 0 && (d.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn bytes(n: usize) -> String {
    match n {
        0..1_000 => count(n, "byte"),
        1_000..1_000_000 => format!("{:.1} KB", n as f64 / 1e3),
        1_000_000..1_000_000_000 => format!("{:.1} MB", n as f64 / 1e6),
        _ => format!("{:.2} GB", n as f64 / 1e9),
    }
}
