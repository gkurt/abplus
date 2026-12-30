//! 3D models on Windows. Nothing shuts the process that reads one in here, so none is read.

use std::path::Path;
use std::process::Command;

/// Whether models show here. `viewer::missing` takes the viewer out of the list otherwise.
pub const WORKS: bool = false;

pub fn sandboxed(me: &Path, _out: &Path, _folder: bool) -> Command {
    Command::new(me)
}

#[cfg(not(test))]
pub fn close_others() {}

#[cfg(not(test))]
pub fn shut_in(_folder: Option<&Path>) -> Result<(), String> {
    Err("AB+ reads models only where it can shut the reader in, which it can't on Windows yet".into())
}
