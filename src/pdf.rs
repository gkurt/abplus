//! PDF files, in Apple's own view (`pdf.m`), so that their text can be selected and their links work.

use std::any::Any;
use std::cell::Cell;
use std::ffi::{CString, c_char, c_void};

use rune::{El, Icon, Key, KeyEvent, NativeView, Tx, Waker, el};
use rune_kit::{Button, ButtonVariant, IconButton, IconButtonVariant, Kit};

use crate::pane::{Pane, PaneId};
use crate::search::{Place, Seek};
use crate::system::{NAME, holder};
use crate::view::{count, thousands};
use crate::viewer::{Body, Make, Source};
use crate::{State, keys};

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

#[cfg(target_os = "macos")]
pub const WORKS: bool = true;

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn pdf_read(bytes: *const u8, length: usize, pages: *mut i32) -> *mut c_void;
    fn pdf_drop(document: *mut c_void);
    fn pdf_new(holder: *mut c_void, document: *mut c_void, wake: extern "C" fn(*mut c_void), context: *mut c_void) -> *mut c_void;
    fn pdf_shown(pdf: *mut c_void, on: bool, dark: bool);
    fn pdf_command(pdf: *mut c_void, key: c_char);
    fn pdf_find(pdf: *mut c_void, text: *const c_char);
    fn pdf_want(pdf: *mut c_void, page: u32, skip: u32);
    fn pdf_step(pdf: *mut c_void, back: bool);
    fn pdf_go(pdf: *mut c_void, page: i32, zoom: f64);
    fn pdf_mark(pdf: *mut c_void, page: i32, places: *const f64, count: usize);
    fn pdf_state(pdf: *mut c_void, out: *mut Now);
    fn pdf_close(pdf: *mut c_void);
}

#[cfg(target_os = "linux")]
#[path = "pdf/linux.rs"]
pub mod native;
#[cfg(windows)]
#[path = "pdf/windows.rs"]
pub mod native;
#[cfg(not(target_os = "macos"))]
pub use native::*;

/// A document on its way from the worker that read it to the window.
pub struct Read(*mut c_void);

// SAFETY: only one thread has it at a time.
unsafe impl Send for Read {}

impl Read {
    /// The document in `bytes`, with its number of pages. `None` when macOS can't read it.
    pub fn new(bytes: &[u8]) -> Option<(Read, usize)> {
        let mut pages = 0;
        // SAFETY: pdf.m copies the bytes.
        let read = Read(unsafe { pdf_read(bytes.as_ptr(), bytes.len(), &mut pages) });
        (!read.0.is_null()).then_some((read, pages.max(0) as usize))
    }

    pub fn raw(&self) -> *mut c_void {
        self.0
    }

    /// For C that takes the document over.
    pub fn take(&mut self) -> *mut c_void {
        std::mem::replace(&mut self.0, std::ptr::null_mut())
    }
}

impl Drop for Read {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { pdf_drop(self.0) };
        }
    }
}

pub fn prepare(source: Source) -> Result<Make, String> {
    let bytes = source.doc.text()?;
    let (read, pages) = Read::new(&bytes).ok_or_else(|| format!("{NAME} can't read this PDF. It may be damaged"))?;
    Ok(Box::new(move |waker| {
        let slot = NativeView::new();
        Box::new(Pages {
            view: View::new(&slot, read, waker),
            slot,
            pages,
            now: Now::default(),
            needle: String::new(),
            on_screen: true,
            dark: Cell::new(None),
        })
    }))
}

pub struct View {
    pub raw: *mut c_void,
    waker: *mut Waker,
}

impl View {
    /// `None` without a window system, as in tests.
    pub fn new(slot: &NativeView, mut read: Read, waker: Waker) -> Option<View> {
        extern "C" fn wake(context: *mut c_void) {
            // SAFETY: `context` is the waker below, which outlives the view.
            unsafe { (*context.cast::<Waker>())() }
        }
        let holder = holder(slot)?;
        let waker = Box::into_raw(Box::new(waker));
        // SAFETY: the holder is a live view, and pdf.m takes the document over.
        Some(View { raw: unsafe { pdf_new(holder, read.take(), wake, waker.cast()) }, waker })
    }

    // SAFETY, for all below: the view is alive until `drop`.
    pub fn command(&self, key: char) {
        unsafe { pdf_command(self.raw, key as c_char) };
    }

    pub fn find(&self, needle: &str) {
        if let Ok(text) = CString::new(needle) {
            unsafe { pdf_find(self.raw, text.as_ptr()) };
        }
    }

    /// Goes to the next match, or the one before.
    pub fn step(&self, back: bool) {
        unsafe { pdf_step(self.raw, back) };
    }

    /// Goes to a page, from 1. A zoom of 0 fits the width.
    pub fn go(&self, page: i32, zoom: f64) {
        unsafe { pdf_go(self.raw, page, zoom) };
    }

    pub fn show(&self, on: bool, dark: bool) {
        unsafe { pdf_shown(self.raw, on, dark) };
    }

    pub fn now(&self) -> Now {
        let mut now = Now::default();
        unsafe { pdf_state(self.raw, &mut now) };
        now
    }
}

impl Drop for View {
    fn drop(&mut self) {
        // SAFETY: pdf.m doesn't use the waker after `pdf_close`.
        unsafe {
            pdf_close(self.raw);
            drop(Box::from_raw(self.waker));
        }
    }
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
    dark: Cell<Option<bool>>,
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

    fn dress(&self, dark: bool) {
        self.dark.set(Some(dark));
        if let Some(v) = &self.view {
            v.show(self.on_screen, dark);
        }
    }
}

/// The page in view, counted from 1, or 0 when there is none.
pub fn page_of(s: &State, id: PaneId) -> usize {
    s.body::<Pages>(id).map_or(0, |p| p.now.page.max(0) as usize)
}

/// Marks places on a page, which are left, top, width and height as parts of it, instead of those marked before.
pub fn mark(s: &State, id: PaneId, page: usize, places: &[[f64; 4]]) {
    if let Some(v) = s.body::<Pages>(id).and_then(|p| p.view.as_ref()) {
        // SAFETY: the view is alive, and `places` has four numbers for each.
        unsafe { pdf_mark(v.raw, page as i32, places.as_ptr().cast(), places.len()) };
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
        if self.dark.get() != Some(k.dark) {
            self.dress(k.dark);
        }
        el().key("pages")
            .label(format!("Page {} of {}", self.now.page, self.pages))
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .fill(k.c.bg_deep)
            .native_view_under(&self.slot)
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
        if self.pages > 1 && self.now.page > 0 {
            return format!("Page {} of {}", thousands(self.now.page as usize), thousands(self.pages));
        }
        count(self.pages, "page")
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
        if let (Some(v), Place::Page(page)) = (&self.view, &to.place) {
            unsafe { pdf_want(v.raw, *page, to.before) };
        }
    }

    fn on_key(&mut self, ev: &KeyEvent, _: &mut Tx) -> bool {
        let key = match &ev.key {
            Key::Command('=' | '+') => '+',
            Key::Command('-') => '-',
            Key::Command('0') => '0',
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
        let Some(now) = self.view.as_ref().map(View::now) else { return false };
        now != std::mem::replace(&mut self.now, now)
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
        self.dress(self.dark.get().unwrap_or_default());
    }
}
