//! New PDFs from other files, for systems without a writer of their own.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::draft::Draft;
use super::file::Pdf;
use super::object::Obj;
use super::pages::Picture;
use crate::convert::native;
use crate::load::file_name;

/// Programs stop at pages of this size, in points.
const LARGEST: f64 = 14_000.0;

fn write(draft: &Draft, out: &Path) -> Result<(), String> {
    let bytes = draft.write()?;
    draft.verify(&bytes)?;
    std::fs::write(out, bytes).map_err(|e| format!("The PDF can't be written: {e}"))
}

/// The pages of several PDFs in one.
pub fn join(files: &[PathBuf], out: &Path) -> Result<(), String> {
    let mut all = Draft::empty();
    for f in files {
        let failed = |why: String| format!("{} can't be added: {why}", file_name(f));
        let bytes = std::fs::read(f).map_err(|e| failed(e.to_string()))?;
        let pdf = Pdf::open(bytes.into()).map_err(failed)?;
        if pdf.trailer.has("Encrypt") {
            return Err(failed("it is protected".into()));
        }
        let from = Draft::new(Arc::new(pdf)).map_err(failed)?;
        let pages: Vec<usize> = (0..from.pages.len()).collect();
        let at = all.pages.len();
        all.insert_pages(&from, &pages, at).map_err(failed)?;
    }
    write(&all, out)
}

/// A PDF with a picture on its page. A JPEG goes in as it is, unless it has to be smaller.
pub fn from_picture(bytes: &[u8], svg: bool, side: Option<u32>, out: &Path) -> Result<(), String> {
    let whole = if side.is_none() { Picture::jpeg(bytes) } else { None };
    let read = || native::pixels(bytes, svg, side).map(|(w, h, rgba)| Picture::rgba([w, h], &rgba));
    let picture = whole.or_else(read).ok_or_else(|| format!("{} can't read this picture", crate::system::NAME))?;
    let [w, h] = picture.size.map(f64::from);
    let mut draft = Draft::empty();
    draft.insert_picture_as(&picture, 0, w * (LARGEST / w.max(h)).min(1.0));
    write(&draft, out)
}

/// A text in a PDF, whose bytes can be in one of several encodings.
pub fn said(bytes: &[u8]) -> String {
    Obj::Text(bytes.to_vec()).text().unwrap_or_default()
}
