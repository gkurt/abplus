//! What `convert.m` does with macOS's own frameworks.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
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
    fn pdf_from_picture(bytes: *const u8, length: usize, svg: bool, out: *const c_char, job: *const Job) -> *mut c_char;
    fn pdf_pictures(bytes: *const u8, length: usize, kind: *const c_char, out: *const c_char, count: *mut c_int, job: *const Job) -> *mut c_char;
    fn pdf_words(bytes: *const u8, length: usize, rich: bool, out: *const c_char, job: *const Job) -> *mut c_char;
    fn pdf_each(bytes: *const u8, length: usize, to: *mut c_void, each: extern "C" fn(*mut c_void, u32, *const c_char) -> bool) -> *mut c_char;
    fn pdf_join(files: *const *const c_char, count: usize, out: *const c_char) -> *mut c_char;
    fn font_plain(bytes: *const u8, length: usize, face: c_int, size: *mut usize) -> *mut u8;
    fn sound_write(path: *const c_char, kind: c_char, out: *const c_char, job: *const Job) -> *mut c_char;
    fn film_write(path: *const c_char, mov: bool, hevc: bool, out: *const c_char, copied: *mut bool, job: *const Job) -> *mut c_char;
    fn film_gif(path: *const c_char, out: *const c_char, cut: *mut bool, job: *const Job) -> *mut c_char;
}

#[cfg(not(target_os = "macos"))]
use crate::{
    font::native::font_plain,
    pdf::native::{pdf_each, pdf_from_picture, pdf_join, pdf_pictures, pdf_words},
    picture::native::{picture_about, picture_pixels, picture_write},
};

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

fn job(o: &Options, work: &Work) -> Job {
    Job { quality: f64::from(o.quality) / 100.0, side: o.side.map_or(0, |s| s as c_int), bare: o.bare, stop: &*work.stop, done: &*work.done }
}

/// Turns what a function of convert.m says into a result.
fn told(raw: *mut c_char) -> Result<(), String> {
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

pub fn picture_pdf(bytes: &[u8], svg: bool, out: &Path, o: &Options, work: &Work) -> Result<(), String> {
    told(unsafe { pdf_from_picture(bytes.as_ptr(), bytes.len(), svg, c(out)?.as_ptr(), &job(o, work)) })
}

/// `out` has a `%d` where the number of the page goes.
pub fn pdf_pages(bytes: &[u8], kind: &CStr, out: &Path, o: &Options, work: &Work) -> Result<usize, String> {
    let mut count = 0;
    told(unsafe { pdf_pictures(bytes.as_ptr(), bytes.len(), kind.as_ptr(), c(out)?.as_ptr(), &mut count, &job(o, work)) })?;
    Ok(count as usize)
}

pub fn pdf_text(bytes: &[u8], rich: bool, out: &Path, work: &Work) -> Result<(), String> {
    told(unsafe { pdf_words(bytes.as_ptr(), bytes.len(), rich, c(out)?.as_ptr(), &job(&Options::default(), work)) })
}

/// Hands the text of each page to `each`, with its number from 1, until that says no.
pub fn pdf_pages_text(bytes: &[u8], mut each: impl FnMut(u32, &str) -> bool) -> Result<(), String> {
    extern "C" fn page<F: FnMut(u32, &str) -> bool>(to: *mut c_void, number: u32, text: *const c_char) -> bool {
        // SAFETY: convert.m passes `to` back as it got it, and a C string.
        unsafe { (*to.cast::<F>())(number, &CStr::from_ptr(text).to_string_lossy()) }
    }
    fn of<F: FnMut(u32, &str) -> bool>(_: &F) -> extern "C" fn(*mut c_void, u32, *const c_char) -> bool {
        page::<F>
    }
    let call = of(&each);
    told(unsafe { pdf_each(bytes.as_ptr(), bytes.len(), (&raw mut each).cast(), call) })
}

pub fn join_pdfs(files: &[PathBuf], out: &Path) -> Result<(), String> {
    let names = files.iter().map(|f| c(f)).collect::<Result<Vec<_>, _>>()?;
    let raw: Vec<_> = names.iter().map(|n| n.as_ptr()).collect();
    told(unsafe { pdf_join(raw.as_ptr(), raw.len(), c(out)?.as_ptr()) })
}

/// A face of a font as TrueType or OpenType.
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
