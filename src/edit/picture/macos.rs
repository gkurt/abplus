use std::ffi::{c_char, c_void};

use rune::NativeView;

use super::RawPart;
pub use crate::web::native::{attach, behind};

/// Whether these files show here. `viewer::missing` takes the viewer out of the list otherwise.
pub const WORKS: bool = true;

type Told = extern "C" fn(*mut c_void, *const c_char, *const u8, usize) -> bool;

unsafe extern "C" {
    fn draw_new(holder: *mut c_void, parts: *const RawPart, count: usize, told: Told, context: *mut c_void) -> *mut c_void;
    pub fn draw_run(draw: *mut c_void, script: *const c_char);
    pub fn draw_shown(draw: *mut c_void, on: bool);
    pub fn draw_focus(draw: *mut c_void);
    pub fn draw_close(draw: *mut c_void);
}

/// `None` without a window system, as in tests.
pub unsafe fn open(slot: &NativeView, parts: *const RawPart, count: usize, told: Told, context: *mut c_void) -> Option<*mut c_void> {
    let holder = crate::system::holder(slot)?;
    // SAFETY: the holder is a live view, and the caller answers for the rest.
    Some(unsafe { draw_new(holder, parts, count, told, context) })
}
