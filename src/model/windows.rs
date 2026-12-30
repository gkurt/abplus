//! 3D models: reading, showing and writing them. None of it works on Windows yet.

use std::ffi::{c_char, c_void};
use std::path::Path;
use std::process::Command;
use std::ptr::null_mut;

use super::{Facts, File};
use crate::system::given;

/// Whether these files show here. `viewer::missing` takes the viewer out of the list otherwise.
pub const WORKS: bool = false;

const LATER: &str = "This doesn't work on Windows yet";

pub unsafe fn model_convert(_path: *const c_char, _extension: *const c_char, _files: *const File, _count: usize, _out: *const c_char) -> *mut c_char {
    given(LATER)
}

pub unsafe fn model_write(_from: *const c_char, _kind: *const c_char, _out: *const c_char) -> *mut c_char {
    given(LATER)
}

pub unsafe fn model_read(_path: *const c_char) -> *mut c_void {
    null_mut()
}

pub unsafe fn model_drop(_scene: *mut c_void) {}

pub unsafe fn model_about(_scene: *mut c_void, _out: *mut Facts) -> *mut c_char {
    null_mut()
}

pub unsafe fn model_new(_holder: *mut c_void, _scene: *mut c_void) -> *mut c_void {
    null_mut()
}

pub unsafe fn model_stand(_model: *mut c_void, _third: bool, _dark: bool) {}

pub unsafe fn model_show(_model: *mut c_void, _on: bool, _dark: bool, _back: u32, _ground: bool, _edges: i32) {}

pub unsafe fn model_command(_model: *mut c_void, _key: c_char) {}

pub unsafe fn model_play(_model: *mut c_void, _clip: i32, _play: bool) {}

pub unsafe fn model_close(_model: *mut c_void) {}

/// This program, where it may write only the file `out`, or with `folder` what is in its folder, and reach no network.
/// Nothing keeps it to that here yet, which has to come before a reader does.
pub fn sandboxed(me: &Path, _out: &Path, _folder: bool) -> Command {
    Command::new(me)
}
