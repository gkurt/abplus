//! PDFs in Apple's own view (`pdf.m`), which gives them selection, links, search and zooming.

pub mod make;

use std::ffi::{CString, c_char, c_void};

use rune::{El, NativeView, Tx, Waker};
use rune_kit::Kit;

use super::{Line, Now, Place, Spot};
use crate::pane::PaneId;
use crate::system::{NAME, holder};
use crate::theme::Paint;

unsafe extern "C" {
    fn pdf_read(bytes: *const u8, length: usize, pages: *mut i32) -> *mut c_void;
    fn pdf_drop(document: *mut c_void);
    fn pdf_new(holder: *mut c_void, document: *mut c_void, wake: extern "C" fn(*mut c_void), context: *mut c_void) -> *mut c_void;
    fn pdf_shown(pdf: *mut c_void, on: bool, dark: bool, back: u32);
    fn pdf_command(pdf: *mut c_void, key: c_char);
    fn pdf_find(pdf: *mut c_void, text: *const c_char);
    fn pdf_want(pdf: *mut c_void, page: u32, skip: u32);
    fn pdf_step(pdf: *mut c_void, back: bool);
    fn pdf_go(pdf: *mut c_void, page: i32, zoom: f64);
    fn pdf_mark(pdf: *mut c_void, page: i32, places: *const f64, count: usize);
    fn pdf_state(pdf: *mut c_void, out: *mut Now);
    fn pdf_close(pdf: *mut c_void);
    fn pdf_spot(pdf: *mut c_void, out: *mut Spot);
    fn pdf_return(pdf: *mut c_void, spot: *const Spot);
    fn pdf_swap(pdf: *mut c_void, document: *mut c_void);
    fn pdf_places(pdf: *mut c_void, out: *mut Place, room: i32) -> i32;
    fn pdf_follow(pdf: *mut c_void, top: f64);
    fn pdf_scroll(pdf: *mut c_void, dx: f64, dy: f64);
    fn pdf_magnify(pdf: *mut c_void, by: f64, x: f64, y: f64);
    #[allow(clippy::too_many_arguments)]
    fn pdf_select(pdf: *mut c_void, first: i32, x1: f64, y1: f64, last: i32, x2: f64, y2: f64, clicks: i32, out: *mut Line, room: i32) -> i32;
    fn pdf_on_text(pdf: *mut c_void, page: i32, x: f64, y: f64) -> bool;
    fn pdf_letters(document: *mut c_void, page: i32) -> i32;
    fn pdf_copy(pdf: *mut c_void) -> bool;
    fn pdf_draw(document: *mut c_void, page: i32, width: i32, height: i32, rgba: *mut u8) -> bool;
}

/// Pages that are on screen at once, at most.
const MOST_PLACES: usize = 64;
const MOST_LINES: usize = 4000;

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

    pub fn open(bytes: &[u8]) -> Result<(Read, usize), String> {
        Read::new(bytes).ok_or_else(|| format!("{NAME} can't read this PDF. It may be damaged"))
    }

    /// For C that takes the document over.
    fn take(&mut self) -> *mut c_void {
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

pub struct View {
    raw: *mut c_void,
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

    /// Goes to a page, and the search that has just begun to a match on it.
    pub fn want(&self, page: u32, skip: u32) {
        unsafe { pdf_want(self.raw, page, skip) };
    }

    /// Marks places on a page, from 1, which are left, top, width and height as parts of it, instead of those marked before.
    pub fn mark(&self, page: usize, places: &[[f64; 4]]) {
        // SAFETY: `places` has four numbers for each.
        unsafe { pdf_mark(self.raw, page as i32, places.as_ptr().cast(), places.len()) };
    }

    pub fn show(&self, on: bool, paint: Paint) {
        unsafe { pdf_shown(self.raw, on, paint.dark, paint.desk) };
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

// SAFETY, for all below: the view is alive as long as `self`, and every buffer is as long as it says.
impl View {
    /// Makes it wake when the pages move. The first `top` points are covered, so the pages can be scrolled out from under that.
    pub fn follow(&self, top: f64) {
        unsafe { pdf_follow(self.raw, top) };
    }

    pub fn spot(&self) -> Spot {
        let mut out = Spot { x: 0.0, y: 0.0, zoom: 0.0 };
        unsafe { pdf_spot(self.raw, &mut out) };
        out
    }

    pub fn go_back(&self, to: Spot) {
        unsafe { pdf_return(self.raw, &to) };
    }

    /// Shows a new version of the document in the same place.
    pub fn swap(&self, mut read: Read) {
        unsafe { pdf_swap(self.raw, read.take()) };
    }

    pub fn places(&self) -> Vec<Place> {
        let mut out = vec![Place::default(); MOST_PLACES];
        let count = unsafe { pdf_places(self.raw, out.as_mut_ptr(), MOST_PLACES as i32) };
        out.truncate(count as usize);
        out
    }

    pub fn scroll(&self, dx: f64, dy: f64, _smooth: bool) {
        unsafe { pdf_scroll(self.raw, dx, dy) };
    }

    pub fn magnify(&self, by: f64, x: f64, y: f64) {
        unsafe { pdf_magnify(self.raw, by, x, y) };
    }

    /// Selects the text between two points of pages, by letters, words or lines for one, two or three clicks.
    pub fn select(&self, from: (usize, [f64; 2]), to: (usize, [f64; 2]), clicks: u32) -> Vec<Line> {
        let mut out = vec![Line::default(); MOST_LINES];
        let ((a, [x1, y1]), (b, [x2, y2])) = (from, to);
        let count = unsafe { pdf_select(self.raw, a as i32, x1, y1, b as i32, x2, y2, clicks as i32, out.as_mut_ptr(), MOST_LINES as i32) };
        out.truncate(count as usize);
        out
    }

    /// Whether a point of a page is on a line of text.
    pub fn on_text(&self, page: usize, [x, y]: [f64; 2]) -> bool {
        unsafe { pdf_on_text(self.raw, page as i32, x, y) }
    }

    pub fn select_none(&self) {
        unsafe { pdf_select(self.raw, -1, 0.0, 0.0, -1, 0.0, 0.0, 1, std::ptr::null_mut(), 0) };
    }

    pub fn copy(&self, _: &mut Tx) -> bool {
        unsafe { pdf_copy(self.raw) }
    }
}

// The view does all of this by itself, and a system where pages are drawn here has to be told.
impl View {
    /// Puts the pages in `el`, which fills the panel.
    pub fn under(&self, el: El, slot: &NativeView, _: PaneId, _: &Kit) -> El {
        el.native_view_under(slot)
    }

    /// What goes over the pages. With `mouse` it also takes the mouse.
    pub fn over(&self, _: PaneId, _mouse: bool, _: &Kit) -> Vec<El> {
        Vec::new()
    }

    pub fn frame(&self, _: f64, _: &mut Tx) -> bool {
        false
    }

    /// Whether the pages in view show the last version.
    pub fn is_current(&self) -> bool {
        true
    }

    pub fn wait(&self) {}

    /// What is not right on the page in view.
    pub fn note(&self) -> String {
        String::new()
    }

    pub fn select_all(&self) -> bool {
        false
    }
}

/// How many letters a page has. A scanned one has none of its own.
pub fn letters(read: &Read, page: usize) -> usize {
    unsafe { pdf_letters(read.0, page as i32) }.max(0) as usize
}

/// A page as a picture of `w` by `h` pixels.
pub fn draw(read: &Read, page: usize, w: u32, h: u32) -> Option<Vec<u8>> {
    let mut rgba = vec![0; w as usize * h as usize * 4];
    unsafe { pdf_draw(read.0, page as i32, w as i32, h as i32, rgba.as_mut_ptr()) }.then_some(rgba)
}

/// What macOS finds in the fields of a page.
#[cfg(all(test, target_os = "macos"))]
pub fn values(read: &Read, page: i32) -> Vec<String> {
    unsafe extern "C" {
        fn pdf_values(document: *mut c_void, page: i32, out: *mut u8, room: usize) -> usize;
    }
    let mut out = vec![0; 4096];
    let used = unsafe { pdf_values(read.0, page, out.as_mut_ptr(), 4096) };
    out.truncate(used);
    out.split(|b| *b == 0).filter(|v| !v.is_empty()).map(|v| String::from_utf8_lossy(v).into_owned()).collect()
}
