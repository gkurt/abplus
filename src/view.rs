//! What the window looks like.

use std::borrow::Cow;
use std::path::Path;

use rune::tok::type_;
use rune::{Align, Cx, DragPayload, El, Icon, ScrollSpec, SurfaceFit, Tx, col, el, row, text};
use rune_kit::{
    Button, Cell, Dock, DockDropTarget, DockLayout, DockZoneConfig, IconButton, Kit, Markdown, SegmentedControl, SplitPane, Table,
    TableColumn, TableState, TextInput, Tree, TreeItem,
    shell::{SIDEBAR, resolve_drop_target},
};

use crate::core::Kind;
use crate::files::Entry;
use crate::load::file_name;
use crate::pane::{Open, Pane, PaneId};
use crate::settings::Theme;
use crate::{Dragged, State, preferences};

const LINE: f32 = 18.0;
/// The height of the strip at the top of each panel.
pub const BAR: f32 = 52.0;

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let k = Kit::neutral(match s.settings.theme {
        Theme::System => cx.system_dark(),
        Theme::Light => false,
        Theme::Dark => true,
    });
    let (width, height) = cx.window_size();
    let inset = cx.titlebar_inset();
    let panel = if s.settings.panel { s.settings.panel_width.min(width * 0.6) } else { 0.0 };
    let main = if s.settings_open {
        preferences::view(s, if s.settings.panel { 0.0 } else { inset }, &k)
    } else {
        panels(s, [panel, 0.0, width - panel, height], inset, &k)
    };
    let body = if s.settings.panel {
        SplitPane::horizontal(panel / width, side_panel(s, inset, &k), main)
            .key("split")
            .min_sizes(160.0, 300.0)
            .label("Side panel width")
            .on_change(move |s: &mut State, ratio| {
                s.settings.panel_width = (ratio * width).clamp(160.0, 600.0);
                s.save_settings();
            })
            .build(&k)
    } else {
        main
    };
    col().key("root").w_full().h_full().fill(k.c.page).child(body.w_full().h_full())
}

/// The open files side by side. `area` is where they go in the window.
fn panels(s: &State, area: [f32; 4], inset: f32, k: &Kit) -> El {
    let rects = s.layout.leaf_rects(area);
    let find = |p: DropPoint| resolve_drop_target(&p.0, p.1, p.2, DockZoneConfig::default());
    let dock = Dock::new(&s.layout, |id| {
        let rect = rects.iter().find(|(i, _)| *i == id).map_or(area, |r| r.1);
        match s.pane(*id) {
            Some(p) => panel(s, p, rect, area, inset, k),
            None => el(),
        }
    })
    .key("panels")
    .pane_key(|id| format!("panel-{id}"))
    .empty(welcome(s, k))
    .min_pane_size(180.0)
    .hovered(s.hover.as_ref())
    .on_ratio_change(|s: &mut State, path, ratio| {
        s.layout.set_ratio(path.branches(), ratio);
    })
    .on_hover(|s: &mut State, target, _| s.hover = target)
    .on_drop(|s: &mut State, file: &Dragged, target, _| s.drop_at(&file.0, target))
    .build(k);
    // Files dragged in from another app follow the same zones.
    el().key("drop").w_full().h_full().child(dock)
        .on_drop_move(move |s: &mut State, at, _| {
            let target = find(DropPoint(s.layout.clone(), [0.0, 0.0, at.w, at.h], [at.x, at.y]));
            s.hover = target;
        })
        .on_drop_hover(|s: &mut State, over, _| {
            if !over {
                s.hover = None;
            }
        })
        .on_drop_files(move |s: &mut State, files, tx| {
            let target = tx.drop_point().and_then(|at| find(DropPoint(s.layout.clone(), [0.0, 0.0, at.w, at.h], [at.x, at.y])));
            if let Some(f) = files.first() {
                s.drop_at(f, target.unwrap_or(DockDropTarget::Empty));
            }
        })
}

struct DropPoint(DockLayout<PaneId>, [f32; 4], [f32; 2]);

fn panel(s: &State, p: &Pane, rect: [f32; 4], area: [f32; 4], inset: f32, k: &Kit) -> El {
    let id = p.id;
    let top = rect[1] < 1.0;
    let corner = top && rect[0] < 1.0;
    let mut out = col().w_full().h_full().fill(k.c.page).child(toolbar(s, p, rect, area, if corner { inset } else { 0.0 }, k));
    if let Some(e) = &p.error {
        out = out.child(notice(e, k));
    } else if let Some(o) = p.open.as_ref().filter(|o| !o.info.note.is_empty()) {
        out = out.child(notice(&o.info.note, k));
    }
    let body = match &p.open {
        None if p.loading.is_some() => message("Opening…", k),
        None => message("Pick a file in the side panel, or drop one here.", k),
        Some(o) => match o.info.kind {
            Kind::Table if o.info.columns.is_empty() => message("This file is empty.", k),
            Kind::Table => table(s, p, o, k),
            Kind::Image => picture(o, k),
            Kind::Pdf => pages(id, o, k),
            Kind::Markdown if o.markdown.is_some() && p.filter.text.is_empty() => markdown(o, k),
            _ => lines(id, o, k),
        },
    };
    out.child(body).on_press_within(move |s: &mut State, tx: &mut Tx| s.use_pane(id, tx))
}

/// `inset` is the room that the window's own buttons take at the start.
fn toolbar(s: &State, p: &Pane, rect: [f32; 4], area: [f32; 4], inset: f32, k: &Kit) -> El {
    let (id, width) = (p.id, rect[2]);
    let top = rect[1] < 1.0;
    let several = s.panes.len() > 1;
    let mut bar = row().key("toolbar").w_full().h(BAR).pr(12.0).pl(inset + 12.0).gap(10.0).center_y();
    if top {
        bar = bar.window_drag();
    }
    if top && rect[0] < 1.0 && !s.settings.panel {
        bar = bar.child(panel_button(k));
    }
    let name = p.path().map_or("Empty".into(), |p| file_name(p));
    // The panel in use is the one with the strong name.
    let ink = if several && s.focus != id { k.c.text_muted } else { k.c.text_base };
    // The window draws over its own title bar, so the file's name goes here.
    bar = bar.child(
        col().key("title").grow(1.0).min_w(90.0).gap(1.0)
            .child(text(name).key("name").font(k.ty.text_small_medium).color(ink).w_full().truncate_middle())
            .child(text(summary(p)).key("summary").font(k.ty.text_xsmall).color(k.c.text_muted).w_full().truncate()),
    );
    if let Some(o) = &p.open {
        if o.info.sheets.len() > 1 {
            bar = bar.child(
                col().key("sheets").max_w(width * 0.4).min_w(0.0).child(
                    SegmentedControl::new(&o.info.sheets, Some(o.info.sheet)).label("Sheets").fit().scrolls(true)
                        .on_pick(move |s: &mut State, i, _| {
                            if let Some(path) = s.pane(id).and_then(|p| p.open.as_ref()).map(|o| o.path.clone()) {
                                s.load_sheet(id, &path, i);
                            }
                        })
                        .build(k),
                ),
            );
        }
        if has_lines(o) && width > 340.0 {
            bar = bar.child(
                TextInput::new(&p.filter)
                    .placeholder(if o.info.kind == Kind::Table { "Filter rows" } else { "Filter lines" })
                    .width(Some(if width < 760.0 { 110.0 } else { 220.0 }))
                    .on_edit_opt(move |s: &mut State| s.pane_mut(id).map(|p| &mut p.filter))
                    .build(k)
                    .key(format!("filter-{id}")),
            );
        }
        if (o.info.format.starts_with("CSV") || o.info.format == "TSV") && width > 460.0 {
            bar = bar.child(
                Button::new("Header row").pressed(o.info.header).on_press(move |s: &mut State| s.toggle_header(id)).build(k).key("header-row"),
            );
        }
    }
    if top && rect[0] + rect[2] > area[0] + area[2] - 1.0 {
        bar = bar.child(Button::new("Open").on_press(|s: &mut State, tx: &mut Tx| s.choose(tx)).build(k).key("open"));
    }
    if several {
        bar = bar.child(
            IconButton::new(k.glyph.close).help("Close panel").on_press(move |s: &mut State, tx: &mut Tx| s.close_pane(id, tx)).build(k).key(format!("close-{id}")),
        );
    }
    bar
}

pub fn panel_button(k: &Kit) -> El {
    IconButton::new(&SIDEBAR).help("Show or hide files").on_press(|s: &mut State| s.toggle_panel()).build(k).key("panel-toggle")
}

/// The folder tree. Clicking a file opens it, and dragging one onto the panels splits them.
fn side_panel(s: &State, inset: f32, k: &Kit) -> El {
    let head = row().key("side-head").w_full().h(BAR).pl(inset + 8.0).pr(8.0).center_y().justify_end().window_drag().child(panel_button(k));
    let mut place = row().key("place").w_full().px(8.0).pb(6.0).gap(4.0).center_y().child(
        text(file_name(&s.files.root)).key("root-name").font(k.ty.text_small_medium).color(k.c.text_base).grow(1.0).min_w(0.0).truncate_middle(),
    );
    if let Some(up) = s.files.root.parent().map(ToOwned::to_owned) {
        place = place.child(IconButton::new(k.glyph.chevron_up).help("Enclosing folder").on_press(move |s: &mut State| s.set_root(up.clone())).build(k).key("up"));
    }
    place = place.child(Button::new("Folder…").on_press(|s: &mut State, tx: &mut Tx| s.choose_folder(tx)).build(k).key("folder"));
    let tree = Tree::new(|s: &State| &s.files.tree, |s: &mut State| &mut s.files.tree, |e: &Entry| e.name.as_str())
        .name("Files")
        .row(|e, r| {
            let icon = match (e.dir, r.expanded) {
                (false, _) => &FILE,
                (true, Some(true)) => &rune_kit::glyphs::FOLDER_OPEN,
                _ => &rune_kit::glyphs::FOLDER,
            };
            TreeItem::new(e.name.clone()).icon(icon)
        })
        .row_el(|_, e, _, el| if e.dir { el } else { el.drag_preview_label(e.name.clone()) })
        .open_on_click(true)
        .on_open(|s: &mut State, id, _| s.load(Path::new(id)))
        .on_toggle(|s: &mut State, id, open, _| {
            if open {
                s.list(id.into());
            }
        })
        .on_drag_payload(|s: &State, id| {
            let e = s.files.tree.get(id).filter(|e| !e.dir)?;
            Some(DragPayload::new(Dragged(e.path.clone())))
        })
        .scroll_bar(true)
        .build(s, k)
        .grow(1.0)
        .min_h(0.0);
    let mut out = col().key("side").w_full().h_full().min_w(0.0).fill(k.c.bg_base).child(head).child(place);
    if let Some(e) = &s.files.error {
        out = out.child(notice(e, k));
    }
    out.child(col().key("tree").w_full().grow(1.0).min_h(0.0).px(4.0).child(tree)).child(
        row().key("side-foot").w_full().padding(8.0).child(
            Button::new("Settings").pressed(s.settings_open).on_press(|s: &mut State| s.toggle_settings()).build(k).key("settings"),
        ),
    )
}

static FILE: Icon = Icon {
    name: "ab-file",
    view: 16.0,
    body: r#"<path d="M4 2.5H9.5L12.5 5.5V13.5H4V2.5Z" stroke="currentColor" fill="none"/><path d="M9.5 2.5V5.5H12.5" stroke="currentColor" fill="none"/>"#,
};

fn open(s: &State, id: PaneId) -> Option<&Open> {
    s.pane(id)?.open.as_ref()
}

/// Pictures and PDFs have no rows to count or filter.
fn has_lines(o: &Open) -> bool {
    !matches!(o.info.kind, Kind::Image | Kind::Pdf)
}

fn summary(p: &Pane) -> String {
    if p.loading.is_some() {
        return "Opening…".into();
    }
    let Some(o) = &p.open else { return String::new() };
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
    if p.arranging {
        out += "  ·  Working…";
    }
    out
}

pub fn notice(message: &str, k: &Kit) -> El {
    row().key("notice").w_full().px(12.0).py(8.0).fill(k.c.surface_raised).child(
        text(message).font(k.ty.text_small).color(k.c.text_base).wrap().role("status"),
    )
}

fn message(what: &str, k: &Kit) -> El {
    col().w_full().grow(1.0).center().child(text(what).font(k.ty.body).color(k.c.text_muted))
}

fn welcome(s: &State, k: &Kit) -> El {
    let title = if s.hover.is_some() { "Drop to open" } else { "Drop a file here" };
    // With the side panel hidden, this is where to bring it back.
    let bar = row().key("toolbar").w_full().h(BAR).window_drag();
    let mut c = col().key("welcome").w_full().grow(1.0).center().gap(12.0)
        .child(text(title).font(type_::TITLE).color(k.c.text_base))
        .child(text("CSV, text, images and any other file").font(k.ty.body).color(k.c.text_muted))
        .child(Button::new("Open a file").on_press(|s: &mut State, tx: &mut Tx| s.choose(tx)).build(k).key("open"));
    if !s.settings.panel {
        c = c.child(Button::new("Show files").on_press(|s: &mut State| s.toggle_panel()).build(k).key("panel-toggle"));
    }
    col().w_full().h_full().child(bar).child(c)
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

fn table(s: &State, p: &Pane, o: &Open, k: &Kit) -> El {
    let id = p.id;
    let digits = thousands(o.info.total).len().max(2) as f32;
    let mut t = Table::new_opt(
        move |s: &State| s.pane(id).map(|p| &p.table),
        move |s: &mut State| s.pane_mut(id).map(|p| &mut p.table),
        move |s: &State| open(s, id).map_or(0, |o| o.shown),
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
            let Some(o) = open(s, id) else { return Cell::text("") };
            let Some(r) = o.row(i) else { return Cell::text("") };
            let Ok(c) = col.parse::<usize>() else { return Cell::text(thousands(r.source as usize + 1)).muted() };
            let value = one_line(r.cells.get(c).map_or("", String::as_str));
            if numeric.get(c) == Some(&true) { Cell::text(value).mono() } else { Cell::text(value) }
        })
        .on_sort(move |s: &mut State, col, dir, _| {
            if let Ok(c) = col.parse() {
                s.sort_by(id, c, dir);
            }
        })
        .on_select(move |s: &mut State, row, _| {
            if let Some(p) = s.pane_mut(id) {
                p.picked = row.parse().ok();
            }
        })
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
    if let Some(r) = p.picked.and_then(|i| o.row(i)) {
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

fn lines(id: PaneId, o: &Open, k: &Kit) -> El {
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
                    let r = open(s, id).and_then(|o| o.row(i));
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

fn pages(id: PaneId, o: &Open, k: &Kit) -> El {
    let Some(pdf) = &o.pdf else { return message("This PDF can't be shown.", k) };
    let (paper, edge) = (rune::Color::WHITE, k.c.border_base);
    col().key("pages").w_full().grow(1.0).min_h(0.0).fill(k.c.bg_deep).scroll(ScrollSpec::default()).child(
        col().key("rows").w_full().py(8.0).virtual_rows(
            pdf.count,
            1100.0,
            |_: &State, i| Cow::Owned(i.to_string()),
            move |s: &State, i| {
                let page = open(s, id).and_then(|o| o.pdf.as_ref()).and_then(|p| p.page(i));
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
