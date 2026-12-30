//! Files on the clipboard, copies and the Trash on macOS.

use std::ffi::{CStr, OsString, c_char, c_long, c_void};
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rune::Tx;

use super::Clip;
use crate::State;
use crate::system::c_path as c;

unsafe extern "C" {
    pub safe fn ab_alt_down() -> bool;
    safe fn ab_clipboard_change() -> c_long;
    safe fn ab_clipboard_count() -> c_long;
    fn ab_copy_files(paths: *const *const c_char, count: usize) -> c_long;
    fn ab_clipboard_files(ask: bool, length: *mut usize) -> *mut c_char;
    fn ab_copy_to(from: *const c_char, to: *const c_char) -> *mut c_char;
    fn ab_trash(path: *const c_char) -> *mut c_char;
    fn free(what: *mut c_void);
}

/// The menu of a file has "Cut". Finder moves what was copied instead.
pub const CUTS: bool = false;

/// The files that were copied here, and the number that macOS gave to that.
static COPIED: Mutex<Option<(c_long, Vec<PathBuf>)>> = Mutex::new(None);

/// `why` is null, or a text that is ours to free.
fn answer(why: *mut c_char) -> Result<(), String> {
    if why.is_null() {
        return Ok(());
    }
    // SAFETY: a text of `strdup`, which nothing else has.
    let said = unsafe { CStr::from_ptr(why) }.to_string_lossy().into_owned();
    unsafe { free(why.cast()) };
    Err(said)
}

/// Whether macOS moved a file to the Trash, or why not.
pub fn trash(path: &Path) -> Result<(), String> {
    // SAFETY: the path outlives the call.
    answer(unsafe { ab_trash(c(path)?.as_ptr()) })
}

pub fn copy_to(from: &Path, to: &Path) -> Result<(), String> {
    // SAFETY: the paths outlive the call.
    answer(unsafe { ab_copy_to(c(from)?.as_ptr(), c(to)?.as_ptr()) })
}

pub fn copy_files(paths: &[PathBuf], _cut: bool, _: &mut Tx) {
    let Ok(all) = paths.iter().map(|p| c(p)).collect::<Result<Vec<_>, _>>() else { return };
    let pointers: Vec<_> = all.iter().map(|p| p.as_ptr()).collect();
    // SAFETY: the paths outlive the call.
    *COPIED.lock().unwrap() = Some((unsafe { ab_copy_files(pointers.as_ptr(), pointers.len()) }, paths.to_vec()));
}

/// Hands over what is on the clipboard. Without `ask` it leaves out the names when macOS would ask the person.
pub fn with_clip(s: &mut State, ask: bool, tx: &mut Tx, then: impl FnOnce(&mut State, Clip, &mut Tx) + 'static) {
    then(s, clip(ask), tx);
}

fn clip(ask: bool) -> Clip {
    let count = usize::try_from(ab_clipboard_count()).unwrap_or(0);
    if count == 0 {
        return Clip::default();
    }
    if let Some((_, paths)) = COPIED.lock().unwrap().as_ref().filter(|c| c.0 == ab_clipboard_change()) {
        return Clip { count, names: Some(paths.clone()), cut: false };
    }
    let mut length = 0;
    // SAFETY: the answer is null, or `length` bytes that are ours to free.
    let bytes = unsafe { ab_clipboard_files(ask, &mut length) };
    if bytes.is_null() {
        return Clip { count, names: None, cut: false };
    }
    let all = unsafe { std::slice::from_raw_parts(bytes.cast::<u8>(), length) }.to_vec();
    unsafe { free(bytes.cast()) };
    let names: Vec<PathBuf> = all.split(|b| *b == 0).filter(|p| !p.is_empty()).map(|p| OsString::from_vec(p.to_vec()).into()).collect();
    Clip { count, names: Some(names), cut: false }
}
