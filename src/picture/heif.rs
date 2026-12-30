//! HEIC and AVIF through the system's libheif, which finds the decoders and encoders that are installed.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;

use super::Pixels;
use super::colours::Space;
use super::decode::{Head, Image, Kind, MOST, light};
use super::facts::{self, Facts};
use crate::edit::pixels::Raster;
use crate::system::library;

type Ptr = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct Told {
    code: c_int,
    more: c_int,
    message: *const c_char,
}

/// The start of what it says about colours by number.
#[repr(C)]
struct Numbers {
    version: u8,
    primaries: c_int,
    transfer: c_int,
    matrix: c_int,
    full: u8,
}

type Write = unsafe extern "C" fn(Ptr, *const c_void, usize, Ptr) -> Told;

#[repr(C)]
struct Writer {
    version: c_int,
    write: Write,
}

library! {
    "libheif.so.1" {
        heif_init: fn(Ptr) -> Told;
        heif_have_encoder_for_format: fn(c_int) -> c_int;
        heif_context_alloc: fn() -> Ptr;
        heif_context_free: fn(Ptr);
        heif_context_read_from_memory_without_copy: fn(Ptr, *const c_void, usize, Ptr) -> Told;
        heif_context_get_number_of_top_level_images: fn(Ptr) -> c_int;
        heif_context_get_primary_image_handle: fn(Ptr, *mut Ptr) -> Told;
        heif_image_handle_release: fn(Ptr);
        heif_image_handle_get_width: fn(Ptr) -> c_int;
        heif_image_handle_get_height: fn(Ptr) -> c_int;
        heif_image_handle_has_alpha_channel: fn(Ptr) -> c_int;
        heif_image_handle_is_premultiplied_alpha: fn(Ptr) -> c_int;
        heif_image_handle_get_luma_bits_per_pixel: fn(Ptr) -> c_int;
        heif_image_handle_has_depth_image: fn(Ptr) -> c_int;
        heif_image_handle_get_number_of_auxiliary_images: fn(Ptr, c_int) -> c_int;
        heif_image_handle_get_raw_color_profile_size: fn(Ptr) -> usize;
        heif_image_handle_get_raw_color_profile: fn(Ptr, Ptr) -> Told;
        heif_image_handle_get_nclx_color_profile: fn(Ptr, *mut *mut Numbers) -> Told;
        heif_nclx_color_profile_free: fn(*mut Numbers);
        heif_image_handle_get_number_of_metadata_blocks: fn(Ptr, *const c_char) -> c_int;
        heif_image_handle_get_list_of_metadata_block_IDs: fn(Ptr, *const c_char, *mut u32, c_int) -> c_int;
        heif_image_handle_get_metadata_type: fn(Ptr, u32) -> *const c_char;
        heif_image_handle_get_metadata_content_type: fn(Ptr, u32) -> *const c_char;
        heif_image_handle_get_metadata_size: fn(Ptr, u32) -> usize;
        heif_image_handle_get_metadata: fn(Ptr, u32, Ptr) -> Told;
        heif_decode_image: fn(Ptr, *mut Ptr, c_int, c_int, Ptr) -> Told;
        heif_image_release: fn(Ptr);
        heif_image_get_width: fn(Ptr, c_int) -> c_int;
        heif_image_get_height: fn(Ptr, c_int) -> c_int;
        heif_image_get_bits_per_pixel_range: fn(Ptr, c_int) -> c_int;
        heif_image_get_plane_readonly: fn(Ptr, c_int, *mut c_int) -> *const u8;
        heif_image_create: fn(c_int, c_int, c_int, c_int, *mut Ptr) -> Told;
        heif_image_add_plane: fn(Ptr, c_int, c_int, c_int, c_int) -> Told;
        heif_image_get_plane: fn(Ptr, c_int, *mut c_int) -> *mut u8;
        heif_image_set_raw_color_profile: fn(Ptr, *const c_char, *const c_void, usize) -> Told;
        heif_context_get_encoder_for_format: fn(Ptr, c_int, *mut Ptr) -> Told;
        heif_encoder_set_lossy_quality: fn(Ptr, c_int) -> Told;
        heif_encoder_release: fn(Ptr);
        heif_context_encode_image: fn(Ptr, Ptr, Ptr, Ptr, *mut Ptr) -> Told;
        heif_context_add_exif_metadata: fn(Ptr, Ptr, *const c_void, c_int) -> Told;
        heif_context_add_XMP_metadata: fn(Ptr, Ptr, *const c_void, c_int) -> Told;
        heif_context_write: fn(Ptr, *mut Writer, Ptr) -> Told;
    }
}

const RGB: c_int = 1;
const EIGHT: [c_int; 2] = [10, 11];
/// Values of two bytes, the smaller one first.
const DEEP: [c_int; 2] = [14, 15];
/// All values of a pixel beside each other.
const TOGETHER: c_int = 10;

fn api() -> Result<&'static Api, String> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    let open = || {
        let api = Api::open()?;
        // SAFETY: it needs no options.
        (unsafe { (api.heif_init)(null_mut()) }.code == 0).then_some(api)
    };
    API.get_or_init(open).as_ref().ok_or_else(|| {
        "HEIC and AVIF pictures are read by libheif, which isn't installed or is too old. On Debian and Ubuntu it is in the package libheif1".into()
    })
}

fn told(t: Told) -> Result<(), String> {
    if t.code == 0 {
        return Ok(());
    }
    // SAFETY: the message is a text of the library's own.
    let said = if t.message.is_null() { "no reason was given".into() } else { unsafe { CStr::from_ptr(t.message) }.to_string_lossy() };
    // It has no decoder of its own.
    if t.code == 4 && t.more == 3000 || said.contains("plugin") || said.contains("decoder") {
        return Err("There is no decoder for this picture. On Debian and Ubuntu it is in the package libheif-plugin-libde265 for HEIC, and in \
                    libheif-plugin-dav1d for AVIF"
            .into());
    }
    Err(format!("libheif can't read this picture ({said})"))
}

/// Something of the library's, and what gives it back.
struct Held(Ptr, unsafe extern "C" fn(Ptr));

impl Drop for Held {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: it is ours, and nothing uses it after this.
            unsafe { (self.1)(self.0) };
        }
    }
}

/// The main picture of a file. The order matters: the picture goes before the file.
struct Open<'a> {
    api: &'static Api,
    picture: Held,
    all: Held,
    _bytes: &'a [u8],
}

// SAFETY, for all that follows: the bytes outlive `Open`, everything that is handed out is checked, and rooms have the size that is asked for.
impl Open<'_> {
    fn new(b: &[u8]) -> Result<Open<'_>, String> {
        let api = api()?;
        unsafe {
            let all = Held((api.heif_context_alloc)(), api.heif_context_free);
            told((api.heif_context_read_from_memory_without_copy)(all.0, b.as_ptr().cast(), b.len(), null_mut()))?;
            let mut picture = null_mut();
            told((api.heif_context_get_primary_image_handle)(all.0, &mut picture))?;
            Ok(Open { api, picture: Held(picture, api.heif_image_handle_release), all, _bytes: b })
        }
    }

    fn size(&self) -> (u32, u32) {
        let [w, h] = [self.api.heif_image_handle_get_width, self.api.heif_image_handle_get_height].map(|f| unsafe { f(self.picture.0) });
        (w.max(0) as u32, h.max(0) as u32)
    }

    fn clear(&self) -> bool {
        unsafe { (self.api.heif_image_handle_has_alpha_channel)(self.picture.0) != 0 }
    }

    fn profile(&self) -> Option<Vec<u8>> {
        unsafe {
            let size = (self.api.heif_image_handle_get_raw_color_profile_size)(self.picture.0);
            let mut out = vec![0u8; Some(size).filter(|s| (1..16 << 20).contains(s))?];
            told((self.api.heif_image_handle_get_raw_color_profile)(self.picture.0, out.as_mut_ptr().cast())).ok()?;
            Some(out)
        }
    }

    /// The numbers of ITU-T H.273 for its colours and its curve.
    fn numbers(&self) -> (u8, u8) {
        unsafe {
            let mut n = null_mut();
            if (self.api.heif_image_handle_get_nclx_color_profile)(self.picture.0, &mut n).code != 0 || n.is_null() {
                return (2, 2);
            }
            let out = ((*n).primaries as u8, (*n).transfer as u8);
            (self.api.heif_nclx_color_profile_free)(n);
            out
        }
    }
}

pub fn head(b: &[u8], kind: Kind) -> Result<Head, String> {
    let o = Open::new(b)?;
    let (w, h) = o.size();
    /// Not the alpha, which is part of the picture.
    const OTHERS: c_int = 2;
    let (many, more) = unsafe {
        (
            (o.api.heif_context_get_number_of_top_level_images)(o.all.0) > 1,
            (o.api.heif_image_handle_has_depth_image)(o.picture.0) != 0
                || (o.api.heif_image_handle_get_number_of_auxiliary_images)(o.picture.0, OTHERS) > 0,
        )
    };
    let (primaries, transfer) = o.numbers();
    let odd = match o.profile() {
        Some(icc) => Space::new(Some(&icc)).0.is_none(),
        None => Space::of_numbers(primaries, transfer).is_none(),
    };
    Ok(Head { kind, w, h, way: 1, many, odd: odd || matches!(transfer, 16 | 18), clear: o.clear(), more })
}

pub fn facts(b: &[u8]) -> Facts {
    let mut out = Facts::default();
    let Ok(o) = Open::new(b) else { return out };
    let (api, p) = (o.api, o.picture.0);
    unsafe {
        let count = (api.heif_image_handle_get_number_of_metadata_blocks)(p, null()).clamp(0, 100);
        let mut all = vec![0u32; count as usize];
        (api.heif_image_handle_get_list_of_metadata_block_IDs)(p, null(), all.as_mut_ptr(), count);
        for id in all {
            let text = |t: *const c_char| if t.is_null() { String::new() } else { CStr::from_ptr(t).to_string_lossy().into_owned() };
            let size = (api.heif_image_handle_get_metadata_size)(p, id);
            let is = text((api.heif_image_handle_get_metadata_type)(p, id));
            let xmp = text((api.heif_image_handle_get_metadata_content_type)(p, id)) == "application/rdf+xml";
            if !(1..64 << 20).contains(&size) || is != "Exif" && !xmp {
                continue;
            }
            let mut body = vec![0u8; size];
            if (api.heif_image_handle_get_metadata)(p, id, body.as_mut_ptr().cast()).code != 0 {
                continue;
            }
            if xmp {
                out.xmp = Some(body);
            } else {
                // It says first how much comes before the data.
                let skip = body.first_chunk::<4>().map_or(0, |n| u32::from_be_bytes(*n) as usize);
                out.exif = body.get(4usize.saturating_add(skip)..).map(|e| e.strip_prefix(b"Exif\0\0").unwrap_or(e).to_vec());
            }
        }
    }
    // The library has turned the picture already.
    out.exif = out.exif.and_then(|e| facts::changed(&e, 1, None));
    out
}

pub fn read(b: &[u8]) -> Result<Image, String> {
    let o = Open::new(b)?;
    let (w, h) = o.size();
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MOST {
        return Err("This picture is larger than AB+ can read".into());
    }
    let clear = o.clear();
    let (api, p) = (o.api, o.picture.0);
    unsafe {
        let deep = (api.heif_image_handle_get_luma_bits_per_pixel)(p) > 8;
        let mut decoded = null_mut();
        told((api.heif_decode_image)(p, &mut decoded, RGB, if deep { DEEP[1] } else { EIGHT[1] }, null_mut()))?;
        let decoded = Held(decoded, api.heif_image_release);
        let (w, h) = ((api.heif_image_get_width)(decoded.0, TOGETHER), (api.heif_image_get_height)(decoded.0, TOGETHER));
        let mut stride = 0;
        let plane = (api.heif_image_get_plane_readonly)(decoded.0, TOGETHER, &mut stride);
        let (w, h, stride) = (w.max(0) as usize, h.max(0) as usize, stride.max(0) as usize);
        let wide = w * if deep { 8 } else { 4 };
        if plane.is_null() || w == 0 || h == 0 || stride < wide {
            return Err("This picture is damaged".into());
        }
        let bits = (api.heif_image_get_bits_per_pixel_range)(decoded.0, TOGETHER).clamp(1, 16);
        let most = (1u32 << bits) - 1;
        let row = |y: usize| std::slice::from_raw_parts(plane.add(y * stride), wide);
        let mut px = if deep {
            let grow = |v: [u8; 2]| ((u32::from(u16::from_le_bytes(v)).min(most) * 65535 + most / 2) / most) as u16;
            let one = |p: &[u8; 8]| [0, 2, 4, 6].map(|k| grow([p[k], p[k + 1]]));
            Pixels::Sixteen(Raster { w, h, px: (0..h).flat_map(|y| row(y).as_chunks::<8>().0.iter().map(one)).collect() })
        } else {
            Pixels::Eight(Raster { w, h, px: (0..h).flat_map(|y| row(y).as_chunks::<4>().0.iter().copied()).collect() })
        };
        if clear && (api.heif_image_handle_is_premultiplied_alpha)(p) != 0 {
            px.divide();
        }
        let space = match o.profile() {
            Some(icc) => Space::new(Some(&icc)),
            None => {
                let (primaries, transfer) = o.numbers();
                light(&mut px, primaries, transfer).0
            }
        };
        Ok(Image { space, clear, ..Image::new(px) })
    }
}

fn format(kind: Kind) -> c_int {
    if kind == Kind::Avif { 4 } else { 1 }
}

/// Whether an encoder for this type is installed.
pub fn writes(kind: Kind) -> bool {
    api().is_ok_and(|api| unsafe { (api.heif_have_encoder_for_format)(format(kind)) } != 0)
}

pub fn write(i: &Image, kind: Kind, quality: f64, facts: &Facts) -> Result<Vec<u8>, String> {
    unsafe extern "C" fn take(_: Ptr, data: *const c_void, size: usize, out: Ptr) -> Told {
        // SAFETY: `out` is the list below, and the library says how much there is.
        unsafe { (*out.cast::<Vec<u8>>()).extend_from_slice(std::slice::from_raw_parts(data.cast::<u8>(), size)) };
        Told { code: 0, more: 0, message: c"".as_ptr() }
    }
    const BITS: u32 = 10;
    let api = api()?;
    let (w, h) = i.px.size();
    let (wide, high) = (w as c_int, h as c_int);
    let deep = matches!(i.px, Pixels::Sixteen(_));
    let channels = if i.clear { 4 } else { 3 };
    unsafe {
        let all = Held((api.heif_context_alloc)(), api.heif_context_free);
        let mut encoder = null_mut();
        told((api.heif_context_get_encoder_for_format)(all.0, format(kind), &mut encoder))?;
        let encoder = Held(encoder, api.heif_encoder_release);
        told((api.heif_encoder_set_lossy_quality)(encoder.0, (quality * 100.0).round() as c_int))?;
        let mut picture = null_mut();
        told((api.heif_image_create)(wide, high, RGB, (if deep { DEEP } else { EIGHT })[usize::from(i.clear)], &mut picture))?;
        let picture = Held(picture, api.heif_image_release);
        told((api.heif_image_add_plane)(picture.0, TOGETHER, wide, high, if deep { BITS as c_int } else { 8 }))?;
        let mut stride = 0;
        let plane = (api.heif_image_get_plane)(picture.0, TOGETHER, &mut stride);
        let size = w as usize * channels * if deep { 2 } else { 1 };
        if plane.is_null() || (stride as usize) < size {
            return Err("There is no room for this picture".into());
        }
        for y in 0..h as usize {
            let row = std::slice::from_raw_parts_mut(plane.add(y * stride as usize), size);
            match &i.px {
                Pixels::Eight(p) => {
                    for (to, from) in row.chunks_exact_mut(channels).zip(&p.px[y * p.w..]) {
                        to.copy_from_slice(&from[..channels]);
                    }
                }
                Pixels::Sixteen(p) => {
                    let most = (1u32 << BITS) - 1;
                    for (to, from) in row.chunks_exact_mut(channels * 2).zip(&p.px[y * p.w..]) {
                        for (to, v) in to.as_chunks_mut::<2>().0.iter_mut().zip(from) {
                            *to = (((u32::from(*v) * most + 32767) / 65535) as u16).to_le_bytes();
                        }
                    }
                }
            }
        }
        if let Some(icc) = &i.space.0 {
            told((api.heif_image_set_raw_color_profile)(picture.0, c"prof".as_ptr(), icc.as_ptr().cast(), icc.len()))?;
        }
        let mut made = null_mut();
        told((api.heif_context_encode_image)(all.0, picture.0, encoder.0, null_mut(), &mut made))?;
        let made = Held(made, api.heif_image_handle_release);
        if let Some(e) = &facts.exif {
            told((api.heif_context_add_exif_metadata)(all.0, made.0, e.as_ptr().cast(), e.len() as c_int))?;
        }
        if let Some(x) = &facts.xmp {
            told((api.heif_context_add_XMP_metadata)(all.0, made.0, x.as_ptr().cast(), x.len() as c_int))?;
        }
        let mut out: Vec<u8> = Vec::new();
        let mut writer = Writer { version: 1, write: take };
        told((api.heif_context_write)(all.0, &mut writer, (&raw mut out).cast()))?;
        Ok(out)
    }
}
