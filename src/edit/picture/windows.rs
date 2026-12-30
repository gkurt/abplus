//! The web view with the page of the picture editor. None of it works on Windows yet.

use std::ffi::{c_char, c_void};
use std::ptr::null_mut;

use super::RawPart;

/// Whether these files show here. `viewer::missing` takes the viewer out of the list otherwise.
pub const WORKS: bool = false;

pub unsafe fn draw_new(
    _holder: *mut c_void,
    _parts: *const RawPart,
    _count: usize,
    _told: extern "C" fn(*mut c_void, *const c_char, *const u8, usize) -> bool,
    _context: *mut c_void,
) -> *mut c_void {
    null_mut()
}

pub unsafe fn draw_run(_draw: *mut c_void, _script: *const c_char) {}

pub unsafe fn draw_shown(_draw: *mut c_void, _on: bool) {}

pub unsafe fn draw_focus(_draw: *mut c_void) {}

pub unsafe fn draw_close(_draw: *mut c_void) {}
