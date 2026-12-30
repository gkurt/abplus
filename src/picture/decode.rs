//! Reads pictures with Rust alone, except HEIC and AVIF. Pixels keep their numbers, depth and profile. Files are untrusted, so every size is
//! checked before there is room for it.

use std::io::Cursor;

use hayro_jpeg2000::ColorSpace as Jp2;
use jxl_oxide::{JxlImage, PixelFormat};
use rune_codecs::png::{ColorType as Png, Transparency};
use rune_codecs::{AlphaMode, gif, png};
use rune_jpeg::{ColorSpace as Jpeg, DensityUnit};
use tiff::ColorType as Tiff;
use tiff::decoder::{Decoder, DecodingResult, Limits};
use tiff::tags::Tag;

use super::colours::{self, Space};
use super::facts::{self, Facts};
use super::{Pixels, heif};
use crate::edit::pixels::Raster;

/// The longest side, and the most pixels.
const SIDE: u32 = 60_000;
pub const MOST: u64 = 150_000_000;
/// Room for them.
const ROOM: usize = 1 << 30;
const TOO_LARGE: &str = "This picture is larger than AB+ can read";
const DAMAGED: &str = "This picture is damaged";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Png,
    Jpeg,
    Tiff,
    WebP,
    Heic,
    Gif,
    Bmp,
    Avif,
    Icon,
    MacIcon,
    Photoshop,
    Jpeg2000,
    JpegXl,
    /// Rows of plain numbers after a few words.
    Plain,
}

/// What is known without the pixels.
#[derive(Clone, Debug)]
pub struct Head {
    pub kind: Kind,
    pub w: u32,
    pub h: u32,
    pub way: i32,
    pub many: bool,
    /// Its colours can't be written back as they are.
    pub odd: bool,
    pub clear: bool,
    /// It has a second picture for HDR screens, or one of the depth.
    pub more: bool,
}

/// One picture of a file.
#[derive(Clone, Debug)]
pub struct Image {
    pub px: Pixels,
    pub space: Space,
    /// It has only shades of gray, and no profile of its own for them.
    pub gray: bool,
    pub clear: bool,
    pub way: i32,
    /// How long a picture of an animation stays, in seconds.
    pub stays: f64,
}

impl Image {
    pub fn new(px: Pixels) -> Image {
        Image { px, space: Space(None), gray: false, clear: false, way: 1, stays: 0.0 }
    }
}

pub fn kind(b: &[u8]) -> Option<Kind> {
    let brand = b.get(4..12).filter(|t| t.starts_with(b"ftyp")).map(|t| &t[4..]);
    Some(match b {
        [0x89, b'P', b'N', b'G', ..] => Kind::Png,
        [0xff, 0xd8, 0xff, ..] => Kind::Jpeg,
        [b'I', b'I', b'*', 0, ..] | [b'M', b'M', 0, b'*', ..] => Kind::Tiff,
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Kind::WebP,
        [b'G', b'I', b'F', b'8', ..] => Kind::Gif,
        [b'B', b'M', ..] if b.len() > 26 => Kind::Bmp,
        [0, 0, 1 | 2, 0, n, ..] if *n > 0 => Kind::Icon,
        [b'i', b'c', b'n', b's', ..] => Kind::MacIcon,
        [b'8', b'B', b'P', b'S', ..] => Kind::Photoshop,
        [0, 0, 0, 12, b'j', b'P', b' ', b' ', ..] | [0xff, 0x4f, 0xff, 0x51, ..] => Kind::Jpeg2000,
        [0xff, 0x0a, ..] | [0, 0, 0, 12, b'J', b'X', b'L', b' ', ..] => Kind::JpegXl,
        [b'P', b'1'..=b'6', c, ..] if c.is_ascii_whitespace() => Kind::Plain,
        _ => match brand? {
            b"avif" | b"avis" => Kind::Avif,
            b"heic" | b"heix" | b"heim" | b"heis" | b"hevc" | b"hevx" | b"mif1" | b"msf1" => Kind::Heic,
            _ => return None,
        },
    })
}

fn fits(w: u32, h: u32) -> Result<(usize, usize), String> {
    if w == 0 || h == 0 {
        return Err(DAMAGED.into());
    }
    if w.max(h) > SIDE || u64::from(w) * u64::from(h) > MOST { Err(TOO_LARGE.into()) } else { Ok((w as usize, h as usize)) }
}

fn number(b: &[u8], at: usize, count: usize) -> Option<usize> {
    Some(b.get(at..at.checked_add(count)?)?.iter().fold(0, |all, x| all << 8 | usize::from(*x)))
}

fn little(b: &[u8], at: usize, count: usize) -> Option<usize> {
    Some(b.get(at..at.checked_add(count)?)?.iter().rev().fold(0, |all, x| all << 8 | usize::from(*x)))
}

const PNG: rune_codecs::DecodeLimits = rune_codecs::DecodeLimits::new(SIDE, SIDE, MOST, ROOM);
const JPEG: rune_jpeg::DecodeLimits = rune_jpeg::DecodeLimits::new(SIDE, SIDE, MOST, ROOM);
const WEBP: rune_webp::DecodeLimits = rune_webp::DecodeLimits::new(SIDE, SIDE, MOST, ROOM);

fn why(e: impl std::fmt::Display) -> String {
    format!("{DAMAGED}, or uses a part of its format that can't be read ({e})")
}

pub fn head(b: &[u8]) -> Result<Head, String> {
    let kind = kind(b).ok_or("This is not a type of picture that AB+ can read")?;
    let plain = Head { kind, w: 0, h: 0, way: 1, many: false, odd: false, clear: false, more: false };
    let out = match kind {
        Kind::Png => {
            let i = png::read_info(b, PNG).map_err(why)?;
            // Without a profile, these say what the colours are.
            let own = i.iccp.is_none() && i.srgb.is_none() && i.gamma.is_some_and(|g| g.abs_diff(45_455) > 100);
            let light = i.cicp.is_some_and(|c| (c.color_primaries, c.transfer_characteristics) != (1, 13));
            Head {
                w: i.width,
                h: i.height,
                way: i.exif.as_deref().map_or(1, facts::way),
                many: i.actl.is_some_and(|a| a.num_frames > 1),
                odd: own || light || i.iccp.as_ref().is_some_and(|p| !usable(&p.data)),
                clear: !i.is_opaque(),
                ..plain
            }
        }
        Kind::Jpeg => {
            let i = rune_jpeg::decode_info(b, JPEG).map_err(why)?;
            let inks = matches!(i.color_space, Jpeg::Cmyk | Jpeg::Ycck);
            Head {
                w: i.width,
                h: i.height,
                way: i.exif.as_deref().map_or(1, facts::way),
                odd: inks || i.precision != 8 || i.icc_profile.as_ref().is_some_and(|p| !usable(p)),
                more: segments(b).iter().any(|(m, s)| {
                    *m == 0xe2 && s.starts_with(b"urn:iso:std:iso:ts:21496")
                        || *m == 0xe1 && [&b"hdrgm:Version"[..], b"HDRGainMap", b"GDepth:"].iter().any(|n| s.windows(n.len()).any(|w| w == *n))
                        // Phones of Apple name the second picture only there.
                        || *m == 0xe2 && s.starts_with(b"MPF\0") && holds(b, b"HDRGainMap")
                }),
                ..plain
            }
        }
        Kind::Tiff => {
            let mut d = tiff(b)?;
            let (w, h) = d.dimensions().map_err(why)?;
            let kind = d.colortype().map_err(why)?;
            let known = matches!(kind, Tiff::Gray(1..=16) | Tiff::GrayA(8 | 16) | Tiff::RGB(8 | 16) | Tiff::RGBA(8 | 16) | Tiff::Palette(1..=8));
            let whole = d.find_tag_unsigned_vec::<u16>(Tag::SampleFormat).ok().flatten().is_none_or(|f| f.iter().all(|f| *f == 1));
            let profile = d.get_tag_u8_vec(Tag::IccProfile).ok();
            Head {
                w,
                h,
                way: facts::way(b),
                many: d.more_images(),
                odd: !known || !whole || profile.is_some_and(|p| !usable(&p)),
                clear: matches!(kind, Tiff::GrayA(_) | Tiff::RGBA(_)),
                ..plain
            }
        }
        Kind::WebP => {
            let i = rune_webp::decode_info(b, WEBP).map_err(why)?;
            Head {
                w: i.width,
                h: i.height,
                way: i.exif.as_deref().map_or(1, without_name),
                many: i.is_animated && i.num_frames > 1,
                odd: i.icc_profile.as_ref().is_some_and(|p| !usable(p)),
                clear: i.has_alpha,
                ..plain
            }
        }
        Kind::Gif => {
            let i = gif::read_info(b, PNG).map_err(why)?;
            let (frames, clear) = gif_frames(b);
            Head { w: i.width.into(), h: i.height.into(), many: frames > 1, clear, ..plain }
        }
        Kind::Heic | Kind::Avif => heif::head(b, kind)?,
        Kind::Bmp => {
            let d = Dib::read(b, 14).ok_or(DAMAGED)?;
            Head { w: d.w, h: d.h, clear: d.masks[3] != 0, ..plain }
        }
        Kind::Icon | Kind::MacIcon => {
            let i = main(b)?;
            let (w, h) = i.px.size();
            Head { w, h, clear: true, ..plain }
        }
        Kind::Photoshop => {
            let at = |i, n| number(b, i, n).unwrap_or(0);
            Head { w: at(18, 4) as u32, h: at(14, 4) as u32, odd: true, clear: at(12, 2) > 3, ..plain }
        }
        Kind::Jpeg2000 => {
            let i = jp2(b)?;
            Head { w: i.width(), h: i.height(), clear: i.has_alpha(), ..plain }
        }
        Kind::JpegXl => {
            let i = JxlImage::read_with_defaults(Cursor::new(b)).map_err(why)?;
            Head { w: i.width(), h: i.height(), many: i.image_header().metadata.animation.is_some(), clear: i.pixel_format().has_alpha(), ..plain }
        }
        Kind::Plain => {
            let p = Netpbm::read(b).ok_or(DAMAGED)?;
            Head { w: p.w, h: p.h, ..plain }
        }
    };
    fits(out.w, out.h)?;
    Ok(out)
}

/// Whether the colours of a file can stay what they are. Grays with a profile become sRGB without a loss that shows.
fn usable(icc: &[u8]) -> bool {
    icc.get(16..20) == Some(b"GRAY") || Space::new(Some(icc)).0.is_some()
}

fn holds(b: &[u8], what: &[u8]) -> bool {
    b.windows(what.len()).any(|w| w == what)
}

/// The way up from EXIF data that can have a name before it.
fn without_name(exif: &[u8]) -> i32 {
    facts::way(exif.strip_prefix(b"Exif\0\0").unwrap_or(exif))
}

/// The parts of a JPEG file before its pixels: their marks and what is in them.
pub fn segments(b: &[u8]) -> Vec<(u8, &[u8])> {
    let (mut out, mut at) = (Vec::new(), 2);
    while let (Some(0xff), Some(mark)) = (b.get(at), b.get(at + 1)) {
        if *mark == 0xff {
            at += 1;
            continue;
        }
        if matches!(mark, 0xda | 0xd9) {
            break;
        }
        let Some(body) = number(b, at + 2, 2).filter(|n| *n >= 2).and_then(|n| b.get(at + 4..at + 2 + n)) else { break };
        out.push((*mark, body));
        at += 4 + body.len();
    }
    out
}

const XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
const PHOTOSHOP: &[u8] = b"Photoshop 3.0\0";

/// The facts beside the pixels of the first picture.
pub fn facts(b: &[u8]) -> Facts {
    let mut out = Facts::default();
    match kind(b) {
        Some(Kind::Png) => {
            for (name, body) in png_chunks(b) {
                match name {
                    b"eXIf" => out.exif = Some(body.to_vec()),
                    b"iTXt" => out.xmp = out.xmp.or(body.strip_prefix(b"XML:com.adobe.xmp\0\0\0\0\0").map(<[u8]>::to_vec)),
                    b"pHYs" if body.get(8) == Some(&1) => {
                        let each = [0, 4].map(|at| number(body, at, 4).unwrap_or(0) as f64 * 0.0254);
                        out.dpi = Some(each.map(|v| if (v - v.round()).abs() < 0.02 { v.round() } else { v })).filter(|d| d[0] > 0.0 && d[1] > 0.0);
                    }
                    _ => {}
                }
            }
        }
        Some(Kind::Jpeg) => {
            for (mark, body) in segments(b) {
                match mark {
                    0xe1 if body.starts_with(b"Exif\0\0") => out.exif = out.exif.or(Some(body[6..].to_vec())),
                    0xe1 => out.xmp = out.xmp.or(body.strip_prefix(XMP).map(<[u8]>::to_vec)),
                    0xed => out.iptc = out.iptc.or(body.strip_prefix(PHOTOSHOP).and_then(|r| resource(r, 0x404)).map(<[u8]>::to_vec)),
                    _ => {}
                }
            }
            let jfif = rune_jpeg::decode_info(b, JPEG).ok().and_then(|i| i.jfif);
            out.dpi = jfif.and_then(|j| {
                let each = match j.units {
                    DensityUnit::DotsPerInch => 1.0,
                    DensityUnit::DotsPerCm => 2.54,
                    DensityUnit::None => return None,
                };
                Some([j.x_density, j.y_density].map(|v| f64::from(v) * each)).filter(|d| d[0] > 0.0 && d[1] > 0.0)
            });
        }
        Some(Kind::Tiff) => return facts::of_tiff(b),
        Some(Kind::WebP) => {
            let mut at = 12;
            while let (Some(name), Some(size)) = (b.get(at..at + 4), little(b, at + 4, 4)) {
                let Some(body) = b.get(at + 8..at + 8 + size) else { break };
                match name {
                    b"EXIF" => out.exif = Some(body.strip_prefix(b"Exif\0\0").unwrap_or(body).to_vec()),
                    b"XMP " => out.xmp = Some(body.to_vec()),
                    _ => {}
                }
                at += 8 + size + size % 2;
            }
        }
        Some(Kind::Heic | Kind::Avif) => out = heif::facts(b),
        Some(Kind::Photoshop) => {
            if let Some(all) = Psd::read(b).map(|p| p.resources) {
                let find = |id| resource(all, id).map(<[u8]>::to_vec);
                (out.exif, out.xmp, out.iptc) = (find(1058), find(1060), find(0x404));
                let dpi = resource(all, 1005).and_then(|r| Some([number(r, 0, 4)?, number(r, 8, 4)?].map(|v| v as f64 / 65536.0)));
                out.dpi = dpi.filter(|d| d[0] > 0.0 && d[1] > 0.0);
            }
        }
        Some(Kind::Bmp) => {
            let each = [38, 42].map(|at| (little(b, at, 4).unwrap_or(0) as f64 * 0.0254).round());
            out.dpi = Some(each).filter(|d| d.iter().all(|v| (1.0..100_000.0).contains(v)));
        }
        _ => {}
    }
    out.dpi = out.dpi.or_else(|| facts::dpi(out.exif.as_deref()?));
    out
}

/// A part of what Photoshop keeps beside a picture.
fn resource(mut b: &[u8], id: usize) -> Option<&[u8]> {
    while b.starts_with(b"8BIM") {
        let name = 1 + number(b, 6, 1)?;
        let at = 6 + name + name % 2;
        let size = number(b, at, 4)?;
        let body = b.get(at + 4..(at + 4).checked_add(size)?)?;
        if number(b, 4, 2)? == id {
            return Some(body);
        }
        b = b.get(at + 4 + size + size % 2..)?;
    }
    None
}

pub fn png_chunks(b: &[u8]) -> Vec<(&[u8], &[u8])> {
    let (mut out, mut at) = (Vec::new(), 8);
    while let Some(size) = number(b, at, 4) {
        let Some(body) = (at + 8).checked_add(size).and_then(|end| b.get(at + 8..end)) else { break };
        out.push((&b[at + 4..at + 8], body));
        at += 12 + size;
    }
    out
}

/// The picture that a file is for: the first, or the largest of an icon.
pub fn main(b: &[u8]) -> Result<Image, String> {
    match kind(b).ok_or("This is not a type of picture that AB+ can read")? {
        Kind::Png => still_png(b),
        Kind::Jpeg => jpeg(b),
        Kind::Tiff => match facts::preview(b).filter(|p| tiff_is_small(b, p)) {
            Some(p) => jpeg(p).map(|i| Image { way: facts::way(b), ..i }),
            None => page(&mut tiff(b)?, facts::way(b)),
        },
        Kind::Heic | Kind::Avif => heif::read(b),
        Kind::Bmp => {
            let at = little(b, 10, 4).ok_or(DAMAGED)?;
            Dib::read(b, 14).ok_or(DAMAGED)?.pixels(b, at)
        }
        Kind::Icon => icon(b),
        Kind::MacIcon => mac_icon(b),
        Kind::Photoshop => Psd::read(b).ok_or(DAMAGED)?.pixels(),
        Kind::Jpeg2000 => jpeg2000(b),
        Kind::JpegXl => jpeg_xl(b),
        Kind::Plain => Netpbm::read(b).ok_or(DAMAGED)?.pixels(b),
        Kind::WebP | Kind::Gif => frames(b, 1)?.pop().ok_or_else(|| DAMAGED.into()),
    }
}

/// All pictures of an animation or all pages, up to `most`.
pub fn frames(b: &[u8], most: usize) -> Result<Vec<Image>, String> {
    let mut out = Vec::new();
    let mut room = ROOM;
    let mut add = |i: Image| {
        let (w, h) = i.px.size();
        room = room.saturating_sub(w as usize * h as usize * if matches!(i.px, Pixels::Eight(_)) { 4 } else { 8 });
        out.push(i);
        if room == 0 { Err(TOO_LARGE.to_owned()) } else { Ok(out.len() < most) }
    };
    match kind(b) {
        Some(Kind::Gif) => {
            let mut d = gif::GifDecoder::new(b, PNG).map_err(why)?;
            let (w, h) = fits(d.info().width.into(), d.info().height.into())?;
            let mut now = Raster { w, h, px: vec![[0u8; 4]; w * h] };
            while let Some(f) = d.next_frame().map_err(why)? {
                let before = (f.info.dispose == gif::DisposalMethod::Previous).then(|| now.clone());
                let i = f.info;
                let at = [i.left, i.top, i.width, i.height].map(usize::from);
                over(&mut now, at, |x, y| {
                    let p = &f.pixels[(y * at[2] + x) * 4..][..4];
                    (p[3] > 0).then(|| [p[0], p[1], p[2], p[3]])
                });
                let clear = now.px.iter().any(|p| p[3] < 255);
                let more = add(Image { clear, stays: delay(f64::from(i.delay) / 100.0), ..Image::new(Pixels::Eight(now.clone())) })?;
                if !more {
                    break;
                }
                match before {
                    Some(b) => now = b,
                    None if i.dispose == gif::DisposalMethod::Background => over(&mut now, at, |_, _| Some([0; 4])),
                    None => {}
                }
            }
        }
        Some(Kind::WebP) => {
            let i = rune_webp::decode_info(b, WEBP).map_err(why)?;
            fits(i.width, i.height)?;
            let one = |w: u32, h: u32, px: &[u8], stays| Image {
                space: Space::new(i.icc_profile.as_deref()),
                clear: i.has_alpha,
                way: i.exif.as_deref().map_or(1, without_name),
                stays,
                ..Image::new(Pixels::Eight(Raster { w: w as usize, h: h as usize, px: px.as_chunks::<4>().0.to_vec() }))
            };
            if !i.is_animated {
                add(one(i.width, i.height, &rune_webp::decode_rgba8_pixels(b, WEBP).map_err(why)?, 0.0))?;
            } else {
                let mut d = rune_webp::AnimDecoder::new(b, WEBP).map_err(why)?;
                while let Some(f) = d.next_composited(rune_webp::AlphaMode::Straight) {
                    let f = f.map_err(why)?;
                    if !add(one(f.width, f.height, &f.pixels, delay(f64::from(f.duration_ms) / 1000.0)))? {
                        break;
                    }
                }
            }
        }
        Some(Kind::Png) if png::read_info(b, PNG).is_ok_and(|i| i.is_animated()) => {
            let mut d = png::ApngDecoder::new(b, PNG).map_err(why)?;
            let info = d.info().clone();
            let (w, h) = fits(info.width, info.height)?;
            let mut now = Raster { w, h, px: vec![[0u8; 4]; w * h] };
            while let Some(f) = d.next_frame(AlphaMode::Straight).map_err(why)? {
                let c = f.control;
                let before = (c.dispose_op == png::DisposeOp::Previous).then(|| now.clone());
                let at = [c.x_offset, c.y_offset, c.width, c.height].map(|v| v as usize);
                let top = Raster { w: at[2], h: at[3], px: f.pixels.as_chunks::<4>().0.to_vec() };
                if c.blend_op == png::BlendOp::Over && at[0] + at[2] <= w && at[1] + at[3] <= h {
                    now.draw([at[0], at[1]], &top);
                } else {
                    over(&mut now, at, |x, y| top.px.get(y * at[2] + x).copied());
                }
                let mut i = Image { clear: !info.is_opaque(), stays: delay(c.delay_ms() / 1000.0), ..Image::new(Pixels::Eight(now.clone())) };
                i.space = Space::new(info.icc_profile());
                if !add(i)? {
                    break;
                }
                match before {
                    Some(b) => now = b,
                    None if c.dispose_op == png::DisposeOp::Background => over(&mut now, at, |_, _| Some([0; 4])),
                    None => {}
                }
            }
        }
        Some(Kind::Tiff) => {
            let mut d = tiff(b)?;
            loop {
                let way = d.find_tag_unsigned::<u16>(Tag::Orientation).ok().flatten().map_or(1, |w| i32::from(w).clamp(1, 8));
                if !add(page(&mut d, way)?)? || !d.more_images() {
                    break;
                }
                d.next_image().map_err(why)?;
            }
        }
        _ => _ = add(main(b)?)?,
    }
    Ok(out)
}

/// Browsers take a very short time for a mistake, and so does macOS.
fn delay(seconds: f64) -> f64 {
    if seconds > 0.011 { seconds } else { 0.1 }
}

/// Puts pixels in a place that can reach over the edge.
fn over(now: &mut Raster<u8>, [left, top, w, h]: [usize; 4], from: impl Fn(usize, usize) -> Option<[u8; 4]>) {
    for y in 0..h.min(now.h.saturating_sub(top)) {
        for x in 0..w.min(now.w.saturating_sub(left)) {
            if let Some(p) = from(x, y) {
                now.px[(top + y) * now.w + left + x] = p;
            }
        }
    }
}

/// How many pictures a GIF has, and whether any of them has a colour that can be seen through.
fn gif_frames(b: &[u8]) -> (usize, bool) {
    let table = |flags: u8| if flags & 0x80 != 0 { 3 << ((flags & 7) + 1) } else { 0 };
    let (mut at, mut count, mut clear) = (13 + b.get(10).map_or(0, |f| table(*f)), 0, false);
    loop {
        match b.get(at) {
            Some(0x21) => {
                clear |= b.get(at + 1) == Some(&0xf9) && b.get(at + 3).is_some_and(|f| f & 1 != 0);
                at += 2;
            }
            Some(0x2c) => {
                count += 1;
                at += 11 + b.get(at + 9).map_or(0, |f| table(*f));
            }
            _ => return (count, clear),
        }
        while let Some(n) = b.get(at).filter(|n| **n > 0) {
            at += 1 + usize::from(*n);
        }
        at += 1;
    }
}

fn still_png(b: &[u8]) -> Result<Image, String> {
    let d = png::decode_raw(b, PNG).map_err(why)?;
    let i = &d.info;
    let (w, h) = fits(i.width, i.height)?;
    let bits = usize::from(i.bit_depth.bits());
    let deep = bits == 16;
    let row = (w * i.color_type.channels() * bits).div_ceil(8);
    // One value of a row, as it is in the file.
    let value = |line: &[u8], at: usize| -> u16 {
        match bits {
            16 => u16::from_be_bytes([line[at * 2], line[at * 2 + 1]]),
            8 => line[at].into(),
            _ => (line[at * bits / 8] >> (8 - bits - at * bits % 8) & ((1 << bits) - 1)).into(),
        }
    };
    let most = ((1u32 << bits.min(16)) - 1) as u16;
    let mut all = Raster { w, h, px: Vec::with_capacity(w * h) };
    for line in d.pixels.chunks_exact(row).take(h) {
        all.px.extend((0..w).map(|x| {
            let at = |k: usize| value(line, x * i.color_type.channels() + k);
            match i.color_type {
                Png::Grayscale => {
                    let v = at(0);
                    let clear = matches!(i.trns, Some(Transparency::Gray(t)) if t == v);
                    // One to eight bits spread over eight.
                    let v = if bits < 8 { v * (255 / most) } else { v };
                    [v, v, v, if clear { 0 } else { most.max(255) }]
                }
                Png::GrayscaleAlpha => [at(0), at(0), at(0), at(1)],
                Png::Rgb => {
                    let p = [at(0), at(1), at(2)];
                    let clear = matches!(i.trns, Some(Transparency::Rgb(r, g, b)) if [r, g, b] == p);
                    [p[0], p[1], p[2], if clear { 0 } else { most }]
                }
                Png::Rgba => [at(0), at(1), at(2), at(3)],
                Png::Indexed => {
                    let n = usize::from(at(0));
                    let c = i.palette.as_ref().and_then(|p| p.get(n)).copied().unwrap_or_default();
                    let a = if let Some(Transparency::Indexed(t)) = &i.trns { t.get(n).copied().unwrap_or(255) } else { 255 };
                    [c[0].into(), c[1].into(), c[2].into(), a.into()]
                }
            }
        }));
    }
    if all.px.len() != w * h {
        return Err(DAMAGED.into());
    }
    let mut px = Pixels::Sixteen(all);
    if !deep {
        px = px.narrow();
    }
    let gray = matches!(i.color_type, Png::Grayscale | Png::GrayscaleAlpha);
    let own = match i.cicp {
        Some(c) => light(&mut px, c.color_primaries, c.transfer_characteristics),
        None => with_profile(&mut px, i.icc_profile(), gray),
    };
    let out = Image { space: own.0, gray: own.1, clear: !i.is_opaque(), way: i.exif.as_deref().map_or(1, facts::way), ..Image::new(px) };
    Ok(out)
}

/// What the numbers of a picture mean, and whether it is a plain gray. Grays with a profile are turned into sRGB.
fn with_profile(px: &mut Pixels, icc: Option<&[u8]>, gray: bool) -> (Space, bool) {
    match icc {
        Some(icc) if icc.get(16..20) == Some(b"GRAY") => (Space(None), colours::grays(px, icc).is_none()),
        Some(icc) => (Space::new(Some(icc)), gray && Space::new(Some(icc)).0.is_none()),
        None => (Space(None), gray),
    }
}

/// The colours that numbers of ITU-T H.273 name. Light for HDR screens becomes sRGB.
pub fn light(px: &mut Pixels, primaries: u8, transfer: u8) -> (Space, bool) {
    if let Some(space) = Space::of_numbers(primaries, transfer) {
        return (space, false);
    }
    let mut wide = std::mem::replace(px, Pixels::Eight(Raster { w: 0, h: 0, px: Vec::new() })).widened();
    colours::toned(&mut wide, primaries, transfer);
    *px = Pixels::Sixteen(wide);
    (Space(None), false)
}

fn jpeg(b: &[u8]) -> Result<Image, String> {
    let i = rune_jpeg::decode_info(b, JPEG).map_err(why)?;
    let (w, h) = fits(i.width, i.height)?;
    let way = i.exif.as_deref().map_or(1, facts::way);
    if matches!(i.color_space, Jpeg::Cmyk | Jpeg::Ycck) {
        let mut d = rune_jpeg::decode_raw(b, JPEG).map_err(why)?;
        let all = d.pixels.as_chunks_mut::<4>().0;
        for p in all.iter_mut() {
            if i.color_space == Jpeg::Ycck {
                let [y, cb, cr] = [p[0], p[1], p[2]].map(f32::from);
                let rgb = [y + 1.402 * (cr - 128.0), y - 0.344_14 * (cb - 128.0) - 0.714_14 * (cr - 128.0), y + 1.772 * (cb - 128.0)];
                (0..3).for_each(|k| p[k] = rgb[k].round().clamp(0.0, 255.0) as u8);
            }
            // Photoshop writes how much paper is left instead of how much ink there is.
            if i.adobe_transform.is_some() {
                *p = p.map(|v| 255 - v);
            }
        }
        return Ok(Image { way, ..Image::new(Pixels::Eight(Raster { w, h, px: colours::inks(all, i.icc_profile.as_deref()) })) });
    }
    let mut px = Pixels::Eight(Raster { w, h, px: rune_jpeg::decode_rgba8_pixels(b, JPEG).map_err(why)?.as_chunks::<4>().0.to_vec() });
    let (space, gray) = with_profile(&mut px, i.icc_profile.as_deref(), i.color_space == Jpeg::Gray);
    Ok(Image { space, gray, way, ..Image::new(px) })
}

fn tiff(b: &[u8]) -> Result<Decoder<Cursor<&[u8]>>, String> {
    let mut limits = Limits::default();
    (limits.decoding_buffer_size, limits.intermediate_buffer_size, limits.ifd_value_size) = (ROOM, ROOM / 2, 16 << 20);
    Ok(Decoder::new(Cursor::new(b)).map_err(why)?.with_limits(limits))
}

/// Raw files of cameras begin with a small picture, and have a larger one for looking at.
fn tiff_is_small(b: &[u8], preview: &[u8]) -> bool {
    let first = tiff(b).and_then(|mut d| {
        let size = d.dimensions().map_err(why)?;
        d.colortype().map_err(why)?;
        // The numbers of a sensor aren't colours yet.
        let sensor = matches!(d.find_tag_unsigned::<u16>(Tag::PhotometricInterpretation), Ok(Some(32803 | 34892)));
        Ok(if sensor { (0, 0) } else { size })
    });
    let Ok(p) = rune_jpeg::decode_info(preview, JPEG) else { return false };
    first.map_or(true, |(w, _)| p.width > w)
}

/// A page of a TIFF file.
fn page(d: &mut Decoder<Cursor<&[u8]>>, way: i32) -> Result<Image, String> {
    let (w, h) = d.dimensions().map_err(why)?;
    let (w, h) = fits(w, h)?;
    let kind = d.colortype().map_err(why)?;
    let plan = d.image_buffer_layout().map_err(why)?;
    let mut read = DecodingResult::U8(Vec::new());
    d.read_image_to_buffer(&mut read).map_err(why)?;
    let icc = d.get_tag_u8_vec(Tag::IccProfile).ok();
    let extra = d.find_tag_unsigned_vec::<u16>(Tag::ExtraSamples).ok().flatten().unwrap_or_default();
    let samples = usize::from(d.find_tag_unsigned::<u16>(Tag::SamplesPerPixel).ok().flatten().unwrap_or(1)).max(1);
    let palette = if matches!(kind, Tiff::Palette(_)) { d.get_tag_u16_vec(Tag::ColorMap).map_err(why)? } else { Vec::new() };
    let bits = usize::from(kind.bit_depth());
    let deep = bits > 8;
    // Where the values of a colour follow each other, or all values of a pixel.
    let planes = plan.planes > 1;
    let row = plan.row_stride.map_or(0, |r| r.get());
    let step = |bytes: usize| (row / bytes, plan.plane_stride.map_or(0, |p| p.get()) / bytes);
    let get: Box<dyn Fn(usize, usize, usize) -> Option<u16> + '_> = match &read {
        DecodingResult::U8(v) => {
            let (row, plane) = step(1);
            let most = ((1u32 << bits) - 1) as u16;
            let grow = if matches!(kind, Tiff::Palette(_)) { 1 } else { 255 / most.max(1) };
            Box::new(move |x, y, k| {
                let (at, from) = if planes { (x, k * plane + y * row) } else { (x * samples + k, y * row) };
                if bits == 8 {
                    return v.get(from + at).map(|v| u16::from(*v));
                }
                let byte = *v.get(from + at * bits / 8)?;
                Some((u16::from(byte) >> (8 - bits - at * bits % 8) & most) * grow)
            })
        }
        DecodingResult::U16(v) => {
            let (row, plane) = step(2);
            Box::new(move |x, y, k| v.get(if planes { k * plane + y * row + x } else { y * row + x * samples + k }).copied())
        }
        DecodingResult::U32(v) => {
            let (row, plane) = step(4);
            Box::new(move |x, y, k| v.get(if planes { k * plane + y * row + x } else { y * row + x * samples + k }).map(|v| (v >> 16) as u16))
        }
        DecodingResult::F32(v) => {
            let (row, plane) = step(4);
            // Numbers with a point are light, where 1 is white.
            let shade = |v: f32| if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
            Box::new(move |x, y, k| {
                let v = v.get(if planes { k * plane + y * row + x } else { y * row + x * samples + k })?;
                Some((shade(v.clamp(0.0, 1.0)) * 65535.0).round() as u16)
            })
        }
        _ => return Err("This kind of number in a TIFF file can't be read".into()),
    };
    let full = if deep { u16::MAX } else { 255 };
    let mut all = Raster { w, h, px: Vec::with_capacity(w * h) };
    let (mut gray, mut clear) = (false, false);
    for y in 0..h {
        for x in 0..w {
            let at = |k: usize| get(x, y, k).ok_or(DAMAGED);
            all.px.push(match kind {
                Tiff::Gray(_) => [at(0)?, at(0)?, at(0)?, full],
                Tiff::GrayA(_) => [at(0)?, at(0)?, at(0)?, at(1)?],
                Tiff::RGB(_) => [at(0)?, at(1)?, at(2)?, full],
                Tiff::RGBA(_) | Tiff::CMYK(8 | 16) => [at(0)?, at(1)?, at(2)?, at(3)?],
                Tiff::Palette(1..=8) => {
                    let (n, third) = (usize::from(at(0)?), palette.len() / 3);
                    let c = |k: usize| palette.get(k * third + n).map_or(0, |v| v >> 8);
                    [c(0), c(1), c(2), full]
                }
                Tiff::YCbCr(8) => {
                    let [y, b, r] = [at(0)?, at(1)?, at(2)?].map(f32::from);
                    let rgb = [y + 1.402 * (r - 128.0), y - 0.344_14 * (b - 128.0) - 0.714_14 * (r - 128.0), y + 1.772 * (b - 128.0)];
                    let [r, g, b] = rgb.map(|v| v.round().clamp(0.0, 255.0) as u16);
                    [r, g, b, full]
                }
                _ => return Err("The colours of this TIFF file can't be read".into()),
            });
        }
    }
    drop(get);
    match kind {
        Tiff::Gray(_) => gray = true,
        Tiff::GrayA(_) => (gray, clear) = (true, true),
        Tiff::RGBA(_) => clear = true,
        _ => {}
    }
    if clear && extra.first() == Some(&1) {
        // Already multiplied.
        for p in all.px.iter_mut().filter(|p| p[3] > 0 && p[3] < full) {
            let a = u32::from(p[3]);
            (0..3).for_each(|k| p[k] = ((u32::from(p[k]) * u32::from(full) + a / 2) / a).min(full.into()) as u16);
        }
    }
    let mut px = Pixels::Sixteen(all);
    if !deep {
        px = px.narrow();
    }
    if let (Tiff::CMYK(_), px) = (kind, &px) {
        let inks: Vec<[u8; 4]> = match px {
            Pixels::Eight(p) => p.px.clone(),
            Pixels::Sixteen(p) => p.px.iter().map(|p| p.map(|v| (v >> 8) as u8)).collect(),
        };
        return Ok(Image { way, ..Image::new(Pixels::Eight(Raster { w, h, px: colours::inks(&inks, icc.as_deref()) })) });
    }
    let (space, gray) = with_profile(&mut px, icc.as_deref(), gray);
    Ok(Image { space, gray, clear, way, ..Image::new(px) })
}

/// The head of a BMP picture, which is also in icons.
struct Dib {
    w: u32,
    h: u32,
    /// The first row is at the top.
    down: bool,
    bits: usize,
    packed: usize,
    /// Where red, green, blue and alpha are in a pixel of 16 or 32 bits.
    masks: [u32; 4],
    /// Where the palette starts, how many colours it has and how many bytes each.
    palette: (usize, usize, usize),
}

impl Dib {
    fn read(b: &[u8], at: usize) -> Option<Dib> {
        let size = little(b, at, 4)?;
        if size == 12 {
            let bits = little(b, at + 10, 2)?;
            let colours = if bits <= 8 { 1 << bits } else { 0 };
            let (w, h) = (little(b, at + 4, 2)? as u32, little(b, at + 6, 2)? as u32);
            return Some(Dib { w, h, down: false, bits, packed: 0, masks: [0; 4], palette: (at + 12, colours, 3) });
        }
        let h = little(b, at + 8, 4)? as u32 as i32;
        let (bits, packed) = (little(b, at + 14, 2)?, little(b, at + 16, 4)?);
        let mask = |i: usize| little(b, at + 40 + i * 4, 4).unwrap_or(0) as u32;
        let masks = match (packed, bits) {
            (3 | 6, _) => [mask(0), mask(1), mask(2), if size >= 56 || packed == 6 { mask(3) } else { 0 }],
            (_, 16) => [0x7c00, 0x3e0, 0x1f, 0],
            _ => [0xff_0000, 0xff00, 0xff, 0],
        };
        let used = little(b, at + 32, 4)?;
        let colours = if bits > 8 {
            0
        } else if used == 0 {
            1 << bits
        } else {
            used.min(256)
        };
        let after = if size == 40 { [0, 0, 0, 12, 0, 0, 16][packed.min(6)] } else { 0 };
        Some(Dib { w: little(b, at + 4, 4)? as u32, h: h.unsigned_abs(), down: h < 0, bits, packed, masks, palette: (at + size + after, colours, 4) })
    }

    fn end(&self) -> usize {
        self.palette.0 + self.palette.1 * self.palette.2
    }

    fn pixels(&self, b: &[u8], at: usize) -> Result<Image, String> {
        let (w, h) = fits(self.w, self.h)?;
        if !matches!(self.bits, 1 | 4 | 8 | 16 | 24 | 32) || !matches!(self.packed, 0..=3 | 6) {
            return Err("This kind of BMP picture can't be read".into());
        }
        let colour = |i: usize| {
            let c = b.get(self.palette.0 + i * self.palette.2..).filter(|_| i < self.palette.1);
            c.and_then(|c| c.get(..3)).map_or([0, 0, 0, 255], |c| [c[2], c[1], c[0], 255])
        };
        let mut px = vec![[0u8, 0, 0, 255]; w * h];
        let place = |y: usize| if self.down { y } else { h - 1 - y };
        if matches!(self.packed, 1 | 2) {
            self.runs(b.get(at..).ok_or(DAMAGED)?, w, h, |x, y, i| px[place(y) * w + x] = colour(i));
            return Ok(Image::new(Pixels::Eight(Raster { w, h, px })));
        }
        let row = (w * self.bits).div_ceil(32) * 4;
        let part = |v: u32, mask: u32| {
            let most = u64::from(mask >> mask.trailing_zeros().min(31));
            (u64::from(v & mask) >> mask.trailing_zeros().min(31))
                .saturating_mul(255)
                .checked_add(most / 2)
                .and_then(|v| v.checked_div(most))
                .unwrap_or(0) as u8
        };
        for y in 0..h {
            let line = b.get(at + y * row..).ok_or(DAMAGED)?;
            for (x, p) in px[place(y) * w..][..w].iter_mut().enumerate() {
                *p = match self.bits {
                    24 => line.get(x * 3..x * 3 + 3).map_or([0; 4], |c| [c[2], c[1], c[0], 255]),
                    16 | 32 => {
                        let v = little(line, x * self.bits / 8, self.bits / 8).unwrap_or(0) as u32;
                        let [r, g, b, a] = self.masks.map(|m| part(v, m));
                        [r, g, b, if self.masks[3] == 0 { 255 } else { a }]
                    }
                    n => {
                        let byte = usize::from(line.get(x * n / 8).copied().unwrap_or(0));
                        colour(byte >> (8 - n - x * n % 8) & ((1 << n) - 1))
                    }
                };
            }
        }
        Ok(Image { clear: self.masks[3] != 0, ..Image::new(Pixels::Eight(Raster { w, h, px })) })
    }

    /// Unpacks runs of the same colour.
    fn runs(&self, b: &[u8], w: usize, h: usize, mut put: impl FnMut(usize, usize, usize)) {
        let (mut x, mut y, mut at) = (0, 0, 0);
        let half = self.packed == 2;
        while let Some([n, v]) = b.get(at..at + 2).map(|p| [usize::from(p[0]), usize::from(p[1])]) {
            at += 2;
            let mut one = |x: usize, v: usize| {
                if x < w && y < h {
                    put(x, y, v);
                }
            };
            match (n, v) {
                (0, 0) => (x, y) = (0, y + 1),
                (0, 1) => return,
                (0, 2) => {
                    let Some([dx, dy]) = b.get(at..at + 2).map(|p| [usize::from(p[0]), usize::from(p[1])]) else { return };
                    (x, y, at) = (x + dx, y + dy, at + 2);
                }
                (0, count) => {
                    for i in 0..count {
                        let byte = usize::from(b.get(at + if half { i / 2 } else { i }).copied().unwrap_or(0));
                        one(
                            x + i,
                            if !half {
                                byte
                            } else if i % 2 == 0 {
                                byte >> 4
                            } else {
                                byte & 15
                            },
                        );
                    }
                    x += count;
                    at += (if half { count.div_ceil(2) } else { count }).next_multiple_of(2);
                }
                (count, v) => {
                    (0..count).for_each(|i| {
                        one(
                            x + i,
                            if !half {
                                v
                            } else if i % 2 == 0 {
                                v >> 4
                            } else {
                                v & 15
                            },
                        )
                    });
                    x += count;
                }
            }
            if y >= h {
                return;
            }
        }
    }
}

/// The largest picture of a Windows icon.
fn icon(b: &[u8]) -> Result<Image, String> {
    let count = little(b, 4, 2).unwrap_or(0).min(256);
    let side = |v: u8| if v == 0 { 256 } else { usize::from(v) };
    let all = (0..count).filter_map(|i| {
        let e = b.get(6 + i * 16..22 + i * 16)?;
        Some((side(e[0]), little(e, 6, 2)?, little(e, 8, 4)?, little(e, 12, 4)?))
    });
    let (_, _, size, at) = all.max_by_key(|e| (e.0, e.1)).ok_or(DAMAGED)?;
    let one = b.get(at..at.saturating_add(size).min(b.len())).ok_or(DAMAGED)?;
    if one.starts_with(b"\x89PNG") {
        return still_png(one).map(|i| Image { clear: true, ..i });
    }
    // Twice as high, for the part that says where it can be seen through.
    let mut d = Dib::read(one, 0).ok_or(DAMAGED)?;
    d.h /= 2;
    let mut i = d.pixels(one, d.end())?;
    let (w, h) = (d.w as usize, d.h as usize);
    let Pixels::Eight(p) = &mut i.px else { return Err(DAMAGED.into()) };
    let from = d.end() + (w * d.bits).div_ceil(32) * 4 * h;
    let own = d.bits == 32 && (0..w * h).any(|n| one.get(d.end() + n * 4 + 3).is_some_and(|a| *a > 0));
    let row = w.div_ceil(32) * 4;
    for (n, p) in p.px.iter_mut().enumerate() {
        let (x, y) = (n % w, h - 1 - n / w);
        p[3] = if own {
            one.get(d.end() + (y * w + x) * 4 + 3).copied().unwrap_or(0)
        } else if one.get(from + y * row + x / 8).is_some_and(|m| m >> (7 - x % 8) & 1 == 1) {
            0
        } else {
            255
        };
    }
    Ok(Image { clear: true, ..i })
}

/// The largest picture of a Mac icon.
fn mac_icon(b: &[u8]) -> Result<Image, String> {
    let (mut at, mut all) = (8, Vec::new());
    while let (Some(name), Some(size)) = (b.get(at..at + 4), number(b, at + 4, 4).filter(|n| *n >= 8)) {
        let Some(body) = at.checked_add(size).and_then(|end| b.get(at + 8..end)) else { break };
        all.push((name, body));
        at += size;
    }
    let find = |name: &[u8]| all.iter().find(|e| e.0 == name).map(|e| e.1);
    let whole = |body: &[u8]| {
        let i = main(body).ok().filter(|_| matches!(kind(body), Some(Kind::Png | Kind::Jpeg2000)))?;
        Some(Image { clear: true, ..i })
    };
    let best = all.iter().filter_map(|e| whole(e.1)).max_by_key(|i| i.px.size().0);
    // Older ones have each colour by itself, packed, and where they can be seen through in another part.
    let old = || {
        [
            (&b"it32"[..], &b"t8mk"[..], 128),
            (b"ih32", b"h8mk", 48),
            (b"il32", b"l8mk", 32),
            (b"ic05", b"", 32),
            (b"is32", b"s8mk", 16),
            (b"ic04", b"", 16),
        ]
        .into_iter()
        .find_map(|(name, mask, side)| {
            let body = find(name)?;
            let argb = body.strip_prefix(b"ARGB");
            let count = side * side;
            let body = argb.or(body.strip_prefix(&[0; 4])).unwrap_or(body);
            let flat = unpacked(body, count * if argb.is_some() { 4 } else { 3 })?;
            let mask = find(mask);
            let px = (0..count).map(|i| {
                let at = |k: usize| flat[k * count + i];
                if argb.is_some() { [at(1), at(2), at(3), at(0)] } else { [at(0), at(1), at(2), mask.and_then(|m| m.get(i)).copied().unwrap_or(255)] }
            });
            Some(Image { clear: true, ..Image::new(Pixels::Eight(Raster { w: side, h: side, px: px.collect() })) })
        })
    };
    let good = |i: &Image| i.px.size().0 >= 64;
    best.clone().filter(good).or_else(old).or(best).ok_or_else(|| "There is no picture in this icon that can be read".into())
}

/// The packing of Mac icons.
fn unpacked(b: &[u8], size: usize) -> Option<Vec<u8>> {
    let (mut out, mut at) = (Vec::with_capacity(size), 0);
    while out.len() < size {
        let n = usize::from(*b.get(at)?);
        if n < 128 {
            out.extend(b.get(at + 1..at + 2 + n)?);
            at += 2 + n;
        } else {
            out.resize(out.len() + n - 125, *b.get(at + 1)?);
            at += 2;
        }
    }
    Some(out)
}

/// A Photoshop file, of which only the picture of all its layers together is read.
struct Psd<'a> {
    b: &'a [u8],
    channels: usize,
    w: u32,
    h: u32,
    bits: usize,
    mode: usize,
    palette: &'a [u8],
    resources: &'a [u8],
    clear: bool,
    pixels: usize,
    /// The kind for very large pictures.
    large: bool,
}

impl Psd<'_> {
    fn read(b: &[u8]) -> Option<Psd<'_>> {
        let large = number(b, 4, 2)? == 2;
        let part = |at: usize, wide: usize| {
            let size = number(b, at, wide)?;
            Some((b.get(at + wide..(at + wide).checked_add(size)?)?, at + wide + size))
        };
        let (palette, at) = part(26, 4)?;
        let (resources, at) = part(at, 4)?;
        let wide = if large { 8 } else { 4 };
        let (layers, pixels) = part(at, wide)?;
        // A count below zero says that the picture itself can be seen through.
        let clear = number(layers, 0, wide).is_some_and(|n| n > 0) && number(layers, wide, 2).is_some_and(|n| n & 0x8000 != 0);
        Some(Psd {
            b,
            channels: number(b, 12, 2)?,
            h: number(b, 14, 4)? as u32,
            w: number(b, 18, 4)? as u32,
            bits: number(b, 22, 2)?,
            mode: number(b, 24, 2)?,
            palette,
            resources,
            clear,
            pixels,
            large,
        })
    }

    fn pixels(&self) -> Result<Image, String> {
        const INDEXED: usize = 2;
        const INKS: usize = 4;
        let (w, h) = fits(self.w, self.h)?;
        let colours = match self.mode {
            1 | 8 | INDEXED => 1,
            3 => 3,
            INKS => 4,
            _ => return Err("The colours of this Photoshop file can't be read".into()),
        };
        if !matches!(self.bits, 8 | 16) || self.channels < colours || self.channels > 56 {
            return Err("This kind of Photoshop file can't be read".into());
        }
        let clear = self.clear && self.channels > colours && matches!(self.mode, 1 | 3);
        let wanted = colours + usize::from(clear);
        let row = w * self.bits / 8;
        let b = self.b.get(self.pixels + 2..).ok_or(DAMAGED)?;
        let mut planes = vec![0u8; row * h * wanted];
        match number(self.b, self.pixels, 2) {
            Some(0) => {
                let all = b.get(..planes.len()).ok_or(DAMAGED)?;
                planes.copy_from_slice(all);
            }
            Some(1) => {
                let wide = if self.large { 4 } else { 2 };
                let mut at = self.channels * h * wide;
                for (i, line) in planes.chunks_exact_mut(row).enumerate() {
                    let size = number(b, i * wide, wide).ok_or(DAMAGED)?;
                    pack_bits(b.get(at..at + size).ok_or(DAMAGED)?, line);
                    at += size;
                }
            }
            _ => return Err("This kind of Photoshop file can't be read".into()),
        }
        let at = |i: usize, k: usize| {
            let from = k * row * h + i * self.bits / 8;
            if self.bits == 8 { u16::from(planes[from]) } else { u16::from_be_bytes([planes[from], planes[from + 1]]) }
        };
        let full = if self.bits == 8 { 255 } else { u16::MAX };
        let icc = resource(self.resources, 1039);
        if self.mode == INKS {
            // Again how much paper is left.
            let inks: Vec<[u8; 4]> = (0..w * h).map(|i| [0, 1, 2, 3].map(|k| 255 - (at(i, k) >> (self.bits - 8)) as u8)).collect();
            return Ok(Image::new(Pixels::Eight(Raster { w, h, px: colours::inks(&inks, icc) })));
        }
        let colour = |n: usize, k: usize| self.palette.get(k * 256 + n).map_or(0, |v| u16::from(*v));
        let one = |i: usize| match self.mode {
            INDEXED => [0, 1, 2].map(|k| colour(usize::from(at(i, 0)), k)),
            3 => [at(i, 0), at(i, 1), at(i, 2)],
            _ => [at(i, 0); 3],
        };
        let px = (0..w * h).map(|i| {
            let [r, g, b] = one(i);
            let a = if clear { at(i, colours) } else { full };
            // The colours were mixed with white paper.
            let own = |v: u16| {
                let (v, a, full) = (i64::from(v), i64::from(a), i64::from(full));
                if a == 0 { full as u16 } else { ((v - (full - a)) * full / a).clamp(0, full) as u16 }
            };
            if a < full { [own(r), own(g), own(b), a] } else { [r, g, b, a] }
        });
        let mut px = Pixels::Sixteen(Raster { w, h, px: px.collect() });
        if self.bits == 8 {
            px = px.narrow();
        }
        let (space, gray) = with_profile(&mut px, icc, matches!(self.mode, 1 | 8));
        Ok(Image { space, gray, clear, ..Image::new(px) })
    }
}

/// The packing of Photoshop, for one row.
fn pack_bits(b: &[u8], out: &mut [u8]) {
    let (mut from, mut to) = (0, 0);
    while let Some(n) = b.get(from).map(|n| *n as i8) {
        from += 1;
        if n >= 0 {
            let count = usize::try_from(n).unwrap_or(0) + 1;
            let count = count.min(out.len() - to).min(b.len() - from);
            out[to..to + count].copy_from_slice(&b[from..from + count]);
            (from, to) = (from + count, to + count);
        } else if n != -128 {
            let count = (1 - isize::from(n)) as usize;
            let count = count.min(out.len() - to);
            out[to..to + count].fill(b.get(from).copied().unwrap_or(0));
            (from, to) = (from + 1, to + count);
        }
    }
}

fn jp2(b: &[u8]) -> Result<hayro_jpeg2000::Image<'_>, String> {
    hayro_jpeg2000::Image::new(b, &hayro_jpeg2000::DecodeSettings::default()).map_err(why)
}

fn jpeg2000(b: &[u8]) -> Result<Image, String> {
    let i = jp2(b)?;
    let (w, h) = fits(i.width(), i.height())?;
    let mut context = hayro_jpeg2000::DecoderContext::default();
    let d = i.decode(&mut context).map_err(why)?;
    let deep = i.original_bit_depth() > 8;
    let parts = d.components();
    let colours = usize::from(i.color_space().num_channels());
    if parts.len() < colours || parts.iter().any(|p| p.samples().len() < w * h) {
        return Err(DAMAGED.into());
    }
    let full = if deep { 65535.0 } else { 255.0 };
    let at = |n: usize, k: usize| {
        let most = ((1u64 << parts[k].bit_depth().min(32)) - 1) as f32;
        (parts[k].samples()[n] / most * full).round().clamp(0.0, full) as u16
    };
    let clear = i.has_alpha() && parts.len() > colours;
    let (icc, inks) = match i.color_space() {
        Jp2::Icc { profile, num_channels } => (Some(profile.as_slice()), *num_channels == 4),
        Jp2::CMYK => (None, true),
        Jp2::Unknown { .. } if colours != 1 && colours != 3 => return Err("The colours of this picture can't be read".into()),
        _ => (None, false),
    };
    if inks {
        let all: Vec<[u8; 4]> = (0..w * h).map(|n| [0, 1, 2, 3].map(|k| (f32::from(at(n, k)) / full * 255.0) as u8)).collect();
        return Ok(Image::new(Pixels::Eight(Raster { w, h, px: colours::inks(&all, icc) })));
    }
    let gray = colours < 3;
    let px = (0..w * h).map(|n| {
        let a = if clear { at(n, colours) } else { full as u16 };
        if gray { [at(n, 0), at(n, 0), at(n, 0), a] } else { [at(n, 0), at(n, 1), at(n, 2), a] }
    });
    let mut px = Pixels::Sixteen(Raster { w, h, px: px.collect() });
    if !deep {
        px = px.narrow();
    }
    let (space, gray) = with_profile(&mut px, icc, gray);
    Ok(Image { space, gray, clear, ..Image::new(px) })
}

fn jpeg_xl(b: &[u8]) -> Result<Image, String> {
    let i = JxlImage::read_with_defaults(Cursor::new(b)).map_err(why)?;
    fits(i.width(), i.height())?;
    let format = i.pixel_format();
    if matches!(format, PixelFormat::Cmyk | PixelFormat::Cmyka) {
        return Err("The colours of this picture can't be read".into());
    }
    let deep = i.image_header().metadata.bit_depth.bits_per_sample() > 8;
    let r = i.render_frame(0).map_err(why)?;
    let mut s = r.stream();
    let (w, h, channels) = (s.width() as usize, s.height() as usize, s.channels() as usize);
    let mut flat = vec![0u16; w * h * channels];
    s.write_to_buffer(&mut flat);
    let gray = format.is_grayscale();
    let colours = if gray { 1 } else { 3 };
    if channels < colours {
        return Err(DAMAGED.into());
    }
    let one = |p: &[u16]| {
        let a = if channels > colours { p[colours] } else { u16::MAX };
        if gray { [p[0], p[0], p[0], a] } else { [p[0], p[1], p[2], a] }
    };
    let mut px = Pixels::Sixteen(Raster { w, h, px: flat.chunks_exact(channels).map(one).collect() });
    let own = match i.rendered_cicp() {
        Some([primaries, transfer, ..]) if matches!(transfer, 16 | 18) => light(&mut px, primaries, transfer),
        _ => with_profile(&mut px, Some(&i.rendered_icc()), gray),
    };
    if !deep {
        px = Pixels::Eight(px.eighted());
    }
    Ok(Image { space: own.0, gray: own.1, clear: channels > colours, ..Image::new(px) })
}

/// PBM, PGM and PPM.
struct Netpbm {
    kind: u8,
    w: u32,
    h: u32,
    most: usize,
    at: usize,
}

impl Netpbm {
    fn word(b: &[u8], at: &mut usize) -> Option<usize> {
        loop {
            match b.get(*at)? {
                b'#' => *at += b[*at..].iter().position(|c| *c == b'\n')?,
                c if c.is_ascii_whitespace() => *at += 1,
                _ => break,
            }
        }
        let count = b[*at..].iter().take_while(|c| c.is_ascii_digit()).count();
        let out = std::str::from_utf8(&b[*at..*at + count]).ok()?.parse().ok()?;
        *at += count;
        Some(out)
    }

    fn read(b: &[u8]) -> Option<Netpbm> {
        let (kind, mut at) = (b[1] - b'0', 2);
        let (w, h) = (u32::try_from(Self::word(b, &mut at)?).ok()?, u32::try_from(Self::word(b, &mut at)?).ok()?);
        let most = if matches!(kind, 1 | 4) { 1 } else { Self::word(b, &mut at)?.clamp(1, 65535) };
        Some(Netpbm { kind, w, h, most, at: at + 1 })
    }

    fn pixels(&self, b: &[u8]) -> Result<Image, String> {
        let (w, h) = fits(self.w, self.h)?;
        let colours = if matches!(self.kind, 3 | 6) { 3 } else { 1 };
        let (deep, row) = (self.most > 255, w.div_ceil(8));
        let full = if deep { 65535 } else { 255 };
        let mut at = self.at - 1;
        let mut next = |n: usize| match self.kind {
            1 => {
                // Bits need no room between them.
                at += b.get(at..)?.iter().position(|c| matches!(c, b'0' | b'1'))? + 1;
                Some(usize::from(b[at - 1] == b'0'))
            }
            2 | 3 => Self::word(b, &mut at),
            4 => Some(usize::from(b.get(self.at + n / w * row + n % w / 8)? >> (7 - n % w % 8) & 1 == 0)),
            _ if deep => number(b, self.at + n * 2, 2),
            _ => b.get(self.at + n).map(|v| usize::from(*v)),
        };
        let mut flat = Vec::with_capacity(w * h * colours);
        for n in 0..w * h * colours {
            let v = next(n).ok_or("This picture is cut short")?;
            flat.push(((v.min(self.most) * full + self.most / 2) / self.most) as u16);
        }
        let one = |p: &[u16]| if colours == 3 { [p[0], p[1], p[2], full as u16] } else { [p[0], p[0], p[0], full as u16] };
        let mut px = Pixels::Sixteen(Raster { w, h, px: flat.chunks_exact(colours).map(one).collect() });
        if !deep {
            px = px.narrow();
        }
        Ok(Image { gray: colours == 1, ..Image::new(px) })
    }
}
