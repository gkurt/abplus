//! What a folder holds, as a grid of tiles. A click chooses one and a double click opens it in the same panel, or in a new tab with Option.

mod thumbs;

use std::any::Any;
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

use rune::{Align, El, Icon, Key, KeyEvent, PointerPress, ScrollSpec, SurfaceFit, Tx, col, el, row, text};
use rune_kit::{IconButton, IconButtonVariant, Kit, ScrollBar, Spinner};

use crate::core::{Bytes, Doc, Info, Mode};
use crate::fileops::{From, grips};
use crate::files::{self, Item, Kind};
use crate::load::{Loaded, file_name};
use crate::pane::{Pane, PaneId, next_version};
use crate::side::Look;
use crate::view::{count, message};
use crate::viewer::{Body, Viewer, extension};
use crate::window::WinId;
use crate::{APP, State, folder_icons, git, icons};
use thumbs::Thumbs;

const TILE: f32 = 116.0;
const HEIGHT: f32 = 122.0;
const GAP: f32 = 4.0;
const PAD: f32 = 12.0;
const PICTURE: f32 = 68.0;
const ICON: f32 = 48.0;

struct Grid {
    path: PathBuf,
    items: Vec<Item>,
    needle: String,
    /// The items that show, for one choice about hidden files.
    shown: RefCell<Option<(bool, Vec<usize>)>>,
    /// The chosen item.
    at: Option<usize>,
    columns: Cell<usize>,
    /// The panel it is in.
    pane: Cell<PaneId>,
    width: f32,
    thumbs: Thumbs,
    drawn: u64,
    version: u64,
}

/// Reads a folder, on a worker.
pub fn load(path: &Path) -> Result<Loaded, String> {
    let items = files::list(path, true)?;
    let name = file_name(path);
    let doc = Doc::open(Bytes::Owned(Vec::new()), &name, 0, Mode::Hex)?;
    let info = Info { format: "Folder".into(), ..doc.info()? };
    let own = path.to_owned();
    let mut out = Loaded::made(
        doc,
        info,
        Viewer::Folder,
        Box::new(move |waker| {
            Box::new(Grid {
                path: own,
                items,
                needle: String::new(),
                shown: RefCell::default(),
                at: None,
                columns: Cell::new(1),
                pane: Cell::new(0),
                width: 0.0,
                thumbs: Thumbs::new(&waker),
                drawn: 0,
                version: next_version(),
            })
        }),
    );
    out.choices = choices(path);
    Ok(out)
}

/// The viewers for a folder.
pub fn choices(path: &Path) -> Vec<Viewer> {
    if git::is_root(path) { vec![Viewer::Folder, Viewer::Repo] } else { vec![Viewer::Folder] }
}

/// Does something with the whole state after a key, which a viewer can't reach.
fn later(tx: &Tx, f: impl FnOnce(&mut State, WinId) + Send + 'static) {
    let key = tx.window_key().map(str::to_owned);
    if let Some(app) = APP.get() {
        app.update(move |s, _| {
            let w = s.window_of(key.as_deref());
            f(s, w);
        });
    }
}

impl Grid {
    fn shown(&self, hidden: bool) -> std::cell::Ref<'_, Vec<usize>> {
        if self.shown.borrow().as_ref().is_none_or(|s| s.0 != hidden) {
            let fits = |i: &Item| (hidden || !i.name.starts_with('.')) && (self.needle.is_empty() || i.name.to_lowercase().contains(&self.needle));
            *self.shown.borrow_mut() = Some((hidden, (0..self.items.len()).filter(|i| fits(&self.items[*i])).collect()));
        }
        std::cell::Ref::map(self.shown.borrow(), |s| &s.as_ref().expect("just filled").1)
    }

    /// The items as they were listed last.
    fn listed(&self) -> Vec<usize> {
        self.shown.borrow().as_ref().map_or(Vec::new(), |s| s.1.clone())
    }

    fn choose(&mut self, item: Option<usize>) {
        self.at = item;
        self.version = next_version();
    }

    fn chosen(&self) -> Option<PathBuf> {
        self.at.map(|i| self.path.join(&self.items[i].name))
    }

    /// Goes `by` tiles from the chosen one.
    fn step(&mut self, by: isize, tx: &mut Tx) {
        let shown = self.listed();
        let Some(last) = shown.len().checked_sub(1) else { return };
        let to = match self.at.and_then(|at| shown.iter().position(|i| *i == at)) {
            None => 0,
            Some(at) => {
                let to = at as isize + by;
                // Up from the first row and down from the last one stay in their column.
                if by.abs() > 1 && by.abs() < isize::MAX / 4 && (to < 0 || to > last as isize) { at } else { to.clamp(0, last as isize) as usize }
            }
        };
        self.choose(Some(shown[to]));
        tx.scroll_into_view_in(format!("folder-{}", self.pane.get()), self.items[shown[to]].name.clone());
    }

    fn tile(&self, s: &State, w: WinId, id: PaneId, item: usize, look: Look, k: &Kit) -> El {
        let it = &self.items[item];
        let path = self.path.join(&it.name);
        let faded = if it.hidden { 0.5 } else { 1.0 };
        let chosen = self.at == Some(item);
        let going = s.win(w).is_going(&path);
        let face = if going {
            Spinner::new().size(28.0).build(k)
        } else if it.dir {
            look.art_of(folder_icons::of(&path, false), ICON)
        } else {
            match self.thumbs.get(&path, it.changed, &extension(&it.name)) {
                Some(p) => {
                    let (w, h) = p.size();
                    let scale = (PICTURE / w.max(h).max(1) as f32).min(1.0);
                    let (wide, high) = (w as f32 * scale, h as f32 * scale);
                    el().size(wide, high).clip_rounded(3.0).pixels_fit(&p, SurfaceFit::Fit)
                }
                None => look.art_of(icons::of(&it.name), ICON),
            }
        };
        let mut picture = el().key("picture").size(PICTURE + 8.0, PICTURE).child(col().w_full().h_full().center().child(face.opacity(faded)));
        if it.repo {
            let mark = row().size(20.0, 20.0).center().radius(10.0).fill(k.c.bg_base).child(look.art_of(icons::of(".gitignore"), 14.0));
            picture = picture.child(mark.key("repo").pin(None, None, Some(4.0), Some(6.0)).help("Git repository"));
        }
        let ink = if chosen { k.c.text_base } else { look.ink };
        let name = text(it.name.clone())
            .key("name")
            .font(k.ty.text_xsmall)
            .color(ink.alpha(faded))
            .align(Align::Center)
            .wrap_anywhere()
            .max_lines(2)
            .w_full()
            .help_when_truncated(it.name.clone())
            .a11y_hidden();
        let mut out = col()
            .key(it.name.clone())
            .w_full()
            .h(HEIGHT)
            .px(6.0)
            .pt(8.0)
            .gap(5.0)
            .items_center()
            .radius(8.0)
            .role("option")
            .focusable(false)
            .label(it.name.clone())
            .child(picture)
            .child(name);
        if it.empty {
            out = out.child(text("Empty").key("empty").font(k.ty.text_xsmall).color(look.muted.alpha(0.8)));
        }
        out = if chosen { out.fill(look.chosen()) } else { out.hover(look.hover) };
        let (dir, to) = (it.dir, path.clone());
        let press = move |s: &mut State, tx: &mut Tx| {
            tx.blur();
            if let Some(g) = s.body_mut::<Grid>(id) {
                g.choose(Some(item));
            }
        };
        let open = move |s: &mut State, tx: &mut Tx| {
            let apart = tx.mods().alt || tx.mods().cmd;
            s.open_item(w, id, &to, dir, apart);
        };
        grips(out.on_press(press).on_double_press(open), w, &path, &it.name, if dir { Kind::Folder } else { Kind::File }, From::Grid(id))
    }
}

impl Body for Grid {
    fn view(&self, s: &State, pane: &Pane, k: &Kit) -> El {
        let (id, w) = (pane.id, s.window_with(pane.id).unwrap_or(s.front));
        let (own, look) = (self.path.clone(), Look::new(k));
        let shown = self.shown(s.settings.hidden).len();
        let room = (self.width - 2.0 * PAD).max(TILE);
        let columns = ((room + GAP) / (TILE + GAP)).floor().max(1.0) as usize;
        self.columns.set(columns);
        self.pane.set(id);
        let wide = ((room + GAP) / columns as f32 - GAP).floor();
        let out = col()
            // Another folder in the same panel has to be measured anew.
            .key(format!("folder-of-{}", self.path.display()))
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .fill(k.c.bg_base)
            .on_layout(move |s: &mut State, r| {
                if let Some(g) = s.body_mut::<Grid>(id) {
                    g.width = r[2];
                }
            })
            // The room around the tiles stands for the folder itself.
            .on_background_press(move |s: &mut State, tx: &mut Tx| {
                tx.blur();
                if let Some(g) = s.body_mut::<Grid>(id) {
                    g.choose(None);
                }
            })
            .on_secondary_press(move |s: &mut State, at: PointerPress, _| s.open_menu(w, &own, Kind::Folder, From::Grid(id), at));
        if shown == 0 {
            let hidden = self.items.len();
            return out.child(match hidden {
                _ if !self.needle.is_empty() => message("No item has this name.", k),
                0 => message("This folder is empty.", k),
                n => message(&format!("This folder has only {}. Settings can show them.", count(n, "hidden file")), k),
            });
        }
        if self.width == 0.0 {
            return out;
        }
        let kit = k.clone();
        let name = move |s: &State, i: usize| -> String {
            let hidden = s.settings.hidden;
            s.body::<Grid>(id).and_then(|g| Some(g.items[*g.shown(hidden).get(i)?].name.clone())).unwrap_or_default()
        };
        let tiles = col()
            .key("tiles")
            .w_full()
            .padding(PAD)
            .gap(GAP)
            .virtual_grid(
                shown,
                (wide, HEIGHT),
                move |s: &State, i| Cow::Owned(name(s, i)),
                move |s: &State, i| {
                    let Some(g) = s.body::<Grid>(id) else { return el() };
                    let item = g.shown(s.settings.hidden).get(i).copied();
                    item.map_or_else(el, |item| g.tile(s, w, id, item, look, &kit))
                },
            )
            .virtual_grid_cols(columns)
            .virtual_rows_version((self.version, self.drawn, s.settings.hidden, columns, s.win(w).acting.len()));
        out.child(col().key(format!("folder-{id}")).w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(tiles).scroll_bar(k))
    }

    fn summary(&self) -> String {
        let shown = self.listed();
        let folders = shown.iter().filter(|i| self.items[**i].dir).count();
        let parts = [(folders, "folder"), (shown.len() - folders, "file")];
        let said: Vec<String> = parts.into_iter().filter(|p| p.0 > 0).map(|(n, what)| count(n, what)).collect();
        if said.is_empty() { "Empty".into() } else { said.join(", ") }
    }

    fn tools(&self, pane: &Pane, _: f32, k: &Kit) -> Vec<El> {
        let id = pane.id;
        let Some(up) = self.path.parent().map(Path::to_owned) else { return Vec::new() };
        let go = move |s: &mut State| {
            if let Some(w) = s.window_with(id) {
                s.enter(w, id, &up);
            }
        };
        vec![IconButton::new(&UP).variant(IconButtonVariant::Ghost).help("Enclosing folder").shortcut("cmd+up").on_press(go).build(k).key("up")]
    }

    fn search_hint(&self) -> Option<&'static str> {
        Some("Filter files")
    }

    fn search(&mut self, needle: &str) {
        self.needle = needle.trim().to_lowercase();
        *self.shown.get_mut() = None;
        self.choose(None);
    }

    fn on_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let columns = self.columns.get() as isize;
        match &ev.key {
            Key::Up if ev.mods.cmd => {
                let Some(up) = self.path.parent().map(Path::to_owned) else { return false };
                later(tx, move |s, w| s.enter(w, s.focused(w), &up));
            }
            Key::Enter => {
                let Some(at) = self.at else { return false };
                let (path, dir) = (self.path.join(&self.items[at].name), self.items[at].dir);
                let apart = ev.mods.alt || ev.mods.cmd;
                later(tx, move |s, w| s.open_item(w, s.focused(w), &path, dir, apart));
            }
            Key::Escape if self.at.is_some() => self.choose(None),
            Key::Left => self.step(-1, tx),
            Key::Right => self.step(1, tx),
            Key::Up => self.step(-columns, tx),
            Key::Down => self.step(columns, tx),
            Key::Home => self.step(isize::MIN / 2, tx),
            Key::End => self.step(isize::MAX / 2, tx),
            Key::Command(_) | Key::Backspace => {
                let path = self.chosen().unwrap_or_else(|| self.path.clone());
                let ours = matches!(ev.key, Key::Command('c' | 'v')) || (ev.key == Key::Backspace && ev.mods.cmd && self.at.is_some());
                if !ours {
                    return false;
                }
                let ev = ev.clone();
                later(tx, move |s, w| _ = s.file_key(w, &path, &ev));
            }
            _ => return false,
        }
        true
    }

    fn poll(&mut self) -> bool {
        let done = self.thumbs.done();
        done != std::mem::replace(&mut self.drawn, done)
    }

    fn busy(&self) -> bool {
        cfg!(feature = "tooling") && !self.thumbs.is_idle()
    }

    fn resume(&mut self, old: &mut dyn Any) {
        let Some(old) = old.downcast_mut::<Grid>() else { return };
        let name = old.at.map(|i| &old.items[i].name);
        self.at = self.items.iter().position(|i| Some(&i.name) == name);
        self.width = old.width;
        std::mem::swap(&mut self.thumbs, &mut old.thumbs);
    }
}

impl State {
    /// Goes to another folder in a panel that shows one.
    pub fn enter(&mut self, w: WinId, id: PaneId, dir: &Path) {
        self.load_as(id, dir, 0, Some(Viewer::Folder));
        self.show_in_tree(w, dir);
    }

    /// Opens what the grid of a panel holds: in that panel, or in a tab of its own.
    fn open_item(&mut self, w: WinId, id: PaneId, path: &Path, dir: bool, apart: bool) {
        if apart {
            return self.open_kept(w, path);
        }
        if dir {
            return self.enter(w, id, path);
        }
        self.load_as(id, path, 0, None);
        self.show_in_tree(w, path);
    }

    /// The folder that is in front as a grid.
    pub fn folder_in_front(&self, w: WinId) -> Option<PathBuf> {
        self.body::<Grid>(self.focused(w)).map(|g| g.path.clone())
    }
}

static UP: Icon = Icon {
    name: "ab-folder-up",
    view: 16.0,
    body: r#"<path d="M8 13V3.5M3.75 7.5L8 3.25L12.25 7.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
