//! PDF files: reading and showing them, and what conversions make from and into them. None of it works on Windows yet.

use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;

use super::Now;
use crate::convert::native::Job;
use crate::edit::pdf::shown::{Line, Place, Spot};
use crate::system::given;

/// Whether these files show here. `viewer::missing` takes the viewer out of the list otherwise.
pub const WORKS: bool = false;

const LATER: &str = "This doesn't work on Windows yet";

pub unsafe fn pdf_read(_bytes: *const u8, _length: usize, _pages: *mut i32) -> *mut c_void {
    null_mut()
}

pub unsafe fn pdf_drop(_document: *mut c_void) {}

pub unsafe fn pdf_new(_holder: *mut c_void, _document: *mut c_void, _wake: extern "C" fn(*mut c_void), _context: *mut c_void) -> *mut c_void {
    null_mut()
}

pub unsafe fn pdf_shown(_pdf: *mut c_void, _on: bool, _dark: bool) {}

pub unsafe fn pdf_command(_pdf: *mut c_void, _key: c_char) {}

pub unsafe fn pdf_find(_pdf: *mut c_void, _text: *const c_char) {}

pub unsafe fn pdf_want(_pdf: *mut c_void, _page: u32, _skip: u32) {}

pub unsafe fn pdf_step(_pdf: *mut c_void, _back: bool) {}

pub unsafe fn pdf_go(_pdf: *mut c_void, _page: i32, _zoom: f64) {}

pub unsafe fn pdf_mark(_pdf: *mut c_void, _page: i32, _places: *const f64, _count: usize) {}

pub unsafe fn pdf_state(_pdf: *mut c_void, _out: *mut Now) {}

pub unsafe fn pdf_close(_pdf: *mut c_void) {}

pub unsafe fn pdf_from_picture(_bytes: *const u8, _length: usize, _svg: bool, _out: *const c_char, _job: *const Job) -> *mut c_char {
    given(LATER)
}

pub unsafe fn pdf_pictures(
    _bytes: *const u8,
    _length: usize,
    _kind: *const c_char,
    _out: *const c_char,
    _count: *mut c_int,
    _job: *const Job,
) -> *mut c_char {
    given(LATER)
}

pub unsafe fn pdf_words(_bytes: *const u8, _length: usize, _rich: bool, _out: *const c_char, _job: *const Job) -> *mut c_char {
    given(LATER)
}

pub unsafe fn pdf_join(_files: *const *const c_char, _count: usize, _out: *const c_char) -> *mut c_char {
    given(LATER)
}

pub unsafe fn pdf_each(
    _bytes: *const u8,
    _length: usize,
    _to: *mut c_void,
    _each: extern "C" fn(*mut c_void, u32, *const c_char) -> bool,
) -> *mut c_char {
    given(LATER)
}

// What the editor needs ---------------------------------------------------------------------------------------------

pub unsafe fn pdf_spot(_pdf: *mut c_void, _out: *mut Spot) {}

pub unsafe fn pdf_return(_pdf: *mut c_void, _spot: *const Spot) {}

pub unsafe fn pdf_swap(_pdf: *mut c_void, _document: *mut c_void) {}

pub unsafe fn pdf_places(_pdf: *mut c_void, _out: *mut Place, _room: i32) -> i32 {
    0
}

pub unsafe fn pdf_follow(_pdf: *mut c_void, _top: f64) {}

pub unsafe fn pdf_scroll(_pdf: *mut c_void, _dx: f64, _dy: f64) {}

pub unsafe fn pdf_magnify(_pdf: *mut c_void, _by: f64, _x: f64, _y: f64) {}

#[allow(clippy::too_many_arguments)]
pub unsafe fn pdf_select(
    _pdf: *mut c_void,
    _first: i32,
    _x1: f64,
    _y1: f64,
    _last: i32,
    _x2: f64,
    _y2: f64,
    _clicks: i32,
    _out: *mut Line,
    _room: i32,
) -> i32 {
    0
}

pub unsafe fn pdf_copy(_pdf: *mut c_void) -> bool {
    false
}

pub unsafe fn pdf_draw(_document: *mut c_void, _page: i32, _width: i32, _height: i32, _rgba: *mut u8) -> bool {
    false
}
