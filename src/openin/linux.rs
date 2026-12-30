//! The other apps that can open a file. Only showing one in its folder works on Linux so far.

use std::ffi::{CStr, CString, c_char, c_void};
use std::path::Path;
use std::ptr::null_mut;

use crate::system::{open_address, os_text};

const LATER: &str = "This doesn't work on Linux yet";

pub unsafe fn ab_apps(
    _file: *const c_char,
    _ids: *const *const c_char,
    _id_count: usize,
    _paths: *const *const c_char,
    _path_count: usize,
) -> *mut c_char {
    null_mut()
}

pub unsafe fn ab_app_icon(_app: *const c_char, _rgba: *mut u8, _side: usize) -> bool {
    false
}

pub unsafe fn ab_open_in(
    _app: *const c_char,
    _path: *const c_char,
    _kind: u8,
    _args: *const *const c_char,
    _count: usize,
    done: extern "C" fn(*mut c_void, *const c_char),
    context: *mut c_void,
) {
    // The answer is copied before this returns.
    let why = CString::new(LATER).unwrap_or_default();
    done(context, why.as_ptr());
}

pub unsafe fn ab_reveal(path: *const c_char) {
    // SAFETY: the caller has a path that ends with a zero.
    let path = Path::new(os_text(unsafe { CStr::from_ptr(path) }));
    // Desktops have no common way to select the file.
    let _ = open_address(path.parent().unwrap_or(path));
}
