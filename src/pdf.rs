//! PDF files. macOS shows them in Apple's own view (`pdf/apple.rs`), and elsewhere they are drawn here (`pdf/drawn.rs`). Both have a `Read`
//! and a `View` with the same functions.

use std::any::Any;
use std::cell::Cell;

use rune::{El, Icon, Key, KeyEvent, NativeView, Tx, el};
use rune_kit::{Button, ButtonVariant, IconButton, IconButtonVariant, Kit};

use crate::pane::{Pane, PaneId};
use crate::search::{self, Seek};
use crate::view::{count, thousands};
use crate::viewer::{Body, Make, Source};
use crate::{State, keys, theme};

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Now {
    /// 0 when the page fits the panel's width.
    pub zoom: f64,
    pub page: i32,
    at: i32,
    found: i32,
    searching: bool,
}

impl Now {
    pub fn matches(&self) -> String {
        match (self.found, self.searching) {
            (0, true) => "Searching…".into(),
            (0, false) => "No matches".into(),
            (n, more) => format!("{} of {}{}", thousands(self.at as usize), thousands(n as usize), if more { "+" } else { "" }),
        }
    }
}

/// Where a page is, from the top left corner of the view.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    pub page: i32,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// A line of selected text, in the space of its page.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Line {
    pub page: i32,
    /// Left, bottom, right and top.
    pub area: [f64; 4],
}

/// What part of the pages is in view, to come back to.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    x: f64,
    y: f64,
    /// 0 fits the width.
    zoom: f64,
}

#[cfg(target_os = "macos")]
mod apple;
// macOS has it only to compare it with PDFKit.
#[cfg(any(test, not(target_os = "macos")))]
#[cfg_attr(target_os = "macos", allow(dead_code, unused_imports))]
pub mod drawn;

#[cfg(all(test, target_os = "macos"))]
pub use apple::values;
#[cfg(target_os = "macos")]
pub use apple::{Read, View, draw, letters, make};
#[cfg(not(target_os = "macos"))]
pub use drawn::{Read, draw, letters, make, view::View};

pub fn prepare(source: Source) -> Result<Make, String> {
    let bytes = source.doc.text()?;
    let (read, pages) = Read::open(&bytes)?;
    Ok(Box::new(move |waker| {
        let slot = NativeView::new();
        Box::new(Pages {
            view: View::new(&slot, read, waker),
            slot,
            pages,
            now: Now::default(),
            needle: String::new(),
            on_screen: true,
            dressed: Cell::new(None),
        })
    }))
}

pub struct Pages {
    /// Before `slot`, so that it goes before the view it is in.
    pub view: Option<View>,
    slot: NativeView,
    pages: usize,
    now: Now,
    needle: String,
    on_screen: bool,
    /// The theme that the view was last told.
    dressed: Cell<Option<theme::Paint>>,
}

impl Pages {
    fn command(&self, key: char) {
        if let Some(v) = &self.view {
            v.command(key);
        }
    }

    fn step(&self, back: bool) {
        if let Some(v) = &self.view {
            v.step(back);
        }
    }

    fn dress(&self, paint: theme::Paint) {
        self.dressed.set(Some(paint));
        if let Some(v) = &self.view {
            v.show(self.on_screen, paint);
        }
    }
}

/// The pages of a panel, in the viewer or the editor.
#[cfg(not(target_os = "macos"))]
pub fn view_of(s: &State, id: PaneId) -> Option<&View> {
    s.body::<Pages>(id).and_then(|p| p.view.as_ref()).or_else(|| crate::edit::pdf::view_of(s, id))
}

/// Runs without a window, such as tests and `--snap`, don't take real time.
pub fn is_headless() -> bool {
    cfg!(test) || cfg!(feature = "tooling") && std::env::args_os().any(|a| a == "--snap" || a == "--tree")
}

/// The page in view, counted from 1, or 0 when there is none.
pub fn page_of(s: &State, id: PaneId) -> usize {
    s.body::<Pages>(id).map_or(0, |p| p.now.page.max(0) as usize)
}

/// Marks places on a page, which are left, top, width and height as parts of it, instead of those marked before.
pub fn mark(s: &State, id: PaneId, page: usize, places: &[[f64; 4]]) {
    if let Some(v) = s.body::<Pages>(id).and_then(|p| p.view.as_ref()) {
        v.mark(page, places);
    }
}

fn with(id: PaneId, f: impl Fn(&mut Pages) + 'static) -> impl Fn(&mut State) + 'static {
    move |s| {
        if let Some(p) = s.body_mut::<Pages>(id) {
            f(p);
        }
    }
}

impl Body for Pages {
    fn view(&self, _: &State, pane: &Pane, k: &Kit) -> El {
        let id = pane.id;
        if self.dressed.get() != Some(theme::paint(k)) {
            self.dress(theme::paint(k));
        }
        let pages = el().key("pages").label(format!("Page {} of {}", self.now.page, self.pages)).w_full().grow(1.0).min_h(0.0).fill(k.c.bg_deep);
        let pages = self.view.iter().fold(pages, |el, v| v.under(el, &self.slot, id, k).children(v.over(id, true, k)));
        pages
            // A click in the pages doesn't reach the panel.
            .on_focus_change(move |s: &mut State, on, tx: &mut Tx| {
                if on {
                    let w = s.window_of(tx.window_key());
                    s.use_pane(w, id);
                }
            })
    }

    fn summary(&self) -> String {
        if !self.needle.is_empty() {
            return self.now.matches();
        }
        let one = self.pages == 1 || self.now.page == 0;
        let place = if one { count(self.pages, "page") } else { format!("Page {} of {}", thousands(self.now.page as usize), thousands(self.pages)) };
        let note = self.view.as_ref().map(View::note).unwrap_or_default();
        if note.is_empty() { place } else { format!("{place} · {note}") }
    }

    fn tools(&self, pane: &Pane, width: f32, k: &Kit) -> Vec<El> {
        let id = pane.id;
        let button = |i: &'static Icon, help: &str| IconButton::new(i).variant(IconButtonVariant::Ghost).help(help);
        let mut out = Vec::new();
        if self.now.zoom > 0.0 {
            out.push(
                Button::new(format!("{:.0}%", self.now.zoom * 100.0))
                    .variant(ButtonVariant::Ghost)
                    .help("Fit the width")
                    .shortcut(keys::ACTUAL_SIZE)
                    .on_press(with(id, |p| p.command('0')))
                    .build(k)
                    .key("zoom-reset"),
            );
        }
        if width > 620.0 {
            let smaller = button(&crate::web::ZOOM_OUT, "Smaller").shortcut(keys::ZOOM_OUT);
            let larger = button(&crate::web::ZOOM_IN, "Larger").shortcut(keys::ZOOM_IN);
            out.push(smaller.on_press(with(id, |p| p.command('-'))).build(k).key("zoom-out"));
            out.push(larger.on_press(with(id, |p| p.command('+'))).build(k).key("zoom-in"));
        }
        out
    }

    fn search_hint(&self) -> Option<&'static str> {
        Some("Find in PDF")
    }

    fn search(&mut self, needle: &str) {
        self.needle = needle.trim().to_owned();
        if let Some(v) = &self.view {
            v.find(&self.needle);
        }
    }

    fn go_to(&mut self, to: &Seek) {
        if let (Some(v), search::Place::Page(page)) = (&self.view, &to.place) {
            v.want(*page, to.before);
        }
    }

    fn on_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let key = match &ev.key {
            Key::Command('=' | '+') => '+',
            Key::Command('-') => '-',
            Key::Command('0') => '0',
            Key::Command('c') => return self.view.as_ref().is_some_and(|v| v.copy(tx)),
            Key::Command('a') => return self.view.as_ref().is_some_and(View::select_all),
            Key::Command('g') | Key::Enter if !self.needle.is_empty() => {
                self.step(ev.mods.shift);
                return true;
            }
            Key::Text(t) if t == " " => {
                if ev.mods.shift {
                    'u'
                } else {
                    'd'
                }
            }
            Key::PageUp | Key::Left => 'u',
            Key::PageDown | Key::Right => 'd',
            Key::Up => 'k',
            Key::Down => 'j',
            Key::Home => 'h',
            Key::End => 'e',
            _ => return false,
        };
        self.command(key);
        true
    }

    fn poll(&mut self) -> bool {
        let Some(v) = &self.view else { return false };
        if is_headless() {
            v.wait();
        }
        let now = v.now();
        now != std::mem::replace(&mut self.now, now)
    }

    fn frame(&mut self, now: f64, tx: &mut Tx) -> bool {
        self.view.as_ref().is_some_and(|v| v.frame(now, tx))
    }

    fn resume(&mut self, old: &mut dyn Any) {
        let Some(v) = &self.view else { return };
        if let Some(old) = old.downcast_ref::<Pages>() {
            v.go(old.now.page, old.now.zoom);
        } else if let Some(at) = crate::edit::pdf::place_of(old) {
            v.go_back(at);
        }
    }

    fn shown(&mut self, on: bool) {
        self.on_screen = on;
        self.dress(self.dressed.get().unwrap_or_default());
    }
}
