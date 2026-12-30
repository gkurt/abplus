//! The dialogs of other apps, through `src/picker.m`.

use std::env;
use std::ffi::{CStr, CString, c_char};
use std::path::Path;
use std::ptr::null;

use super::{Dialog, Kind};
use crate::system::c_path;
use crate::{APP, State};

pub const WORKS: bool = true;

unsafe extern "C" {
    safe fn ab_dialogs_allowed() -> bool;
    safe fn ab_dialogs_ask();
    safe fn ab_dialogs_on_change(changed: extern "C" fn());
    fn ab_dialogs_watch(
        on: bool,
        skip: *const c_char,
        only: *const c_char,
        found: unsafe extern "C" fn(u64, bool, *const c_char, *const c_char, *const f64),
        told: extern "C" fn(u64, bool),
        gone: extern "C" fn(u64),
    );
    fn ab_dialog_place(at: *const f64, width: f64, height: f64, out: *mut f64);
    fn ab_dialog_give(dialog: u64, path: *const c_char, folder: bool) -> i32;
    safe fn ab_dialog_leave(dialog: u64);
    safe fn ab_come_to_front();
}

fn tell(what: impl FnOnce(&mut State, &mut rune::Tx) + Send + 'static) {
    if let Some(app) = APP.get() {
        app.update(what);
    }
}

unsafe extern "C" fn found(id: u64, saves: bool, app: *const c_char, bundle: *const c_char, at: *const f64) {
    // SAFETY: both names end in a zero, and `at` has four numbers. They live as long as this call.
    let (app, bundle, at) = unsafe { (CStr::from_ptr(app), CStr::from_ptr(bundle), at.cast::<[f64; 4]>().read()) };
    let own = |s: &CStr| s.to_string_lossy().into_owned();
    let dialog = Dialog { id, kind: if saves { Kind::Save } else { Kind::Open }, app: own(app), bundle: own(bundle), at, folders: false };
    tell(move |s, tx| s.dialog_found(dialog, tx));
}

extern "C" fn told(id: u64, folders: bool) {
    tell(move |s, _| s.dialog_told(id, folders));
}

extern "C" fn gone(id: u64) {
    tell(move |s, _| s.dialog_gone(id));
}

pub fn allowed() -> bool {
    ab_dialogs_allowed()
}

/// Puts AB+ in the list of apps that can get the permission.
pub fn ask() {
    ab_dialogs_ask();
}

/// Starts or stops watching when the person changes the permission.
pub fn on_change() {
    extern "C" fn changed() {
        tell(|s, _| s.watch_dialogs());
    }
    ab_dialogs_on_change(changed);
}

/// Has to be called on the main thread. `skip` are the bundle IDs of apps that keep their dialogs.
pub fn watch(on: bool, skip: &[&str]) {
    let Ok(skip) = CString::new(skip.join("\n")) else { return };
    // A test run must not take over the dialogs of the person at this Mac.
    let only = env::var("ABP_DIALOGS_OF").ok().and_then(|n| CString::new(n).ok());
    // SAFETY: the texts end in a zero and are copied, and the functions live for ever.
    unsafe { ab_dialogs_watch(on, skip.as_ptr(), only.as_ref().map_or(null(), |o| o.as_ptr()), found, told, gone) };
}

/// Where a window of this size goes to be over a dialog.
pub fn place(at: [f64; 4], (width, height): (f32, f32)) -> [f64; 4] {
    let mut out = [0.0; 4];
    // SAFETY: both have four numbers.
    unsafe { ab_dialog_place(at.as_ptr(), width.into(), height.into(), out.as_mut_ptr()) };
    out
}

/// Takes a dialog to a path, and presses its button if it is one for opening. Can take some seconds.
pub fn give(dialog: u64, path: &Path, folder: bool) -> Result<(), String> {
    let path = c_path(path).map_err(|e| e.to_string())?;
    // SAFETY: the path ends in a zero.
    let why = match unsafe { ab_dialog_give(dialog, path.as_ptr(), folder) } {
        0 => return Ok(()),
        1 => "The dialog has closed.",
        2 => "macOS doesn't allow AB+ to use the dialog. The permission is in System Settings, under Accessibility.",
        3 => "The app with the dialog didn't come to the front, so nothing was typed.",
        4 => "Another app came to the front, so AB+ stopped. Try it again.",
        5 => "The dialog doesn't take a path from AB+. Use the normal dialog.",
        6 => "The dialog didn't go to this file. Try it again, or use the normal dialog.",
        7 if folder => "The dialog doesn't accept this folder.",
        7 => "The dialog doesn't accept this file.",
        8 => "The dialog has the file, but it is still open. Look at the normal dialog.",
        9 => "A key was held down for too long, so nothing was typed. Try it again.",
        _ => "The app with the dialog doesn't answer. Try it again, or use the normal dialog.",
    };
    Err(why.into())
}

/// Brings AB+ to the front. Waits for the main thread, so it can't run there.
pub fn come_to_front() {
    ab_come_to_front();
}

/// Brings the dialog to the front, and leaves it to the person.
pub fn leave(dialog: u64) {
    ab_dialog_leave(dialog);
}
