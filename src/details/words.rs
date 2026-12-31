//! Text in pictures and on pages. macOS recognizes it with the Vision framework (`words.m`), on this computer and without a network.
//! Another system can have its own `on_picture`, `on_page` and `pdf`.

/// A line of text, and where it is: left, top, width and height as parts of the whole.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub at: [f32; 4],
    pub said: String,
}

pub use here::{AVAILABLE, on_page, on_picture, on_pixels, pdf};

#[cfg(target_os = "macos")]
mod here {
    use std::ffi::{CStr, c_char, c_int, c_void};

    use super::Line;

    pub const AVAILABLE: bool = true;

    unsafe extern "C" {
        fn words_find(bytes: *const u8, length: usize, page: c_int) -> *mut c_char;
        fn words_see(rgba: *const u8, width: usize, height: usize) -> *mut c_char;
        fn words_pdf(bytes: *const u8, length: usize) -> *mut c_char;
        fn free(what: *mut c_void);
    }

    fn told(raw: *mut c_char) -> Option<String> {
        if raw.is_null() {
            return None;
        }
        // SAFETY: words.m ends it with a zero, and it is ours to free.
        unsafe {
            let said = CStr::from_ptr(raw).to_string_lossy().into_owned();
            free(raw.cast());
            Some(said)
        }
    }

    fn find(file: &[u8], page: usize) -> Result<Vec<Line>, String> {
        // SAFETY: words.m reads only `length` bytes, and only during the call.
        let said = told(unsafe { words_find(file.as_ptr(), file.len(), page as c_int) }).ok_or("macOS can't read this picture.")?;
        Ok(said.lines().filter_map(super::line).collect())
    }

    /// The text in a picture file.
    pub fn on_picture(file: &[u8]) -> Result<Vec<Line>, String> {
        find(file, 0)
    }

    /// The text in pixels.
    pub fn on_pixels(rgba: &[u8], w: u32, h: u32) -> Result<Vec<Line>, String> {
        if w == 0 || h == 0 || (w as usize * h as usize).checked_mul(4) != Some(rgba.len()) {
            return Err("Invalid picture size.".into());
        }
        // SAFETY: words.m reads four bytes for each pixel, and only during the call.
        let said = told(unsafe { words_see(rgba.as_ptr(), w as usize, h as usize) }).ok_or("macOS couldn't recognize text on this page.")?;
        Ok(said.lines().filter_map(super::line).collect())
    }

    /// The text on a page of a PDF, counted from 1.
    pub fn on_page(file: &[u8], page: usize) -> Result<Vec<Line>, String> {
        find(file, page)
    }

    /// What a PDF says about itself.
    pub fn pdf(file: &[u8]) -> Vec<(String, String)> {
        // SAFETY: as above.
        let said = told(unsafe { words_pdf(file.as_ptr(), file.len()) }).unwrap_or_default();
        said.lines().filter_map(|l| l.split_once('\t')).map(|(a, b)| (a.to_owned(), b.to_owned())).collect()
    }
}

#[cfg(not(target_os = "macos"))]
mod here {
    use super::Line;

    pub const AVAILABLE: bool = false;

    pub fn on_picture(_: &[u8]) -> Result<Vec<Line>, String> {
        Err("Text in pictures can't be read on this system yet.".into())
    }

    pub fn on_pixels(_: &[u8], _: u32, _: u32) -> Result<Vec<Line>, String> {
        on_picture(&[])
    }

    pub fn on_page(file: &[u8], _: usize) -> Result<Vec<Line>, String> {
        on_picture(file)
    }

    pub fn pdf(file: &[u8]) -> Vec<(String, String)> {
        crate::pdf::drawn::make::facts(file)
    }
}

/// Four numbers and the text, with tabs between them.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn line(l: &str) -> Option<Line> {
    let mut parts = l.splitn(5, '\t');
    let mut at = [0.0f32; 4];
    for n in &mut at {
        *n = parts.next()?.parse().ok().filter(|n: &f32| n.is_finite())?.clamp(0.0, 1.0);
    }
    Some(Line { at, said: crate::media::subtitles::tidy(parts.next()?) })
}
