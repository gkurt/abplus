use std::path::Path;
use std::process::Command;

pub const WORKS: bool = true;

/// The document as a page, or a page without a body when it can't be read. `kind` is its type: `doc`, `odt` or `rtf`.
pub fn html(path: &Path, kind: &str) -> Result<String, String> {
    let done = Command::new("/usr/bin/textutil").args(["-format", kind, "-convert", "html", "-stdout"]).arg(path).output();
    let done = done.map_err(|e| format!("textutil: {e}"))?;
    Ok(if done.status.success() { String::from_utf8_lossy(&done.stdout).into_owned() } else { String::new() })
}

/// Only the text of a document.
pub fn plain_text(path: &Path) -> Result<Vec<u8>, String> {
    let program = "/usr/bin/textutil";
    let done = Command::new(program).args(["-convert", "txt", "-stdout"]).arg(path).output().map_err(|e| format!("{program}: {e}"))?;
    if done.status.success() { Ok(done.stdout) } else { Err(String::from_utf8_lossy(&done.stderr).trim().to_owned()) }
}

/// Writes a document as another type, such as `docx`.
pub fn rewrite(from: &Path, kind: &str, to: &Path) -> Result<(), String> {
    let done = Command::new("/usr/bin/textutil").args(["-convert", kind, "-output"]).arg(to).arg(from).output().map_err(|e| e.to_string())?;
    if done.status.success() && to.exists() { Ok(()) } else { Err("macOS can't convert this document. It may be damaged".into()) }
}
