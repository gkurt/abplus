//! Fonts: showing them, and unpacking them for conversions. None of it works on Windows yet.

use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;

use super::Now;

/// Whether these files show here. `viewer::missing` takes the viewer out of the list otherwise.
pub const WORKS: bool = false;

pub unsafe fn font_read(_bytes: *const u8, _length: usize, _faces: *mut i32) -> *mut c_void {
    null_mut()
}

pub unsafe fn font_drop(_faces: *mut c_void) {}

pub unsafe fn font_about(_faces: *mut c_void, _face: i32) -> *mut c_char {
    null_mut()
}

pub unsafe fn font_new(_holder: *mut c_void, _faces: *mut c_void, _wake: extern "C" fn(*mut c_void), _context: *mut c_void) -> *mut c_void {
    null_mut()
}

pub unsafe fn font_face(_font: *mut c_void, _face: i32, _axes: *const f64, _count: usize, _features: *const c_char) {}

pub unsafe fn font_show(_font: *mut c_void, _on: bool, _grid: bool, _dark: bool, _back: u32, _ink: u32, _size: f64) {}

pub unsafe fn font_find(_font: *mut c_void, _text: *const c_char) {}

pub unsafe fn font_move(_font: *mut c_void, _way: c_char) {}

pub unsafe fn font_state(_font: *mut c_void, _out: *mut Now) {}

pub unsafe fn font_close(_font: *mut c_void) {}

pub unsafe fn font_plain(_bytes: *const u8, _length: usize, _face: c_int, _size: *mut usize) -> *mut u8 {
    null_mut()
}
