//! Which app opens which files on Linux. A desktop keeps it for types, not for the endings of names.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::system::freedesktop::{Registry, config_home};
use crate::system::{own_tool, tool, why_not_started};

/// Whether AB+ can become the app that opens a type of file.
pub const SETS_DEFAULTS: bool = true;
pub const ABOUT_DEFAULTS: &str = "Open files in AB+ when you double-click them. The types can be given back to their previous apps. The button for all types does not include source code.";
pub const NOT_INSTALLED: &str = "Install AB+ from its package to change default apps.";
/// The page of the system's settings where the person can do it instead.
pub const DEFAULTS_PAGE: Option<&str> = None;
/// The name of our `.desktop` file.
const OURS: &str = "local.lab.abplus";

pub fn default_app(ext: &str) -> Option<PathBuf> {
    let all = Registry::now();
    all.apps_for(all.named(&format!("a.{ext}"))?).1.map(|e| e.path.clone())
}

pub fn set_default_app(ext: &str, app: &Path) -> Result<(), String> {
    let all = Registry::now();
    let kind = all.named(&format!("a.{ext}")).ok_or("This system doesn't know the type")?;
    let app = all.apps().iter().find(|a| a.path == app).ok_or("The app is no longer installed")?;
    let program = "xdg-mime";
    // xdg-mime fails without this folder.
    let _ = fs::create_dir_all(config_home());
    let out = Command::new(own_tool(program)).args(["default", &format!("{}.desktop", app.id), kind]).output();
    Registry::forget();
    match out {
        Ok(out) if out.status.success() => Ok(()),
        Ok(out) => Err(String::from_utf8_lossy(&out.stderr).trim().to_owned()),
        Err(e) => Err(why_not_started(program, &e)),
    }
}

/// The `.desktop` file that starts this program, or `None` when it isn't installed and so can't be a default.
pub fn bundle() -> Option<PathBuf> {
    let all = Registry::now();
    let ours = all.app(OURS)?;
    let program = PathBuf::from(ours.program().into_iter().next()?);
    let program = if program.is_absolute() { program } else { tool(&program.to_string_lossy())? };
    (program.canonicalize().ok()? == env::current_exe().ok()?.canonicalize().ok()?).then(|| ours.path.clone())
}

pub fn in_finder() -> bool {
    false
}

pub fn show_finder_settings() {}
