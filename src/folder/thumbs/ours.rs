//! Small pictures that AB+ makes itself, of the picture files that it reads without macOS.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use rune::image::{ImageLimits, SvgRasterOptions, raster_rgba_contain, svg_rgba_with_options};

use crate::system::{NOT_HERE, flags};

/// A larger file would take too long for a small picture.
const LARGEST: u64 = 64 << 20;

/// The width, the height and the pixels of a picture that fits in `side`.
pub fn picture(path: &Path, side: u32) -> Option<(u32, u32, Vec<u8>)> {
    let ending = path.extension()?.to_str()?.to_lowercase();
    if !matches!(&*ending, "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "icns" | "svg" | "avif" | "heic" | "heif") {
        return None;
    }
    if !path.metadata().is_ok_and(|m| m.is_file() && m.len() <= LARGEST && flags(&m) & NOT_HERE == 0) {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(path).ok()?.take(LARGEST).read_to_end(&mut bytes).ok()?;
    if ending == "svg" {
        return svg_rgba_with_options(&bytes, &SvgRasterOptions::new(side)).ok();
    }
    raster_rgba_contain(&bytes, side, side, ImageLimits::new().with_first_frame_only(true)).ok()
}
