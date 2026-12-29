//! Full Disk Access: whether macOS lets AB+ read every file without asking for each folder.

use std::fs::File;
use std::process::Command;

/// macOS has no question to ask for this. Only apps with full access can open this file, and trying doesn't make macOS ask. Being refused
/// is also what puts an app in the list of System Settings, so the file has to exist: the one in the home folder is gone from macOS 27.
pub fn is_full() -> bool {
    File::open("/Library/Application Support/com.apple.TCC/TCC.db").is_ok()
}

/// Shows the list of apps with full access. Only the person can turn one on there.
pub fn open_settings() -> Result<(), String> {
    is_full();
    let page = "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_AllFiles";
    let status = Command::new("/usr/bin/open").arg(page).status().map_err(|e| e.to_string())?;
    if status.success() { Ok(()) } else { Err("System Settings didn't open".into()) }
}
