//! What `web.m` does, and what only the other systems need.

use std::ffi::{c_char, c_void};

use rune::{El, KeyEvent, NativeView, Waker};

use super::{Now, RawPart};

/// Whether these files show here. `viewer::missing` takes the viewer out of the list otherwise.
pub const WORKS: bool = true;

unsafe extern "C" {
    #[allow(clippy::too_many_arguments)]
    pub fn web_print(
        file: *const c_char,
        parts: *const RawPart,
        count: usize,
        css: *const c_char,
        width: f64,
        height: f64,
        edges: *const f64,
        slides: bool,
        out: *const c_char,
    ) -> *mut c_char;
    fn web_new(
        holder: *mut c_void,
        file: *const c_char,
        parts: *const RawPart,
        count: usize,
        wake: extern "C" fn(*mut c_void),
        context: *mut c_void,
    ) -> *mut c_void;
    pub fn web_help(web: *mut c_void, script: *const c_char, zooms: bool);
    pub fn web_run(web: *mut c_void, script: *const c_char);
    pub fn web_load(web: *mut c_void, scripts: bool, remote: bool);
    pub fn web_command(web: *mut c_void, key: c_char);
    pub fn web_back(web: *mut c_void);
    pub fn web_find(web: *mut c_void, text: *const c_char, backwards: bool);
    pub fn web_shown(web: *mut c_void, on: bool);
    pub fn web_state(web: *mut c_void, out: *mut Now);
    fn web_clear(web: *mut c_void);
    pub fn web_close(web: *mut c_void);
}

/// Makes a web view in the slot. `None` without a window system, as in tests.
pub unsafe fn open(
    slot: &NativeView,
    file: *const c_char,
    parts: *const RawPart,
    count: usize,
    wake: extern "C" fn(*mut c_void),
    context: *mut c_void,
) -> Option<*mut c_void> {
    let holder = crate::system::holder(slot)?;
    // SAFETY: the holder is a live view, and the caller answers for the rest.
    Some(unsafe { web_new(holder, file, parts, count, wake, context) })
}

/// Lets what is behind the page through where it paints nothing. Whether that can be done here.
pub unsafe fn see_through(web: *mut c_void) -> bool {
    // SAFETY: the caller's.
    unsafe { web_clear(web) };
    true
}

pub fn prepare() {}

pub fn wake_with(_: Waker) {}

pub fn pump() -> bool {
    false
}

pub fn scale(_: f32) {}

/// The view is in its slot from the start.
pub unsafe fn attach(_: *mut c_void, _: &NativeView) {}

/// AppKit hands the keys that a page doesn't use to the window by itself.
pub fn keys() -> Vec<KeyEvent> {
    Vec::new()
}

pub fn release() {}

/// Menus and dialogs show over a page here.
pub fn beneath(_: u64, mut draw: impl FnMut() -> (El, bool)) -> El {
    draw().0
}

pub unsafe fn behind(page: El, _: *mut c_void) -> El {
    page
}
