//! Which app opens which files. None of it works on Windows yet.

use std::ffi::{CString, c_char, c_void};

/// Whether AB+ can become the app that opens a type of file. The settings leave it out otherwise.
pub const SETS_DEFAULTS: bool = false;

const LATER: &str = "This doesn't work on Windows yet";

pub unsafe fn ab_default_app(_ext: *const c_char, _out: *mut c_char, _len: usize) -> bool {
    false
}

pub unsafe fn ab_set_default_app(_ext: *const c_char, _app: *const c_char, done: extern "C" fn(*mut c_void, *const c_char), context: *mut c_void) {
    // The answer is copied before this returns.
    let why = CString::new(LATER).unwrap_or_default();
    done(context, why.as_ptr());
}

pub unsafe fn ab_in_finder() -> bool {
    false
}

pub unsafe fn ab_show_finder_settings() {}
