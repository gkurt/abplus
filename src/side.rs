//! The side panel: favorites, and a folder tree. Clicking a file opens it, and dragging one onto the panels splits them.
//! The rows follow Pierre's trees (https://trees.software) in measures and colours.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::thread;
use std::time::Duration;

use rune::{Color, Drag, El, Icon, Key, KeyEvent, Mods, PayloadHoverPhase, Phase, Tx, col, el, icon, row, text};
use rune_kit::headless::tree::{TreeItemAria, TreeKey, aria_tree};
use rune_kit::{IconButton, IconButtonVariant, Kit, Menu, MenuItem, ScrollBar, SegmentedControl, Spinner, legible};

use crate::crumbs::{self, Go, place_name};
use crate::drag::click_mods;
use crate::fileops::{From, grips};
use crate::files::{self, Entry, Kind, id};
use crate::pane::{Pane, next_version};
use crate::search::Part;
use crate::system::home;
use crate::view::{Fades, Tone, banner, panel_button, theme_button};
use crate::window::WinId;
use crate::{APP, Done, Dragged, State};
use crate::{checkouts, commands, fileops, folder_icons, icons, theme};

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
/// How far the pointer goes before a press on an icon is a drag.
const SLACK: f32 = 4.0;
/// How long the arrow keys have to rest before the panel follows.
const PAUSE: Duration = Duration::from_millis(80);
/// Letters typed within this time belong to one name.
const TYPING: Duration = Duration::from_millis(1000);

/// The colours of rows with files.
#[derive(Clone, Copy)]
pub struct Look {
    dark: bool,
    /// Icons need to be told apart from this, in themes that they were not drawn for.
    back: Option<Color>,
    folder: Option<Color>,
    pub ink: Color,
    pub muted: Color,
    guide: Color,
    pub hover: Color,
    chosen: Color,
    accent: Color,
    /// The lines for the levels show while the pointer is on this.
    pub group: &'static str,
}

impl Look {
    pub fn new(k: &Kit) -> Look {
        let h = theme::hues(k);
        Look {
            dark: k.dark,
            back: h.folder.map(|_| k.c.bg_base),
            folder: h.folder,
            ink: h.row_ink,
            muted: h.row_muted,
            guide: h.row_muted.alpha(0.25),
            hover: h.row_hover,
            chosen: h.row_chosen,
            accent: h.row_accent,
            group: "files",
        }
    }

    pub fn chosen(&self) -> Color {
        self.chosen
    }

    fn icon_ink(&self, art: &icons::Art) -> Color {
        let own = Color::srgb(if self.dark { art.dark } else { art.light });
        let own = self.folder.filter(|_| art.light == folder_icons::BLUE).unwrap_or(own);
        self.back.map_or(own, |back| legible(own, back, 3.0))
    }

    pub fn art(&self, art: &'static icons::Art) -> El {
        self.art_of(art, ICON)
    }

    pub fn art_of(&self, art: &'static icons::Art, size: f32) -> El {
        icon(&art.icon, size).color(self.icon_ink(art)).a11y_hidden()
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
        .children(commands::menu_button(s, w, k, layer))
        .child(el().grow(1.0))
        .child(gear(s, w, k))
        .child(theme_button(s, k))
        .child(panel_button(w, k));
    let mut out = col()
        .key("side")
        .w_full()
        .h_full()
        .min_w(0.0)
        .fill(k.c.bg_base)
        .child(head)
        .child(favorites(s, w, look, k))
        .child(smart_folders(s, w, look, k))
        .child(lists(s, w, k));
    let checkouts = s.win(w).checkouts;
    if !checkouts {
        out = out.child(place(s, w, look, k, layer).children(crate::repo::side_row(s, w, k)));
    }
    if let Some(e) = &files.error {
        out = out.child(banner(Tone::Problem, e, k).on_close(move |s: &mut State| s.win_mut(w).files.error = None).build(k).key("error"));
    }
    out.child(if checkouts { checkouts::view(s, w, look, k) } else { tree(s, w, look, k) }).children(fileops::doing(s, w, k))
}

/// What the panel lists: the files of a folder, or all Git repositories.
fn lists(s: &State, w: WinId, k: &Kit) -> El {
    let on = usize::from(s.win(w).checkouts);
    let pick = SegmentedControl::new(&["Files", "Repositories"], Some(on))
        .key("lists")
        .label("What the side panel lists")
        .width(None)
        .on_pick(move |s: &mut State, i, _| s.show_checkouts(w, i == 1));
    row().key("lists-row").w_full().px(PAD).pt(2.0).pb(6.0).child(pick.build(k).w_full())
}

/// The folder that the tree shows, in a row that differs from those of its files. The folders around it are above, as far as they fit, and
/// its menu has all of them.
fn place(s: &State, w: WinId, look: Look, k: &Kit, layer: &mut Vec<El>) -> El {
    let files = &s.win(w).files;
    let (name, art) = (place_name(&files.root), look.art(folder_icons::of(&files.root, true)));
    let button = row()
        .key("root-name")
        .h(ROW - 4.0)
        .min_w(0.0)
        .shrink()
        .px(PAD)
        .gap(GAP)
        .center_y()
        .radius(6.0)
        .hover(look.hover)
        .child(art.shrink_by(0.0))
        .child(text(name).key("name").font(k.ty.body_medium).color(k.c.text_base).min_w(0.0).truncate_middle())
        .child(icon(&icons::CHEVRON, 10.0).color(look.muted).shrink_by(0.0));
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
        menu = menu.item(MenuItem::new(place_name(&dir)).key(id(&dir)).lead(look.art(folder_icons::of(&dir, here))).checked(here).on_select(
            move |s: &mut State| {
                s.win_mut(w).files.places = false;
                if !here {
                    s.set_root(w, dir.clone());
                }
            },
        ));
    }
    menu = menu.separator().item(MenuItem::new("Choose Folder…").shortcut("⇧⌘O").on_select_tx(move |s: &mut State, tx: &mut Tx| {
        s.win_mut(w).files.places = false;
        s.choose_folder(w, tx);
    }));
    let go: Go = Rc::new(move |s, dir, first, _| {
        s.set_root(w, dir.to_owned());
        s.win_mut(w).files.shown_from = Some(first.to_owned());
    });
    let all: Go = Rc::new(move |s, _, _, _| s.win_mut(w).files.places = true);
    let back = back_button(files.before.last().map(|p| place_name(p)), k).on_press(move |s: &mut State| s.root_back(w));
    let room = s.settings.panel_width - 4.0 * PAD - 26.0;
    let around = crumbs::before(&crumbs::steps(&files.root), room, k.ty.text_xsmall, look, &go, Some(all), files.shown_from.as_deref());
    let around = (!around.is_empty()).then(|| row().key("around").w_full().h(crumbs::HEIGHT).px(PAD * 2.0 - crumbs::PAD).center_y().children(around));
    let root = row()
        .key("root")
        .w_full()
        .px(PAD)
        .gap(2.0)
        .center_y()
        .child(row().key(crumbs::key(&files.root)).grow(1.0).min_w(0.0).center_y().child(menu.build(k, layer)))
        .child(back.build(k).key("back"))
        .child(search_button(s, w, Part::All, k));
    head(k).key("place").py(5.0).gap(1.0).children(around).child(root)
}

/// The box of a heading over a list, which sets it apart from the rows.
pub fn head(k: &Kit) -> El {
    let line = |key: &str| el().key(key).h(1.0).fill(k.c.border_muted).a11y_hidden();
    col().w_full().shrink_by(0.0).fill(k.c.page).child(line("above").pin(Some(0.0), Some(0.0), Some(0.0), None)).child(line("below").pin(
        Some(0.0),
        None,
        Some(0.0),
        Some(0.0),
    ))
}

/// Opens the page that searches, at one of its lists.
pub fn search_button(s: &State, w: WinId, part: Part, k: &Kit) -> El {
    let folder = s.win(w).files.root.clone();
    IconButton::new(&crate::search::IN_FILES)
        .variant(IconButtonVariant::Ghost)
        .help(if part == Part::Repos { "Search repositories" } else { "Search" })
        .shortcut(if part == Part::Repos { "" } else { crate::keys::SEARCH })
        .on_press(move |s: &mut State, tx: &mut Tx| s.search(w, Some(&folder), Some(part), tx))
        .build(k)
        .key("search")
}

/// What is being typed to go to a name, over the list.
pub fn typed(s: &State, w: WinId, top: f32, k: &Kit) -> Option<El> {
    let t = s.win(w).files.typed.as_ref()?;
    let ink = if t.place.is_some() { k.c.text_base } else { k.c.danger.fg };
    let say = t.place.map_or("No match".to_owned(), |(at, of)| format!("{at} of {of}"));
    let words = text(t.text.clone()).font(k.ty.text_small_medium).color(ink).min_w(0.0).truncate_head();
    Some(
        row()
            .key("typed")
            .pin(None, Some(top), Some(PAD * 2.0), None)
            .max_w(200.0)
            .h(28.0)
            .px(10.0)
            .gap(6.0)
            .center_y()
            .radius(7.0)
            .fill(k.c.page)
            .border(1.0, k.c.border_base)
            .shadow(3.0, 12.0, Color::BLACK.alpha(0.18))
            .role("status")
            .label(format!("{}, {say}", t.text))
            .child(icon(&rune_kit::glyphs::SEARCH, 13.0).color(k.c.icon_muted).shrink_by(0.0))
            .child(words)
            .child(text(say).font(k.ty.text_xsmall).color(k.c.text_muted).nowrap().shrink_by(0.0)),
    )
}

/// `to` is the name of what it leads to.
pub fn back_button(to: Option<String>, _: &Kit) -> IconButton {
    let help = to.as_ref().map_or("Nothing to go back to".to_owned(), |to| format!("Back to {to}"));
    IconButton::new(&BACK).variant(IconButtonVariant::Ghost).help(help).disabled(to.is_none())
}

fn smart_folders(s: &State, w: WinId, look: Look, k: &Kit) -> El {
    let list = &s.settings.smart_folders;
    let active = s.pane(s.focused(w)).and_then(|p| p.smart.as_ref());
    let head = row()
        .w_full()
        .h(26.)
        .center_y()
        .px(PAD)
        .radius(6.)
        .hover_fill(look.hover)
        .role("button")
        .label("New Smart Folder")
        .key("smart-new")
        .child(text("Smart Folders").font(k.ty.text_xsmall_medium).color(look.muted).grow(1.))
        .child(text("+").font(k.ty.body_medium).color(look.muted))
        .on_press(move |s: &mut State| {
            let root = s.win(w).files.root.clone();
            s.open_smart(w, "", &root)
        });
    let mut out = col().key("smart-folders").w_full().px(PAD).pb(6.).child(head);
    if !list.is_empty() {
        let rows = list.iter().map(|f| {
            let (name, root) = (f.name.clone(), f.root.clone());
            let item = row()
                .w_full()
                .h(ROW)
                .center_y()
                .gap(6.)
                .px(PAD)
                .radius(6.)
                .hover_fill(look.hover)
                .role("button")
                .label(name.clone())
                .key(format!("smart-{name}"))
                .child(icon(&rune_kit::glyphs::SEARCH, 13.).color(k.c.icon_muted))
                .child(text(name.clone()).font(k.ty.text_small).color(k.c.text_base).min_w(0.).truncate_middle())
                .on_press(move |s: &mut State| s.open_smart(w, &name, &root));
            if active == Some(&f.name) { item.fill(look.chosen()) } else { item }
        });
        out = out.child(col().key("smart-list").w_full().h((list.len() as f32).min(5.) * ROW).scrolls().children(rows).scroll_bar(k));
    }
    out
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
            .child(text("Drop files or folders here").font(k.ty.text_xsmall).color(look.muted).wrap().w_full());
        return out.child(drop_zone(lit(hint), w, |_| 0));
    }
    let mut rows = col().key("rows").w_full().children(list.iter().map(|path| favorite(s, w, path, look, k)));
    if let Some(at) = files.drop_at {
        let y = at.min(list.len()) as f32 * ROW - 1.0;
        rows = rows.child(el().key("drop-line").pin(Some(PAD), Some(y.max(0.0)), Some(PAD), None).h(2.0).radius(1.0).fill(look.accent).a11y_hidden());
    }
    let height = (list.len() as f32).min(MOST) * ROW;
    out.child(
        col().key("favorites-list").w_full().h(height).scrolls().child(drop_zone(rows, w, |y| (y / ROW).round().max(0.0) as usize)).scroll_bar(k),
    )
}

/// Takes files dragged from the tree, or favorites that change places. `at` turns a height into a place in the list.
fn drop_zone(e: El, w: WinId, at: impl Fn(f32) -> usize + Copy + 'static) -> El {
    e.accepts_payload(|_: &State, p| matches!(p.downcast_ref(), Some(Dragged::Files(_))))
        .on_payload_hover(move |s: &mut State, h, _| {
            let at = h.point().filter(|_| h.phase() != PayloadHoverPhase::Leave).map(|p| at(p.y));
            s.win_mut(w).files.drop_at = at;
        })
        .on_payload_drop(move |s: &mut State, p, point, _| {
            if let Some(Dragged::Files(all)) = p.downcast_ref() {
                // Each goes before the last one, so that they keep their order.
                all.iter().rev().for_each(|path| s.keep_favorite(path, at(point.y)));
            }
        })
}

fn favorite(s: &State, w: WinId, path: &Path, look: Look, k: &Kit) -> El {
    let (name, kind) = (place_name(path), s.kind_of(w, path));
    let missing = kind == Kind::Missing;
    let art = if kind == Kind::Folder { folder_icons::of(path, false) } else { icons::of(&name) };
    let pointed = s.win(w).menu.as_ref().is_some_and(|m| m.from == From::Favorites && m.path == path);
    let mut out = line(format!("favorite:{}", path.display()), 0, false, pointed, look)
        .label(name.clone())
        .child(look.art(art).key("icon").opacity(if missing { 0.4 } else { 1.0 }))
        .child(name_text(&name, k).color(if missing { look.muted.alpha(0.6) } else { look.ink }))
        .child(star(path, look));
    if missing {
        out = out.help(format!("{} does not exist", path.display()));
    } else {
        let to = path.to_owned();
        out = out.role("button").on_press(move |s: &mut State, tx: &mut Tx| {
            let dir = kind == Kind::Folder;
            if tx.mods().cmd || tx.mods().alt {
                s.open_kept(w, &to);
            } else if dir {
                s.set_root(w, to.clone());
            } else {
                s.peek(w, &to, false);
            }
        });
    }
    grips(out, w, path, &name, kind, From::Favorites)
}

fn tree(s: &State, w: WinId, look: Look, k: &Kit) -> El {
    let files = &s.win(w).files;
    let (count, kit) = (files.tree.visible_len(), k.clone());
    let mut out = aria_tree(col().key("files"), Some("Files"), true, files.tree.cursor())
        .w_full()
        .grow(1.0)
        .min_h(60.0)
        .hover_group_shared("files")
        .accepts_payload(|_: &State, p| matches!(p.downcast_ref(), Some(Dragged::Files(_))))
        .on_payload_drop(move |s: &mut State, p, _, _| {
            if let Some(Dragged::Files(all)) = p.downcast_ref()
                && let Some(first) = all.first()
            {
                s.drop_on_tree(w, first);
            }
        })
        .on_drop_files(move |s: &mut State, files, _| {
            if let Some(first) = files.first() {
                s.drop_on_tree(w, first);
            }
        })
        .on_key(move |s: &mut State, ev, tx| tree_key(s, w, ev, tx));
    if count == 0 && files.is_listed(&files.root) && files.error.is_none() {
        out = out.child(text("This folder is empty").key("none").font(k.ty.text_xsmall).color(look.muted).wrap().px(PAD * 2.0).py(6.0));
    }
    let rows = col()
        .key("rows")
        .w_full()
        .px(PAD)
        .py(PAD)
        .virtual_rows(
            count,
            ROW,
            move |s: &State, i| Cow::Borrowed(s.win(w).files.tree.visible_id(i).unwrap_or_default()),
            move |s: &State, i| tree_row(s, w, i, look, &kit),
        )
        .virtual_rows_version((files.tree.visible_version(), s.repos.version, s.win(w).acting.len()));
    out.child(
        col()
            .key("viewport")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scrolls()
            .on_layout_tx(move |s: &mut State, r, tx| s.win_mut(w).files.tree.update_viewport(r[3], ROW, tx))
            .child(rows)
            .scroll_bar(k),
    )
    .children(typed(s, w, 6.0, k))
}

fn tree_row(s: &State, w: WinId, i: usize, look: Look, k: &Kit) -> El {
    let files = &s.win(w).files;
    let Some((entry, r)) = files.tree.row(i).and_then(|(n, r)| Some((files.entries.get(n)?, r))) else { return el() };
    let Entry { path, name, parts, dir, empty, bare, repo, error } = entry;
    let pointed = s.win(w).menu.as_ref().is_some_and(|m| m.from == From::Tree && m.path == *path);
    let mut out = TreeItemAria::from_row(&r).label(name).apply(line(id(path), r.depth, r.selected, pointed, look));
    if r.selected {
        // Selected rows that touch are one shape.
        let corner = |j: Option<usize>| if j.and_then(|j| files.tree.visible_id(j)).is_some_and(|id| files.tree.is_selected(id)) { 0.0 } else { 6.0 };
        let (top, bottom) = (corner(i.checked_sub(1)), corner(Some(i + 1)));
        out = out.corners([top, top, bottom, bottom]);
    }
    let last = parts.last().expect("a row stands for something");
    let art = if *dir { folder_icons::of(path, r.expanded == Some(true) && !empty) } else { icons::of(name) };
    let going = s.win(w).is_going(path);
    let art = look.art(art).opacity(if last.hidden { FADED } else { 1.0 });
    out = out.child(match going {
        true => Spinner::new().size(ICON).build(k).key("going"),
        false => handle(w, i, path, *dir, art),
    });
    let font = k.ty.text_small;
    let ink = if r.selected { k.c.text_base } else { look.ink };
    let ink = if going { ink.alpha(FADED) } else { ink };
    let mut names = row().key("names").grow(1.0).min_w(0.0).center_y();
    if parts.len() > 1 {
        let after = if *empty { 40.0 } else { 0.0 } + if repo.is_some() { 26.0 } else { 0.0 } + 14.0;
        let before = 4.0 * PAD + r.depth as f32 * STEP + ICON + GAP;
        let room = s.settings.panel_width - before - after - crumbs::wide(&last.name, font);
        let own = path.clone();
        let go: Go = Rc::new(move |s, dir, _, tx| {
            tx.focus("files", false);
            if s.adds_row(w, &own, click_mods(tx)) {
                return;
            }
            s.win_mut(w).files.open_apart(dir);
            s.list(w, dir.to_owned());
            s.show_first(w, dir);
        });
        names = names.children(crumbs::before(parts, room, font, look, &go, None, None));
        out = out.help(name.clone());
    }
    let shown = text(last.name.clone()).key("label").font(font).color(if last.hidden { ink.alpha(FADED) } else { ink });
    let shown = shown.grow(1.0).min_w(0.0).truncate_middle().a11y_hidden();
    out = out.child(names.child(if parts.len() > 1 { shown.pl(3.0) } else { shown.help_when_truncated(last.name.clone()) }));
    if parts.len() == 1 && last.hidden {
        out = out.help(format!("{name} is hidden in Finder"));
    }
    if *empty {
        let what = if *bare || s.settings.hidden { "Empty" } else { "Only hidden files" };
        out = out.child(text(what).key("empty").font(k.ty.text_xsmall).color(look.muted.alpha(0.8)).shrink_by(0.0));
    }
    if let Some(root) = repo.clone() {
        let own = path.clone();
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
                .label("Show the Git repository")
                .help("Show the Git repository")
                .child(look.art(icons::of(".gitignore")))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    if !s.adds_row(w, &own, click_mods(tx)) {
                        s.open_repo(w, &root);
                    }
                }),
        );
    }
    if let Some(e) = error {
        out = out.child(text("Can't read").font(k.ty.text_xsmall).color(look.muted)).help(e.clone());
    }
    out = out.children(crate::repo::mark(s.mark(path), k));
    let (to, kept, dir) = (path.clone(), path.clone(), *dir);
    out = out
        .on_press(move |s: &mut State, tx: &mut Tx| {
            tx.focus("files", false);
            s.click_row(w, &to, dir, click_mods(tx));
        })
        .on_double_press(move |s: &mut State, tx: &mut Tx| {
            if click_mods(tx).cmd || click_mods(tx).shift {
                return;
            }
            if dir {
                s.fold(w, &kept, false);
                return s.open_kept(w, &kept);
            }
            if !s.pick(w, &kept) {
                s.keep_tab(w);
            }
        });
    out = out.children(files.above(path).zip((0..r.depth).rev()).map(|(folder, level)| rail(w, path, folder, level, look)));
    let label = if r.selected { fileops::drag_label(s, w, path, name, From::Tree) } else { name.clone() };
    grips(out, w, path, &label, if dir { Kind::Folder } else { Kind::File }, From::Tree)
}

/// The icon of a row. A click opens and closes a folder in the tree, while the rest of the row also shows it in a panel. A drag selects
/// the rows that it passes.
fn handle(w: WinId, i: usize, path: &Path, dir: bool, art: El) -> El {
    let path = path.to_owned();
    row().key("icon").w(ICON).h(ROW).shrink_by(0.0).center_y().focusable(false).child(art).on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
        let mods = d.press_mods();
        let files = &mut s.win_mut(w).files;
        match d.phase {
            Phase::Down => files.sweep = None,
            Phase::Move => {
                if files.sweep.is_none() && d.dx.hypot(d.dy) > SLACK {
                    tx.focus("files", false);
                    files.preview = None;
                    files.sweep_from(i, mods.cmd || mods.shift);
                }
                let by = (d.y / ROW).floor() as isize;
                if let Some(to) = files.sweep_to(i.saturating_add_signed(by)) {
                    tx.scroll_into_view_in("files", to);
                }
            }
            Phase::Up if files.sweep.take().is_some() || d.cancelled => {}
            Phase::Up => {
                tx.focus("files", false);
                let plain = !(mods.cmd || mods.shift || mods.alt);
                if dir && plain {
                    let open = files.tree.is_expanded(&id(&path));
                    s.fold(w, &path, open);
                } else if plain && d.clicks > 1 {
                    if !s.pick(w, &path) {
                        s.keep_tab(w);
                    }
                } else {
                    s.click_row(w, &path, dir, mods);
                }
            }
        }
    })
}

/// The part of a row on the line of an open folder above it. A click closes that folder.
fn rail(w: WinId, path: &Path, folder: &Path, level: u32, look: Look) -> El {
    let (own, closed) = (path.to_owned(), folder.to_owned());
    let line = el().key("line").pin(Some(ICON / 2.0 - 1.0), Some(0.0), None, Some(0.0)).w(2.0).fill(Color::TRANSPARENT).group_fill(look.muted);
    el().key(format!("rail{level}"))
        .pin(Some(PAD + level as f32 * STEP), Some(0.0), None, Some(0.0))
        .w(ICON)
        .hover_group_shared(format!("rail:{}", folder.display()))
        .focusable(false)
        .a11y_hidden()
        .child(line)
        .on_press(move |s: &mut State, tx: &mut Tx| {
            tx.focus("files", false);
            if s.adds_row(w, &own, click_mods(tx)) {
                return;
            }
            s.fold(w, &closed, true);
            // The row of the folder can be above what is on screen.
            let files = &mut s.win_mut(w).files;
            let row = id(files.row_of(&closed));
            files.tree.reveal(&row, tx);
        })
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
fn star(path: &Path, look: Look) -> El {
    let what = "Remove from Favorites";
    let to = path.to_owned();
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
        .child(icon(&rune_kit::glyphs::STAR_FILLED, 14.0).color(look.muted))
        .on_press(move |s: &mut State| s.star(&to))
}

fn gear(s: &State, w: WinId, k: &Kit) -> El {
    let shown = s.pane(s.focused(w)).is_some_and(|p| p.settings);
    IconButton::new(&GEAR)
        .help("Settings")
        .shortcut(crate::keys::SETTINGS)
        .pressed(shown)
        .on_press(move |s: &mut State| s.open_settings(w))
        .build(k)
        .key("settings")
}

fn tree_key(s: &mut State, w: WinId, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if s.history_key(w, ev) {
        return true;
    }
    let files = &mut s.win_mut(w).files;
    let before = files.tree.cursor().map(|c| (c.to_owned(), files.tree.is_expanded(c)));
    if let Some((id, _)) = &before
        && fileops::takes(ev)
        && s.file_key(w, &s.together(w, From::Tree, Path::new(id)), ev, tx)
    {
        return true;
    }
    let files = &mut s.win_mut(w).files;
    if ev.key == Key::Escape && (files.typed.take().is_some() || files.pick_one()) {
        return true;
    }
    if ev.key == Key::Enter && !ev.mods.alt {
        let all = files.picked();
        if all.len() > 1 {
            s.open_all(w, &all);
            return true;
        }
    }
    if let Key::Text(letter) = &ev.key
        && !(ev.mods.cmd || ev.mods.ctrl || ev.mods.alt)
        && (letter != " " || files.typed.is_some())
    {
        let names: Vec<String> = (0..files.tree.visible_len())
            .map(|i| files.tree.row(i).and_then(|r| files.entries.get(r.0)).map_or(String::new(), |e| e.name.clone()))
            .collect();
        let at = files.tree.cursor().and_then(|c| (0..names.len()).find(|i| files.tree.visible_id(*i) == Some(c)));
        if let Some(row) = s.type_letter(w, &names, at, letter) {
            let tree = &mut s.win_mut(w).files.tree;
            let to = tree.visible_id(row).unwrap_or_default().to_owned();
            tree.select(&to);
            tree.reveal(&to, tx);
        }
        return true;
    }
    let entries = &files.entries;
    match files.tree.handle_key(ev, &|i| entries[i].name.as_str(), tx) {
        TreeKey::Ignored => return false,
        TreeKey::Open(id) => {
            if ev.mods.cmd || ev.mods.alt {
                s.open_kept(w, Path::new(&id));
            } else if !s.pick(w, Path::new(&id)) {
                s.peek(w, Path::new(&id), false);
            }
        }
        TreeKey::Handled => {
            let Some((id, was)) = before else { return true };
            let open = files.tree.is_expanded(&id);
            if was != open {
                s.fold(w, Path::new(&id), !open);
            }
            if ev.key == Key::Enter {
                s.peek(w, Path::new(&id), true);
            }
            if matches!(ev.key, Key::Up | Key::Down) && !ev.mods.shift {
                s.preview_next(w, Path::new(&id));
            }
        }
    }
    true
}

/// Goes on from the letters `before` with one more: to the next name that starts with all of them, after row `at` when nothing was typed yet.
/// A letter that no name goes on with, but that repeats the ones before, leads to the next name with those. Returns the letters that were
/// searched for, and the row.
pub fn type_on(names: &[impl AsRef<str>], at: Option<usize>, before: &str, letter: &str) -> (String, Option<usize>) {
    let letter = letter.to_lowercase();
    let find = |start: &str, from: usize| {
        let all = names.len();
        (0..all).map(|i| (from + i) % all).find(|i| names[*i].as_ref().to_lowercase().starts_with(start))
    };
    let next = at.map_or(0, |i| i + 1);
    let longer = format!("{before}{letter}");
    let from = if before.is_empty() { next } else { at.unwrap_or(0) };
    if let Some(row) = find(&longer, from) {
        return (longer, Some(row));
    }
    let again = !before.is_empty() && before.chars().all(|c| letter.starts_with(c));
    match find(before, next).filter(|_| again) {
        Some(row) => (before.to_owned(), Some(row)),
        None => (longer, None),
    }
}

impl State {
    /// Goes to a name with one more letter, and shows the letters until nothing was typed for a while. Returns the row.
    pub fn type_letter(&mut self, w: WinId, names: &[impl AsRef<str>], at: Option<usize>, letter: &str) -> Option<usize> {
        let before = self.win_mut(w).files.typed.take().map_or(String::new(), |t| t.text);
        let (text, row) = type_on(names, at, &before, letter);
        let place = row.map(|row| {
            let with = |some: &[_]| some.iter().filter(|n: &&_| AsRef::<str>::as_ref(*n).to_lowercase().starts_with(&text)).count();
            (with(&names[..=row]), with(names))
        });
        self.show_typed(w, text, place);
        row
    }

    fn show_typed(&mut self, w: WinId, text: String, place: Option<(usize, usize)>) {
        let ticket = next_version();
        self.win_mut(w).files.typed = Some(files::Typed { text, place, ticket });
        let Some(app) = APP.get().cloned().filter(|_| !cfg!(feature = "tooling")) else { return };
        thread::spawn(move || {
            thread::sleep(TYPING);
            app.update(move |s, _| {
                let files = &mut s.win_mut(w).files;
                if files.typed.as_ref().is_some_and(|t| t.ticket == ticket) {
                    files.typed = None;
                }
            });
        });
    }

    /// Shows a folder, unless a file or folder is on screen already.
    fn show_first(&mut self, w: WinId, dir: &Path) {
        if self.pane(self.focused(w)).and_then(Pane::path).is_none() {
            self.peek(w, dir, true);
        }
    }

    /// A click on a row with the keys that were held.
    fn click_row(&mut self, w: WinId, path: &Path, dir: bool, mods: Mods) {
        let files = &mut self.win_mut(w).files;
        if mods.alt {
            files.tree.select(&id(path));
            return self.open_kept(w, path);
        }
        if !self.adds_row(w, path, mods) {
            self.press_row(w, path, dir);
        }
    }

    /// Selects a row with those that are selected already, for a click with Cmd or Shift. Such a click opens nothing, wherever on the row it is.
    fn adds_row(&mut self, w: WinId, path: &Path, mods: Mods) -> bool {
        let adds = mods.cmd || mods.shift;
        if adds {
            let files = &mut self.win_mut(w).files;
            files.preview = None;
            files.tree.click(&id(path), mods);
        }
        adds
    }

    /// A click on a row. It shows a file, and opens or closes a folder in the tree.
    pub fn press_row(&mut self, w: WinId, path: &Path, dir: bool) {
        self.win_mut(w).files.preview = None;
        let tree = &mut self.win_mut(w).files.tree;
        let key = id(path);
        let was_open = tree.is_expanded(&key);
        tree.select(&key);
        if !dir {
            return self.peek(w, path, false);
        }
        self.fold(w, path, was_open);
        self.show_first(w, path);
    }

    /// Closes or opens a folder's row.
    pub fn fold(&mut self, w: WinId, dir: &Path, closed: bool) {
        self.win_mut(w).files.tree.set_expanded(&id(dir), !closed);
        if closed {
            let tree = &mut self.win_mut(w).files.tree;
            let inside: Vec<String> = tree.selected().filter(|i| tree.is_descendant(&id(dir), i)).map(str::to_owned).collect();
            if !inside.is_empty() {
                let at = tree.cursor().filter(|c| !inside.iter().any(|i| i == c)).map_or_else(|| id(dir), str::to_owned);
                let kept: Vec<String> = tree.selected().filter(|i| !inside.iter().any(|x| x == i)).map(str::to_owned).collect();
                tree.select(&at);
                kept.iter().chain([&at]).for_each(|i| tree.set_selected(i, true));
            }
            self.win_mut(w).files.closed(dir);
        } else {
            self.unfold(w, dir);
        }
    }

    /// The arrow keys in the tree also change what the panel shows, when it shows the row they start from. A held key loads only the last row.
    fn preview_next(&mut self, w: WinId, from: &Path) {
        let row = self.win(w).files.entries.iter().find(|e| e.path == from);
        // A row can stand for several folders.
        let is_it = |p: &PathBuf| p == from || row.is_some_and(|r| r.parts.iter().any(|x| x.path == *p));
        let shown = self.pane(self.focused(w)).and_then(|p| p.path()).is_some_and(is_it);
        let Some(next) = self.win(w).files.tree.cursor().map(PathBuf::from) else { return };
        if !(shown || self.win(w).files.preview.is_some()) || next == from {
            return;
        }
        let ticket = next_version();
        self.win_mut(w).files.preview = Some(ticket);
        let show = move |s: &mut State| {
            if s.win(w).files.preview == Some(ticket) {
                s.win_mut(w).files.preview = None;
                s.peek(w, &next, next.is_dir());
            }
        };
        let Some(app) = APP.get().cloned().filter(|_| !cfg!(feature = "tooling")) else { return show(self) };
        thread::spawn(move || {
            thread::sleep(PAUSE);
            app.update(move |s, _| show(s));
        });
    }

    /// Reads a folder that has just been opened, and the ones that share its row.
    fn unfold(&mut self, w: WinId, dir: &Path) {
        for d in self.win(w).files.joined(dir) {
            self.list(w, d);
        }
    }

    pub fn star(&mut self, path: &Path) {
        if self.settings.favorites.iter().any(|f| f == path) {
            self.settings.favorites.retain(|f| f != path);
            self.save_settings();
        } else {
            self.keep_favorite(path, usize::MAX);
        }
    }

    pub fn star_all(&mut self, paths: &[PathBuf]) {
        for path in paths {
            if !self.settings.favorites.contains(path) {
                self.keep_favorite(path, usize::MAX);
            }
        }
    }

    /// Puts a file in the favorites before number `at`, or moves it there.
    fn keep_favorite(&mut self, path: &Path, at: usize) {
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

static BACK: Icon = Icon {
    name: "ab-back",
    view: 16.0,
    body: r#"<path d="M13 8H3.5M7.5 3.75L3.25 8L7.5 12.25" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

pub static GEAR: Icon = Icon {
    name: "ab-gear",
    view: 16.0,
    body: r#"<path d="M6.75 3.47L6.98 1.68L9.02 1.68L9.25 3.47L10.32 3.91L11.75 2.81L13.19 4.25L12.09 5.68L12.53 6.75L14.32 6.98L14.32 9.02L12.53 9.25L12.09 10.32L13.19 11.75L11.75 13.19L10.32 12.09L9.25 12.53L9.02 14.32L6.98 14.32L6.75 12.53L5.68 12.09L4.25 13.19L2.81 11.75L3.91 10.32L3.47 9.25L1.68 9.02L1.68 6.98L3.47 6.75L3.91 5.68L2.81 4.25L4.25 2.81L5.68 3.91Z" stroke="currentColor" stroke-linejoin="round" fill="none"/><circle cx="8" cy="8" r="2" stroke="currentColor" fill="none"/>"#,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_letters_lead_to_a_name() {
        let names = ["api", "app", "Archive", "bin", "main.rs", "Makefile", "Öl.txt"];
        let to = |at: Option<usize>, before: &str, letter: &str| type_on(&names, at, before, letter);
        assert_eq!(to(None, "", "a"), ("a".into(), Some(0)));
        assert_eq!(to(Some(0), "a", "a"), ("a".into(), Some(1)), "the same letter again is the next name");
        assert_eq!(to(Some(2), "a", "a"), ("a".into(), Some(0)), "and starts over");
        assert_eq!(to(Some(1), "a", "r"), ("ar".into(), Some(2)), "the letters go on from the one that was searched for");
        assert_eq!(to(Some(4), "ma", "K"), ("mak".into(), Some(5)));
        assert_eq!(to(Some(4), "ma", "i"), ("mai".into(), Some(4)), "a name that still fits stays");
        assert_eq!(to(Some(4), "m", "x"), ("mx".into(), None));
        assert_eq!(to(Some(3), "", "ö"), ("ö".into(), Some(6)));
        assert_eq!(to(Some(0), "", "q"), ("q".into(), None));
        let twice = ["ab", "aardvark", "aachen", "b"];
        assert_eq!(type_on(&twice, Some(0), "a", "a"), ("aa".into(), Some(1)), "a name that has both comes first");
        assert_eq!(type_on(&twice, Some(1), "aa", "a"), ("aa".into(), Some(2)));
        assert_eq!(type_on(&[] as &[&str], None, "", "a"), ("a".into(), None));
    }
}
