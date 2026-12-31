//! What the window looks like.

use std::borrow::Cow;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use rune::{Align, Cx, El, HelpLook, Icon, Key, KeyEvent, PointerEvent, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::{
    Button, ButtonVariant, Callout, CalloutVariant, Cell, ControlSize, Dock, DockDropTarget, DockZoneConfig, IconButton, IconButtonVariant, Kit,
    Markdown, Menu, MenuItem, Placement, SegmentedControl, SplitPane, Table, TableColumn, TableState, TextInput, root,
    shell::{SIDEBAR, resolve_drop_target},
};

use crate::code::LINE;
use crate::core::Kind;
use crate::crumbs::{self, Go};
use crate::fileops::From;
use crate::load::file_name;
use crate::pane::{Open, Pane, PaneId};
use crate::search::Part;
use crate::system::IS_MACOS;
use crate::viewer::Viewer;
use crate::window::{Tab, WinId};
use crate::{
    Dragged, State, archive, convert, details, edit, fileops, files, icons, keys, links, media, openin, palette, picker, preferences, repo, side,
    tabs, theme, update,
};

/// The height of the strip at the top of each panel.
pub const BAR: f32 = 42.0;

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let w = s.window_of(cx.window_key());
    crate::web::native::beneath(w, || window(s, cx))
}

/// The window, and whether a menu or a dialog is over its panels.
fn window(s: &State, cx: &mut Cx<State>) -> (El, bool) {
    let k = s.settings.shown(cx.system_dark()).kit();
    theme::show(&k);
    s.dark.set(k.dark);
    s.still.set(cx.system_reduced_motion());
    cx.foreground(k.c.text_base);
    // Drawn here instead of by macOS, which waits longer and can't be told to hurry.
    cx.help_look(help_look(&k));
    let w = s.window_of(cx.window_key());
    let (width, height) = cx.window_size();
    let ends = cx.chrome_insets();
    let inset = ends.leading;
    let mut layer = Vec::new();
    let solo = s.win(w).tab().and_then(Tab::solo).is_some();
    let full = cx.is_full_screen();
    let with_side = s.settings.panel && !solo;
    let side = if with_side { s.settings.panel_width.min(width * 0.6) } else { 0.0 };
    let bare = s.win(w).is_bare();
    // On the whole screen a file goes without the tabs.
    let alone = solo && s.win(w).full && full;
    let main = panels(s, w, [0.0, 0.0, width - side, height - if alone || bare { 0.0 } else { tabs::STRIP }], full, &k, &mut layer);
    let left = if with_side { 0.0 } else { inset };
    let main = if alone {
        main
    } else if bare {
        el().w_full().h_full().child(main).child(tabs::no_strip(s, w, with_side, left, &k, &mut layer))
    } else {
        tabs::with_strip(tabs::strip(s, w, width - side, with_side, [left, ends.trailing], &k, &mut layer), main)
    };
    let body = if with_side {
        SplitPane::horizontal(side / width, side::view(s, w, inset, &k, &mut layer), main)
            .key("split")
            .min_sizes(200.0, 300.0)
            .label("Side panel width")
            .on_change(move |s: &mut State, ratio| {
                s.settings.panel_width = (ratio * width).clamp(200.0, 600.0);
                s.save_settings();
            })
            .build(&k)
    } else {
        main
    };
    layer.extend(palette::view(s, w, &k));
    convert::dialog::view(s, w, &k, &mut layer);
    fileops::view(s, w, &k, &mut layer);
    edit::view(s, w, &k, &mut layer);
    let update = (!alone).then(|| update::view::strip(s, w, &k)).flatten();
    let picker = picker::strip(s, w, &k);
    let page = col().key("root").w_full().h_full().fill(k.c.page).child(body.w_full().grow(1.0).min_h(0.0)).children(update).children(picker);
    let covered = !layer.is_empty();
    let all = root(page, layer).on_paste_content(move |s: &mut State, what, tx| {
        let id = s.focused(w);
        // Files go to the folder that is chosen in the tree, or that is in front.
        let in_tree = tx.focused() == Some("files");
        let folder = if in_tree { s.win(w).files.tree.cursor().map(std::path::PathBuf::from) } else { s.folder_in_front(w) };
        if let Some(path) = folder {
            let into = if path.is_dir() { path } else { path.parent().map_or(path.clone(), std::path::Path::to_owned) };
            return s.paste_files(w, &into, false, tx);
        }
        if let Some(b) = s.pane_mut(id).and_then(|p| p.open.as_mut()).and_then(|o| o.body.as_mut()) {
            b.paste(what.text());
        }
    });
    (all, covered)
}

fn help_look(k: &Kit) -> HelpLook {
    theme::help(k).font(k.ty.text_xsmall).radius(6.0).padding(8.0, 5.0).max_width(Some(360.0)).delay(0.15).skip_delay(0.6).fade(0.08, 0.05, 1.0)
}

/// The open files side by side. `area` is where they go in the window.
fn panels(s: &State, w: WinId, area: [f32; 4], full: bool, k: &Kit, layer: &mut Vec<El>) -> El {
    let Some(tab) = s.win(w).tab() else { return welcome(s, w, k) };
    let floating = RefCell::new(layer);
    let layout = tab.shown();
    let rects = layout.leaf_rects(area);
    let dock = Dock::new(&layout, |id| {
        let rect = rects.iter().find(|(i, _)| *i == id).map_or(area, |r| r.1);
        match s.pane(*id) {
            Some(p) => panel(s, w, p, rect[2], full, k, &mut floating.borrow_mut()),
            None => el(),
        }
    })
    .key("panels")
    .pane_key(|id| format!("panel-{id}"))
    .empty(welcome(s, w, k))
    .min_pane_size(180.0)
    .hovered(s.win(w).hover.as_ref())
    .on_ratio_change(move |s: &mut State, path, ratio| {
        if let Some(t) = s.win_mut(w).tab_mut() {
            t.layout.set_ratio(path.branches(), ratio);
        }
    })
    .on_hover(move |s: &mut State, target, _| s.win_mut(w).hover = target)
    .on_drop(move |s: &mut State, what: &Dragged, target, _| s.drop_at(w, what, target))
    .build(k);
    // Files dragged in from another app follow the same zones.
    el().key("drop")
        .w_full()
        .h_full()
        .child(dock)
        .on_drop_move(move |s: &mut State, at, _| s.win_mut(w).hover = target_at(s, w, at))
        .on_drop_hover(move |s: &mut State, over, _| {
            if !over {
                s.win_mut(w).hover = None;
            }
        })
        .on_drop_files(move |s: &mut State, files, tx| {
            if let Some(tab) = s.take_dragged_tab() {
                let at = tx.drop_point().and_then(|at| target_at(s, w, at)).unwrap_or(DockDropTarget::Empty);
                return s.drop_at(w, &Dragged::Tab(tab), at);
            }
            let target = tx.drop_point().and_then(|at| target_at(s, w, at)).unwrap_or(DockDropTarget::Empty);
            for (i, f) in files.iter().enumerate() {
                if i == 0 { s.drop_file(w, f, target.clone()) } else { s.open_kept(w, f) }
            }
        })
}

/// The panel and edge under a point on the panels.
fn target_at(s: &State, w: WinId, at: PointerEvent) -> Option<DockDropTarget<PaneId>> {
    resolve_drop_target(&s.win(w).tab()?.shown(), [0.0, 0.0, at.w, at.h], [at.x, at.y], DockZoneConfig::default())
}

fn panel(s: &State, w: WinId, p: &Pane, width: f32, full: bool, k: &Kit, layer: &mut Vec<El>) -> El {
    let id = p.id;
    let mut out = col().w_full().h_full().fill(k.c.page).child(toolbar(s, w, p, width, full, k, layer));
    let note = p.open.as_ref().map(|o| &o.info.note).filter(|n| !n.is_empty());
    let said = p.error.as_ref().map(|e| (Tone::Problem, e)).or(p.stale.as_ref().map(|e| (Tone::Warning, e))).or(note.map(|n| (Tone::Info, n)));
    if let Some((tone, what)) = said {
        let close = move |s: &mut State| {
            let Some(p) = s.pane_mut(id) else { return };
            match tone {
                Tone::Problem => p.error = None,
                Tone::Warning => p.stale = None,
                Tone::Info => _ = p.open.as_mut().map(|o| o.info.note.clear()),
            }
        };
        out = out.child(banner(tone, what, k).on_close(close).build(k).key("banner"));
    }
    let focused = s.win(w).tab().is_some_and(|t| t.focus == id);
    // The side panel says it otherwise.
    if !s.settings.panel && focused {
        out = out.children(fileops::doing(s, w, k));
    }
    let body = match &p.open {
        None if p.settings => preferences::view(s, w, id, p.page, k),
        None if p.loading.is_some() => message("Opening…", k),
        None => message(
            &format!("Open a file from the side panel, or drop one here. {} finds a file by name.", if IS_MACOS { "Cmd-P" } else { "Ctrl+P" }),
            k,
        ),
        Some(o) => match (&o.body, o.viewer) {
            (Some(b), _) => {
                b.over(p, k, layer);
                b.view(s, p, k)
            }
            (_, Viewer::Table) if o.info.columns.is_empty() => message("This file is empty.", k),
            (_, Viewer::Table) => table(s, p, o, k),
            (_, Viewer::Reader) if o.markdown.is_some() && p.filter.text.is_empty() => markdown(id, o, k),
            _ => lines(p, o, k),
        },
    };
    if let Some((ticket, y)) = p.scroll_to {
        // Only handlers can scroll, and this one runs as soon as it is drawn.
        out = out.child(el().key(format!("scroll-{ticket}")).size(0.0, 0.0).on_mount(move |s: &mut State, tx: &mut Tx| {
            let Some(p) = s.pane_mut(id) else { return };
            p.scroll_to = None;
            if let (Some(Viewer::Table), Some(row)) = (p.viewer(), p.picked) {
                return p.table.reveal(row.to_string(), tx);
            }
            let list = if p.viewer() == Some(Viewer::Edit) { format!("editor-{id}/scroll") } else { format!("lines-{id}") };
            tx.scroll_to_instant(list, 0.0, y);
        }));
    }
    let body = details::beside(s, p, body, width, k);
    // In full screen the file has the room.
    out.child(body).children(footer(p, k).filter(|_| !full)).on_press_within(move |s: &mut State, tx: &mut Tx| {
        // The side panel gives up the keys, so that the letters are for the file again.
        if tx.focus_within("side") {
            tx.blur();
        }
        s.use_pane(w, id);
    })
}

fn toolbar(s: &State, w: WinId, p: &Pane, width: f32, full: bool, k: &Kit, layer: &mut Vec<El>) -> El {
    let id = p.id;
    let tab = s.win(w).tab();
    let several = tab.is_some_and(|t| t.layout.pane_count() > 1);
    let focused = tab.is_some_and(|t| t.focus == id);
    let mut bar = row().key("toolbar").w_full().h(BAR).px(12.0).gap(10.0).center_y();
    // A Smart Folder names the tab. The breadcrumbs show where it searches.
    let name = match p.path().filter(|_| p.smart.is_some()) {
        Some(root) => crumbs::place_name(root),
        None => p.name().unwrap_or_else(|| "Empty".into()),
    };
    // The panel in use is the one with the strong name.
    let ink = if several && !focused { k.c.text_muted } else { k.c.text_base };
    // They stay when there is nowhere to go, so that the path doesn't move. A narrow panel has no room for that.
    let (back, ahead) = (
        p.above().map(str::to_owned).or_else(|| p.history.last().map(|h| crumbs::place_name(&h.0))),
        p.ahead.last().map(|h| crumbs::place_name(&h.0)),
    );
    let roomy = width >= 480.0 && !p.settings;
    if roomy || back.is_some() {
        bar = bar.child(side::back_button(back, k).shortcut(keys::BACK).on_press(move |s: &mut State| s.back(id)).build(k).key("back"));
    }
    if roomy || ahead.is_some() {
        let help = ahead.as_ref().map_or("Nothing to go forward to".to_owned(), |to| format!("Forward to {to}"));
        let button = IconButton::new(&FORWARD).variant(IconButtonVariant::Ghost).help(help).shortcut(keys::FORWARD).disabled(ahead.is_none());
        bar = bar.child(button.on_press(move |s: &mut State| s.forward(id)).build(k).key("forward").ml(-8.0));
    }
    bar = bar.child(
        col()
            .key("title")
            .grow(1.0)
            .min_w(90.0)
            .on_layout(move |s: &mut State, r| {
                if let Some(p) = s.pane_mut(id) {
                    p.title_width = r[2];
                }
            })
            .child(title(w, p, name, ink, k)),
    );
    bar = bar.children(media::documents(p, k));
    // In a narrow panel these get a row of their own.
    let narrow = width < 620.0;
    let mut tools = Vec::new();
    if let Some(o) = &p.open {
        if o.info.sheets.len() > 1 {
            tools.push(
                col().key("sheets").max_w(width * if narrow { 0.6 } else { 0.4 }).min_w(0.0).child(
                    SegmentedControl::new(&o.info.sheets, Some(o.info.sheet))
                        .label("Sheets")
                        .fit()
                        .scrolls(true)
                        .on_pick(move |s: &mut State, i, _| {
                            if let Some(path) = s.pane(id).and_then(|p| p.open.as_ref()).map(|o| o.path.clone()) {
                                s.load_as(id, &path, i, Some(Viewer::Table));
                            }
                        })
                        .build(k),
                ),
            );
        }
        if o.viewer == Viewer::Table && (o.info.format.starts_with("CSV") || o.info.format == "TSV") {
            tools
                .push(Button::new("Header row").pressed(o.info.header).on_press(move |s: &mut State| s.toggle_header(id)).build(k).key("header-row"));
        }
    }
    if let Some(b) = p.open.as_ref().and_then(|o| o.body.as_ref()) {
        tools.extend(b.tools(p, width, k));
    }
    let below = if narrow && !tools.is_empty() {
        Some(row().key("toolbar-below").w_full().px(12.0).pb(8.0).gap(10.0).center_y().children(tools))
    } else {
        bar = bar.children(tools);
        None
    };
    if let Some(o) = &p.open
        && o.choices.len() > 1
    {
        bar = bar.child(row().key("viewer").shrink_by(0.0).child(viewers(id, o, p.picking, k, layer)));
    }
    // The strip of tabs has these otherwise.
    if full && s.win(w).full && p.open.is_some() {
        bar = bar.children(actions(s, w, p, width, true, k, layer));
    }
    if several && tab.and_then(Tab::solo).is_none() {
        bar = bar.child(
            IconButton::new(k.glyph.close)
                .help("Close panel")
                .shortcut(keys::CLOSE_PANEL)
                .on_press(move |s: &mut State| s.close_pane(id))
                .build(k)
                .key(format!("close-{id}")),
        );
    }
    col().w_full().child(bar).children(below).children(find_bar(p, k))
}

/// The menu of the ways to show a file. The ones that every file has are under a line.
fn viewers(id: PaneId, o: &Open, open: bool, k: &Kit, layer: &mut Vec<El>) -> El {
    let look = side::Look::new(k);
    let art = |v: Viewer| match v.like() {
        Some(name) => look.art(icons::of(name)),
        None => icon(&edit::PENCIL, side::ICON).color(look.muted).a11y_hidden(),
    };
    let button = row()
        .key("viewer-button")
        .h(28.0)
        .px(8.0)
        .gap(6.0)
        .center_y()
        .radius(6.0)
        .hover_fill(k.c.hover)
        .label("Viewer")
        .child(art(o.viewer))
        .child(text(o.viewer.name()).font(k.ty.text_small_medium).color(k.c.text_base).nowrap())
        .child(icon(&icons::CHEVRON, 10.0).color(look.muted));
    let mut menu = Menu::new(format!("viewer-{id}"))
        .label("Viewer")
        .placement(Placement::BottomEnd)
        .min_width(190.0)
        .trigger(button)
        .open(open)
        .on_toggle(move |s: &mut State| s.picking(id, None))
        .on_close(move |s: &mut State| s.picking(id, Some(false)));
    let (own, any): (Vec<Viewer>, Vec<Viewer>) = o.choices.iter().partition(|v| !v.is_for_any(&o.choices));
    for (i, v) in own.iter().chain(&any).copied().enumerate() {
        if i == own.len() && i > 0 {
            menu = menu.separator();
        }
        menu = menu.item(MenuItem::new(v.name()).lead(art(v)).checked(v == o.viewer).on_select_tx(move |s: &mut State, tx: &mut Tx| {
            s.picking(id, Some(false));
            if tx.mods().alt { s.view_apart(id, v) } else { s.pick_viewer(id, v) }
        }));
    }
    menu.build(k, layer)
}

/// The field for finding, which shows from Cmd-F to Escape. It takes a row, because web and PDF pages cover what floats over them.
fn find_bar(p: &Pane, k: &Kit) -> Option<El> {
    let id = p.id;
    let hint = p.find_hint().filter(|_| p.is_finding())?;
    let input = TextInput::new(&p.filter)
        .placeholder(hint)
        .leading_icon(&rune_kit::glyphs::SEARCH)
        .leading_icon_size(14.0)
        .width(Some(280.0))
        .on_edit_opt(move |s: &mut State| s.pane_mut(id).map(|p| &mut p.filter))
        // The field keeps Return to itself, and viewers use it to go to the next match.
        .on_key_preview(move |s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            if ev.key == Key::Escape {
                s.stop_finding(id, tx);
                return true;
            }
            let body = s.pane_mut(id).and_then(|p| p.open.as_mut()).and_then(|o| o.body.as_mut());
            ev.key == Key::Enter && body.is_some_and(|b| b.on_key(ev, tx))
        })
        .build(k)
        .key(format!("filter-{id}"))
        .on_mount(move |_: &mut State, tx: &mut Tx| tx.focus(format!("filter-{id}"), true));
    let close = IconButton::new(k.glyph.close)
        .variant(IconButtonVariant::Ghost)
        .help("Close")
        .shortcut("esc")
        .on_press(move |s: &mut State, tx: &mut Tx| s.stop_finding(id, tx))
        .build(k)
        .key("find-close");
    // How many were found, for the viewers that say so first.
    let found =
        facts(p).filter(|_| !p.filter.text.is_empty() && !matches!(p.viewer(), Some(Viewer::Hex | Viewer::Bytes | Viewer::Web | Viewer::Font)));
    let found = found.and_then(|[left, _]| Some(left.first()?.split("  ·  ").next()?.to_owned()));
    let found = found.map(|f| text(f).key("found").font(k.ty.text_xsmall).color(k.c.text_muted).pr(6.0).shrink_by(0.0).role("status"));
    Some(row().key("find-bar").w_full().px(12.0).pb(8.0).gap(4.0).center_y().child(el().grow(1.0)).children(found).child(input).child(close))
}

/// The room that `actions` needs in the strip of tabs.
pub fn actions_width(s: &State, w: WinId, width: f32) -> f32 {
    let Some(o) = s.pane(s.focused(w)).and_then(|p| p.open.as_ref()) else { return 0.0 };
    let one = 32.0;
    let edit = if edit::is_editor(o.viewer) { 58.0 + one } else { one };
    edit + 2.0 * one + 52.0 + if width >= NARROW { one } else { 0.0 }
}

/// A strip of tabs narrower than this leaves some buttons out.
const NARROW: f32 = 560.0;

/// The buttons for the file in use. The ones that not every file has come first, so that the others stay in place.
pub fn actions(s: &State, w: WinId, p: &Pane, width: f32, full: bool, k: &Kit, layer: &mut Vec<El>) -> Vec<El> {
    let (id, mut out) = (p.id, Vec::new());
    let Some(o) = &p.open else { return out };
    let solo = s.win(w).tab().and_then(Tab::solo).is_some();
    let button = |i: &'static Icon, help: &str, keys: &str| IconButton::new(i).variant(IconButtonVariant::Ghost).help(help).shortcut(keys);
    let editing = edit::is_editor(o.viewer);
    if editing {
        out.push(
            Button::new("Save")
                .variant(ButtonVariant::Submit)
                .help("Save")
                .shortcut(keys::SAVE)
                .disabled(p.saving || !p.unsaved())
                .on_press(move |s: &mut State| s.save(id))
                .build(k)
                .key("save"),
        );
    }
    if p.other().is_some() {
        out.push(
            button(&edit::PENCIL, if editing { "Stop editing" } else { "Edit" }, keys::EDIT)
                .pressed(editing)
                .on_press(move |s: &mut State| s.toggle_edit(id))
                .build(k)
                .key("edit"),
        );
    }
    if width >= NARROW && !matches!(o.viewer, Viewer::Repo | Viewer::Folder | Viewer::Compare | Viewer::Search) {
        out.push(
            button(&CONVERT, "Convert", keys::CONVERT).on_press(move |s: &mut State, tx: &mut Tx| s.convert_open(w, tx)).build(k).key("convert"),
        );
    }
    if o.viewer != Viewer::Compare {
        out.extend(openin::button(s, w, id, k, layer));
    }
    if !full {
        out.push(
            button(if solo { &RESTORE } else { &MAXIMIZE }, if solo { "Restore" } else { "Maximize" }, keys::MAXIMIZE_LETTER)
                .on_press(move |s: &mut State| s.toggle_solo(w, id))
                .build(k)
                .key("maximize"),
        );
    }
    out.push(
        button(if full { &LEAVE_FULL } else { &FULL }, if full { "Exit full screen" } else { "Full screen" }, keys::FULL_SCREEN_LETTER)
            .on_press(move |s: &mut State, tx: &mut Tx| s.toggle_full(w, id, full, tx))
            .build(k)
            .key("full-screen"),
    );
    out
}

/// The name of what a panel shows, after the folders that it is in.
fn title(w: WinId, p: &Pane, name: String, ink: rune::Color, k: &Kit) -> El {
    let font = k.ty.text_small_medium;
    if let Some(above) = p.above() {
        let (id, look) = (p.id, side::Look::new(k));
        let up: Go = Rc::new(move |s, _, _, _| s.back(id));
        let first = crumbs::crumb(above, Default::default(), false, k.ty.text_small, look, up, Default::default()).key("above");
        let last = text(p.page.name()).key("name").font(font).color(ink).min_w(0.0).truncate().pl(crumbs::PAD);
        return row().key("path").w_full().min_w(0.0).center_y().child(first).child(crumbs::arrow(look)).child(last);
    }
    let last = text(name.clone()).key("name").font(font).color(ink).min_w(0.0).truncate_middle();
    let Some(path) = p.path().filter(|x| p.with.is_none() && archive::origin(x).is_none()) else { return last.w_full() };
    let id = p.id;
    let go: Go = Rc::new(move |s, dir, first, tx| {
        if tx.mods().alt || tx.mods().cmd {
            return s.open_kept(w, dir);
        }
        s.enter(w, id, dir);
        if let Some(p) = s.pane_mut(id) {
            p.shown_from = Some(first.to_owned());
        }
    });
    let room = p.title_width - crumbs::wide(&name, font) - 8.0;
    let before = crumbs::before(&crumbs::steps(path), room, k.ty.text_small, side::Look::new(k), &go, None, p.shown_from.as_deref());
    let last = row().key(crumbs::key(path)).min_w(0.0).shrink().h(crumbs::HEIGHT).center_y().pl(crumbs::PAD).child(last);
    row().key("path").w_full().min_w(0.0).center_y().children(before).child(last)
}

static FORWARD: Icon = Icon {
    name: "ab-forward",
    view: 16.0,
    body: r#"<path d="M3 8H12.5M8.5 3.75L12.75 8L8.5 12.25" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
static CONVERT: Icon = Icon {
    name: "ab-convert",
    view: 16.0,
    body: r#"<path d="M2.5 6.5V6A2 2 0 0 1 4.5 4H13M10.5 1.5L13 4L10.5 6.5M13.5 9.5V10A2 2 0 0 1 11.5 12H3M5.5 9.5L3 12L5.5 14.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
static MAXIMIZE: Icon = Icon {
    name: "ab-maximize",
    view: 16.0,
    body: r#"<rect x="2.5" y="3.5" width="11" height="9" rx="1.5" stroke="currentColor" fill="none"/><path d="M2.5 6H13.5" stroke="currentColor" fill="none"/>"#,
};
static RESTORE: Icon = Icon {
    name: "ab-restore",
    view: 16.0,
    body: r#"<rect x="2.5" y="5.5" width="8" height="7" rx="1.5" stroke="currentColor" fill="none"/><path d="M5.5 3.5H12A1.5 1.5 0 0 1 13.5 5V10" stroke="currentColor" fill="none"/>"#,
};
static FULL: Icon = Icon {
    name: "ab-full",
    view: 16.0,
    body: r#"<path d="M9.5 2.5H13.5V6.5M13.5 2.5L9.5 6.5M6.5 13.5H2.5V9.5M2.5 13.5L6.5 9.5" stroke="currentColor" fill="none"/>"#,
};
static LEAVE_FULL: Icon = Icon {
    name: "ab-leave-full",
    view: 16.0,
    body: r#"<path d="M9.5 2.5V6.5H13.5M9.5 6.5L13.5 2.5M6.5 13.5V9.5H2.5M6.5 9.5L2.5 13.5" stroke="currentColor" fill="none"/>"#,
};

pub fn panel_button(w: WinId, k: &Kit) -> El {
    IconButton::new(&SIDEBAR)
        .help("Show or hide the side panel")
        .shortcut(keys::SIDE)
        .on_press(move |s: &mut State| s.toggle_panel(w))
        .build(k)
        .key("panel-toggle")
}

pub fn theme_button(s: &State, k: &Kit) -> El {
    IconButton::new(if k.dark { &SUN } else { &MOON })
        .help(format!("{} theme", s.settings.other_theme(k.dark).name()))
        .shortcut(keys::THEME)
        .on_press(|s: &mut State| s.toggle_theme())
        .build(k)
        .key("theme-toggle")
}

static SUN: Icon = Icon {
    name: "ab-sun",
    view: 16.0,
    body: r#"<circle cx="8" cy="8" r="2.75" stroke="currentColor" fill="none"/><path d="M8 1.5V3M8 13V14.5M1.5 8H3M13 8H14.5M3.4 3.4L4.46 4.46M11.54 11.54L12.6 12.6M3.4 12.6L4.46 11.54M11.54 4.46L12.6 3.4" stroke="currentColor" stroke-linecap="round" fill="none"/>"#,
};
static MOON: Icon = Icon {
    name: "ab-moon",
    view: 16.0,
    body: r#"<path d="M13.5 9.6A5.75 5.75 0 0 1 6.4 2.5A5.75 5.75 0 1 0 13.5 9.6Z" stroke="currentColor" stroke-linejoin="round" fill="none"/>"#,
};

fn open(s: &State, id: PaneId) -> Option<&Open> {
    s.pane(id)?.open.as_ref()
}

/// Pictures and PDFs have no rows to count or filter.
fn has_lines(o: &Open) -> bool {
    o.body.is_none() && !matches!(o.viewer, Viewer::Picture | Viewer::Pages)
}

/// The facts about a file: on the left what is in it, and on the right the file itself.
fn footer(p: &Pane, k: &Kit) -> Option<El> {
    let [left, right] = facts(p)?;
    let part = |key: &str, all: Vec<String>| text(all.join("  ·  ")).key(key).font(k.ty.text_xsmall).color(k.c.text_muted);
    let bar = row().key("footer").w_full().h(26.0).shrink_by(0.0).px(12.0).gap(16.0).center_y();
    let bar = bar.child(part("facts", left).grow(1.0).min_w(0.0).truncate()).child(part("file-facts", right).shrink_by(0.0));
    Some(col().key("foot").w_full().shrink_by(0.0).child(el().w_full().h(1.0).fill(k.c.border_muted)).child(bar))
}

pub fn facts(p: &Pane) -> Option<[Vec<String>; 2]> {
    let o = p.open.as_ref()?;
    let (mut left, mut right) = (Vec::new(), Vec::new());
    left.extend(p.loading.is_some().then(|| "Opening…".into()));
    left.extend(o.body.as_ref().map(|b| b.summary()).filter(|m| !m.is_empty()));
    if matches!(o.viewer, Viewer::Compare | Viewer::Repo) {
        left.push(o.info.format.clone());
        return Some([left, right]);
    }
    if matches!(o.viewer, Viewer::Folder | Viewer::Search) {
        return Some([left, right]);
    }
    if has_lines(o) {
        let total = count(o.info.total, if o.info.kind == Kind::Table { "row" } else { "line" });
        left.push(if o.shown == o.info.total { total } else { format!("{} of {total}", thousands(o.shown)) });
    }
    if o.info.kind == Kind::Table {
        left.push(count(o.info.columns.len(), "column"));
    }
    if let Some([w, h]) = o.image.as_ref().and_then(|i| i.size()).filter(|_| o.info.format != "SVG") {
        left.push(format!("{w} × {h}"));
    }
    left.extend(archive::origin(&o.path).map(|from| format!("from {from}")));
    left.extend(p.arranging.then(|| "Working…".into()));
    right.extend(o.endings.map(str::to_owned));
    // Source code names its language, which says more than the format.
    if !matches!(o.viewer, Viewer::Code | Viewer::Edit) {
        right.push(o.info.format.clone());
    }
    right.push(if p.unsaved() { "Edited".into() } else { bytes(o.size) });
    Some([left, right])
}

/// How deep the edges of what scrolls fade.
pub const FADE: f32 = 20.0;

/// The edges of what scrolls fade while more is under them.
pub trait Fades {
    fn scrolls(self) -> Self;
    fn scrolls_from(self, spec: ScrollSpec) -> Self;
}

impl Fades for El {
    fn scrolls(self) -> El {
        self.scrolls_from(ScrollSpec::default())
    }

    fn scrolls_from(self, spec: ScrollSpec) -> El {
        // What is brought into view stops clear of the fade.
        self.scroll(spec).scroll_edge_fade(FADE).scroll_margin(FADE)
    }
}

/// How much a banner matters.
#[derive(Clone, Copy)]
pub enum Tone {
    Info,
    Warning,
    Problem,
}

/// Something to say above what a panel shows. The caller can add a way to close it.
pub fn banner(tone: Tone, message: &str, _: &Kit) -> Callout {
    let (variant, role) = match tone {
        Tone::Info => (CalloutVariant::Info, "status"),
        Tone::Warning => (CalloutVariant::Warning, "status"),
        Tone::Problem => (CalloutVariant::Danger, "alert"),
    };
    Callout::new().variant(variant).banner().description(message).role(role)
}

/// A banner that stays.
pub fn notice(message: &str, k: &Kit) -> El {
    banner(Tone::Info, message, k).build(k).key("notice")
}

/// Notes how far a viewer of text is scrolled, for the editor that can take its place.
pub fn keep_scroll(e: El, id: PaneId) -> El {
    e.on_scroll_offset_state(move |s: &mut State, at, tx| {
        tx.live_only();
        if let Some(p) = s.pane_mut(id) {
            p.scrolled = at.offset[1];
        }
    })
}

/// Behind selected text. Rune's own is white, which nobody sees on a light page.
pub fn selection() -> rune::Color {
    theme::selection()
}

pub fn message(what: &str, k: &Kit) -> El {
    col().w_full().grow(1.0).center().px(24.0).child(text(what).font(k.ty.body).color(k.c.text_muted).wrap().max_w(560.0).align(Align::Center))
}

/// Recent files on the page of a new tab.
const RECENT: usize = 6;

/// The page of a new tab.
fn welcome(s: &State, w: WinId, k: &Kit) -> El {
    let open = Button::new(if s.win(w).hover.is_some() { "Drop to open" } else { "Open a file" })
        .control_size(ControlSize::Large)
        .shortcut(keys::OPEN)
        .on_press(move |s: &mut State, tx: &mut Tx| s.choose(w, tx))
        .build(k)
        .key("open")
        .h(48.0)
        .px(32.0);
    let search = Button::new("Search files and repositories")
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Large)
        .icon(&rune_kit::glyphs::SEARCH)
        .shortcut(keys::SEARCH)
        .on_press(move |s: &mut State, tx: &mut Tx| s.search(w, None, Some(Part::All), tx))
        .build(k)
        .key("search");
    let out = col().key("welcome").w_full().h_full().grow(1.0).center().gap(8.0).child(open).child(search);
    if s.recent.is_empty() {
        return out;
    }
    let head = row()
        .key("recent-head")
        .w_full()
        .pl(10.0)
        .center_y()
        .child(text("Recent files").font(k.ty.text_small).color(k.c.text_muted).grow(1.0))
        .child(Button::new("Clear all").variant(ButtonVariant::Ghost).on_press(|s: &mut State| s.recent.clear()).build(k).key("clear"));
    let rows = s.recent.iter().take(RECENT).map(|p| recent(w, p, k));
    out.child(col().key("recent").w_full().max_w(420.0).px(8.0).pt(12.0).gap(2.0).child(head).children(rows))
}

fn recent(w: WinId, path: &Path, k: &Kit) -> El {
    let (name, to, gone) = (file_name(path), path.to_owned(), path.to_owned());
    let folder = path.parent().map(repo::act::short_path).unwrap_or_default();
    let discard = IconButton::new(k.glyph.close)
        .variant(IconButtonVariant::Ghost)
        .help("Remove from recent files")
        .on_press(move |s: &mut State| s.recent.retain(|r| *r != gone))
        .build(k)
        .key("discard")
        .group_opacity(0.0, 1.0);
    let line = row()
        .key(format!("recent:{}", path.display()))
        .role("button")
        .label(name.clone())
        .w_full()
        .h(36.0)
        .pl(10.0)
        .pr(4.0)
        .gap(8.0)
        .center_y()
        .radius(7.0)
        .hover_group()
        .hover_fill(k.c.hover)
        .child(side::file_icon(icons::of(&name), k).shrink_by(0.0))
        .child(text(name.clone()).font(k.ty.text_small).color(k.c.text_base).shrink_by(1.0).min_w(60.0).truncate_middle())
        .child(text(folder).font(k.ty.text_xsmall).color(k.c.text_muted).grow(1.0).shrink_by(3.0).min_w(0.0).truncate_middle())
        .child(discard)
        .on_press(move |s: &mut State, tx: &mut Tx| if tx.mods().cmd || tx.mods().alt { s.open_kept(w, &to) } else { s.load(w, &to) });
    fileops::grips(line, w, path, &name, files::Kind::File, From::Recent)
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
    let number = (k.ty.text_small, k.c.text_muted);
    let numeric: Vec<bool> = o.info.columns.iter().map(|c| c.numeric).collect();
    let grid = t
        .cell(move |s: &State, i, col| {
            let Some(o) = open(s, id) else { return Cell::text("") };
            let Some(r) = o.row(i) else { return Cell::text("") };
            let Ok(c) = col.parse::<usize>() else {
                // Not a part of what gets copied.
                return Cell::el(text(thousands(r.source as usize + 1)).font(number.0).color(number.1).unselectable());
            };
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
        .selectable_cells(true)
        .zebra(true)
        .build(s, k)
        .grow(1.0)
        .min_h(0.0)
        .min_w(0.0);
    let mut body = row()
        .key("body")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(col().key("grid").grow(1.0).h_full().min_w(0.0).min_h(0.0).fill(k.c.bg_base).clip_rounded(0.0).child(grid));
    if let Some(r) = p.picked.and_then(|i| o.row(i)) {
        body = body.child(record(id, o, &r, k));
    }
    body
}

/// Every field of the picked row, in full.
fn record(id: PaneId, o: &Open, r: &crate::core::Row, k: &Kit) -> El {
    let mut list = col()
        .key(format!("record-{}", r.source))
        .w_full()
        .padding(14.0)
        .gap(12.0)
        .child(text(format!("Row {}", thousands(r.source as usize + 1))).font(k.ty.body_medium).color(k.c.text_base));
    for (c, short) in r.cells.iter().enumerate().take(200) {
        let name = o.info.columns.get(c).map_or("", |c| c.name.as_str());
        // The listing cuts long cells, so those are read again whole.
        let full = if short.len() >= 590 { o.doc.cell(r.source, c) } else { short.clone() };
        let value = if full.is_empty() {
            text("Empty").color(k.c.text_faint)
        } else {
            links::plain(text(full.as_str()).color(k.c.text_base).selectable(true).selection_color(selection()), &full, id, k.c.text_accent)
        };
        list = list.child(
            col()
                .key(format!("f{c}"))
                .w_full()
                .gap(2.0)
                .child(text(name).font(k.ty.text_xsmall).color(k.c.text_muted))
                .child(value.font(k.ty.text_small).wrap_anywhere().w_full()),
        );
    }
    col().key("record").w(300.0).h_full().min_h(0.0).fill(k.c.page).scrolls().child(list)
}

fn lines(p: &Pane, o: &Open, k: &Kit) -> El {
    let id = p.id;
    if o.shown == 0 {
        return message(if o.info.total == 0 { "This file is empty." } else { "No lines match." }, k);
    }
    let gutter = thousands(o.info.total).len().max(2) as f32 * 7.4 + 4.0;
    let (mono, ink, faint, accent) = (k.ty.mono, k.c.text_base, k.c.text_faint, k.c.text_accent);
    // Someone who is at the end of a log that grows stays at the end.
    let follow = ScrollSpec { stick_bottom: p.at_end };
    col()
        .key(format!("lines-{id}"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(k.c.bg_base)
        .scrolls_from(follow)
        .on_scroll_offset_state(move |s: &mut State, at, _| {
            if let Some(p) = s.pane_mut(id) {
                p.scrolled = at.offset[1];
                p.at_end = at.offset[1] > 0.0 && at.offset[1] >= at.max[1] - 2.0;
            }
        })
        .child(
            col()
                .key("rows")
                .w_full()
                .py(8.0)
                .selection_group(true)
                .virtual_rows(
                    o.shown,
                    LINE,
                    |_: &State, i| Cow::Owned(i.to_string()),
                    move |s: &State, i| {
                        let r = open(s, id).and_then(|o| o.row(i));
                        let (n, line) = r.map_or((0, String::new()), |r| (r.source + 1, r.cells.into_iter().next().unwrap_or_default()));
                        let mut out = row().w_full().px(8.0).gap(12.0);
                        out = out.child(text(thousands(n as usize)).font(mono).color(faint).align(Align::End).w(gutter));
                        let words = text(line.as_str())
                            .font(mono)
                            .color(ink)
                            .selectable(true)
                            .selection_color(selection())
                            .wrap_anywhere()
                            .grow(1.0)
                            .min_w(0.0);
                        out.child(links::plain(words, &line, id, accent))
                    },
                )
                .virtual_rows_version(o.version),
        )
}

fn markdown(id: PaneId, o: &Open, k: &Kit) -> El {
    let src = o.markdown.as_deref().unwrap_or_default();
    let list = col().key(format!("markdown-{id}")).w_full().grow(1.0).min_h(0.0).fill(k.c.bg_base).scrolls();
    let note = move |s: &mut State, at: rune::ScrollPos, tx: &mut Tx| {
        tx.live_only();
        let Some(p) = s.pane_mut(id) else { return };
        // The first call comes when the height is known.
        if let Some(part) = p.go_part.take() {
            return tx.scroll_to_instant(format!("markdown-{id}"), 0.0, part * at.max[1]);
        }
        p.part = at.offset[1] / at.max[1].max(1.0);
    };
    list.on_scroll_offset_state(note).child(
        col().w_full().items_center().px(24.0).py(28.0).child(
            col().w_full().max_w(720.0).selection_group(true).child(
                Markdown::new(src)
                    .style(theme::markdown(k))
                    .selectable(true)
                    .scroll_wide(true)
                    .on_link_tx(move |s: &mut State, url, tx| links::open(s, id, url, tx))
                    .on_link_key(id)
                    .build(k),
            ),
        ),
    )
}

/// Line breaks would hide the rest of a cell, so a row shows them as a mark.
pub fn one_line(v: &str) -> String {
    if v.contains(['\n', '\r']) { v.replace("\r\n", " ⏎ ").replace(['\n', '\r'], " ⏎ ") } else { v.to_owned() }
}

pub fn count(n: usize, what: &str) -> String {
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

pub fn bytes(n: usize) -> String {
    match n {
        0..1_000 => count(n, "byte"),
        1_000..1_000_000 => format!("{:.1} KB", n as f64 / 1e3),
        1_000_000..1_000_000_000 => format!("{:.1} MB", n as f64 / 1e6),
        _ => format!("{:.2} GB", n as f64 / 1e9),
    }
}
