//! Video and sound: what is in a file, and conversions. Rune plays them. None of it works on Windows yet.

use std::ffi::c_char;
use std::sync::atomic::AtomicBool;

use super::Tracks;
use crate::convert::native::Job;
use crate::system::given;

/// Whether these files show here. `viewer::missing` takes the viewer out of the list otherwise.
pub const WORKS: bool = false;

const LATER: &str = "This doesn't work on Windows yet";

pub unsafe fn media_decoders() -> bool {
    false
}

pub unsafe fn media_tracks(_path: *const c_char, _out: *mut Tracks) {}

pub unsafe fn media_wave(_path: *const c_char, _peaks: *mut f32, _count: usize, _stop: *const AtomicBool) -> bool {
    false
}

pub unsafe fn sound_write(_path: *const c_char, _kind: c_char, _out: *const c_char, _job: *const Job) -> *mut c_char {
    given(LATER)
}

pub unsafe fn film_write(_path: *const c_char, _mov: bool, _hevc: bool, _out: *const c_char, _copied: *mut bool, _job: *const Job) -> *mut c_char {
    given(LATER)
}

pub unsafe fn film_gif(_path: *const c_char, _out: *const c_char, _cut: *mut bool, _job: *const Job) -> *mut c_char {
    given(LATER)
}
