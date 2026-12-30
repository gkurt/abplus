//! The documents that the core doesn't read: DOC, ODT and RTF. None of it works on Windows yet.

use std::path::Path;

/// Whether these documents show here. `viewer::missing` takes the viewer out of the list otherwise.
pub const WORKS: bool = false;

const LATER: &str = "This doesn't work on Windows yet";

/// The document as a page, or a page without a body when it can't be read. `kind` is its type: `doc`, `odt` or `rtf`.
pub fn html(_: &Path, _: &str) -> Result<String, String> {
    Err(LATER.into())
}

/// Only the text of a document.
pub fn plain_text(_: &Path) -> Result<Vec<u8>, String> {
    Err(LATER.into())
}

/// Writes a document as another type, such as `docx`.
pub fn rewrite(_from: &Path, _kind: &str, _to: &Path) -> Result<(), String> {
    Err(LATER.into())
}
