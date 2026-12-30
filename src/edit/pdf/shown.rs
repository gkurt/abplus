//! What shows a PDF while it is edited. The editor asks it only where pages and text are, so that another system can show the
//! pages its own way.

#[cfg(target_os = "macos")]
use std::ffi::c_void;

use crate::pdf::{Read, View};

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
    zoom: f64,
}

#[cfg(not(target_os = "macos"))]
use crate::pdf::native::{pdf_copy, pdf_draw, pdf_follow, pdf_magnify, pdf_places, pdf_return, pdf_scroll, pdf_select, pdf_spot, pdf_swap};

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn pdf_spot(pdf: *mut c_void, out: *mut Spot);
    fn pdf_return(pdf: *mut c_void, spot: *const Spot);
    fn pdf_swap(pdf: *mut c_void, document: *mut c_void);
    fn pdf_places(pdf: *mut c_void, out: *mut Place, room: i32) -> i32;
    fn pdf_follow(pdf: *mut c_void, top: f64);
    fn pdf_scroll(pdf: *mut c_void, dx: f64, dy: f64);
    fn pdf_magnify(pdf: *mut c_void, by: f64, x: f64, y: f64);
    #[allow(clippy::too_many_arguments)]
    fn pdf_select(pdf: *mut c_void, first: i32, x1: f64, y1: f64, last: i32, x2: f64, y2: f64, clicks: i32, out: *mut Line, room: i32) -> i32;
    fn pdf_copy(pdf: *mut c_void) -> bool;
    fn pdf_draw(document: *mut c_void, page: i32, width: i32, height: i32, rgba: *mut u8) -> bool;
}

/// Pages that are on screen at once, at most.
const MOST_PLACES: usize = 64;
const MOST_LINES: usize = 4000;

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

    pub fn scroll(&self, dx: f64, dy: f64) {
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

    pub fn select_none(&self) {
        unsafe { pdf_select(self.raw, -1, 0.0, 0.0, -1, 0.0, 0.0, 1, std::ptr::null_mut(), 0) };
    }

    pub fn copy(&self) -> bool {
        unsafe { pdf_copy(self.raw) }
    }
}

/// A page as a picture of `w` by `h` pixels.
pub fn draw(read: &Read, page: usize, w: u32, h: u32) -> Option<Vec<u8>> {
    let mut rgba = vec![0; w as usize * h as usize * 4];
    unsafe { pdf_draw(read.raw(), page as i32, w as i32, h as i32, rgba.as_mut_ptr()) }.then_some(rgba)
}

/// What macOS finds in the fields of a page.
#[cfg(all(test, target_os = "macos"))]
pub fn values(read: &Read, page: i32) -> Vec<String> {
    unsafe extern "C" {
        fn pdf_values(document: *mut c_void, page: i32, out: *mut u8, room: usize) -> usize;
    }
    let mut out = vec![0; 4096];
    let used = unsafe { pdf_values(read.raw(), page, out.as_mut_ptr(), 4096) };
    out.truncate(used);
    out.split(|b| *b == 0).filter(|v| !v.is_empty()).map(|v| String::from_utf8_lossy(v).into_owned()).collect()
}
