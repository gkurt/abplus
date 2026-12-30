//! Which app opens which files on macOS, and AB+ in Finder's menu.

use std::env;
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;

/// Whether AB+ can become the app that opens a type of file.
pub const SETS_DEFAULTS: bool = true;
pub const ABOUT_DEFAULTS: &str = "Open files in AB+ when you double-click them. macOS may ask you to confirm. The types can be given back to their previous apps. The button for all types does not include source code.";
pub const NOT_INSTALLED: &str = "Run AB+ from its app bundle to change default apps.";
/// The page of the system's settings where the person can do it instead.
pub const DEFAULTS_PAGE: Option<&str> = None;

unsafe extern "C" {
    fn ab_in_finder() -> bool;
    fn ab_show_finder_settings();
    fn ab_default_app(ext: *const c_char, out: *mut c_char, len: usize) -> bool;
    fn ab_set_default_app(ext: *const c_char, app: *const c_char, done: extern "C" fn(*mut c_void, *const c_char), context: *mut c_void);
}

pub fn default_app(ext: &str) -> Option<PathBuf> {
    let c = CString::new(ext).ok()?;
    let mut out = [0 as c_char; 2048];
    // SAFETY: `ab_default_app` writes a terminated string of at most `len` bytes.
    unsafe {
        ab_default_app(c.as_ptr(), out.as_mut_ptr(), out.len()).then(|| PathBuf::from(CStr::from_ptr(out.as_ptr()).to_string_lossy().into_owned()))
    }
}

/// This app's bundle, or `None` when it runs without one and so can't be a default.
pub fn bundle() -> Option<PathBuf> {
    let exe = env::current_exe().ok()?;
    exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")).map(Path::to_owned)
}

/// Waits until macOS has answered, which can ask the person.
pub fn set_default_app(ext: &str, app: &Path) -> Result<(), String> {
    extern "C" fn done(context: *mut c_void, error: *const c_char) {
        // SAFETY: `context` is the box made below, and AppKit answers once.
        let send = unsafe { Box::from_raw(context.cast::<Sender<Option<String>>>()) };
        let error = (!error.is_null()).then(|| unsafe { CStr::from_ptr(error) }.to_string_lossy().into_owned());
        let _ = send.send(error);
    }
    let (Ok(e), Ok(a)) = (CString::new(ext), CString::new(app.to_string_lossy().into_owned())) else { return Ok(()) };
    let (send, receive) = channel::<Option<String>>();
    unsafe { ab_set_default_app(e.as_ptr(), a.as_ptr(), done, Box::into_raw(Box::new(send)).cast()) };
    match receive.recv_timeout(Duration::from_secs(120)) {
        Ok(None) => Ok(()),
        Ok(Some(why)) => Err(why),
        Err(_) => Err("macOS did not answer".into()),
    }
}

/// Whether Finder's menu has AB+. macOS asks the person, not the app.
pub fn in_finder() -> bool {
    // SAFETY: it takes nothing and returns a flag.
    bundle().is_some() && unsafe { ab_in_finder() }
}

/// Opens the list in System Settings where it is turned on.
pub fn show_finder_settings() {
    // SAFETY: called on the main thread, as button presses are.
    unsafe { ab_show_finder_settings() }
}
