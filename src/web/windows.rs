//! Web pages: showing and printing them, and reading Safari's web archives. None of it works on Windows yet.

use std::ffi::{c_char, c_void};
use std::ptr::null_mut;

use super::{Now, RawPart};
use crate::system::given;

/// Whether these files show here. `viewer::missing` takes the viewer out of the list otherwise.
pub const WORKS: bool = false;

const LATER: &str = "This doesn't work on Windows yet";

#[allow(clippy::too_many_arguments)]
pub unsafe fn web_print(
    _file: *const c_char,
    _parts: *const RawPart,
    _count: usize,
    _css: *const c_char,
    _width: f64,
    _height: f64,
    _edges: *const f64,
    _slides: bool,
    _out: *const c_char,
) -> *mut c_char {
    given(LATER)
}

pub unsafe fn web_new(
    _holder: *mut c_void,
    _file: *const c_char,
    _parts: *const RawPart,
    _count: usize,
    _wake: extern "C" fn(*mut c_void),
    _context: *mut c_void,
) -> *mut c_void {
    null_mut()
}

pub unsafe fn web_help(_web: *mut c_void, _script: *const c_char, _zooms: bool) {}

pub unsafe fn web_run(_web: *mut c_void, _script: *const c_char) {}

pub unsafe fn web_load(_web: *mut c_void, _scripts: bool, _remote: bool) {}

pub unsafe fn web_command(_web: *mut c_void, _key: c_char) {}

pub unsafe fn web_back(_web: *mut c_void) {}

pub unsafe fn web_find(_web: *mut c_void, _text: *const c_char, _backwards: bool) {}

pub unsafe fn web_shown(_web: *mut c_void, _on: bool) {}

pub unsafe fn web_state(_web: *mut c_void, _out: *mut Now) {}

pub unsafe fn web_clear(_web: *mut c_void) {}

pub unsafe fn web_close(_web: *mut c_void) {}

pub unsafe fn web_archive(
    _bytes: *const u8,
    _length: usize,
    _each: extern "C" fn(*mut c_void, *const c_char, *const c_char, *const c_char, *const u8, usize),
    _to: *mut c_void,
) {
}
