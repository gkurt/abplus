//! The pixels of a picture file: what an editor does to them, and how they are written back. Pixels that nothing was done
//! to keep their exact values, as long as the type of the file has no loss of its own.

use std::collections::VecDeque;
use std::ffi::{CStr, c_void};

use crate::convert::webp;
use crate::system::{IS_MACOS, NAME};

/// A side of the largest picture that WebKit can hold, and how many pixels the editor takes.
pub const MOST_SIDE: u32 = 16_384;
pub const MOST_PIXELS: u64 = 64_000_000;
/// Little of a JPEG or HEIC is lost at this, and it is not much larger than what cameras write.
const QUALITY: f64 = 0.92;
const WEBP: i32 = 3;

/// What `picture.m` finds before the pixels of a file.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct About {
    pub kind: i32,
    pub width: u32,
    pub height: u32,
    /// How the picture has to be turned to be upright, as EXIF counts it.
    pub way: i32,
    pub many: bool,
    pub odd: bool,
    pub clear: bool,
    pub more: bool,
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn picture_look(bytes: *const u8, length: usize, out: *mut About) -> bool;
    fn picture_read(bytes: *const u8, length: usize, width: *mut u32, height: *mut u32, deep: *mut bool, space: *mut *mut c_void) -> *mut c_void;
    fn space_free(space: *mut c_void);
    fn picture_match(pixels: *const u8, w: u32, h: u32, space: *mut c_void, deep: bool, out: *mut c_void) -> bool;
    #[allow(clippy::too_many_arguments)]
    fn picture_put(
        bytes: *const u8,
        length: usize,
        pixels: *const c_void,
        w: u32,
        h: u32,
        deep: bool,
        clear: bool,
        space: *mut c_void,
        quality: f64,
        size: *mut usize,
    ) -> *mut u8;
    fn picture_turned(bytes: *const u8, length: usize, way: i32, size: *mut usize) -> *mut u8;
}

#[cfg(not(target_os = "macos"))]
use crate::picture::native::*;

unsafe extern "C" {
    fn free(what: *mut c_void);
}

impl About {
    pub fn read(bytes: &[u8]) -> Option<About> {
        let mut out = About { kind: -1, width: 0, height: 0, way: 1, many: false, odd: false, clear: false, more: false };
        // SAFETY: here and below, picture.m keeps nothing of the bytes after a call.
        unsafe { picture_look(bytes.as_ptr(), bytes.len(), &mut out) }.then_some(out)
    }

    /// The size of the picture when it is upright.
    pub fn size(&self) -> (u32, u32) {
        if self.way > 4 { (self.height, self.width) } else { (self.width, self.height) }
    }

    pub fn mime(&self) -> &'static CStr {
        [c"image/png", c"image/jpeg", c"image/tiff", c"image/webp", c"image/heic", c"image/gif", c"image/bmp"]
            .get(self.kind as usize)
            .copied()
            .unwrap_or(c"application/octet-stream")
    }

    /// Why the picture can't be edited.
    pub fn refusal(&self) -> Option<String> {
        const INSTEAD: &str = "Convert it to PNG to edit a copy.";
        if self.many {
            return Some(format!("This file has more than one picture, and saving would keep only the first. {INSTEAD}"));
        }
        if self.kind < 0 {
            return Some(format!("AB+ can't write this type of picture. {INSTEAD}"));
        }
        if self.odd {
            return Some(format!("The colours of this picture would change when it is saved. {INSTEAD}"));
        }
        let pixels = u64::from(self.width) * u64::from(self.height);
        if self.width.max(self.height) > MOST_SIDE || pixels > MOST_PIXELS {
            return Some(format!(
                "This picture has {} × {} pixels. The editor takes up to {} million, with sides of up to {MOST_SIDE}.",
                self.width,
                self.height,
                MOST_PIXELS / 1_000_000
            ));
        }
        None
    }

    /// What saving loses that the picture on screen doesn't show.
    pub fn loss(&self) -> Option<&'static str> {
        match self.kind {
            // The other systems have no way to turn a HEIC picture but to write it again.
            4 if self.more && !IS_MACOS => Some("Saving leaves out the HDR and depth data of this photo."),
            _ if self.more => Some("Saving leaves out the HDR and depth data of this photo. Rotating and flipping alone keep them."),
            5 => Some("A GIF has up to 256 colours, so saving can change some of them a little."),
            _ => None,
        }
    }
}

/// One thing that was done, in the order it was. Sizes and places are in pixels of the picture at that point.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Crop([u32; 4]),
    /// Clockwise, in quarters.
    Turn(u8),
    /// Left to right, or top to bottom.
    Flip {
        across: bool,
    },
    Size([u32; 2]),
    /// A part of what was drawn: red, green, blue and alpha in sRGB, not multiplied.
    Ink([u32; 4], Vec<u8>),
}

/// The steps that make a picture upright.
pub fn upright(way: i32) -> &'static [Step] {
    const FLIP: Step = Step::Flip { across: true };
    match way {
        2 => &[FLIP],
        3 => &[Step::Turn(2)],
        4 => &[Step::Flip { across: false }],
        5 => &[FLIP, Step::Turn(3)],
        6 => &[Step::Turn(1)],
        7 => &[FLIP, Step::Turn(1)],
        8 => &[Step::Turn(3)],
        _ => &[],
    }
}

pub trait Channel: Copy + Default + PartialEq + Send + Sync {
    const MOST: f32;
    const DEEP: bool;
    fn get(self) -> f32;
    fn of(v: f32) -> Self;
}

impl Channel for u8 {
    const MOST: f32 = 255.0;
    const DEEP: bool = false;
    fn get(self) -> f32 {
        f32::from(self)
    }
    fn of(v: f32) -> u8 {
        v.round() as u8
    }
}

impl Channel for u16 {
    const MOST: f32 = 65535.0;
    const DEEP: bool = true;
    fn get(self) -> f32 {
        f32::from(self)
    }
    fn of(v: f32) -> u16 {
        v.round() as u16
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Raster<T> {
    pub w: usize,
    pub h: usize,
    pub px: Vec<[T; 4]>,
}

impl<T: Channel> Raster<T> {
    /// Another arrangement of the same pixels: `from` says where each one comes from.
    fn moved(&self, w: usize, h: usize, from: impl Fn(usize, usize) -> (usize, usize)) -> Raster<T> {
        let mut px = Vec::with_capacity(w * h);
        for y in 0..h {
            px.extend((0..w).map(|x| {
                let (x, y) = from(x, y);
                self.px[y * self.w + x]
            }));
        }
        Raster { w, h, px }
    }

    /// Does everything but ink, which needs the colours of the file.
    pub fn step(self, step: &Step) -> Result<Raster<T>, String> {
        let (w, h) = (self.w, self.h);
        Ok(match *step {
            Step::Crop([x, y, cw, ch]) => {
                let [x, y, cw, ch] = [x, y, cw, ch].map(|v| v as usize);
                if cw == 0 || ch == 0 || x + cw > w || y + ch > h {
                    return Err("The part to keep is not in the picture".into());
                }
                self.moved(cw, ch, |a, b| (x + a, y + b))
            }
            Step::Turn(1) => self.moved(h, w, |x, y| (y, h - 1 - x)),
            Step::Turn(2) => self.moved(w, h, |x, y| (w - 1 - x, h - 1 - y)),
            Step::Turn(3) => self.moved(h, w, |x, y| (w - 1 - y, x)),
            Step::Flip { across: true } => self.moved(w, h, |x, y| (w - 1 - x, y)),
            Step::Flip { across: false } => self.moved(w, h, |x, y| (x, h - 1 - y)),
            Step::Size([to_w, to_h]) => {
                if to_w == 0 || to_h == 0 || to_w.max(to_h) > MOST_SIDE || u64::from(to_w) * u64::from(to_h) > MOST_PIXELS {
                    return Err("The new size is too large".into());
                }
                self.sized(to_w as usize, to_h as usize)
            }
            Step::Turn(_) | Step::Ink(..) => self,
        })
    }

    /// Draws `ink`, which has the colours of this picture, at a place that is inside it.
    pub fn draw(&mut self, at: [usize; 2], ink: &Raster<T>) {
        for y in 0..ink.h {
            let row = (at[1] + y) * self.w + at[0];
            for (under, over) in self.px[row..row + ink.w].iter_mut().zip(&ink.px[y * ink.w..]) {
                let a = over[3].get() / T::MOST;
                if a <= 0.0 {
                    continue;
                }
                if a >= 1.0 {
                    *under = *over;
                    continue;
                }
                let below = under[3].get() / T::MOST * (1.0 - a);
                let all = a + below;
                for k in 0..3 {
                    under[k] = T::of((over[k].get() * a + under[k].get() * below) / all);
                }
                under[3] = T::of(all * T::MOST);
            }
        }
    }

    /// Resized with a Lanczos filter, one direction after the other.
    fn sized(self, w: usize, h: usize) -> Raster<T> {
        if (w, h) == (self.w, self.h) {
            return self;
        }
        let across = Weights::new(self.w, w);
        let down = Weights::new(self.h, h);
        let clear = |p: &[T; 4]| {
            let a = p[3].get() / T::MOST;
            [p[0].get() * a, p[1].get() * a, p[2].get() * a, p[3].get()]
        };
        // Only the rows that the next one is made of, with their new width.
        let mut rows: VecDeque<Vec<[f32; 4]>> = VecDeque::new();
        let mut first = 0;
        let narrow = |i: usize| {
            let row: Vec<[f32; 4]> = self.px[i * self.w..][..self.w].iter().map(clear).collect();
            let mut out = vec![[0.0f32; 4]; w];
            for (x, sum) in out.iter_mut().enumerate() {
                across.of(x).for_each(|(j, share)| add(sum, &row[j], share));
            }
            out
        };
        let mut px = Vec::with_capacity(w * h);
        let mut line = vec![[0.0f32; 4]; w];
        for y in 0..h {
            line.fill([0.0; 4]);
            for (i, share) in down.of(y) {
                while first < i && !rows.is_empty() && first < down.from[y].0 {
                    rows.pop_front();
                    first += 1;
                }
                if rows.is_empty() {
                    first = i;
                }
                while first + rows.len() <= i {
                    rows.push_back(narrow(first + rows.len()));
                }
                for (sum, p) in line.iter_mut().zip(&rows[i - first]) {
                    add(sum, p, share);
                }
            }
            px.extend(line.iter().map(|p| {
                let a = p[3].clamp(0.0, T::MOST);
                let colour = |v: f32| T::of(if a > 0.0 { (v * T::MOST / a).clamp(0.0, T::MOST) } else { 0.0 });
                [colour(p[0]), colour(p[1]), colour(p[2]), T::of(a)]
            }));
        }
        Raster { w, h, px }
    }
}

fn add(sum: &mut [f32; 4], p: &[f32; 4], share: f32) {
    for k in 0..4 {
        sum[k] += p[k] * share;
    }
}

/// How much of each old pixel goes into a new one.
struct Weights {
    /// The first old pixel for each new one, and where its shares start.
    from: Vec<(usize, usize)>,
    shares: Vec<f32>,
}

impl Weights {
    fn new(old: usize, new: usize) -> Weights {
        let scale = old as f64 / new as f64;
        let wide = scale.max(1.0);
        let lanczos = |x: f64| {
            let x = x * std::f64::consts::PI;
            if x.abs() < 1e-9 { 1.0 } else { 3.0 * x.sin() * (x / 3.0).sin() / (x * x) }
        };
        let (mut from, mut shares) = (Vec::with_capacity(new + 1), Vec::new());
        for i in 0..new {
            let middle = (i as f64 + 0.5) * scale - 0.5;
            let first = (middle - 3.0 * wide).ceil().max(0.0) as usize;
            let last = ((middle + 3.0 * wide).floor() as usize).min(old - 1);
            let start = shares.len();
            shares.extend((first..=last).map(|j| {
                let x = (j as f64 - middle) / wide;
                if x.abs() < 3.0 { lanczos(x) as f32 } else { 0.0 }
            }));
            let sum: f32 = shares[start..].iter().sum();
            shares[start..].iter_mut().for_each(|s| *s /= sum);
            from.push((first, start));
        }
        from.push((0, shares.len()));
        Weights { from, shares }
    }

    fn of(&self, i: usize) -> impl Iterator<Item = (usize, f32)> {
        let (first, start) = self.from[i];
        self.shares[start..self.from[i + 1].1].iter().enumerate().map(move |(k, s)| (first + k, *s))
    }
}

/// The colours of a file, which are a `CGColorSpace`.
struct Space(*mut c_void);

impl Drop for Space {
    fn drop(&mut self) {
        // SAFETY: picture.m has given it to us.
        unsafe { space_free(self.0) };
    }
}

/// The pixels of a file as they are stored, with 8 or 16 bits for each value.
#[derive(Clone, Debug)]
pub enum Pixels {
    Eight(Raster<u8>),
    Sixteen(Raster<u16>),
}

fn read(bytes: &[u8]) -> Result<(Pixels, Space), String> {
    let (mut w, mut h, mut deep, mut space) = (0, 0, false, std::ptr::null_mut());
    // SAFETY: picture.m makes `w * h` pixels, and both they and the colours are ours to free.
    unsafe {
        let raw = picture_read(bytes.as_ptr(), bytes.len(), &mut w, &mut h, &mut deep, &mut space);
        let space = Space(space);
        if raw.is_null() {
            return Err(format!("{NAME} can't read this picture"));
        }
        let (w, h) = (w as usize, h as usize);
        let out = if deep {
            Pixels::Sixteen(Raster { w, h, px: std::slice::from_raw_parts(raw.cast(), w * h).to_vec() })
        } else {
            Pixels::Eight(Raster { w, h, px: std::slice::from_raw_parts(raw.cast(), w * h).to_vec() })
        };
        free(raw);
        Ok((out, space))
    }
}

/// `file` after all of `steps`, in the same format.
pub fn edited(file: &[u8], steps: &[Step]) -> Result<Vec<u8>, String> {
    let about = About::read(file).ok_or_else(|| format!("{NAME} can't read this picture"))?;
    if let Some(why) = about.refusal() {
        return Err(why);
    }
    if matches!(about.kind, 1 | 4)
        && let Some(way) = way_after(about.way, steps)
        && let Some(out) = turned(file, way)
    {
        return Ok(out);
    }
    let (pixels, space) = read(file)?;
    match pixels {
        Pixels::Eight(p) => written(file, &about, all_done(p, &about, steps, &space)?, &space),
        Pixels::Sixteen(p) => written(file, &about, all_done(p, &about, steps, &space)?, &space),
    }
}

fn all_done<T: Channel>(mut p: Raster<T>, about: &About, steps: &[Step], space: &Space) -> Result<Raster<T>, String> {
    for step in upright(about.way).iter().chain(steps) {
        let Step::Ink([x, y, w, h], ink) = step else {
            p = p.step(step)?;
            continue;
        };
        let [x, y, w, h] = [*x, *y, *w, *h].map(|v| v as usize);
        if x + w > p.w || y + h > p.h || ink.len() != w * h * 4 {
            return Err("What was drawn doesn't fit the picture".into());
        }
        let mut own = Raster { w, h, px: vec![[T::default(); 4]; w * h] };
        // SAFETY: both have `w * h` pixels.
        if !unsafe { picture_match(ink.as_ptr(), w as u32, h as u32, space.0, T::DEEP, own.px.as_mut_ptr().cast()) } {
            return Err(format!("{NAME} can't change the colours of what was drawn"));
        }
        p.draw([x, y], &own);
    }
    Ok(p)
}

fn written<T: Channel>(file: &[u8], about: &About, p: Raster<T>, space: &Space) -> Result<Vec<u8>, String> {
    let clear = about.clear && p.px.iter().any(|p| p[3].get() < T::MOST);
    if about.kind == WEBP {
        let rgba: Vec<u8> = p.px.iter().flat_map(|p| p.map(|v| (v.get() * 255.0 / T::MOST).round() as u8)).collect();
        return with_facts(file, webp::write(p.w as u32, p.h as u32, &rgba)?, p.w as u32, p.h as u32, clear);
    }
    let mut size = 0;
    // SAFETY: there are `w * h` pixels, and the file it makes is ours to free.
    let raw = unsafe {
        let pixels = p.px.as_ptr().cast();
        picture_put(file.as_ptr(), file.len(), pixels, p.w as u32, p.h as u32, T::DEEP, clear, space.0, QUALITY, &mut size)
    };
    taken(raw, size).ok_or_else(|| format!("{NAME} can't write this picture"))
}

fn taken(raw: *mut u8, size: usize) -> Option<Vec<u8>> {
    if raw.is_null() {
        return None;
    }
    // SAFETY: picture.m says how long it is, and it is ours to free.
    unsafe {
        let out = std::slice::from_raw_parts(raw, size).to_vec();
        free(raw.cast());
        Some(out)
    }
}

/// How a picture has to be turned after `steps` which only turn it, so that its pixels can stay as they are in the file.
fn way_after(way: i32, steps: &[Step]) -> Option<i32> {
    if !steps.iter().all(|s| matches!(s, Step::Turn(_) | Step::Flip { .. })) {
        return None;
    }
    let after = |way: i32, more: &[Step]| {
        let small = Raster { w: 2, h: 3, px: (0..6).map(|i| [i as u8; 4]).collect() };
        upright(way).iter().chain(more).try_fold(small, |p, s| p.step(s)).ok()
    };
    let wanted = after(way, steps)?;
    (1..=8).find(|w| after(*w, &[]).as_ref() == Some(&wanted))
}

fn turned(file: &[u8], way: i32) -> Option<Vec<u8>> {
    let mut size = 0;
    let out = taken(unsafe { picture_turned(file.as_ptr(), file.len(), way, &mut size) }, size)?;
    About::read(&out).is_some_and(|a| a.way == way).then_some(out)
}

/// The chunks of a WebP file: names and where their bytes are.
fn chunks(file: &[u8]) -> Vec<(&[u8], &[u8])> {
    let (mut out, mut at) = (Vec::new(), 12);
    while let Some(head) = file.get(at..at + 8) {
        let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        let Some(body) = file.get(at + 8..(at + 8).saturating_add(size)) else { break };
        out.push((&head[..4], body));
        at += 8 + size + size % 2;
    }
    out
}

/// `new`, a plain WebP file, with the colour profile and the facts about the photo that `old` has.
fn with_facts(old: &[u8], new: Vec<u8>, w: u32, h: u32, clear: bool) -> Result<Vec<u8>, String> {
    let all = chunks(old);
    let find = |name: &[u8]| all.iter().find(|c| c.0 == name).map(|c| c.1);
    let (profile, xmp) = (find(b"ICCP"), find(b"XMP "));
    let exif = find(b"EXIF").map(|e| {
        let mut e = e.to_vec();
        set_upright(&mut e);
        e
    });
    if profile.is_none() && exif.is_none() && xmp.is_none() {
        return Ok(new);
    }
    let pixels = chunks(&new).first().ok_or("The picture could not be written")?.1.to_vec();
    let mut body = b"WEBP".to_vec();
    let mut put = |name: &[u8], bytes: &[u8]| {
        body.extend(name);
        body.extend((bytes.len() as u32).to_le_bytes());
        body.extend(bytes);
        body.resize(body.len() + bytes.len() % 2, 0);
    };
    let flags = u32::from(profile.is_some()) << 5 | u32::from(clear) << 4 | u32::from(exif.is_some()) << 3 | u32::from(xmp.is_some()) << 2;
    let mut head = flags.to_le_bytes().to_vec();
    head.extend(&(w - 1).to_le_bytes()[..3]);
    head.extend(&(h - 1).to_le_bytes()[..3]);
    put(b"VP8X", &head);
    profile.inspect(|p| put(b"ICCP", p));
    put(b"VP8L", &pixels);
    exif.inspect(|e| put(b"EXIF", e));
    xmp.inspect(|x| put(b"XMP ", x));
    let mut out = b"RIFF".to_vec();
    out.extend((body.len() as u32).to_le_bytes());
    out.extend(body);
    Ok(out)
}

/// Notes in EXIF data that the picture is upright.
fn set_upright(exif: &mut [u8]) -> Option<()> {
    let base = if exif.starts_with(b"Exif\0\0") { 6 } else { 0 };
    let e = &mut exif[base..];
    let big = e.starts_with(b"MM");
    let short = |e: &[u8], at: usize| {
        let b: [u8; 2] = e.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if big { u16::from_be_bytes(b) } else { u16::from_le_bytes(b) })
    };
    let b: [u8; 4] = e.get(4..8)?.try_into().ok()?;
    let first = if big { u32::from_be_bytes(b) } else { u32::from_le_bytes(b) } as usize;
    for i in 0..usize::from(short(e, first)?) {
        let at = first.checked_add(2 + i * 12)?;
        if short(e, at)? == 0x112 {
            e.get_mut(at + 8..at + 10)?.copy_from_slice(&if big { 1u16.to_be_bytes() } else { 1u16.to_le_bytes() });
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use std::{env, fs};

    use super::*;
    use crate::convert::{Folder, Options, Work, native};

    const ALL: [&CStr; 6] = [c"public.png", c"public.jpeg", c"public.tiff", c"public.heic", c"com.compuserve.gif", c"com.microsoft.bmp"];

    /// A picture with a different colour in each cell of 16 by 16 pixels, and 64 colours in all.
    fn cells<T: Channel>(w: usize, h: usize, alpha: fn(usize) -> f32) -> Raster<T> {
        let part = |v: usize| T::of((v % 4) as f32 / 3.0 * T::MOST);
        let px = (0..w * h).map(|i| (i % w, i / w)).map(|(x, y)| [part(x / 16), part(y / 16), part(x / 16 + y / 16), T::of(alpha(x) * T::MOST)]);
        Raster { w, h, px: px.collect() }
    }

    fn srgb() -> Space {
        read(&webp::write(1, 1, &[0, 0, 0, 255]).unwrap()).unwrap().1
    }

    /// `p` as a PNG file with 8 or 16 bits.
    fn png<T: Channel>(p: Raster<T>) -> Vec<u8> {
        let start = native::as_png(&webp::write(1, 1, &[0, 0, 0, 0]).unwrap(), false).unwrap();
        let about = About { clear: true, ..About::read(&start).unwrap() };
        written(&start, &about, p, &srgb()).unwrap()
    }

    fn other(png: &[u8], kind: &CStr) -> Vec<u8> {
        let f = Folder::new(&env::temp_dir()).unwrap();
        let out = f.path().join("a");
        native::picture(png, false, kind, &out, &Options::default(), &Work::default()).unwrap();
        fs::read(out).unwrap()
    }

    fn eight(file: &[u8]) -> Raster<u8> {
        match read(file).unwrap().0 {
            Pixels::Eight(p) => p,
            Pixels::Sixteen(_) => panic!("it has 16 bits"),
        }
    }

    fn red(x: u32, y: u32, w: u32, h: u32) -> Step {
        Step::Ink([x, y, w, h], [255, 0, 0, 255].repeat((w * h) as usize))
    }

    #[test]
    fn what_was_not_drawn_on_keeps_its_pixels() {
        let opaque = cells::<u8>(128, 96, |_| 1.0);
        let base = png(opaque.clone());
        assert_eq!(eight(&base), opaque);
        let mut files: Vec<Vec<u8>> = ALL.iter().map(|k| other(&base, k)).collect();
        files.push(webp::write(128, 96, opaque.px.as_flattened()).unwrap());
        // Colours survive under any alpha, even where nothing can be seen.
        files.push(png(cells::<u8>(128, 96, |x| (x % 256) as f32 / 255.0)));
        for (i, file) in files.iter().enumerate() {
            let about = About::read(file).unwrap();
            assert_eq!(about.refusal(), None, "{i}");
            let before = eight(file);
            let after = edited(file, &[red(16, 32, 32, 16)]).unwrap();
            assert_eq!(About::read(&after).unwrap().kind, about.kind);
            let after = eight(&after);
            // JPEG and HEIC lose a little every time.
            let lossy = matches!(about.kind, 1 | 4);
            let mut off = 0;
            for (at, (a, b)) in before.px.iter().zip(&after.px).enumerate() {
                let (x, y) = (at % 128, at / 128);
                let wanted = if (16..48).contains(&x) && (32..48).contains(&y) { &[255, 0, 0, 255] } else { a };
                if lossy {
                    off += wanted.iter().zip(b).map(|(a, b)| usize::from(a.abs_diff(*b))).sum::<usize>();
                } else {
                    assert_eq!(wanted, b, "file {i} at {x}, {y}");
                }
            }
            assert!(off / before.px.len() < 20, "{off}");
        }
    }

    #[test]
    fn sixteen_bits_and_grays_stay() {
        let deep = cells::<u16>(64, 48, |x| 1.0 - x as f32 / 640.0);
        let file = png(deep.clone());
        for file in [file.clone(), other(&file, c"public.tiff")] {
            let Pixels::Sixteen(before) = read(&file).unwrap().0 else { panic!() };
            let out = edited(&file, &[red(0, 0, 4, 4)]).unwrap();
            let Pixels::Sixteen(after) = read(&out).unwrap().0 else { panic!() };
            assert_eq!(after.px[0], [65535, 0, 0, 65535]);
            assert_eq!(before.px[4 * 64..], after.px[4 * 64..]);
        }
        // A gray picture has one value for each pixel until it gets a colour.
        let gray: Vec<u8> = (0..=255).collect();
        let pgm = [b"P5 16 16 255\n".as_slice(), &gray].concat();
        let file = other(&pgm, c"public.png");
        assert_eq!(file[25], 0, "it is a gray PNG");
        let before = eight(&file);
        let turned = edited(&file, &[Step::Flip { across: true }]).unwrap();
        assert_eq!(turned[25], 0);
        assert_eq!(eight(&turned), before.clone().step(&Step::Flip { across: true }).unwrap());
        let drawn = edited(&file, &[red(0, 0, 1, 1)]).unwrap();
        assert_ne!(drawn[25], 0);
        assert_eq!(eight(&drawn).px[1..], before.px[1..]);
    }

    #[test]
    fn steps_move_pixels() {
        let p = Raster { w: 3, h: 2, px: (0..6).map(|i| [i as u8; 4]).collect() };
        let after = |steps: &[Step]| {
            let p = steps.iter().try_fold(p.clone(), |p, s| p.step(s))?;
            Ok::<_, String>((p.w, p.h, p.px.iter().map(|p| p[0]).collect::<Vec<_>>()))
        };
        assert_eq!(after(&[Step::Turn(1)]).unwrap(), (2, 3, vec![3, 0, 4, 1, 5, 2]));
        assert_eq!(after(&[Step::Turn(3)]).unwrap(), (2, 3, vec![2, 5, 1, 4, 0, 3]));
        assert_eq!(after(&[Step::Turn(2)]).unwrap(), (3, 2, vec![5, 4, 3, 2, 1, 0]));
        assert_eq!(after(&[Step::Flip { across: true }]).unwrap(), (3, 2, vec![2, 1, 0, 5, 4, 3]));
        assert_eq!(after(&[Step::Flip { across: false }]).unwrap(), (3, 2, vec![3, 4, 5, 0, 1, 2]));
        assert_eq!(after(&[Step::Crop([1, 0, 2, 2]), Step::Turn(1)]).unwrap(), (2, 2, vec![4, 1, 5, 2]));
        for bad in [Step::Crop([2, 0, 2, 2]), Step::Crop([0, 0, 0, 1]), Step::Crop([u32::MAX, 0, 1, 1]), Step::Size([0, 5]), Step::Size([20_000, 1])]
        {
            assert!(after(std::slice::from_ref(&bad)).is_err(), "{bad:?}");
        }
        let file = png(cells::<u8>(20, 10, |_| 1.0));
        for bad in [Step::Ink([10, 0, 11, 1], vec![0; 44]), Step::Ink([0, 0, 2, 2], vec![0; 15])] {
            assert!(edited(&file, &[bad]).is_err());
        }
    }

    #[test]
    fn a_resized_picture_keeps_its_colours() {
        let half = |alpha: u8| Raster { w: 40, h: 30, px: vec![[200u8, 100, 50, alpha]; 1200] };
        for (w, h) in [(20, 15), (80, 60), (7, 90), (1, 1), (40, 30)] {
            for alpha in [255, 128] {
                let p = half(alpha).step(&Step::Size([w, h])).unwrap();
                assert_eq!((p.w, p.h, p.px.len()), (w as usize, h as usize, (w * h) as usize));
                assert!(p.px.iter().all(|p| p.iter().zip([200, 100, 50, alpha]).all(|(a, b)| a.abs_diff(b) <= 1)), "{w}x{h} {:?}", p.px[0]);
            }
        }
        // What can't be seen doesn't colour the edges of the rest.
        let px = (0..64).map(|i| if i % 8 < 4 { [255u8, 0, 0, 255] } else { [0, 255, 0, 0] }).collect();
        let p = Raster { w: 8, h: 8, px }.step(&Step::Size([4, 4])).unwrap();
        assert!(p.px.iter().filter(|p| p[3] > 0).all(|p| p[1] == 0), "{:?}", p.px);
        // The left half stays on the left.
        assert!(p.px[0][3] > 240 && p.px[3][3] < 15);
    }

    #[test]
    fn a_photo_on_its_side_is_saved_upright() {
        let jpeg = other(&png(cells::<u8>(64, 32, |_| 1.0)), c"public.jpeg");
        for way in 1..=8 {
            let side = turned(&jpeg, way).unwrap();
            let about = About::read(&side).unwrap();
            assert_eq!((about.way, about.size()), (way, if way > 4 { (32, 64) } else { (64, 32) }));
            assert_eq!(eight(&side), eight(&jpeg), "the pixels are the same");
            // Turning alone changes no pixels at all.
            let quarter = edited(&side, &[Step::Turn(1)]).unwrap();
            assert_eq!(eight(&quarter), eight(&jpeg));
            let twice = edited(&quarter, &[Step::Turn(2), Step::Turn(1)]).unwrap();
            assert_eq!(About::read(&twice).unwrap().way, way);
            let drawn = edited(&side, &[red(0, 0, 16, 16)]).unwrap();
            let after = About::read(&drawn).unwrap();
            assert_eq!((after.way, after.size()), (1, about.size()));
            assert!(eight(&drawn).px[5 * after.width as usize + 5][0] > 230);
        }
    }

    /// Gives a PNG file the colours of Display P3 and 144 pixels to an inch.
    #[cfg(target_os = "macos")]
    fn in_p3(path: &std::path::Path) {
        let how = ["-m", "/System/Library/ColorSync/Profiles/Display P3.icc", "-s", "dpiWidth", "144", "-s", "dpiHeight", "144"];
        assert!(std::process::Command::new("/usr/bin/sips").args(how).arg(path).output().unwrap().status.success());
    }

    /// Its profile and its resolution.
    #[cfg(target_os = "macos")]
    fn described(path: &std::path::Path) -> String {
        let done = std::process::Command::new("/usr/bin/sips").args(["-g", "profile", "-g", "dpiWidth"]).arg(path).output().unwrap();
        String::from_utf8(done.stdout).unwrap()
    }

    #[cfg(not(target_os = "macos"))]
    use crate::picture::native::tests::{described, in_p3};

    #[test]
    fn colours_and_facts_stay() {
        let f = Folder::new(&env::temp_dir()).unwrap();
        let wide = f.path().join("wide.png");
        fs::write(&wide, png(cells::<u8>(64, 32, |_| 1.0))).unwrap();
        in_p3(&wide);
        let file = fs::read(&wide).unwrap();
        let after = edited(&file, &[red(0, 0, 16, 16)]).unwrap();
        // Red of sRGB is a weaker red in Display P3.
        let [r, g, b, _] = eight(&after).px[0];
        assert!(r.abs_diff(234) <= 1 && g.abs_diff(51) <= 1 && b.abs_diff(35) <= 1, "{r} {g} {b}");
        assert_eq!(eight(&file).px[20 * 64..], eight(&after).px[20 * 64..]);
        fs::write(&wide, &after).unwrap();
        let said = described(&wide);
        assert!(said.contains("Display P3") && said.contains("144"), "{said}");
        // The same for WebP, whose files are put together here.
        let exif = [&b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01"[..], &[0, 6, 0, 0], &[0; 4]].concat();
        let plain = webp::write(64, 32, cells::<u8>(64, 32, |_| 1.0).px.as_flattened()).unwrap();
        let old = [b"RIFF\0\0\0\0WEBPEXIF".as_slice(), &(exif.len() as u32).to_le_bytes(), &exif].concat();
        let out = with_facts(&old, plain, 64, 32, false).unwrap();
        assert_eq!(chunks(&out).iter().map(|c| c.0).collect::<Vec<_>>(), [&b"VP8X"[..], b"VP8L", b"EXIF"]);
        assert_eq!(chunks(&out)[2].1[18..20], [0, 1]);
        assert_eq!(eight(&out), cells::<u8>(64, 32, |_| 1.0));
    }

    #[test]
    fn a_picture_that_would_lose_something_is_refused() {
        let frame = b"\x2c\0\0\0\0\x01\0\x01\0\0\x02\x02\x44\x01\0";
        let gif = |frames: usize| [b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff".as_slice(), &frame.repeat(frames), b";"].concat();
        assert_eq!(About::read(&gif(1)).unwrap().refusal(), None);
        assert!(About::read(&gif(2)).unwrap().refusal().unwrap().contains("more than one"));
        let psd = other(&png(cells::<u8>(8, 8, |_| 1.0)), c"com.adobe.photoshop-image");
        assert!(About::read(&psd).unwrap().refusal().unwrap().contains("can't write"));
        let huge = About { width: 20_000, height: 9_000, ..About::read(&gif(1)).unwrap() };
        assert!(huge.refusal().unwrap().contains("up to 64 million"));
        assert!(About::read(b"no picture").is_none());
        let half = png(cells::<u8>(128, 96, |_| 1.0));
        // Damaged files end in a message, or in a picture that lacks a part.
        for n in [8, 40, 100, half.len() / 2] {
            let _ = edited(&half[..n], &[red(0, 0, 1, 1)]);
        }
    }
}
