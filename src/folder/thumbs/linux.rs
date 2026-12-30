//! Small pictures of files: those that the desktop has made already, and our own of pictures.

use std::ffi::{CStr, c_char};
use std::fs;
use std::path::{Path, PathBuf};

use rune::image::{ImageLimits, raster_rgba_contain};

use crate::details::sums::md5;
use crate::system::{changed, freedesktop, os_text};

#[path = "ours.rs"]
mod ours;

/// `path` has to end with a zero, and `rgba` has room for `side` rows of `side` pixels.
pub unsafe fn ab_thumbnail(path: *const c_char, side: usize, rgba: *mut u8, width: *mut usize, height: *mut usize) -> bool {
    // SAFETY: the caller has a path that ends with a zero.
    let path = Path::new(os_text(unsafe { CStr::from_ptr(path) }));
    let Some((w, h, pixels)) = ready(path, side as u32, &freedesktop::cache_home().join("thumbnails")).or_else(|| ours::picture(path, side as u32))
    else {
        return false;
    };
    // SAFETY: the picture fits in `side`, which the buffer holds.
    unsafe {
        rgba.copy_from_nonoverlapping(pixels.as_ptr(), pixels.len());
        (*width, *height) = (w as usize, h as usize);
    }
    true
}

/// The picture that a file manager has made, unless the file has changed since.
fn ready(path: &Path, side: u32, cache: &Path) -> Option<(u32, u32, Vec<u8>)> {
    // The person's own thumbnails say nothing of files that are thumbnails.
    if path.starts_with(cache) {
        return None;
    }
    let when = changed(&path.metadata().ok()?).to_string();
    let name = format!("{}.png", md5(&freedesktop::address(path)));
    let sizes = if side <= 256 { ["large", "x-large", "xx-large", "normal"] } else { ["x-large", "xx-large", "large", "normal"] };
    let all = sizes.iter().map(|s| -> PathBuf { cache.join(s).join(&name) });
    let png = all.filter_map(|p| fs::read(p).ok()).find(|png| said(png, b"Thumb::MTime").as_deref() == Some(&when))?;
    raster_rgba_contain(&png, side, side, ImageLimits::new()).ok()
}

/// What a text in a PNG file says.
fn said(png: &[u8], key: &[u8]) -> Option<String> {
    let mut at = 8;
    while let Some(&[a, b, c, d]) = png.get(at..at + 4) {
        let length = u32::from_be_bytes([a, b, c, d]) as usize;
        let (kind, data) = (png.get(at + 4..at + 8)?, png.get(at + 8..at.checked_add(8)?.checked_add(length)?)?);
        if kind == b"tEXt"
            && let Some(value) = data.strip_prefix(key).and_then(|d| d.strip_prefix(b"\0"))
        {
            // Some programs add a part of a second.
            let text = String::from_utf8_lossy(value);
            return Some(text.split('.').next().unwrap_or_default().to_owned());
        }
        at += length + 12;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::Folder;

    #[test]
    fn a_thumbnail_is_used_until_its_file_changes() {
        let f = Folder::new(&std::env::temp_dir()).unwrap();
        let (file, cache) = (f.path().join("a b.pdf"), f.path().join("thumbnails"));
        fs::write(&file, "").unwrap();
        fs::create_dir_all(cache.join("large")).unwrap();
        let mut png = rune::image::encode_png_rgba8(300, 200, &[255; 300 * 200 * 4]).unwrap();
        let text = [b"Thumb::MTime\0", changed(&file.metadata().unwrap()).to_string().as_bytes()].concat();
        let chunk = [&(text.len() as u32).to_be_bytes(), &b"tEXt"[..], &text].concat();
        let sum = crc(&chunk[4..]).to_be_bytes();
        png.splice(33..33, [&chunk[..], &sum].concat());
        fs::write(cache.join("large").join(format!("{}.png", md5(&freedesktop::address(&file)))), png).unwrap();
        let (w, h, _) = ready(&file, 192, &cache).unwrap();
        assert_eq!((w, h), (192, 128));
        fs::File::open(&file).unwrap().set_modified(std::time::UNIX_EPOCH).unwrap();
        assert!(ready(&file, 192, &cache).is_none());
        // As in the description of the standard.
        assert_eq!(md5("file:///home/jens/photos/me.png"), "c6ee772d9e49320e97ec29a7eb5b1697");
    }

    fn crc(bytes: &[u8]) -> u32 {
        !bytes.iter().fold(!0u32, |c, b| (0..8).fold(c ^ u32::from(*b), |c, _| if c & 1 == 1 { c >> 1 ^ 0xedb8_8320 } else { c >> 1 }))
    }
}
