//! PDFs on systems without a viewer of their own. The crate `hayro` draws the pages, in Rust alone, and Rune shows them.
//!
//! `doc.rs` opens a file, `guard.rs` finds what would take too much memory, `words.rs` has the text of a page, `draw.rs` its pixels, `work.rs`
//! runs beside the window, `view.rs` is what the panel shows, and `make.rs` is for conversions, searching and details.

use std::sync::Arc;

use hayro::RenderCache;
use hayro::hayro_interpret::InterpreterCache;

mod doc;
mod draw;
mod guard;
pub mod make;
#[cfg(test)]
mod tests;
pub mod view;
mod words;
mod work;

use doc::Doc;

/// An open PDF.
pub struct Read(Arc<Doc>);

impl Read {
    /// The document in `bytes`, with its number of pages.
    pub fn open(bytes: &[u8]) -> Result<(Read, usize), String> {
        let doc = Doc::open(bytes)?;
        let pages = doc.sheets.len();
        Ok((Read(doc), pages))
    }

    pub fn new(bytes: &[u8]) -> Option<(Read, usize)> {
        Read::open(bytes).ok()
    }
}

/// A page as a picture of `w` by `h` pixels.
/// How many letters a page has. A scanned one has none of its own.
pub fn letters(read: &Read, page: usize) -> usize {
    words::read(&read.0, page, &InterpreterCache::new(), &|| true).map_or(0, |w| w.letters.len())
}

pub fn draw(read: &Read, page: usize, w: u32, h: u32) -> Option<Vec<u8>> {
    picture(&read.0, page, w, h).ok().map(|p| p.0)
}

fn picture(doc: &Doc, page: usize, w: u32, h: u32) -> Result<(Vec<u8>, Vec<&'static str>), &'static str> {
    let words = words::read(doc, page, &InterpreterCache::new(), &|| true).ok_or(words::DAMAGED)?;
    if let Some(why) = words.trouble {
        return Err(why);
    }
    let (rgba, mut notes) = draw::part(doc, page, &RenderCache::new(), [w, h], [0; 2], [w, h])?;
    words.notes.iter().for_each(|n| words::note(&mut notes, n));
    Ok((rgba, notes))
}
