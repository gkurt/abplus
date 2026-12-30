//! The clipboard for files and the Trash. Only copying works on Windows so far.

use std::ffi::{CStr, c_char, c_long};
use std::path::Path;
use std::ptr::null_mut;

use crate::system::{copy_all, given, os_text};

const LATER: &str = "This doesn't work on Windows yet";

pub fn ab_alt_down() -> bool {
    false
}

pub fn ab_clipboard_change() -> c_long {
    0
}

pub fn ab_clipboard_count() -> c_long {
    0
}

pub unsafe fn ab_copy_file(_path: *const c_char) -> c_long {
    0
}

pub unsafe fn ab_clipboard_files(_ask: bool, _length: *mut usize) -> *mut c_char {
    null_mut()
}

pub unsafe fn ab_copy_to(from: *const c_char, to: *const c_char) -> *mut c_char {
    // SAFETY: the caller has paths that end with a zero.
    let [from, to] = [from, to].map(|p| Path::new(os_text(unsafe { CStr::from_ptr(p) })));
    copy_all(from, to).map_or_else(|e| given(&e.to_string()), |()| null_mut())
}

pub unsafe fn ab_trash(_path: *const c_char) -> *mut c_char {
    given(LATER)
}
