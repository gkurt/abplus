//! Small pictures of files: our own, of pictures. Other files keep their icon.

use std::ffi::{CStr, c_char};
use std::path::Path;

use crate::system::os_text;

#[path = "ours.rs"]
mod ours;

/// `path` has to end with a zero, and `rgba` has room for `side` rows of `side` pixels.
pub unsafe fn ab_thumbnail(path: *const c_char, side: usize, rgba: *mut u8, width: *mut usize, height: *mut usize) -> bool {
    // SAFETY: the caller has a path that ends with a zero.
    let Some((w, h, pixels)) = ours::picture(Path::new(os_text(unsafe { CStr::from_ptr(path) })), side as u32) else { return false };
    // SAFETY: the picture fits in `side`, which the buffer holds.
    unsafe {
        rgba.copy_from_nonoverlapping(pixels.as_ptr(), pixels.len());
        (*width, *height) = (w as usize, h as usize);
    }
    true
}
