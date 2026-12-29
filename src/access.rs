//! Full Disk Access: whether macOS lets AB+ read every file without asking for each folder.

use std::fs::File;
use std::process::Command;

use crate::files::home;

/// macOS has no question to ask for this. Only apps with full access can open this file, and trying doesn't make macOS ask.
pub fn is_full() -> bool {
    File::open("/Library/Application Support/com.apple.TCC/TCC.db").is_ok()
}

/// Gets AB+ into the list of System Settings, where an app is only once macOS has refused it one of these. The file that `is_full` tries
/// doesn't count.
fn enter_list() {
    for path in ["Library/Safari/Bookmarks.plist", "Library/Safari", "Library/Mail", "Library/Messages", ".Trash"] {
        let _ = File::open(home().join(path));
    }
}

/// Shows the list of apps with full access. Only the person can turn one on there.
pub fn open_settings() -> Result<(), String> {
    enter_list();
    let page = "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_AllFiles";
    let status = Command::new("/usr/bin/open").arg(page).status().map_err(|e| e.to_string())?;
    if status.success() { Ok(()) } else { Err("System Settings didn't open".into()) }
}
