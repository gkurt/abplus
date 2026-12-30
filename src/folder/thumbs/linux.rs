//! Small pictures of files. None of it works on Linux yet.

use std::ffi::c_char;

pub unsafe fn ab_thumbnail(_path: *const c_char, _side: usize, _rgba: *mut u8, _width: *mut usize, _height: *mut usize) -> bool {
    false
}
