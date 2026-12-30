//! What `convert.m` does with macOS's own frameworks.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32};

use super::{Options, Work};
use crate::system::c_path as c;

/// `side` is 0 for a picture as large as it is, `stop` becomes true when the person has had enough, and `done` counts to 1000.
#[repr(C)]
pub struct Job {
    pub quality: f64,
    pub side: c_int,
    pub bare: bool,
    pub stop: *const AtomicBool,
    pub done: *const AtomicU32,
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn picture_write(bytes: *const u8, length: usize, svg: bool, kind: *const c_char, out: *const c_char, job: *const Job) -> *mut c_char;
    fn picture_pixels(bytes: *const u8, length: usize, svg: bool, side: c_int, width: *mut u32, height: *mut u32) -> *mut u8;
    fn picture_about(bytes: *const u8, length: usize, width: *mut u32, height: *mut u32) -> bool;
    fn font_plain(bytes: *const u8, length: usize, face: c_int, size: *mut usize) -> *mut u8;
    fn sound_write(path: *const c_char, kind: c_char, out: *const c_char, job: *const Job) -> *mut c_char;
    fn film_write(path: *const c_char, mov: bool, hevc: bool, out: *const c_char, copied: *mut bool, job: *const Job) -> *mut c_char;
    fn film_gif(path: *const c_char, out: *const c_char, cut: *mut bool, job: *const Job) -> *mut c_char;
}

#[cfg(not(target_os = "macos"))]
use crate::picture::native::{picture_about, picture_pixels, picture_write};

/// Outside macOS `film.rs` leaves sound and film to ffmpeg, and never comes here.
#[cfg(not(target_os = "macos"))]
mod film {
    use super::{Job, c_char};
    use crate::system::given;

    const WHY: &str = "Sound and video are only converted by ffmpeg here";

    pub unsafe fn sound_write(_: *const c_char, _: c_char, _: *const c_char, _: *const Job) -> *mut c_char {
        given(WHY)
    }

    pub unsafe fn film_write(_: *const c_char, _: bool, _: bool, _: *const c_char, _: *mut bool, _: *const Job) -> *mut c_char {
        given(WHY)
    }

    pub unsafe fn film_gif(_: *const c_char, _: *const c_char, _: *mut bool, _: *const Job) -> *mut c_char {
        given(WHY)
    }
}
#[cfg(not(target_os = "macos"))]
use film::{film_gif, film_write, sound_write};

unsafe extern "C" {
    fn free(what: *mut c_void);
}

pub fn job(o: &Options, work: &Work) -> Job {
    Job { quality: f64::from(o.quality) / 100.0, side: o.side.map_or(0, |s| s as c_int), bare: o.bare, stop: &*work.stop, done: &*work.done }
}

/// Turns what a function of convert.m says into a result.
pub fn told(raw: *mut c_char) -> Result<(), String> {
    if raw.is_null() {
        return Ok(());
    }
    // SAFETY: it ends with a zero, and is ours to free.
    unsafe {
        let text = CStr::from_ptr(raw).to_string_lossy().into_owned();
        free(raw.cast());
        Err(text)
    }
}

/// Bytes that C has made, as our own.
fn taken(raw: *mut u8, size: usize) -> Option<Vec<u8>> {
    if raw.is_null() {
        return None;
    }
    // SAFETY: convert.m says how long it is, and it is ours to free.
    unsafe {
        let out = std::slice::from_raw_parts(raw, size).to_vec();
        free(raw.cast());
        Some(out)
    }
}

// SAFETY, for all that follows: the texts and bytes outlive the calls, which keep none of them.

pub fn picture(bytes: &[u8], svg: bool, kind: &CStr, out: &Path, o: &Options, work: &Work) -> Result<(), String> {
    told(unsafe { picture_write(bytes.as_ptr(), bytes.len(), svg, kind.as_ptr(), c(out)?.as_ptr(), &job(o, work)) })
}

/// Width, height, and red, green, blue and alpha of each pixel.
pub fn pixels(bytes: &[u8], svg: bool, side: Option<u32>) -> Option<(u32, u32, Vec<u8>)> {
    let (mut w, mut h) = (0, 0);
    let raw = unsafe { picture_pixels(bytes.as_ptr(), bytes.len(), svg, side.map_or(0, |s| s as c_int), &mut w, &mut h) };
    Some((w, h, taken(raw, w as usize * h as usize * 4)?))
}

pub fn picture_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let (mut w, mut h) = (0, 0);
    unsafe { picture_about(bytes.as_ptr(), bytes.len(), &mut w, &mut h) }.then_some((w, h))
}

pub fn as_png(bytes: &[u8], svg: bool) -> Option<Vec<u8>> {
    let folder = super::Folder::new(&std::env::temp_dir()).ok()?;
    let out = folder.path().join("a.png");
    picture(bytes, svg, c"public.png", &out, &Options::default(), &Work::default()).ok()?;
    std::fs::read(out).ok()
}

#[cfg(not(target_os = "macos"))]
pub use crate::font::drawn::plain as plain_font;

/// A face of a font as TrueType or OpenType.
#[cfg(target_os = "macos")]
pub fn plain_font(bytes: &[u8], face: usize) -> Option<Vec<u8>> {
    let mut size = 0;
    let raw = unsafe { font_plain(bytes.as_ptr(), bytes.len(), face as c_int, &mut size) };
    taken(raw, size)
}

pub fn sound(path: &Path, kind: u8, out: &Path, o: &Options, work: &Work) -> Result<(), String> {
    told(unsafe { sound_write(c(path)?.as_ptr(), kind as c_char, c(out)?.as_ptr(), &job(o, work)) })
}

/// Returns whether the film was copied as it is.
pub fn film(path: &Path, mov: bool, hevc: bool, out: &Path, o: &Options, work: &Work) -> Result<bool, String> {
    let mut copied = false;
    told(unsafe { film_write(c(path)?.as_ptr(), mov, hevc, c(out)?.as_ptr(), &mut copied, &job(o, work)) })?;
    Ok(copied)
}

/// Returns whether its end is missing.
pub fn gif(path: &Path, out: &Path, o: &Options, work: &Work) -> Result<bool, String> {
    let mut cut = false;
    told(unsafe { film_gif(c(path)?.as_ptr(), c(out)?.as_ptr(), &mut cut, &job(o, work)) })?;
    Ok(cut)
}
