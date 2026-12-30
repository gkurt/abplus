//! The strip of tabs at the top of a window. A tab can be dragged along it, onto the panels to split
//! them, to another window, or out of every window to get its own.

use rune::{Color, DragPayload, El, Icon, PayloadHoverPhase, PointerPress, Titlebar, col, el, icon, row, text};
use rune_kit::{IconButton, Kit};

use std::rc::Rc;

use crate::load::file_name;
use crate::pane::{Pane, PaneId};
use crate::view::{self, panel_button};
use crate::viewer::Viewer;
use crate::window::{Tab, WinId};
use crate::{Dragged, State, commands, crumbs, folder_icons, icons, keys, repo, side};

pub const STRIP: f32 = 44.0;
const TAB_H: f32 = 30.0;
const GAP: f32 = 4.0;
const TAB: f32 = 200.0;
/// The widest tab with several panels.
const MOST: f32 = 420.0;

/// The tabs are where the title would be, on every system.
pub fn titlebar() -> Titlebar {
    Titlebar::new(STRIP).own_frame(true)
}

/// `inset` is the room that the window's own buttons take at the start and at the end.
pub fn strip(s: &State, w: WinId, width: f32, with_side: bool, inset: [f32; 2], k: &Kit, layer: &mut Vec<El>) -> El {
    let win = s.win(w);
    let mut bar = row().key("strip").w_full().h(STRIP).pl(inset[0] + 8.0).pr(inset[1] + 8.0).gap(6.0).center_y().fill(k.c.bg_base).window_drag();
    let tools = s.pane(s.focused(w)).filter(|p| p.open.is_some()).map_or(Vec::new(), |p| view::actions(s, w, p, width, false, k, layer));
    let mut left = width - inset[0] - inset[1] - 16.0 - 34.0 - view::actions_width(s, w, width);
    if !with_side {
        let menu = commands::menu_button(s, w, k, layer);
        left -= if menu.is_some() { 68.0 } else { 34.0 };
        bar = bar.children(menu).child(panel_button(w, k));
    }
    let wide: Rc<[f32]> = widths(&win.tabs.iter().map(|t| wanted(s, t, k)).collect::<Vec<_>>(), left).into();
    let mut tabs = row().key("tabs").h(TAB_H).gap(GAP).center_y();
    for (i, t) in win.tabs.iter().enumerate() {
        tabs = tabs.child(tab(s, w, t, wide[i], win.strip_drop == Some(i), k));
    }
    let end = win.strip_drop == Some(win.tabs.len());
    let placer = || {
        let wide = wide.clone();
        move |x: f32| place(&wide, x)
    };
    let (hovers, drops, moves, files_at) = (placer(), placer(), placer(), placer());
    let plus = IconButton::new(&PLUS).help("New tab").shortcut(keys::NEW_TAB).on_press(move |s: &mut State| s.new_tab(w)).build(k).key("new-tab");
    let tabs = tabs.child(mark(end, k)).child(plus);
    // The room after the tabs takes drops too.
    let lane = row()
        .key("lane")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .center_y()
        .clip_rounded(0.0)
        .child(tabs)
        .accepts_payload(|_: &State, p| p.is::<Dragged>())
        .on_payload_hover(move |s: &mut State, h, _| {
            let at = h.point().filter(|_| h.phase() != PayloadHoverPhase::Leave).map(|p| hovers(p.x));
            s.win_mut(w).strip_drop = at;
        })
        .on_payload_drop_as(move |s: &mut State, what: &Dragged, at, _| {
            let at = drops(at.x);
            s.win_mut(w).strip_drop = None;
            match what {
                Dragged::Tab(t) => s.move_tab(*t, w, at),
                Dragged::File(path) => {
                    s.open_kept(w, path);
                    let new = s.win(w).active;
                    s.move_tab(new, w, at);
                }
            }
        })
        .on_drop_move(move |s: &mut State, at, _| s.win_mut(w).strip_drop = Some(moves(at.x)))
        .on_drop_hover(move |s: &mut State, over, _| {
            if !over {
                s.win_mut(w).strip_drop = None;
            }
        })
        .on_drop_files(move |s: &mut State, files, tx| {
            let at = tx.drop_point().map_or(s.win(w).tabs.len(), |at| files_at(at.x));
            s.win_mut(w).strip_drop = None;
            s.drop_files_on_strip(w, files, at);
        });
    bar.child(lane).child(row().key("actions").shrink_by(0.0).gap(2.0).center_y().children(tools))
}

/// How wide a tab would like to be. One with several panels names them all.
fn wanted(s: &State, t: &Tab, k: &Kit) -> f32 {
    let panes = t.layout.panes();
    if panes.len() < 2 {
        return TAB;
    }
    let each = |id: &PaneId| s.pane(*id).and_then(Pane::name).map_or(0.0, |n| crumbs::wide(&n, k.ty.text_small)) + 40.0;
    (panes.into_iter().map(each).sum::<f32>() + 30.0).clamp(TAB, MOST)
}

/// The widths of the tabs. They are all the same when there is not enough room.
fn widths(wanted: &[f32], room: f32) -> Vec<f32> {
    let gaps = GAP * wanted.len() as f32;
    if wanted.iter().sum::<f32>() + gaps <= room {
        return wanted.to_vec();
    }
    vec![((room - gaps) / wanted.len().max(1) as f32).clamp(44.0, TAB); wanted.len()]
}

/// The place among the tabs for a drop at `x`.
fn place(widths: &[f32], x: f32) -> usize {
    let mut start = 0.0;
    for (i, w) in widths.iter().enumerate() {
        if x < start + w / 2.0 {
            return i;
        }
        start += w + GAP;
    }
    widths.len()
}

/// Shows where a drop would go.
fn mark(on: bool, k: &Kit) -> El {
    let line = el().w(2.0).h(TAB_H - 8.0).radius(1.0);
    if on { line.fill(k.c.text_base) } else { line.w(0.0) }
}

/// The names of the files in a tab, the one in use first.
fn title(s: &State, t: &Tab) -> String {
    let name = |id| s.pane(id).and_then(|p| p.name());
    let first = name(t.focus).unwrap_or_else(|| "New tab".into());
    let edited = t.layout.panes().into_iter().any(|id| s.pane(*id).is_some_and(Pane::unsaved));
    let first = if edited { format!("• {first}") } else { first };
    match t.layout.pane_count() {
        0 | 1 => first,
        n => format!("{first} + {}", n - 1),
    }
}

/// What is in a panel: the type of its file, or one of the app's own pages.
fn art(s: &State, id: PaneId, ink: Color, k: &Kit) -> El {
    let own = |i: &'static Icon| icon(i, 16.0).color(ink).a11y_hidden();
    let Some(p) = s.pane(id) else { return own(&PAGE) };
    if p.settings {
        return own(&side::GEAR);
    }
    if p.with.is_some() {
        return own(&repo::SPLIT);
    }
    if p.viewer() == Some(Viewer::Repo) {
        return own(&repo::BRANCH);
    }
    if p.viewer() == Some(Viewer::Search) {
        return own(&rune_kit::glyphs::SEARCH);
    }
    if p.viewer() == Some(Viewer::Folder)
        && let Some(path) = p.path()
    {
        return side::file_icon(folder_icons::of(path, true), k);
    }
    p.path().map_or_else(|| own(&PAGE), |path| side::file_icon(icons::of(&file_name(path)), k))
}

/// The icon and name of a tab. With enough room those of every panel, as in "Downloads | Home".
fn names(s: &State, w: WinId, t: &Tab, title: &str, width: f32, ink: Color, k: &Kit) -> El {
    let font = if t.passing { k.ty.text_small.italic() } else { k.ty.text_small };
    let one = |id: PaneId, name: String, ink: Color| {
        row()
            .key(format!("name-{id}"))
            .min_w(0.0)
            .gap(6.0)
            .center_y()
            .child(art(s, id, ink, k).key("icon").shrink_by(0.0))
            .child(text(name).font(font).color(ink).grow(1.0).min_w(0.0).truncate_middle())
    };
    let panes = t.layout.panes();
    let out = row().key("names").grow(1.0).min_w(0.0).gap(7.0).center_y();
    if panes.len() < 2 || width < 90.0 * panes.len() as f32 {
        return out.child(one(t.focus, title.to_owned(), ink).grow(1.0));
    }
    let mut out = out;
    for (i, id) in panes.into_iter().enumerate() {
        if i > 0 {
            out = out.child(el().key(format!("line-{i}")).w(1.0).h(14.0).shrink_by(0.0).fill(k.c.border_base));
        }
        let Some(p) = s.pane(*id) else { continue };
        let name = p.name().unwrap_or_else(|| "Empty".into());
        let name = if p.unsaved() { format!("• {name}") } else { name };
        let (tab, id, ink) = (t.id, *id, if *id == t.focus { ink } else { k.c.text_muted });
        out = out.child(one(id, name, ink).on_secondary_press(move |s: &mut State, at: PointerPress, tx| s.open_tab_menu(w, tab, Some(id), at, tx)));
    }
    out
}

fn tab(s: &State, w: WinId, t: &Tab, width: f32, drop_before: bool, k: &Kit) -> El {
    let id = t.id;
    let active = s.win(w).active == id;
    let name = title(s, t);
    let ink = if active { k.c.text_base } else { k.c.text_muted };
    let mut chip = row()
        .key(format!("tab-{id}"))
        .role("tab")
        .label(name.clone())
        .w(width)
        .h(TAB_H)
        .pl(8.0)
        .pr(4.0)
        .gap(6.0)
        .center_y()
        .radius(7.0)
        .hover_group()
        .child(names(s, w, t, &name, width, ink, k));
    if width > 86.0 || active {
        let close = IconButton::new(k.glyph.close)
            .help("Close tab")
            .shortcut(keys::CLOSE_TAB)
            .on_press(move |s: &mut State| s.close_tab(w, id))
            .build(k)
            .key("close");
        chip = chip.child(if active { close } else { close.group_opacity(0.0, 1.0) });
    }
    chip = if active { chip.fill(k.c.page).border(1.0, k.c.border_base) } else { chip.hover_fill(k.c.page) };
    let chip = chip
        .help(name.clone())
        .drag_preview_label(name)
        .on_press(move |s: &mut State| s.show_tab(w, id))
        .on_double_press(move |s: &mut State| s.keep_tab(w))
        .on_secondary_press(move |s: &mut State, at: PointerPress, tx| s.open_tab_menu(w, id, None, at, tx))
        .on_middle_press(move |s: &mut State| s.close_tab(w, id))
        .on_drag_payload(move |_: &State| Some(DragPayload::new(Dragged::Tab(id))))
        .on_payload_drag_start(move |s: &mut State, _, tx| s.tab_drag_started(id, tx))
        .on_payload_drag_end(move |s: &mut State, how, tx| s.tab_drag_ended(id, how, tx))
        .on_drag_end(move |s: &mut State, how, tx| s.tab_files_dropped(id, how, tx));
    if drop_before { row().center_y().gap(GAP).child(mark(true, k)).child(chip) } else { chip }
}

static PAGE: Icon = Icon {
    name: "ab-page",
    view: 16.0,
    body: r#"<path d="M4 2.5H9.5L12.5 5.5V13.5H4ZM9.5 2.5V5.5H12.5" stroke="currentColor" stroke-linejoin="round" fill="none"/>"#,
};
static PLUS: Icon = Icon { name: "ab-plus", view: 16.0, body: r#"<path d="M8 3.5V12.5M3.5 8H12.5" stroke="currentColor" fill="none"/>"# };

/// The strip above what the window shows.
/// What stays at the top of a window without tabs, over its page: a place to drag the window by, and the button of a hidden side panel.
pub fn no_strip(s: &State, w: WinId, with_side: bool, inset: f32, k: &Kit, layer: &mut Vec<El>) -> El {
    let menu = if with_side { None } else { commands::menu_button(s, w, k, layer) };
    row()
        .key("no-strip")
        .absolute(0.0, 0.0)
        .w_full()
        .h(STRIP)
        .pl(inset + 8.0)
        .center_y()
        .window_drag()
        .gap(6.0)
        .children(menu)
        .children((!with_side).then(|| panel_button(w, k)))
}

pub fn with_strip(strip: El, body: El) -> El {
    col().w_full().h_full().child(strip).child(col().key("under-strip").w_full().grow(1.0).min_h(0.0).child(body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_share_the_room_and_drops_find_their_place() {
        assert_eq!(widths(&[200.0, 320.0], 600.0), [200.0, 320.0]);
        assert_eq!(widths(&[200.0, 320.0], 308.0), [150.0, 150.0]);
        assert_eq!(widths(&[200.0; 40], 300.0)[0], 44.0);
        let w = [200.0, 320.0];
        assert_eq!([0.0, 99.0, 101.0, 363.0, 365.0, 900.0].map(|x| place(&w, x)), [0, 0, 1, 1, 2, 2]);
        assert_eq!(place(&[], 10.0), 0);
    }
}
