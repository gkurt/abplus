//! Pictures on Linux and Windows, with Rust's own readers and writers in place of ImageIO. HEIC and AVIF go through libheif on Linux.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::path::Path;
use std::ptr::null_mut;
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};

use rune::SvgRasterOptions;

use crate::convert::native::Job;
use crate::edit::pixels::{About, Channel, Pixels, Raster, Step, upright};
use crate::system::{self, NAME, given};

mod colours;
mod decode;
mod encode;
mod facts;
#[cfg_attr(windows, path = "no_heif.rs")]
mod heif;

use colours::Space;
use decode::{Image, Kind};

pub const WORKS: bool = true;

/// More pictures of an animation than this are left out.
const MOST_FRAMES: usize = 2000;

impl Pixels {
    pub fn size(&self) -> (u32, u32) {
        match self {
            Pixels::Eight(p) => (p.w as u32, p.h as u32),
            Pixels::Sixteen(p) => (p.w as u32, p.h as u32),
        }
    }

    fn step(self, s: &Step) -> Result<Pixels, String> {
        Ok(match self {
            Pixels::Eight(p) => Pixels::Eight(p.step(s)?),
            Pixels::Sixteen(p) => Pixels::Sixteen(p.step(s)?),
        })
    }

    fn sized(self, w: u32, h: u32) -> Result<Pixels, String> {
        self.step(&Step::Size([w, h]))
    }

    /// Values of eight bits that were kept in sixteen.
    fn narrow(self) -> Pixels {
        match self {
            Pixels::Sixteen(p) => Pixels::Eight(Raster { w: p.w, h: p.h, px: p.px.iter().map(|p| p.map(|v| v as u8)).collect() }),
            p => p,
        }
    }

    /// Sixteen bits as eight.
    fn eighted(self) -> Raster<u8> {
        match self {
            Pixels::Eight(p) => p,
            Pixels::Sixteen(p) => Raster { w: p.w, h: p.h, px: p.px.iter().map(|p| p.map(|v| ((u32::from(v) + 128) / 257) as u8)).collect() },
        }
    }

    fn widened(self) -> Raster<u16> {
        match self {
            Pixels::Eight(p) => Raster { w: p.w, h: p.h, px: p.px.iter().map(|p| p.map(|v| u16::from(v) * 257)).collect() },
            Pixels::Sixteen(p) => p,
        }
    }

    #[cfg(target_os = "linux")]
    /// Takes the alpha out of colours that were multiplied by it.
    fn divide(&mut self) {
        fn all<T: Channel>(p: &mut Raster<T>) {
            for p in p.px.iter_mut().filter(|p| p[3].get() > 0.0 && p[3].get() < T::MOST) {
                let a = p[3].get() / T::MOST;
                (0..3).for_each(|k| p[k] = T::of((p[k].get() / a).min(T::MOST)));
            }
        }
        match self {
            Pixels::Eight(p) => all(p),
            Pixels::Sixteen(p) => all(p),
        }
    }

    fn on_white(self) -> Pixels {
        fn all<T: Channel>(mut p: Raster<T>) -> Raster<T> {
            for p in &mut p.px {
                let a = p[3].get() / T::MOST;
                (0..3).for_each(|k| p[k] = T::of(p[k].get() * a + T::MOST * (1.0 - a)));
                p[3] = T::of(T::MOST);
            }
            p
        }
        match self {
            Pixels::Eight(p) => Pixels::Eight(all(p)),
            Pixels::Sixteen(p) => Pixels::Sixteen(all(p)),
        }
    }
}

impl Image {
    /// The right way up, and not larger than `side`.
    fn ready(mut self, side: u32) -> Result<Image, String> {
        for s in upright(self.way) {
            self.px = self.px.step(s)?;
        }
        self.way = 1;
        let (w, h) = self.px.size();
        let long = w.max(h);
        if side > 0 && long > side {
            let part = |v: u32| (f64::from(v) * f64::from(side) / f64::from(long)).round().max(1.0) as u32;
            self.px = self.px.sized(part(w), part(h))?;
        }
        Ok(self)
    }

    fn in_srgb(mut self) -> Image {
        if colours::convert(&mut self.px, &self.space, &Space(None)).is_some() {
            self.space = Space(None);
        }
        self
    }

    fn eighted(self) -> Image {
        Image { px: Pixels::Eight(self.px.eighted()), ..self }
    }
}

/// An SVG at a size, or at twice its own.
fn drawn(svg: &[u8], side: u32) -> Result<Image, String> {
    static FONTS: OnceLock<(&str, Vec<Arc<[u8]>>)> = OnceLock::new();
    let (family, fonts) = FONTS.get_or_init(|| {
        let (family, files) = system::svg_fonts();
        (family, files.iter().filter_map(|f| std::fs::read(f).ok()).map(Arc::from).collect())
    });
    let options = fonts.iter().cloned().fold(SvgRasterOptions::new(side).fallback_family(family), SvgRasterOptions::font_bytes);
    let (w, h, px) = rune::svg_rgba_with_options(svg, &options).map_err(|e| format!("This SVG can't be drawn: {e}"))?;
    let px = Raster { w: w as usize, h: h as usize, px: px.as_chunks::<4>().0.to_vec() };
    Ok(Image { clear: true, ..Image::new(Pixels::Eight(px)) })
}

/// Whether this type can be made here, by the ending that `convert.rs` gives it.
pub fn writes(id: &str) -> bool {
    match id {
        "heic" => heif::writes(Kind::Heic),
        "avif" => heif::writes(Kind::Avif),
        // There is no writer for it that is good and free to use.
        "jp2" => false,
        _ => true,
    }
}

fn converted(b: &[u8], svg: bool, kind: &str, quality: f64, side: u32, bare: bool, stopped: impl Fn() -> bool) -> Result<Vec<u8>, String> {
    let from = decode::kind(b).filter(|_| !svg);
    let (gif, png, tiff) = (kind == "com.compuserve.gif", kind == "public.png", kind == "public.tiff");
    let moves = matches!(from, Some(Kind::Gif | Kind::Png | Kind::WebP)) && (gif || png);
    let icon = matches!(kind, "com.microsoft.ico" | "com.apple.icns");
    let all = if svg {
        vec![drawn(b, side)?]
    } else if moves || from == Some(Kind::Tiff) && tiff && !decode::head(b)?.many.eq(&false) {
        decode::frames(b, MOST_FRAMES)?
    } else {
        vec![decode::main(b)?]
    };
    let opaque = matches!(kind, "public.jpeg" | "com.microsoft.bmp");
    let profile = matches!(
        kind,
        "public.png" | "public.jpeg" | "public.tiff" | "public.heic" | "public.avif" | "com.adobe.photoshop-image" | "com.ilm.openexr-image"
    );
    let deep = profile && kind != "public.jpeg";
    let mut ready = Vec::with_capacity(all.len());
    for i in all {
        if stopped() {
            return Err("Stopped".into());
        }
        let mut i = i.ready(if icon { 0 } else { side })?;
        if opaque && i.clear {
            (i.px, i.clear) = (i.px.on_white(), false);
        }
        if !profile {
            i = i.in_srgb();
        }
        ready.push(if deep { i } else { i.eighted() });
    }
    let mut facts = if svg { facts::Facts::default() } else { decode::facts(b) };
    if bare {
        facts = facts::Facts { dpi: facts.dpi, ..Default::default() };
    }
    let first = ready.first().ok_or("There is no picture")?;
    // The picture is upright now, and can have another size.
    facts.exif = facts.exif.and_then(|e| facts::changed(&e, 1, Some(first.px.size())));
    if stopped() {
        return Err("Stopped".into());
    }
    match kind {
        "public.png" => encode::png(&ready, &facts, &Vec::new()),
        "public.jpeg" => encode::jpeg(first, &facts, quality, None, &[]),
        "public.tiff" => encode::tiff(&ready, &facts, true),
        "com.compuserve.gif" => encode::gif(&ready),
        "com.microsoft.bmp" => encode::bmp(first, &facts),
        "com.truevision.tga-image" => encode::tga(first),
        "com.microsoft.ico" => encode::ico(first),
        "com.apple.icns" => encode::icns(first),
        "com.adobe.photoshop-image" => encode::psd(first, &facts),
        "com.ilm.openexr-image" => encode::exr(first),
        "public.heic" => heif::write(first, Kind::Heic, quality, &facts),
        "public.avif" => heif::write(first, Kind::Avif, quality, &facts),
        _ => Err(format!("{NAME} can't write this type of picture")),
    }
}

/// A PNG of the picture at `path`, in a format that Rune can't decode.
pub fn as_png(path: &Path) -> Result<Vec<u8>, String> {
    let b = std::fs::read(path).map_err(|e| e.to_string())?;
    let i = decode::main(&b)?.ready(0)?;
    encode::png(&[i], &facts::Facts::default(), &Vec::new())
}

// What follows has the names and the arguments of convert.m and edit/picture.m.
// SAFETY, for all of it: the callers pass bytes with their length, texts that end with a zero, and places that are theirs.

unsafe fn bytes<'a>(b: *const u8, length: usize) -> &'a [u8] {
    if b.is_null() { &[] } else { unsafe { std::slice::from_raw_parts(b, length) } }
}

/// Room that C's `free` gives back.
fn room<T: Copy>(from: &[T]) -> *mut T {
    unsafe extern "C" {
        fn malloc(size: usize) -> *mut c_void;
    }
    unsafe {
        let out = malloc(size_of_val(from).max(1)).cast::<T>();
        if !out.is_null() {
            out.copy_from_nonoverlapping(from.as_ptr(), from.len());
        }
        out
    }
}

pub unsafe fn picture_write(b: *const u8, length: usize, svg: bool, kind: *const c_char, out: *const c_char, job: *const Job) -> *mut c_char {
    let (b, kind, out, job) = unsafe { (bytes(b, length), CStr::from_ptr(kind).to_string_lossy(), CStr::from_ptr(out), &*job) };
    let stopped = || unsafe { &*job.stop }.load(Ordering::Relaxed);
    let made = converted(b, svg, &kind, job.quality, job.side.max(0) as u32, job.bare, stopped);
    match made.and_then(|m| std::fs::write(system::os_text(out), m).map_err(|e| e.to_string())) {
        Ok(()) => null_mut(),
        Err(why) => given(&why),
    }
}

pub unsafe fn picture_pixels(b: *const u8, length: usize, svg: bool, side: c_int, width: *mut u32, height: *mut u32) -> *mut u8 {
    let (b, side) = (unsafe { bytes(b, length) }, side.max(0) as u32);
    let read = if svg { drawn(b, side) } else { decode::main(b).and_then(|i| i.ready(side)) };
    let Ok(i) = read else { return null_mut() };
    let p = i.in_srgb().px.eighted();
    unsafe { (*width, *height) = (p.w as u32, p.h as u32) };
    room(p.px.as_flattened())
}

pub unsafe fn picture_about(b: *const u8, length: usize, width: *mut u32, height: *mut u32) -> bool {
    let Ok(h) = decode::head(unsafe { bytes(b, length) }) else { return false };
    unsafe { (*width, *height) = (h.w, h.h) };
    true
}

/// The types that can be changed, in the order of `About::mime`.
const CHANGED: [Kind; 7] = [Kind::Png, Kind::Jpeg, Kind::Tiff, Kind::WebP, Kind::Heic, Kind::Gif, Kind::Bmp];

pub unsafe fn picture_look(b: *const u8, length: usize, out: *mut About) -> bool {
    let b = unsafe { bytes(b, length) };
    let Ok(h) = decode::head(b) else { return false };
    let raw = h.kind == Kind::Tiff && facts::preview(b).is_some();
    let writes = h.kind != Kind::Heic || heif::writes(Kind::Heic);
    let kind = CHANGED.iter().position(|k| *k == h.kind).filter(|_| writes && !raw).map_or(-1, |k| k as i32);
    unsafe { *out = About { kind, width: h.w, height: h.h, way: h.way, many: h.many, odd: h.odd, clear: h.clear, more: h.more } };
    true
}

/// `space` becomes a `Space`, which `space_free` takes back.
pub unsafe fn picture_read(b: *const u8, length: usize, width: *mut u32, height: *mut u32, deep: *mut bool, space: *mut *mut c_void) -> *mut c_void {
    let Ok(i) = decode::main(unsafe { bytes(b, length) }) else { return null_mut() };
    let (w, h) = i.px.size();
    unsafe {
        (*width, *height, *deep) = (w, h, matches!(i.px, Pixels::Sixteen(_)));
        *space = Box::into_raw(Box::new(i.space)).cast();
    }
    match &i.px {
        Pixels::Eight(p) => room(&p.px).cast(),
        Pixels::Sixteen(p) => room(&p.px).cast(),
    }
}

pub unsafe fn space_free(space: *mut c_void) {
    if !space.is_null() {
        drop(unsafe { Box::from_raw(space.cast::<Space>()) });
    }
}

pub unsafe fn picture_match(pixels: *const u8, w: u32, h: u32, space: *mut c_void, deep: bool, out: *mut c_void) -> bool {
    let count = w as usize * h as usize;
    let from = unsafe { std::slice::from_raw_parts(pixels.cast::<[u8; 4]>(), count) };
    let space = unsafe { &*space.cast::<Space>() };
    let plain = Raster { w: w as usize, h: h as usize, px: from.to_vec() };
    // In sixteen bits, so that nothing is rounded twice.
    let mut px = if space.0.is_none() && !deep { Pixels::Eight(plain) } else { Pixels::Sixteen(Pixels::Eight(plain).widened()) };
    if colours::convert(&mut px, &Space(None), space).is_none() {
        return false;
    }
    unsafe {
        if deep {
            std::slice::from_raw_parts_mut(out.cast::<[u16; 4]>(), count).copy_from_slice(&px.widened().px);
        } else {
            std::slice::from_raw_parts_mut(out.cast::<[u8; 4]>(), count).copy_from_slice(&px.eighted().px);
        }
    }
    true
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn picture_put(
    b: *const u8,
    length: usize,
    pixels: *const c_void,
    w: u32,
    h: u32,
    deep: bool,
    clear: bool,
    space: *mut c_void,
    quality: f64,
    size: *mut usize,
) -> *mut u8 {
    let (b, space) = unsafe { (bytes(b, length), &*space.cast::<Space>()) };
    let (w, h) = (w as usize, h as usize);
    let px = unsafe {
        if deep {
            Pixels::Sixteen(Raster { w, h, px: std::slice::from_raw_parts(pixels.cast::<[u16; 4]>(), w * h).to_vec() })
        } else {
            Pixels::Eight(Raster { w, h, px: std::slice::from_raw_parts(pixels.cast::<[u8; 4]>(), w * h).to_vec() })
        }
    };
    let Ok(out) = put(b, px, clear, space, quality) else { return null_mut() };
    unsafe { *size = out.len() };
    room(&out)
}

/// The file with these pixels in place of its own. The picture is upright now.
fn put(b: &[u8], px: Pixels, clear: bool, space: &Space, quality: f64) -> Result<Vec<u8>, String> {
    let was = decode::main(b)?;
    let mut facts = decode::facts(b);
    facts.exif = facts.exif.and_then(|e| facts::changed(&e, 1, Some(px.size())));
    let i = Image { px, space: space.clone(), gray: was.gray, clear, way: 1, stays: 0.0 };
    match decode::kind(b).ok_or("This is no picture")? {
        Kind::Png => {
            // Grays with a profile have become sRGB.
            let gray = b.get(25).is_some_and(|c| matches!(c, 0 | 4));
            encode::png(&[i], &facts, &encode::png_kept(b, was.gray || !gray))
        }
        Kind::Jpeg => encode::jpeg(&i, &facts, quality, encode::sampling(b), &encode::jpeg_kept(b)),
        Kind::Tiff => encode::tiff(&[i], &facts, facts::packed(b)),
        Kind::Heic => heif::write(&i, Kind::Heic, quality, &facts),
        Kind::Gif => encode::gif(&[i]),
        Kind::Bmp => encode::bmp(&i, &facts),
        _ => Err("This type can't be written".into()),
    }
}

pub unsafe fn picture_turned(b: *const u8, length: usize, way: i32, size: *mut usize) -> *mut u8 {
    let b = unsafe { bytes(b, length) };
    let Some(out) = turned(b, way) else { return null_mut() };
    unsafe { *size = out.len() };
    room(&out)
}

/// The JPEG file with nothing changed but which way up it is. Other types have their pixels turned.
fn turned(b: &[u8], way: i32) -> Option<Vec<u8>> {
    if decode::kind(b) != Some(Kind::Jpeg) {
        return None;
    }
    const NAME: &[u8] = b"Exif\0\0";
    let old = decode::segments(b).into_iter().find(|(m, s)| *m == 0xe1 && s.starts_with(NAME)).map(|s| s.1);
    let exif = match old {
        Some(e) => facts::changed(&e[NAME.len()..], way, None)?,
        None => facts::only_way(way),
    };
    let long = u16::try_from(exif.len() + NAME.len() + 2).ok()?;
    let part = [&[0xff, 0xe1][..], &long.to_be_bytes(), NAME, &exif].concat();
    let (before, after) = match old {
        Some(e) => {
            let at = e.as_ptr().addr() - b.as_ptr().addr();
            (&b[..at - 4], &b[at + e.len()..])
        }
        // After the part that says that it is a JPEG file, which comes first.
        None => {
            let first = decode::segments(b).first().filter(|s| s.0 == 0xe0).map_or(0, |s| s.1.len() + 4);
            b.split_at(2 + first)
        }
    };
    Some([before, &part, after].concat())
}

#[cfg(test)]
pub mod tests;
