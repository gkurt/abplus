//! The other apps that can open a file. Only showing one in its folder works on Windows so far.

use std::ffi::{CStr, CString, OsString, c_char, c_void};
use std::path::Path;
use std::process::Command;
use std::ptr::null_mut;

use crate::system::os_text;

const LATER: &str = "This doesn't work on Windows yet";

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
    let mut select = OsString::from("/select,");
    select.push(path);
    let _ = Command::new("explorer").arg(select).status();
}
