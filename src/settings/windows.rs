//! Which app opens which files on Windows, where only the person can change it. Nobody has run this yet.

use std::path::{Path, PathBuf};

/// Whether AB+ can become the app that opens a type of file.
pub const SETS_DEFAULTS: bool = false;
pub const ABOUT_DEFAULTS: &str = "Windows Settings has the list of which app opens which files.";
pub const NOT_INSTALLED: &str = "";
/// The page of the system's settings where the person can do it instead.
pub const DEFAULTS_PAGE: Option<&str> = Some("ms-settings:defaultapps");

pub fn default_app(_: &str) -> Option<PathBuf> {
    None
}

pub fn set_default_app(_: &str, _: &Path) -> Result<(), String> {
    Err("Windows lets only you change this".into())
}

pub fn bundle() -> Option<PathBuf> {
    None
}

pub fn in_finder() -> bool {
    false
}

pub fn show_finder_settings() {}
