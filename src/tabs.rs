//! The strip of tabs at the top of a window. A tab can be dragged along it, onto the panels to split
//! them, to another window, or out of every window to get its own.

use rune::{Color, DragPayload, El, Icon, PayloadHoverPhase, Tx, col, el, icon, row, text};
use rune_kit::{Button, IconButton, Kit};

use crate::load::file_name;
use crate::view::panel_button;
use crate::viewer::Viewer;
use crate::window::{Tab, WinId};
use crate::{Dragged, State, folder_icons, icons, keys, repo, side};

pub const STRIP: f32 = 44.0;
const TAB_H: f32 = 30.0;
const GAP: f32 = 4.0;

/// `inset` is the room that the window's own buttons take at the start.
pub fn strip(s: &State, w: WinId, width: f32, with_side: bool, inset: f32, k: &Kit) -> El {
    let win = s.win(w);
    let mut bar = row().key("strip").w_full().h(STRIP).pl(inset + 8.0).pr(8.0).gap(6.0).center_y().fill(k.c.bg_base).window_drag();
    let mut left = width - inset - 16.0 - 34.0 - 68.0;
    if !with_side {
        bar = bar.child(panel_button(w, k));
        left -= 34.0;
    }
    let each = (left / win.tabs.len().max(1) as f32 - GAP).clamp(44.0, 200.0);
    let mut tabs = row().key("tabs").h(TAB_H).gap(GAP).center_y();
    for (i, t) in win.tabs.iter().enumerate() {
        tabs = tabs.child(tab(s, w, t, each, win.strip_drop == Some(i), k));
    }
    let end = win.strip_drop == Some(win.tabs.len());
    let place = move |s: &State, x: f32| {
        let at = ((x + (each + GAP) / 2.0) / (each + GAP)).max(0.0) as usize;
        at.min(s.win(w).tabs.len())
    };
    let tabs = tabs
        .child(mark(end, k))
        .child(IconButton::new(&PLUS).help("New tab").shortcut(keys::NEW_TAB).on_press(move |s: &mut State| s.new_tab(w)).build(k).key("new-tab"));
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
            let at = h.point().filter(|_| h.phase() != PayloadHoverPhase::Leave).map(|p| place(s, p.x));
            s.win_mut(w).strip_drop = at;
        })
        .on_payload_drop_as(move |s: &mut State, what: &Dragged, at, _| {
            let at = place(s, at.x);
            s.win_mut(w).strip_drop = None;
            match what {
                Dragged::Tab(t) => s.move_tab(*t, w, at),
                Dragged::File(path) => {
                    s.load_in_tab(w, path);
                    let new = s.win(w).active;
                    s.move_tab(new, w, at);
                }
            }
        })
        .on_drop_move(move |s: &mut State, at, _| s.win_mut(w).strip_drop = Some(place(s, at.x)))
        .on_drop_hover(move |s: &mut State, over, _| {
            if !over {
                s.win_mut(w).strip_drop = None;
            }
        })
        .on_drop_files(move |s: &mut State, files, tx| {
            let at = tx.drop_point().map_or(s.win(w).tabs.len(), |at| place(s, at.x));
            s.win_mut(w).strip_drop = None;
            s.drop_files_on_strip(w, files, at);
        });
    bar.child(lane).child(Button::new("Open").on_press(move |s: &mut State, tx: &mut Tx| s.choose(w, tx)).build(k).key("open"))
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
    let edited = t.layout.panes().into_iter().any(|id| s.pane(*id).is_some_and(crate::pane::Pane::unsaved));
    let first = if edited { format!("• {first}") } else { first };
    match t.layout.pane_count() {
        0 | 1 => first,
        n => format!("{first} + {}", n - 1),
    }
}

/// What is in the panel in use: the type of its file, or one of the app's own pages.
fn art(s: &State, t: &Tab, ink: Color, k: &Kit) -> El {
    let own = |i: &'static Icon| icon(i, 16.0).color(ink).a11y_hidden();
    let Some(p) = s.pane(t.focus) else { return own(&PAGE) };
    if p.settings {
        return own(&side::GEAR);
    }
    if p.with.is_some() {
        return own(&repo::SPLIT);
    }
    if p.viewer() == Some(Viewer::Repo) {
        return own(&repo::BRANCH);
    }
    if p.viewer() == Some(Viewer::Folder)
        && let Some(path) = p.path()
    {
        return side::file_icon(folder_icons::of(path, true), k);
    }
    p.path().map_or_else(|| own(&PAGE), |path| side::file_icon(icons::of(&file_name(path)), k))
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
        .child(art(s, t, ink, k).key("icon").shrink_by(0.0))
        .child(
            text(name.clone())
                .font(if t.passing { k.ty.text_small.italic() } else { k.ty.text_small })
                .color(ink)
                .grow(1.0)
                .min_w(0.0)
                .truncate_middle(),
        );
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
        .help(if t.passing { format!("{name}. Double-click to keep this tab") } else { name.clone() })
        .drag_preview_label(name)
        .on_press(move |s: &mut State| s.show_tab(w, id))
        .on_double_press(move |s: &mut State| s.keep_tab(w))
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
pub fn with_strip(strip: El, body: El) -> El {
    col().w_full().h_full().child(strip).child(col().key("under-strip").w_full().grow(1.0).min_h(0.0).child(body))
}
