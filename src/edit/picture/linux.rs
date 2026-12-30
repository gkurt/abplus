//! The web view with the page of the picture editor. It is one of those in `web/linux.rs`.

use std::ffi::{c_char, c_void};
use std::ptr::null_mut;

use rune::NativeView;

use super::RawPart;
use crate::web::native::{Told, open_editor, trouble};
pub use crate::web::native::{attach, behind, draw_focus, web_close as draw_close, web_run as draw_run, web_shown as draw_shown};

/// Whether these files show here. `viewer::missing` takes the viewer out of the list otherwise.
pub const WORKS: bool = true;

/// `None` without a window system, as in tests.
pub unsafe fn open(_: &NativeView, parts: *const RawPart, count: usize, told: Told, context: *mut c_void) -> Option<*mut c_void> {
    // SAFETY: the caller's.
    let page = unsafe { open_editor(parts.cast(), count, told, context) }?;
    if page.is_null() {
        let why = trouble();
        told(context, c"error".as_ptr(), why.as_ptr(), why.len());
        return Some(null_mut::<c_char>().cast());
    }
    Some(page)
}
