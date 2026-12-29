//! The side panel: a folder tree. Clicking a file opens it, and dragging one onto the panels splits them.

use std::path::Path;

use rune::{DragPayload, El, Icon, Tx, col, row, text};
use rune_kit::{Button, IconButton, Kit, Tree, TreeItem};

use crate::files::Entry;
use crate::load::file_name;
use crate::view::{notice, panel_button};
use crate::window::WinId;
use crate::{Dragged, State};

/// `inset` is the room that the window's own buttons take. What floats goes in `layer`.
pub fn view(s: &State, w: WinId, inset: f32, k: &Kit, _layer: &mut Vec<El>) -> El {
    let files = &s.win(w).files;
    let head = row().key("side-head").w_full().h(crate::tabs::STRIP).pl(inset + 8.0).pr(8.0).center_y().justify_end().window_drag().child(panel_button(k));
    let mut place = row().key("place").w_full().px(8.0).pb(6.0).gap(4.0).center_y().child(
        text(file_name(&files.root)).key("root-name").font(k.ty.text_small_medium).color(k.c.text_base).grow(1.0).min_w(0.0).truncate_middle(),
    );
    if let Some(up) = files.root.parent().map(ToOwned::to_owned) {
        place = place.child(IconButton::new(k.glyph.chevron_up).help("Enclosing folder").on_press(move |s: &mut State| s.set_root(w, up.clone())).build(k).key("up"));
    }
    place = place.child(Button::new("Folder…").on_press(move |s: &mut State, tx: &mut Tx| s.choose_folder(w, tx)).build(k).key("folder"));
    let tree = Tree::new(move |s: &State| &s.win(w).files.tree, move |s: &mut State| &mut s.win_mut(w).files.tree, |e: &Entry| e.name.as_str())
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
        .on_open(move |s: &mut State, id, _| s.load(w, Path::new(id)))
        .on_toggle(move |s: &mut State, id, open, _| {
            if open {
                s.list(w, id.into());
            }
        })
        .on_drag_payload(move |s: &State, id| {
            let e = s.win(w).files.tree.get(id).filter(|e| !e.dir)?;
            Some(DragPayload::new(Dragged::File(e.path.clone())))
        })
        .scroll_bar(true)
        .build(s, k)
        .grow(1.0)
        .min_h(0.0);
    let mut out = col().key("side").w_full().h_full().min_w(0.0).fill(k.c.bg_base).child(head).child(place);
    if let Some(e) = &files.error {
        out = out.child(notice(e, k));
    }
    out.child(col().key("tree").w_full().grow(1.0).min_h(0.0).px(4.0).child(tree)).child(
        row().key("side-foot").w_full().padding(8.0).child(
            Button::new("Settings").pressed(s.win(w).settings_open).on_press(move |s: &mut State| s.toggle_settings(w)).build(k).key("settings"),
        ),
    )
}

static FILE: Icon = Icon {
    name: "ab-file",
    view: 16.0,
    body: r#"<path d="M4 2.5H9.5L12.5 5.5V13.5H4V2.5Z" stroke="currentColor" fill="none"/><path d="M9.5 2.5V5.5H12.5" stroke="currentColor" fill="none"/>"#,
};
