//! The side panel: favorites, and a folder tree. Clicking a file opens it, and dragging one onto the panels splits them.
//! The rows follow Pierre's trees (https://trees.software) in measures and colours.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use rune::{Color, DragPayload, El, Icon, Key, KeyEvent, PayloadHoverPhase, PointerPress, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::headless::tree::{TreeItemAria, TreeKey, aria_tree};
use rune_kit::{IconButton, IconButtonVariant, Kit, Menu, MenuItem, ScrollBar, TextInput, context_menu};

use crate::files::{self, Entry, Kind, RowMenu, home, id};
use crate::icons;
use crate::load::file_name;
use crate::view::{notice, panel_button, theme_button};
use crate::window::WinId;
use crate::{Done, Dragged, State};

pub const ROW: f32 = 28.0;
pub const ICON: f32 = 16.0;
pub const GAP: f32 = 6.0;
/// From one level to the next, which puts an icon under the name above it.
const STEP: f32 = ICON + GAP;
/// Around the rows, and inside them.
pub const PAD: f32 = 8.0;
/// More favorites than this scroll.
const MOST: f32 = 7.5;
/// How strong a hidden file's name is.
const FADED: f32 = 0.5;

/// Pierre's colours.
#[derive(Clone, Copy)]
pub struct Look {
    dark: bool,
    pub ink: Color,
    pub muted: Color,
    guide: Color,
    hover: Color,
    chosen: Color,
    accent: Color,
    /// The lines for the levels show while the pointer is on this.
    pub group: &'static str,
}

impl Look {
    pub fn new(k: &Kit) -> Look {
        let (muted, accent) = (Color::srgb(0x84848a), Color::srgb(0x009fff));
        let (ink, hover, chosen) = if k.dark { (0xadadb1, 0.10, 0.18) } else { (0x5c5c61, 0.08, 0.14) };
        Look {
            dark: k.dark,
            ink: Color::srgb(ink),
            muted,
            guide: muted.alpha(0.25),
            hover: accent.alpha(hover),
            chosen: accent.alpha(chosen),
            accent,
            group: "files",
        }
    }

    pub fn art(&self, art: &'static icons::Art) -> El {
        icon(&art.icon, ICON).color(Color::srgb(if self.dark { art.dark } else { art.light })).a11y_hidden()
    }
}

/// `inset` is the room that the window's own buttons take. What floats goes in `layer`.
pub fn view(s: &State, w: WinId, inset: f32, k: &Kit, layer: &mut Vec<El>) -> El {
    let (files, look) = (&s.win(w).files, Look::new(k));
    let head = row()
        .key("side-head")
        .w_full()
        .h(crate::tabs::STRIP)
        .pl(inset + 8.0)
        .pr(8.0)
        .center_y()
        .justify_end()
        .gap(2.0)
        .window_drag()
        .child(theme_button(k))
        .child(panel_button(w, k));
    let mut out = col()
        .key("side")
        .w_full()
        .h_full()
        .min_w(0.0)
        .fill(k.c.bg_base)
        .child(head)
        .child(favorites(s, w, look, k))
        .child(place(s, w, look, k, layer))
        .children(crate::repo::side_row(s, w, k));
    if let Some(e) = &files.error {
        out = out.child(notice(e, k));
    }
    layer.extend(files.menu.as_ref().map(|m| row_menu(s, w, m, k)).into_iter().flatten());
    out.child(tree(s, w, look, k)).child(foot(s, w, k))
}

/// The folder that the tree shows, after the ones around it as far as they fit. Its menu has all of them.
fn place(s: &State, w: WinId, look: Look, k: &Kit, layer: &mut Vec<El>) -> El {
    let files = &s.win(w).files;
    let button = row()
        .key("root-name")
        .h(ROW)
        .min_w(0.0)
        .shrink()
        .px(CRUMB_PAD)
        .gap(4.0)
        .center_y()
        .radius(6.0)
        .hover(look.hover)
        .child(text(place_name(&files.root)).key("name").font(k.ty.text_small_medium).color(k.c.text_base).min_w(0.0).truncate_middle())
        .child(icon(&icons::CHEVRON, 10.0).color(look.muted));
    let mut menu = Menu::new("places")
        .label("Folders")
        .trigger(button)
        .open(files.places)
        .on_toggle(move |s: &mut State| s.win_mut(w).files.places ^= true)
        .on_close(move |s: &mut State| s.win_mut(w).files.places = false);
    let mut dirs: Vec<PathBuf> = files.root.ancestors().map(Path::to_owned).collect();
    if !files.root.starts_with(home()) {
        dirs.push(home());
    }
    for dir in dirs {
        let here = dir == files.root;
        menu =
            menu.item(MenuItem::new(place_name(&dir)).key(id(&dir)).lead(look.art(&icons::FOLDER)).checked(here).on_select(move |s: &mut State| {
                s.win_mut(w).files.places = false;
                if !here {
                    s.set_root(w, dir.clone());
                }
            }));
    }
    menu = menu.separator().item(MenuItem::new("Choose Folder…").shortcut("⇧⌘O").on_select_tx(move |s: &mut State, tx: &mut Tx| {
        s.win_mut(w).files.places = false;
        s.choose_folder(w, tx);
    }));
    let mut out = row().key("place").w_full().pl(PAD + CRUMB_PAD).pr(PAD).py(2.0).center_y();
    let crumbs = crumbs(&files.root, s.settings.panel_width - 2.0 * PAD - 34.0, k);
    let outermost = crumbs.first().copied().unwrap_or(&files.root);
    if let Some(left_out) = outermost.parent().filter(|_| outermost != home()) {
        let open = move |s: &mut State| s.win_mut(w).files.places = true;
        out = out.child(crumb("…".into(), look, k).key("more").help(left_out.display().to_string()).on_press(open)).child(slash(look));
    }
    for dir in crumbs {
        let to = dir.to_owned();
        let link = crumb(place_name(dir), look, k).key(format!("crumb:{}", dir.display())).help(dir.display().to_string());
        out = out.child(link.on_press(move |s: &mut State| s.set_root(w, to.clone()))).child(slash(look));
    }
    out = out.child(menu.build(k, layer)).child(el().grow(1.0));
    if let Some(up) = files.root.parent().map(ToOwned::to_owned) {
        out = out.child(
            IconButton::new(&UP)
                .variant(IconButtonVariant::Ghost)
                .help("Enclosing folder")
                .on_press(move |s: &mut State| s.set_root(w, up.clone()))
                .build(k)
                .key("up"),
        );
    }
    out
}

const CRUMB_PAD: f32 = 4.0;
const SLASH: f32 = 8.0;

/// The folders around `root` that fit in front of its name, the outermost first. Those around the home folder are left out.
fn crumbs<'a>(root: &'a Path, width: f32, k: &Kit) -> Vec<&'a Path> {
    let wide = |name: &str, font| rune::text::measure(name, &[], font, None).0;
    let mut left = width - wide(&place_name(root), k.ty.text_small_medium) - 3.0 * CRUMB_PAD - 14.0;
    let own = home();
    let around: Vec<&Path> = if root == own { Vec::new() } else { root.ancestors().skip(1).collect() };
    let mut out = Vec::new();
    for dir in around {
        let this = wide(&place_name(dir), k.ty.text_small) + 2.0 * CRUMB_PAD + SLASH;
        // Room for the dots, unless this is the outermost.
        let more = if dir == own || dir.parent().is_none() { 0.0 } else { 26.0 };
        if left < this + more {
            break;
        }
        left -= this;
        out.push(dir);
        if dir == own {
            break;
        }
    }
    out.reverse();
    out
}

fn crumb(name: String, look: Look, k: &Kit) -> El {
    let words = text(name.clone()).font(k.ty.text_small).color(look.muted).nowrap();
    row().h(ROW).px(CRUMB_PAD).shrink_by(0.0).center_y().radius(6.0).hover(look.hover).role("button").label(name).child(words)
}

fn slash(look: Look) -> El {
    icon(&icons::CHEVRON, SLASH).color(look.muted.alpha(0.7)).icon_rotation(-std::f32::consts::FRAC_PI_2).shrink_by(0.0).a11y_hidden()
}

fn place_name(dir: &Path) -> String {
    if dir.parent().is_none() { "Computer".into() } else { file_name(dir) }
}

fn favorites(s: &State, w: WinId, look: Look, k: &Kit) -> El {
    let (files, list) = (&s.win(w).files, &s.settings.favorites);
    let head = row()
        .key("favorites-head")
        .w_full()
        .h(26.0)
        .px(PAD)
        .gap(4.0)
        .center_y()
        .radius(6.0)
        .hover_group()
        .label("Favorites")
        .role("button")
        .expanded(!files.folded)
        .child(text("Favorites").font(k.ty.text_xsmall_medium).color(look.muted))
        .child(chevron(!files.folded, 10.0, look).group_opacity(if files.folded { 1.0 } else { 0.0 }, 1.0))
        .on_press(move |s: &mut State| s.win_mut(w).files.folded ^= true);
    let mut out = col().key("favorites").w_full().px(PAD).pb(6.0);
    let lit = |e: El| if files.drop_at.is_some() { e.fill(look.chosen) } else { e };
    if files.folded {
        return out.child(drop_zone(lit(head), w, |_| usize::MAX));
    }
    out = out.child(drop_zone(head, w, |_| 0));
    if list.is_empty() {
        let hint = row()
            .key("favorites-none")
            .w_full()
            .min_h(ROW)
            .px(PAD)
            .py(5.0)
            .center_y()
            .radius(6.0)
            .child(text("Drag a file or folder here to keep it").font(k.ty.text_xsmall).color(look.muted).wrap().w_full());
        return out.child(drop_zone(lit(hint), w, |_| 0));
    }
    let mut rows = col().key("rows").w_full().children(list.iter().map(|path| favorite(s, w, path, look, k)));
    if let Some(at) = files.drop_at {
        let y = at.min(list.len()) as f32 * ROW - 1.0;
        rows = rows.child(el().key("drop-line").pin(Some(PAD), Some(y.max(0.0)), Some(PAD), None).h(2.0).radius(1.0).fill(look.accent).a11y_hidden());
    }
    let height = (list.len() as f32).min(MOST) * ROW;
    out.child(
        col()
            .key("favorites-list")
            .w_full()
            .h(height)
            .scroll(ScrollSpec::default())
            .child(drop_zone(rows, w, |y| (y / ROW).round().max(0.0) as usize))
            .scroll_bar(k),
    )
}

/// Takes files dragged from the tree, or favorites that change places. `at` turns a height into a place in the list.
fn drop_zone(e: El, w: WinId, at: impl Fn(f32) -> usize + Copy + 'static) -> El {
    e.accepts_payload(|_: &State, p| matches!(p.downcast_ref(), Some(Dragged::File(_))))
        .on_payload_hover(move |s: &mut State, h, _| {
            let at = h.point().filter(|_| h.phase() != PayloadHoverPhase::Leave).map(|p| at(p.y));
            s.win_mut(w).files.drop_at = at;
        })
        .on_payload_drop(move |s: &mut State, p, point, _| {
            if let Some(Dragged::File(path)) = p.downcast_ref() {
                s.keep(path, at(point.y));
            }
        })
}

fn favorite(s: &State, w: WinId, path: &Path, look: Look, k: &Kit) -> El {
    let (name, kind, files) = (place_name(path), s.kind_of(w, path), &s.win(w).files);
    let missing = kind == Kind::Missing;
    let art = if kind == Kind::Folder { &icons::FOLDER } else { icons::of(&name) };
    let pointed = files.menu.as_ref().is_some_and(|m| m.favorite && m.path == path);
    let mut out = line(format!("favorite:{}", path.display()), 0, false, pointed, look)
        .label(name.clone())
        .child(look.art(art).key("icon").opacity(if missing { 0.4 } else { 1.0 }))
        .child(name_text(&name, k).color(if missing { look.muted.alpha(0.6) } else { look.ink }))
        .child(star(path, true, look));
    if missing {
        out = out.help(format!("{} is not there now", path.display()));
    } else {
        let to = path.to_owned();
        out = out.role("button").on_press(move |s: &mut State, tx: &mut Tx| s.open_row(w, &to, tx.mods().cmd));
    }
    grips(out, w, path, &name, kind, true)
}

fn tree(s: &State, w: WinId, look: Look, k: &Kit) -> El {
    let files = &s.win(w).files;
    let (count, kit) = (files.tree.visible_len(), k.clone());
    let mut out = aria_tree(col().key("files"), Some("Files"), false, files.tree.cursor())
        .w_full()
        .grow(1.0)
        .min_h(60.0)
        .hover_group_shared("files")
        .on_key(move |s: &mut State, ev, tx| tree_key(s, w, ev, tx));
    if count == 0 && files.is_listed(&files.root) && files.error.is_none() {
        let what = if files.tree.is_filtering() { "No loaded file has this in its name" } else { "This folder is empty" };
        out = out.child(text(what).key("none").font(k.ty.text_xsmall).color(look.muted).wrap().px(PAD * 2.0).py(6.0));
    }
    let rows = col()
        .key("rows")
        .w_full()
        .px(PAD)
        .pb(PAD)
        .virtual_rows(
            count,
            ROW,
            move |s: &State, i| Cow::Borrowed(s.win(w).files.tree.visible_id(i).unwrap_or_default()),
            move |s: &State, i| tree_row(s, w, i, look, &kit),
        )
        .virtual_rows_version((files.tree.visible_version(), s.repos.version));
    out.child(
        col()
            .key("viewport")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .on_layout_tx(move |s: &mut State, r, tx| s.win_mut(w).files.tree.update_viewport(r[3], ROW, tx))
            .child(rows)
            .scroll_bar(k),
    )
}

fn tree_row(s: &State, w: WinId, i: usize, look: Look, k: &Kit) -> El {
    let files = &s.win(w).files;
    let Some((entry, r)) = files.tree.row(i).and_then(|(n, r)| Some((files.entries.get(n)?, r))) else { return el() };
    let Entry { path, name, parts, dir, empty, bare, repo, error } = entry;
    let pointed = files.menu.as_ref().is_some_and(|m| !m.favorite && m.path == *path);
    let mut out = TreeItemAria::from_row(&r).label(name).apply(line(id(path), r.depth, r.selected, pointed, look));
    out = match r.expanded {
        Some(open) if !empty => out.child(chevron(open, ICON, look)),
        // There is nothing to open here, or a filter leaves nothing.
        _ if *dir => out.child(look.art(&icons::FOLDER)),
        _ => out.child(look.art(icons::of(name)).key("icon").opacity(if parts[0].hidden { FADED } else { 1.0 })),
    };
    let font = if r.matched { k.ty.text_small_medium } else { k.ty.text_small };
    let ink = if r.selected || r.matched { k.c.text_base } else { look.ink };
    let shade = |hidden: bool| if hidden { ink.alpha(FADED) } else { ink };
    out = match &parts[..] {
        [one] => out.child(name_text(name, k).font(font).color(shade(one.hidden))),
        many => out.child(row().key("chips").grow(1.0).min_w(0.0).gap(3.0).center_y().children(many.iter().enumerate().map(|(i, p)| {
            let chip = row()
                .key(format!("chip-{i}"))
                .h(20.0)
                .px(6.0)
                .min_w(18.0)
                .shrink()
                .center_y()
                .radius(5.0)
                .fill(look.guide.alpha(0.16))
                .hover(look.chosen)
                .child(text(p.name.clone()).font(font).color(shade(p.hidden)).min_w(0.0).truncate_middle().a11y_hidden());
            // The last one is what the row itself opens.
            if i + 1 == many.len() {
                return chip;
            }
            let dir = p.path.clone();
            chip.role("button").focusable(false).label(format!("Open {} by itself", p.name)).on_press(move |s: &mut State, tx: &mut Tx| {
                tx.focus("files", false);
                s.win_mut(w).files.open_apart(&dir);
                s.list(w, dir.clone());
            })
        }))),
    };
    if parts.iter().any(|p| p.hidden) {
        out = out.help("Hidden in Finder");
    }
    if *empty {
        let what = if *bare || s.settings.hidden { "Empty" } else { "Only hidden files" };
        out = out.child(text(what).key("empty").font(k.ty.text_xsmall).color(look.muted.alpha(0.8)).shrink_by(0.0));
    }
    if let Some(root) = repo.clone() {
        out = out.child(
            row()
                .key("repo")
                .size(20.0, 20.0)
                .shrink_by(0.0)
                .center()
                .radius(5.0)
                .hover(look.chosen)
                .focusable(false)
                .role("button")
                .label("Git repository. Show it")
                .help("Git repository. Click to show it")
                .child(look.art(icons::of(".gitignore")))
                .on_press(move |s: &mut State| s.open_repo(w, &root)),
        );
    }
    if let Some(e) = error {
        out = out.child(text("Can't read").font(k.ty.text_xsmall).color(look.muted)).help(e.clone());
    }
    out = out.children(crate::repo::mark(s.mark(path), k));
    let (to, dir) = (path.clone(), *dir);
    out = out.child(star(path, s.settings.favorites.contains(path), look)).on_press(move |s: &mut State, tx: &mut Tx| {
        let key = id(&to);
        let open = s.win_mut(w).files.tree.click_row(&key, dir, Default::default());
        tx.focus("files", false);
        match open {
            Some(true) => s.unfold(w, &to),
            Some(false) => s.win_mut(w).files.closed(&to),
            None => s.open_row(w, &to, tx.mods().cmd),
        }
    });
    grips(out, w, path, name, if dir { Kind::Folder } else { Kind::File }, false)
}

/// An empty row with its lines for the levels above it.
pub fn line(key: String, depth: u32, chosen: bool, pointed: bool, look: Look) -> El {
    let mut out = row().key(key).w_full().h(ROW).pl(PAD + depth as f32 * STEP).pr(4.0).gap(GAP).center_y().radius(6.0).hover_group_pointer();
    out = match (chosen, pointed) {
        (true, _) => out.fill(look.chosen),
        (_, true) => out.fill(look.hover),
        _ => out.hover(look.hover),
    };
    if depth == 0 {
        return out;
    }
    // The lines show while the pointer is anywhere on the tree.
    let guides = (0..depth).map(|level| {
        let x = PAD + level as f32 * STEP + ICON / 2.0 - 0.5;
        el().key(format!("guide{level}")).pin(Some(x), Some(0.0), None, Some(0.0)).w(1.0).fill(look.guide).group_opacity(0.0, 1.0)
    });
    out.child(el().key("guides").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).hover_group_shared(look.group).a11y_hidden().children(guides))
}

/// The colour of the row in use, outside the tree.
pub fn chosen(k: &Kit) -> Color {
    Look::new(k).chosen
}

/// The icon of a file outside the tree.
pub fn file_icon(art: &'static icons::Art, k: &Kit) -> El {
    Look::new(k).art(art)
}

pub fn chevron(open: bool, size: f32, look: Look) -> El {
    icon(&icons::CHEVRON, size).key("chevron").color(look.muted).icon_rotation(if open { 0.0 } else { -std::f32::consts::FRAC_PI_2 }).a11y_hidden()
}

pub fn name_text(name: &str, k: &Kit) -> El {
    text(name).key("label").font(k.ty.text_small).grow(1.0).min_w(0.0).truncate_middle().help_when_truncated(name).a11y_hidden()
}

/// Shows on the row under the pointer.
fn star(path: &Path, on: bool, look: Look) -> El {
    let what = if on { "Remove from Favorites" } else { "Add to Favorites" };
    let to = path.to_owned();
    let glyph = if on { &rune_kit::glyphs::STAR_FILLED } else { &rune_kit::glyphs::STAR };
    row()
        .key("star")
        .size(22.0, 22.0)
        .center()
        .radius(5.0)
        .hover(look.hover)
        .group_opacity(0.0, 1.0)
        .focusable(false)
        .label(what)
        .role("button")
        .help(what)
        .child(icon(glyph, 14.0).color(look.muted))
        .on_press(move |s: &mut State| s.star(&to))
}

/// What rows in both lists do: they can be dragged, and have a menu.
fn grips(e: El, w: WinId, path: &Path, name: &str, kind: Kind, favorite: bool) -> El {
    let (drag, out, menu) = (path.to_owned(), path.to_owned(), path.to_owned());
    e.drag_out(move |_: &State| Some(crate::drag::file_item(out.clone())))
        .on_drag_payload(move |_: &State| Some(DragPayload::new(Dragged::File(drag.clone()))))
        .drag_preview_label(name)
        .on_secondary_press(move |s: &mut State, at: PointerPress, _| {
            s.win_mut(w).files.menu = Some(RowMenu { path: menu.clone(), kind, favorite, at });
        })
}

fn row_menu(s: &State, w: WinId, m: &RowMenu, k: &Kit) -> Vec<El> {
    let item = |name: &str, act: fn(&mut State, WinId, &Path, &mut Tx)| {
        let path = m.path.clone();
        MenuItem::new(name).on_select_tx(move |s: &mut State, tx: &mut Tx| {
            s.win_mut(w).files.menu = None;
            act(s, w, &path, tx);
        })
    };
    let starred = s.settings.favorites.contains(&m.path);
    let mut menu = context_menu("row-menu", el(), Some(m.at))
        .label("File actions")
        .focus_return("files")
        .on_close(move |s: &mut State| s.win_mut(w).files.menu = None);
    menu = match m.kind {
        Kind::File => {
            menu.item(item("Open", |s, w, p, _| s.open_row(w, p, false))).item(item("Open in New Tab", |s, w, p, _| s.load_in_tab(w, p))).separator()
        }
        Kind::Folder => {
            let menu = menu.item(item("Use as Root", |s, w, p, _| s.set_root(w, p.to_owned())));
            let repo = s.repo_at(&m.path).is_some_and(|r| r == m.path);
            let menu = if repo { menu.item(item("Show Repository", |s, w, p, _| s.open_repo(w, p))) } else { menu };
            menu.item(item("Compare with…", |s, w, p, tx| s.choose_compare(w, Some(p.to_owned()), tx))).separator()
        }
        Kind::Missing => menu,
    };
    menu = menu.item(item(if starred { "Remove from Favorites" } else { "Add to Favorites" }, |s, _, p, _| s.star(p))).separator();
    if m.kind == Kind::File {
        if let Some(open) = s.comparable(w).filter(|o| **o != m.path) {
            menu = menu.item(item(&format!("Compare with “{}”", file_name(open)), |s, w, p, _| {
                if let Some(open) = s.comparable(w).cloned() {
                    s.compare(w, &open, p);
                }
            }));
        }
        menu = menu.item(item("Compare with…", |s, w, p, tx| s.choose_compare(w, Some(p.to_owned()), tx)));
        menu = menu.item(item("Convert…", |s, w, p, _| s.ask_convert(w, vec![p.to_owned()]))).separator();
    }
    if m.kind != Kind::Missing {
        menu = menu.item(item("Reveal in Finder", |s, w, p, tx| {
            if let Err(e) = tx.reveal_path(p) {
                s.win_mut(w).files.error = Some(format!("Can't show {}: {e}", file_name(p)));
            }
        }));
    }
    menu = menu.item(item("Copy Path", |_, _, p, tx| tx.copy(id(p)))).item(item("Copy Name", |_, _, p, tx| tx.copy(file_name(p))));
    let mut out = Vec::new();
    let trigger = menu.build(k, &mut out);
    out.insert(0, trigger);
    out
}

fn foot(s: &State, w: WinId, k: &Kit) -> El {
    let win = s.win(w);
    let shown = s.pane(s.focused(w)).is_some_and(|p| p.settings);
    let gear = IconButton::new(&GEAR)
        .variant(IconButtonVariant::Ghost)
        .help("Settings")
        .shortcut(crate::keys::SETTINGS)
        .pressed(shown)
        .on_press(move |s: &mut State| s.open_settings(w));
    row()
        .key("side-foot")
        .w_full()
        .padding(PAD)
        .gap(PAD)
        .center_y()
        .child(
            TextInput::new(&win.files.filter)
                .placeholder("Filter files")
                .leading_icon(&rune_kit::glyphs::SEARCH)
                .leading_icon_size(14.0)
                .clear_button()
                .width(None)
                .on_edit(move |s: &mut State| &mut s.win_mut(w).files.filter)
                .on_change(move |s: &mut State, tx| s.filter_files(w, tx))
                .on_key_preview(move |s: &mut State, ev: &KeyEvent, tx| {
                    let clear = ev.key == Key::Escape && !s.win(w).files.filter.text.is_empty();
                    if clear {
                        s.win_mut(w).files.filter = rune::TextEdit::new("");
                        s.filter_files(w, tx);
                    }
                    clear
                })
                .build(k)
                .grow(1.0)
                .min_w(0.0)
                .key("file-filter"),
        )
        .child(gear.build(k).key("settings"))
}

fn tree_key(s: &mut State, w: WinId, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let files = &mut s.win_mut(w).files;
    let before = files.tree.cursor().map(|c| (c.to_owned(), files.tree.is_expanded(c)));
    let entries = &files.entries;
    match files.tree.handle_key(ev, &|i| entries[i].name.as_str(), tx) {
        TreeKey::Ignored => return false,
        TreeKey::Open(id) => s.open_row(w, Path::new(&id), ev.mods.cmd),
        TreeKey::Handled => {
            let Some((id, was)) = before else { return true };
            match (was, files.tree.is_expanded(&id)) {
                (false, true) => s.unfold(w, Path::new(&id)),
                (true, false) => files.closed(Path::new(&id)),
                _ => {}
            }
        }
    }
    true
}

impl State {
    /// Opens a file, or makes a folder the root of the panel.
    fn open_row(&mut self, w: WinId, path: &Path, new_tab: bool) {
        if new_tab { self.load_in_tab(w, path) } else { self.load(w, path) }
    }

    /// Reads a folder that has just been opened, and the ones that share its row.
    fn unfold(&mut self, w: WinId, dir: &Path) {
        for d in self.win(w).files.joined(dir) {
            self.list(w, d);
        }
    }

    /// Applies the filter field. The list starts at its top, or goes back to the open file.
    fn filter_files(&mut self, w: WinId, tx: &mut Tx) {
        let files = &mut self.win_mut(w).files;
        files.apply_filter();
        if !files.tree.is_filtering() {
            self.follow(w);
        } else if let Some(first) = files.tree.visible_id(0) {
            tx.scroll_into_view_in("files", first);
        }
    }

    fn star(&mut self, path: &Path) {
        if self.settings.favorites.iter().any(|f| f == path) {
            self.settings.favorites.retain(|f| f != path);
            self.save_settings();
        } else {
            self.keep(path, usize::MAX);
        }
    }

    /// Puts a file in the favorites before number `at`, or moves it there.
    fn keep(&mut self, path: &Path, at: usize) {
        files::place(&mut self.settings.favorites, path, at);
        self.save_settings();
        self.check_favorites();
    }

    /// Looks on a worker which favorites are folders and which are gone.
    pub fn check_favorites(&mut self) {
        let list = self.settings.favorites.clone();
        if !list.is_empty() {
            self.listing += 1;
            self.work(move || Done::Favorites(list.into_iter().map(|p| (p.clone(), files::kind(&p))).collect()));
        }
    }

    /// What a favorite is. Until a worker has looked, a name with an ending is taken for a file.
    fn kind_of(&self, w: WinId, path: &Path) -> Kind {
        let guess = if path.extension().is_some() { Kind::File } else { Kind::Folder };
        self.win(w).files.kinds.get(path).copied().unwrap_or(guess)
    }
}

static UP: Icon = Icon {
    name: "ab-up",
    view: 16.0,
    body: r#"<path d="M8 13V3.5M3.75 7.5L8 3.25L12.25 7.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

pub static GEAR: Icon = Icon {
    name: "ab-gear",
    view: 16.0,
    body: r#"<path d="M6.75 3.47L6.98 1.68L9.02 1.68L9.25 3.47L10.32 3.91L11.75 2.81L13.19 4.25L12.09 5.68L12.53 6.75L14.32 6.98L14.32 9.02L12.53 9.25L12.09 10.32L13.19 11.75L11.75 13.19L10.32 12.09L9.25 12.53L9.02 14.32L6.98 14.32L6.75 12.53L5.68 12.09L4.25 13.19L2.81 11.75L3.91 10.32L3.47 9.25L1.68 9.02L1.68 6.98L3.47 6.75L3.91 5.68L2.81 4.25L4.25 2.81L5.68 3.91Z" stroke="currentColor" stroke-linejoin="round" fill="none"/><circle cx="8" cy="8" r="2" stroke="currentColor" fill="none"/>"#,
};
