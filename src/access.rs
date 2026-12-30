//! Full Disk Access: whether macOS lets AB+ read every file without asking for each folder.

use std::fs::File;

use crate::demo;
use crate::system::open_address;

/// macOS has no question to ask for this. Only apps with full access can open this file, and trying doesn't make macOS ask.
pub fn is_full() -> bool {
    // The folders of a demo are none that macOS guards.
    demo::is_on() || File::open("/Library/Application Support/com.apple.TCC/TCC.db").is_ok()
}

/// Shows where apps get full access. Only the person can add one to the list there: macOS 27 no longer does when it refuses a file.
pub fn open_settings() -> Result<(), String> {
    let page = "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_AllFiles";
    let opened = open_address(page).map_err(|e| e.to_string())?;
    if opened { Ok(()) } else { Err("System Settings didn't open".into()) }
}
