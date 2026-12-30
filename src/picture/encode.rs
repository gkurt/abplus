//! Writes pictures. Depth, profile, resolution and facts go along where a type has room for them, and what has no room for a profile gets sRGB.

use std::collections::HashMap;

use jpeg_encoder::{ColorType as Jpeg, Encoder, PixelDensity, PixelDensityUnit, SamplingFactor};
use moxcms::{CicpColorPrimaries, CicpProfile, ColorProfile, Layout, MatrixCoefficients, TransferCharacteristics, TransformOptions};
use rune_codecs::png::{self, BitDepth, ColorType, EncodeOptions};
use weezl::BitOrder;

use super::decode::{Image, png_chunks};
use super::facts::{self, Entry, Facts};
use super::{Pixels, decode};
use crate::convert::crc;
use crate::edit::pixels::Raster;

type Done = Result<Vec<u8>, String>;

/// Names and contents of parts of a PNG file.
pub type Chunks<'a> = Vec<(&'a [u8], &'a [u8])>;

impl Image {
    /// Every pixel is a plain gray, as the file had only those.
    fn is_gray(&self) -> bool {
        fn all<T: Copy + PartialEq>(p: &Raster<T>) -> bool {
            p.px.iter().all(|p| p[0] == p[1] && p[1] == p[2])
        }
        self.gray
            && match &self.px {
                Pixels::Eight(p) => all(p),
                Pixels::Sixteen(p) => all(p),
            }
    }

    /// The values of each pixel at `wanted`, one after the other, with the larger byte first or last.
    fn flat(&self, wanted: &[usize], big: bool) -> Vec<u8> {
        match &self.px {
            Pixels::Eight(p) => p.px.iter().flat_map(|p| wanted.iter().map(|k| p[*k])).collect(),
            Pixels::Sixteen(p) => {
                p.px.iter().flat_map(|p| wanted.iter().flat_map(|k| if big { p[*k].to_be_bytes() } else { p[*k].to_le_bytes() })).collect()
            }
        }
    }

    fn eight(&self) -> Result<&Raster<u8>, String> {
        let Pixels::Eight(p) = &self.px else { return Err("This type takes only eight bits".into()) };
        Ok(p)
    }
}

fn chunk(out: &mut Vec<u8>, name: &[u8], body: &[u8]) {
    out.extend((body.len() as u32).to_be_bytes());
    let at = out.len();
    out.extend(name);
    out.extend(body);
    out.extend(crc(&out[at..]).to_be_bytes());
}

/// `kept` are parts of the file that was changed, which stay as they are. More than one picture makes an animation.
pub fn png(all: &[Image], facts: &Facts, kept: &Chunks) -> Done {
    let first = all.first().ok_or("There is no picture")?;
    let clear = all.iter().any(|i| i.clear);
    let gray = all.iter().all(Image::is_gray);
    let deep = matches!(first.px, Pixels::Sixteen(_));
    let (kind, wanted): (ColorType, &[usize]) = match (gray, clear) {
        (true, false) => (ColorType::Grayscale, &[0]),
        (true, true) => (ColorType::GrayscaleAlpha, &[0, 3]),
        (false, false) => (ColorType::Rgb, &[0, 1, 2]),
        (false, true) => (ColorType::Rgba, &[0, 1, 2, 3]),
    };
    let depth = if deep { BitDepth::Sixteen } else { BitDepth::Eight };
    let (w, h) = first.px.size();
    let mut out = Vec::new();
    let mut number = 0u32;
    for (n, i) in all.iter().enumerate() {
        let one = png::encode_raw(w, h, kind, depth, &i.flat(wanted, true), None, None, &EncodeOptions::default());
        let one = one.map_err(|e| format!("The PNG can't be written: {e}"))?;
        let parts = png_chunks(&one);
        if n == 0 {
            out.extend(&one[..8]);
            chunk(&mut out, b"IHDR", parts[0].1);
            before_pixels(&mut out, first, facts, kept)?;
            if all.len() > 1 {
                chunk(&mut out, b"acTL", &[(all.len() as u32).to_be_bytes(), [0; 4]].concat());
            }
        }
        if all.len() > 1 {
            let mut control = [number, w, h, 0, 0].iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<u8>>();
            control.extend(((i.stays * 1000.0).round() as u16).to_be_bytes());
            control.extend(1000u16.to_be_bytes());
            control.extend([0, 0]);
            chunk(&mut out, b"fcTL", &control);
            number += 1;
        }
        for (_, body) in parts.iter().filter(|p| p.0 == b"IDAT") {
            if n == 0 {
                chunk(&mut out, b"IDAT", body);
                continue;
            }
            chunk(&mut out, b"fdAT", &[&number.to_be_bytes()[..], body].concat());
            number += 1;
        }
    }
    chunk(&mut out, b"IEND", b"");
    Ok(out)
}

fn before_pixels(out: &mut Vec<u8>, i: &Image, facts: &Facts, kept: &Chunks) -> Result<(), String> {
    let has = |name: &[u8]| kept.iter().any(|k| k.0 == name);
    for (name, body) in kept {
        chunk(out, name, body);
    }
    if !has(b"iCCP") && !has(b"sRGB") && !has(b"gAMA") {
        match &i.space.0 {
            Some(icc) => {
                let packed = rune_deflate::compress_zlib(icc, 6);
                chunk(out, b"iCCP", &[b"ICC profile\0\0".as_slice(), &packed].concat());
            }
            None => chunk(out, b"sRGB", &[0]),
        }
    }
    if let Some([x, y]) = facts.dpi.filter(|_| !has(b"pHYs")) {
        let each = [x, y].map(|v| ((v / 0.0254).round() as u32).to_be_bytes());
        chunk(out, b"pHYs", &[each.as_flattened(), &[1]].concat());
    }
    if let Some(e) = &facts.exif {
        chunk(out, b"eXIf", e);
    }
    if let Some(x) = &facts.xmp {
        chunk(out, b"iTXt", &[b"XML:com.adobe.xmp\0\0\0\0\0".as_slice(), x].concat());
    }
    Ok(())
}

/// `sampling` is how the colours of the file before were stored, and `kept` are parts of it by their number.
pub fn jpeg(i: &Image, facts: &Facts, quality: f64, sampling: Option<(u8, u8)>, kept: &[(u8, &[u8])]) -> Done {
    const NAME: &str = "The JPEG can't be written";
    /// A part has its own length in two bytes.
    const MOST: usize = 65_000;
    let p = i.eight()?;
    let (Ok(w), Ok(h)) = (u16::try_from(p.w), u16::try_from(p.h)) else { return Err("A JPEG can't be larger than 65535 pixels".into()) };
    let quality = (quality * 100.0).round().clamp(1.0, 100.0) as u8;
    let mut out = Vec::new();
    let mut e = Encoder::new(&mut out, quality);
    let usual = if quality >= 90 { SamplingFactor::F_1_1 } else { SamplingFactor::F_2_2 };
    e.set_sampling_factor(sampling.and_then(|(x, y)| SamplingFactor::from_factors(x, y)).unwrap_or(usual));
    e.set_optimized_huffman_tables(true);
    if let Some([x, y]) = facts.dpi {
        let density = [x, y].map(|v| v.round().clamp(1.0, 65535.0) as u16);
        e.set_density(PixelDensity { density: (density[0], density[1]), unit: PixelDensityUnit::Inches });
    }
    let mut add = |number: u8, body: Vec<u8>| e.add_app_segment(number, body).map_err(|e| format!("{NAME}: {e}"));
    if let Some(x) = &facts.exif {
        // The notes of a camera are the only part of it that is so long.
        let short = |x: &Vec<u8>| {
            let mut all = facts::lists(x)?;
            all.camera.retain(|e| e.bytes.len() < 8000);
            Some(facts::block(&all.main, &all.camera, &all.place))
        };
        if let Some(x) = if x.len() > MOST { short(x) } else { Some(x.clone()) }.filter(|x| x.len() <= MOST) {
            add(1, [b"Exif\0\0".as_slice(), &x].concat())?;
        }
    }
    if let Some(x) = facts.xmp.as_ref().filter(|x| x.len() <= MOST) {
        add(1, [b"http://ns.adobe.com/xap/1.0/\0".as_slice(), x].concat())?;
    }
    for (number, body) in kept {
        add(*number, body.to_vec())?;
    }
    if let Some(x) = facts.iptc.as_ref().filter(|x| x.len() <= MOST && !kept.iter().any(|k| k.0 == 13)) {
        let head = [b"Photoshop 3.0\x008BIM\x04\x04\0\0".as_slice(), &(x.len() as u32).to_be_bytes()].concat();
        add(13, [&head, x.as_slice(), &[0][..x.len() % 2]].concat())?;
    }
    if let Some(icc) = &i.space.0 {
        e.add_icc_profile(icc).map_err(|e| format!("{NAME}: {e}"))?;
    }
    let done = if i.is_gray() { e.encode(&i.flat(&[0], true), w, h, Jpeg::Luma) } else { e.encode(&i.flat(&[0, 1, 2], true), w, h, Jpeg::Rgb) };
    done.map_err(|e| format!("{NAME}: {e}"))?;
    Ok(out)
}

/// A TIFF file with a page for each picture. The facts are the first one's.
pub fn tiff(all: &[Image], facts: &Facts, packed: bool) -> Done {
    const LARGE: &str = "This picture is too large for a TIFF file";
    let mut out = b"II*\0\0\0\0\0".to_vec();
    // Where the place of the next page goes.
    let mut link = 4;
    for (n, i) in all.iter().enumerate() {
        let (w, h) = i.px.size();
        let (gray, deep) = (i.is_gray(), matches!(i.px, Pixels::Sixteen(_)));
        let mut wanted = if gray { vec![0] } else { vec![0, 1, 2] };
        if i.clear {
            wanted.push(3);
        }
        let samples = wanted.len();
        let row = w as usize * samples * if deep { 2 } else { 1 };
        let mut flat = i.flat(&wanted, false);
        if packed {
            // Neighbours are alike, so what differs packs better.
            for line in flat.chunks_exact_mut(row) {
                if deep {
                    for x in (samples..row / 2).rev() {
                        let [a, b] = [x, x - samples].map(|at| u16::from_le_bytes([line[at * 2], line[at * 2 + 1]]));
                        line[x * 2..x * 2 + 2].copy_from_slice(&a.wrapping_sub(b).to_le_bytes());
                    }
                } else {
                    (samples..row).rev().for_each(|x| line[x] = line[x].wrapping_sub(line[x - samples]));
                }
            }
        }
        let rows = (64usize << 10).div_ceil(row.max(1)).max(1);
        let (mut places, mut sizes) = (Vec::new(), Vec::new());
        for strip in flat.chunks(rows * row) {
            let made = if packed {
                let mut e = weezl::encode::Encoder::with_tiff_size_switch(BitOrder::Msb, 8);
                Some(e.encode(strip).map_err(|e| format!("The TIFF can't be written: {e}"))?)
            } else {
                None
            };
            let strip = made.as_deref().unwrap_or(strip);
            out.resize(out.len().next_multiple_of(2), 0);
            places.push(u32::try_from(out.len()).map_err(|_| LARGE)?);
            sizes.push(strip.len() as u32);
            out.extend(strip);
        }
        let mut main = vec![
            Entry::longs(0x100, &[w]),
            Entry::longs(0x101, &[h]),
            Entry::shorts(0x102, &vec![if deep { 16 } else { 8 }; samples]),
            Entry::shorts(0x103, &[if packed { 5 } else { 1 }]),
            Entry::shorts(0x106, &[if gray { 1 } else { 2 }]),
            Entry::longs(0x111, &places),
            Entry::shorts(0x112, &[1]),
            Entry::shorts(0x115, &[samples as u16]),
            Entry::longs(0x116, &[rows as u32]),
            Entry::longs(0x117, &sizes),
            Entry::shorts(0x11c, &[1]),
        ];
        if packed {
            main.push(Entry::shorts(0x13d, &[2]));
        }
        if i.clear {
            main.push(Entry::shorts(0x152, &[2]));
        }
        main.extend(i.space.0.as_ref().map(|icc| Entry::raw(0x8773, icc.clone())));
        let mut lists = facts::Lists { main: Vec::new(), camera: Vec::new(), place: Vec::new() };
        if n == 0 {
            lists = facts.exif.as_deref().and_then(facts::lists).unwrap_or(lists);
            lists.main.retain(|e| !matches!(e.tag, 0x11a | 0x11b | 0x128));
            main.append(&mut lists.main);
            main.extend(facts.xmp.as_ref().map(|x| Entry { tag: 700, kind: 1, count: x.len() as u32, bytes: x.clone() }));
            main.extend(facts.iptc.as_ref().map(|x| Entry::raw(0x83bb, x.clone())));
        }
        let [x, y] = facts.dpi.unwrap_or([72.0; 2]);
        main.extend([Entry::part(0x11a, x), Entry::part(0x11b, y), Entry::shorts(0x128, &[2])]);
        let count = main.len() + usize::from(!lists.camera.is_empty()) + usize::from(!lists.place.is_empty());
        let at = facts::append(&mut out, &main, &lists.camera, &lists.place);
        let place = u32::try_from(at).ok().filter(|_| u32::try_from(out.len()).is_ok()).ok_or(LARGE)?;
        out[link..link + 4].copy_from_slice(&place.to_le_bytes());
        link = at + 2 + count * 12;
    }
    Ok(out)
}

/// The colours of a GIF, at most 256, and which of them each pixel has.
struct Palette {
    colours: Vec<[u8; 3]>,
    /// The number of the one that can be seen through.
    clear: Option<u8>,
    picks: Vec<u8>,
}

impl Palette {
    fn new(p: &Raster<u8>) -> Palette {
        let clear = p.px.iter().any(|p| p[3] < 128);
        let most = 256 - usize::from(clear);
        let mut out = Palette::exact(p, most).unwrap_or_else(|| Palette::nearest(p, most));
        if clear {
            let n = out.colours.len() as u8;
            out.clear = Some(n);
            out.colours.push([0; 3]);
            out.picks.iter_mut().zip(&p.px).filter(|(_, p)| p[3] < 128).for_each(|(pick, _)| *pick = n);
        }
        out
    }

    /// When there are no more colours than there is room for, none of them changes.
    fn exact(p: &Raster<u8>, most: usize) -> Option<Palette> {
        let mut known: HashMap<[u8; 3], usize> = HashMap::new();
        let (mut colours, mut picks) = (Vec::new(), Vec::with_capacity(p.px.len()));
        for p in &p.px {
            let c = [p[0], p[1], p[2]];
            if p[3] < 128 {
                picks.push(0);
                continue;
            }
            let n = *known.entry(c).or_insert(colours.len());
            if n == colours.len() {
                if colours.len() == most {
                    return None;
                }
                colours.push(c);
            }
            picks.push(n as u8);
        }
        Some(Palette { colours, clear: None, picks })
    }

    /// Divides the colours into groups that hold as many pixels, and spreads what is off to the pixels beside.
    fn nearest(p: &Raster<u8>, most: usize) -> Palette {
        // Colours that differ in little count as one: five bits for each part.
        let place = |c: [u8; 3]| usize::from(c[0] >> 3) << 10 | usize::from(c[1] >> 3) << 5 | usize::from(c[2] >> 3);
        let mut sums = vec![[0u64; 4]; 1 << 15];
        for p in p.px.iter().filter(|p| p[3] >= 128) {
            let s = &mut sums[place([p[0], p[1], p[2]])];
            (0..3).for_each(|k| s[k] += u64::from(p[k]));
            s[3] += 1;
        }
        let bins: Vec<([u8; 3], u64)> =
            sums.iter().filter(|s| s[3] > 0).map(|s| ([0, 1, 2].map(|k| ((s[k] + s[3] / 2) / s[3]) as u8), s[3])).collect();
        let width = |b: &[([u8; 3], u64)]| {
            let each = [0, 1, 2].map(|k| {
                let all = b.iter().map(|c| c.0[k]);
                all.clone().max().unwrap_or(0) - all.min().unwrap_or(0)
            });
            (0..3).map(|k| (each[k], k)).max().unwrap_or((0, 0))
        };
        let mut groups = vec![bins];
        while groups.len() < most {
            let weight = |g: &Vec<([u8; 3], u64)>| u64::from(width(g).0) * g.iter().map(|c| c.1).sum::<u64>();
            let Some(at) = (0..groups.len()).filter(|i| groups[*i].len() > 1).max_by_key(|i| weight(&groups[*i])) else { break };
            let mut g = groups.swap_remove(at);
            let k = width(&g).1;
            g.sort_by_key(|c| c.0[k]);
            let half = g.iter().map(|c| c.1).sum::<u64>() / 2;
            let mut seen = 0;
            let cut = g.iter().position(|c| {
                seen += c.1;
                seen > half
            });
            let rest = g.split_off(cut.unwrap_or(1).clamp(1, g.len() - 1));
            groups.extend([g, rest]);
        }
        let mean = |g: &Vec<([u8; 3], u64)>| {
            let all = g.iter().map(|c| c.1).sum::<u64>().max(1);
            [0, 1, 2].map(|k| ((g.iter().map(|c| u64::from(c.0[k]) * c.1).sum::<u64>() + all / 2) / all) as u8)
        };
        let colours: Vec<[u8; 3]> = groups.iter().map(mean).collect();
        let far = |a: [u8; 3], b: &[u8; 3]| (0..3).map(|k| u32::from(a[k].abs_diff(b[k])).pow(2)).sum::<u32>();
        let mut found = vec![None::<u8>; 1 << 15];
        let mut picks = Vec::with_capacity(p.px.len());
        let (mut now, mut below) = (vec![[0i32; 3]; p.w + 3], vec![[0i32; 3]; p.w + 3]);
        for row in p.px.chunks(p.w) {
            for (x, p) in row.iter().enumerate() {
                if p[3] < 128 {
                    picks.push(0);
                    continue;
                }
                let want = [0, 1, 2].map(|k| i32::from(p[k]) + now[x + 1][k] / 16);
                let c = want.map(|v| v.clamp(0, 255) as u8);
                let n = *found[place(c)].get_or_insert_with(|| (0..colours.len()).min_by_key(|i| far(c, &colours[*i])).unwrap_or(0) as u8);
                picks.push(n);
                for k in 0..3 {
                    let off = i32::from(c[k]) - i32::from(colours[usize::from(n)][k]);
                    now[x + 2][k] += off * 7;
                    below[x][k] += off * 3;
                    below[x + 1][k] += off * 5;
                    below[x + 2][k] += off;
                }
            }
            std::mem::swap(&mut now, &mut below);
            below.fill([0; 3]);
        }
        Palette { colours, clear: None, picks }
    }
}

pub fn gif(all: &[Image]) -> Done {
    const NAME: &str = "The GIF can't be written";
    let (w, h) = all.first().ok_or("There is no picture")?.px.size();
    let (Ok(w), Ok(h)) = (u16::try_from(w), u16::try_from(h)) else { return Err("A GIF can't be larger than 65535 pixels".into()) };
    let size = [w.to_le_bytes(), h.to_le_bytes()].concat();
    let mut out = [b"GIF89a".as_slice(), &size, &[0x70, 0, 0]].concat();
    if all.len() > 1 {
        // Again and again.
        out.extend(b"\x21\xff\x0bNETSCAPE2.0\x03\x01\0\0\0");
    }
    for i in all {
        let mut p = Palette::new(i.eight()?);
        let bits = usize::BITS - (p.colours.len().max(2) - 1).leading_zeros();
        p.colours.resize(1 << bits, [0; 3]);
        let stays = ((i.stays * 100.0).round() as u16).to_le_bytes();
        // What can be seen through needs the picture before to go first.
        let gone = if all.len() > 1 && p.clear.is_some() { 2 << 2 } else { 1 << 2 };
        out.extend([0x21, 0xf9, 4, gone | u8::from(p.clear.is_some()), stays[0], stays[1], p.clear.unwrap_or(0), 0]);
        out.extend([0x2c, 0, 0, 0, 0]);
        out.extend(&size);
        out.push(0x80 | (bits as u8 - 1));
        out.extend(p.colours.as_flattened());
        let least = bits.max(2) as u8;
        out.push(least);
        let packed = weezl::encode::Encoder::new(BitOrder::Lsb, least).encode(&p.picks).map_err(|e| format!("{NAME}: {e}"))?;
        for part in packed.chunks(255) {
            out.push(part.len() as u8);
            out.extend(part);
        }
        out.push(0);
    }
    out.push(b';');
    Ok(out)
}

/// A picture as BMP files and icons hold it: from the bottom up, and blue first.
fn dib(i: &Image, high: u32, dpi: [f64; 2]) -> Done {
    let p = i.eight()?;
    let bits: u16 = if i.clear { 32 } else { 24 };
    let row = (p.w * usize::from(bits)).div_ceil(32) * 4;
    let head: u32 = if i.clear && high == p.h as u32 { 108 } else { 40 };
    let mut out = Vec::new();
    [head, p.w as u32, high].iter().for_each(|v| out.extend(v.to_le_bytes()));
    out.extend(1u16.to_le_bytes());
    out.extend(bits.to_le_bytes());
    let size = u32::try_from(row * p.h).map_err(|_| "This picture is too large for a BMP file")?;
    let each = dpi.map(|v| (v / 0.0254).round() as u32);
    [if head == 108 { 3 } else { 0 }, size, each[0], each[1], 0, 0].iter().for_each(|v| out.extend(v.to_le_bytes()));
    if head == 108 {
        [0xff_0000u32, 0xff00, 0xff, 0xff00_0000].iter().for_each(|v| out.extend(v.to_le_bytes()));
        out.extend(b"BGRs");
        out.resize(108, 0);
    }
    for line in p.px.chunks(p.w).rev() {
        let at = out.len();
        line.iter().for_each(|p| out.extend(&[p[2], p[1], p[0], p[3]][..usize::from(bits) / 8]));
        out.resize(at + row, 0);
    }
    Ok(out)
}

pub fn bmp(i: &Image, facts: &Facts) -> Done {
    let (_, h) = i.px.size();
    let body = dib(i, h, facts.dpi.unwrap_or([72.0; 2]))?;
    let head = 14 + if i.clear { 108 } else { 40 };
    let size = u32::try_from(14 + body.len()).map_err(|_| "This picture is too large for a BMP file")?;
    Ok([b"BM".as_slice(), &size.to_le_bytes(), &[0; 4], &(head as u32).to_le_bytes(), &body].concat())
}

pub fn tga(i: &Image) -> Done {
    let p = i.eight()?;
    let (Ok(w), Ok(h)) = (u16::try_from(p.w), u16::try_from(p.h)) else { return Err("A TGA can't be larger than 65535 pixels".into()) };
    let parts = if i.clear { 4 } else { 3 };
    let mut out = vec![0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    out.extend([w.to_le_bytes(), h.to_le_bytes()].as_flattened());
    // From the top down, and how many bits alpha has.
    out.extend([parts as u8 * 8, 0x20 | if i.clear { 8 } else { 0 }]);
    p.px.iter().for_each(|p| out.extend(&[p[2], p[1], p[0], p[3]][..parts]));
    out.extend([0; 8]);
    out.extend(b"TRUEVISION-XFILE.\0");
    Ok(out)
}

/// In the middle of a square, as icons are.
fn square(i: &Image, side: u32) -> Result<Image, String> {
    let (w, h) = i.px.size();
    let scale = f64::from(side) / f64::from(w.max(h));
    let [w, h] = [w, h].map(|v| (f64::from(v) * scale).round().max(1.0) as u32);
    let small = i.px.clone().sized(w, h)?;
    let Pixels::Eight(small) = small else { return Err("An icon takes only eight bits".into()) };
    let side = side as usize;
    let mut all = Raster { w: side, h: side, px: vec![[0u8; 4]; side * side] };
    let at = [(side - small.w) / 2, (side - small.h) / 2];
    for (y, line) in small.px.chunks(small.w).enumerate() {
        all.px[(at[1] + y) * side + at[0]..][..small.w].copy_from_slice(line);
    }
    Ok(Image { clear: true, ..Image::new(Pixels::Eight(all)) })
}

/// The sizes of an icon that a picture is large enough for. One there has to be.
fn sizes<T: Copy>(i: &Image, all: &[(u32, T)]) -> Vec<(u32, T)> {
    let (w, h) = i.px.size();
    all.iter().enumerate().filter(|(n, s)| *n == 0 || s.0 <= w.max(h)).map(|(_, s)| *s).collect()
}

pub fn ico(i: &Image) -> Done {
    let mut all = Vec::new();
    for (side, ()) in sizes(i, &[16, 32, 48, 64, 128, 256].map(|s| (s, ()))) {
        let one = square(i, side)?;
        // Only the largest is packed, as old programs read no other way.
        let body = if side == 256 {
            png(&[one], &Facts::default(), &Vec::new())?
        } else {
            let mask = vec![0u8; side.div_ceil(32) as usize * 4 * side as usize];
            [dib(&one, side * 2, [0.0; 2])?, mask].concat()
        };
        all.push((side, body));
    }
    let mut out = [0, 0, 1, 0, all.len() as u8, 0].to_vec();
    let mut at = 6 + all.len() * 16;
    for (side, body) in &all {
        let side = if *side == 256 { 0 } else { *side as u8 };
        out.extend([side, side, 0, 0, 1, 0, 32, 0]);
        out.extend((body.len() as u32).to_le_bytes());
        out.extend((at as u32).to_le_bytes());
        at += body.len();
    }
    out.extend(all.into_iter().flat_map(|a| a.1));
    Ok(out)
}

pub fn icns(i: &Image) -> Done {
    const NAMES: [(u32, &[u8; 4]); 6] = [(16, b"icp4"), (32, b"icp5"), (128, b"ic07"), (256, b"ic08"), (512, b"ic09"), (1024, b"ic10")];
    let mut body = Vec::new();
    for (side, name) in sizes(i, &NAMES) {
        let one = png(&[square(i, side)?], &Facts::default(), &Vec::new())?;
        body.extend(name);
        body.extend((one.len() as u32 + 8).to_be_bytes());
        body.extend(one);
    }
    Ok([b"icns".as_slice(), &(body.len() as u32 + 8).to_be_bytes(), &body].concat())
}

/// A Photoshop file. A picture that can be seen through is a layer, and any other one the background.
pub fn psd(i: &Image, facts: &Facts) -> Done {
    let (w, h) = i.px.size();
    if w.max(h) > 30_000 {
        return Err("A Photoshop file can't be larger than 30000 pixels".into());
    }
    let deep = matches!(i.px, Pixels::Sixteen(_));
    let long = |v: usize| (v as u32).to_be_bytes();
    let mut resources = Vec::new();
    let mut keep = |id: u16, body: &[u8]| {
        resources.extend([b"8BIM".as_slice(), &id.to_be_bytes(), &[0, 0], &long(body.len()), body, &[0][..body.len() % 2]].concat());
    };
    let dpi = facts.dpi.unwrap_or([72.0; 2]).map(|v| ((v * 65536.0).round() as u32).to_be_bytes());
    keep(1005, &[&dpi[0][..], &[0, 1, 0, 1], &dpi[1], &[0, 1, 0, 1]].concat());
    for (id, body) in [(1039, &i.space.0), (1058, &facts.exif), (1060, &facts.xmp), (0x404, &facts.iptc)] {
        body.iter().for_each(|b| keep(id, b));
    }
    let plane = |k: usize| i.flat(&[k], true);
    let size = w as usize * h as usize * if deep { 2 } else { 1 };
    let mut layers = Vec::new();
    if i.clear {
        let mut one = (-1i16).to_be_bytes().to_vec();
        [0, 0, h as usize, w as usize].iter().for_each(|v| one.extend(long(*v)));
        one.extend(4u16.to_be_bytes());
        for channel in [-1i16, 0, 1, 2] {
            one.extend(channel.to_be_bytes());
            one.extend(long(size + 2));
        }
        // It has no mask, and is named.
        one.extend([b"8BIMnorm".as_slice(), &[255, 0, 0, 0], &long(16), &long(0), &long(0), b"\x07Picture"].concat());
        for k in [3, 0, 1, 2] {
            one.extend([0, 0]);
            one.extend(plane(k));
        }
        one.resize(one.len().next_multiple_of(4), 0);
        layers = [&long(one.len())[..], &one, &long(0)].concat();
    }
    let mut out = [b"8BPS\0\x01\0\0\0\0\0\0\0".as_slice(), &[if i.clear { 4 } else { 3 }], &long(h as usize), &long(w as usize)].concat();
    out.extend([0, if deep { 16 } else { 8 }, 0, 3, 0, 0, 0, 0]);
    out.extend(long(resources.len()));
    out.extend(resources);
    out.extend(long(layers.len()));
    out.extend(layers);
    out.extend([0, 0]);
    let whole = if i.clear { Image { px: i.px.clone().on_white(), ..i.clone() } } else { i.clone() };
    (0..3).for_each(|k| out.extend(whole.flat(&[k], true)));
    if i.clear {
        out.extend(plane(3));
    }
    Ok(out)
}

/// Light in numbers with a point. Colours beyond sRGB go in the wider ones of Rec. 2020, which the file says.
pub fn exr(i: &Image) -> Done {
    let (w, h) = i.px.size();
    let wide = i.space.0.is_some();
    let number = |primaries, curve| CicpProfile {
        color_primaries: primaries,
        transfer_characteristics: curve,
        matrix_coefficients: MatrixCoefficients::Identity,
        full_range: true,
    };
    let primaries = if wide { CicpColorPrimaries::Bt2020 } else { CicpColorPrimaries::Bt709 };
    let light = ColorProfile::new_from_cicp(number(primaries, TransferCharacteristics::Linear));
    let from = i.space.0.as_ref().and_then(|icc| ColorProfile::new_from_slice(icc).ok()).unwrap_or_else(ColorProfile::new_srgb);
    let t = from
        .create_transform_f32(Layout::Rgba, &light, Layout::Rgba, TransformOptions::default())
        .map_err(|e| format!("The colours can't be changed: {e}"))?;
    let points: Vec<f32> = match &i.px {
        Pixels::Eight(p) => p.px.as_flattened().iter().map(|v| f32::from(*v) / 255.0).collect(),
        Pixels::Sixteen(p) => p.px.as_flattened().iter().map(|v| f32::from(*v) / 65535.0).collect(),
    };
    let mut lit = vec![0f32; points.len()];
    t.transform(&points, &mut lit).map_err(|e| format!("The colours can't be changed: {e}"))?;
    let mut out = vec![0x76, 0x2f, 0x31, 0x01, 2, 0, 0, 0];
    let mut say = |name: &str, kind: &str, body: &[u8]| {
        out.extend([name.as_bytes(), &[0], kind.as_bytes(), &[0], &(body.len() as i32).to_le_bytes(), body].concat());
    };
    // The names of the channels in the order of the alphabet.
    let names: &[(&[u8], usize)] = if i.clear { &[(b"A", 3), (b"B", 2), (b"G", 1), (b"R", 0)] } else { &[(b"B", 2), (b"G", 1), (b"R", 0)] };
    let channels: Vec<u8> = names.iter().flat_map(|n| [n.0, &[0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0]].concat()).chain([0]).collect();
    let window: Vec<u8> = [0, 0, w - 1, h - 1].iter().flat_map(|v| v.to_le_bytes()).collect();
    let whites = [0.3127f32, 0.3290];
    let corners = if wide { [0.708f32, 0.292, 0.170, 0.797, 0.131, 0.046] } else { [0.64, 0.33, 0.30, 0.60, 0.15, 0.06] };
    say("channels", "chlist", &channels);
    say("chromaticities", "chromaticities", &corners.iter().chain(&whites).flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
    say("compression", "compression", &[0]);
    say("dataWindow", "box2i", &window);
    say("displayWindow", "box2i", &window);
    say("lineOrder", "lineOrder", &[0]);
    say("pixelAspectRatio", "float", &1f32.to_le_bytes());
    say("screenWindowCenter", "v2f", &[0; 8]);
    say("screenWindowWidth", "float", &1f32.to_le_bytes());
    out.push(0);
    let line = w as usize * names.len() * 2;
    let first = out.len() + h as usize * 8;
    (0..h as usize).for_each(|y| out.extend(((first + y * (line + 8)) as u64).to_le_bytes()));
    for (y, row) in lit.as_chunks::<4>().0.chunks(w as usize).enumerate() {
        out.extend((y as i32).to_le_bytes());
        out.extend((line as i32).to_le_bytes());
        for (_, k) in names {
            // Alpha is already in the light.
            row.iter().for_each(|p| out.extend(half(if *k == 3 { p[3] } else { p[*k] * p[3] }).to_le_bytes()));
        }
    }
    Ok(out)
}

/// A number with a point in two bytes, for values from 0 to 2.
pub fn half(v: f32) -> u16 {
    let v = v.clamp(0.0, 2.0);
    if v < 6.103_515_6e-5 {
        return (v * 16_777_216.0).round() as u16;
    }
    let bits = v.to_bits();
    let short = (bits >> 13) - (112 << 10);
    (short + (bits >> 12 & 1)) as u16
}

/// How the colours of a JPEG file are stored: how many pixels across and down share one.
pub fn sampling(b: &[u8]) -> Option<(u8, u8)> {
    let frame = decode::segments(b).into_iter().find(|(m, _)| matches!(m, 0xc0..=0xc2))?.1;
    let part = |i: usize| frame.get(7 + i * 3).map(|v| (v >> 4, v & 15));
    let (first, second) = (part(0)?, part(1)?);
    (second == (1, 1)).then_some(first)
}

/// What stays of a JPEG file apart from the facts: Photoshop's part and the notes of other programs.
pub fn jpeg_kept(b: &[u8]) -> Vec<(u8, &[u8])> {
    decode::segments(b).into_iter().filter(|(m, s)| *m == 0xed && s.starts_with(b"Photoshop 3.0\0")).map(|(m, s)| (m - 0xe0, s)).collect()
}

/// What stays of a PNG file apart from the facts. The colours stay when the pixels still have them.
pub fn png_kept(b: &[u8], colours: bool) -> Chunks<'_> {
    let stays = |name: &[u8], body: &[u8]| match name {
        b"iCCP" | b"sRGB" | b"gAMA" | b"cHRM" | b"cICP" => colours,
        b"pHYs" | b"tEXt" | b"zTXt" => true,
        b"iTXt" => !body.starts_with(b"XML:com.adobe.xmp\0"),
        _ => false,
    };
    png_chunks(b).into_iter().filter(|(name, body)| stays(name, body)).collect()
}
