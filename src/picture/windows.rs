//! Pictures of the types that Rune can't read, conversions, and the pixels for the editor. None of it works on Windows yet.

use std::ffi::{c_char, c_int, c_void};
use std::path::Path;
use std::ptr::null_mut;

use crate::convert::native::Job;
use crate::edit::pixels::About;
use crate::system::given;

/// Whether these files show here. `viewer::missing` takes the viewer out of the list otherwise.
pub const WORKS: bool = false;

const LATER: &str = "This doesn't work on Windows yet";

pub unsafe fn picture_write(
    _bytes: *const u8,
    _length: usize,
    _svg: bool,
    _kind: *const c_char,
    _out: *const c_char,
    _job: *const Job,
) -> *mut c_char {
    given(LATER)
}

pub unsafe fn picture_pixels(_bytes: *const u8, _length: usize, _svg: bool, _side: c_int, _width: *mut u32, _height: *mut u32) -> *mut u8 {
    null_mut()
}

pub unsafe fn picture_about(_bytes: *const u8, _length: usize, _width: *mut u32, _height: *mut u32) -> bool {
    false
}

pub unsafe fn picture_look(_bytes: *const u8, _length: usize, _out: *mut About) -> bool {
    false
}

pub unsafe fn picture_read(
    _bytes: *const u8,
    _length: usize,
    _width: *mut u32,
    _height: *mut u32,
    _deep: *mut bool,
    _space: *mut *mut c_void,
) -> *mut c_void {
    null_mut()
}

pub unsafe fn space_free(_space: *mut c_void) {}

pub unsafe fn picture_match(_pixels: *const u8, _w: u32, _h: u32, _space: *mut c_void, _deep: bool, _out: *mut c_void) -> bool {
    false
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn picture_put(
    _bytes: *const u8,
    _length: usize,
    _pixels: *const c_void,
    _w: u32,
    _h: u32,
    _deep: bool,
    _clear: bool,
    _space: *mut c_void,
    _quality: f64,
    _size: *mut usize,
) -> *mut u8 {
    null_mut()
}

pub unsafe fn picture_turned(_bytes: *const u8, _length: usize, _way: i32, _size: *mut usize) -> *mut u8 {
    null_mut()
}

/// A PNG of the picture at `path`, in a format that Rune can't decode.
pub fn as_png(_: &Path) -> Result<Vec<u8>, String> {
    Err(LATER.into())
}
