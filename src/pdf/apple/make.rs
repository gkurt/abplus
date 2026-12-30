//! What conversions and searching get from PDFs through PDFKit. The functions in C are in `convert.m`.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::path::{Path, PathBuf};

use crate::convert::native::{Job, job, told};
use crate::convert::{Options, Work};
use crate::system::c_path as c;

unsafe extern "C" {
    fn pdf_from_picture(bytes: *const u8, length: usize, svg: bool, out: *const c_char, job: *const Job) -> *mut c_char;
    fn pdf_pictures(bytes: *const u8, length: usize, kind: *const c_char, out: *const c_char, count: *mut c_int, job: *const Job) -> *mut c_char;
    fn pdf_words(bytes: *const u8, length: usize, rich: bool, out: *const c_char, job: *const Job) -> *mut c_char;
    fn pdf_each(bytes: *const u8, length: usize, to: *mut c_void, each: extern "C" fn(*mut c_void, u32, *const c_char) -> bool) -> *mut c_char;
    fn pdf_join(files: *const *const c_char, count: usize, out: *const c_char) -> *mut c_char;
}

// SAFETY, for all that follows: the texts and bytes outlive the calls, which keep none of them.

pub fn from_picture(bytes: &[u8], svg: bool, out: &Path, o: &Options, work: &Work) -> Result<(), String> {
    told(unsafe { pdf_from_picture(bytes.as_ptr(), bytes.len(), svg, c(out)?.as_ptr(), &job(o, work)) })
}

/// Writes a picture of each page. `out` has a `%d` where the number goes. Returns how many there are, and what is not right with them.
pub fn pictures(bytes: &[u8], kind: &CStr, out: &Path, o: &Options, work: &Work) -> Result<(usize, Vec<&'static str>), String> {
    let mut count = 0;
    told(unsafe { pdf_pictures(bytes.as_ptr(), bytes.len(), kind.as_ptr(), c(out)?.as_ptr(), &mut count, &job(o, work)) })?;
    Ok((count as usize, Vec::new()))
}

pub fn text(bytes: &[u8], rich: bool, out: &Path, work: &Work) -> Result<(), String> {
    told(unsafe { pdf_words(bytes.as_ptr(), bytes.len(), rich, c(out)?.as_ptr(), &job(&Options::default(), work)) })
}

/// Hands the text of each page to `each`, with its number from 1, until that says no.
pub fn each_page(bytes: &[u8], mut each: impl FnMut(u32, &str) -> bool) -> Result<(), String> {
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

pub fn join(files: &[PathBuf], out: &Path) -> Result<(), String> {
    let names = files.iter().map(|f| c(f)).collect::<Result<Vec<_>, _>>()?;
    let raw: Vec<_> = names.iter().map(|n| n.as_ptr()).collect();
    told(unsafe { pdf_join(raw.as_ptr(), raw.len(), c(out)?.as_ptr()) })
}
