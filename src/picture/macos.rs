use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::{env, fs, process};

pub const WORKS: bool = true;

/// Whether this type can be made here, by the ending that `convert.rs` gives it.
pub fn writes(_: &str) -> bool {
    true
}

/// A PNG of the picture at `path`, in a format that Rune can't decode.
pub fn as_png(path: &Path) -> Result<Vec<u8>, String> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let out = env::temp_dir().join(format!("abplus-{}-{}.png", process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let program = "/usr/bin/sips";
    let done =
        Command::new(program).args(["-s", "format", "png"]).arg(path).arg("--out").arg(&out).output().map_err(|e| format!("{program}: {e}"))?;
    let png = if done.status.success() {
        fs::read(&out).map_err(|_| "macOS can't read this picture".into())
    } else {
        Err(String::from_utf8_lossy(&done.stderr).trim().to_owned())
    };
    let _ = fs::remove_file(&out);
    png
}
