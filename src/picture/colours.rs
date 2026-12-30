//! From the colours of one profile to those of another.

use moxcms::{CicpColorPrimaries, CicpProfile, ColorProfile, DataColorSpace, Layout, MatrixCoefficients, TransferCharacteristics, TransformOptions};

use super::Pixels;
use crate::edit::pixels::Raster;

/// The colours that a file's numbers mean: those of an ICC profile for red, green and blue, or of sRGB.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Space(pub Option<Vec<u8>>);

impl Space {
    /// Keeps a profile that can be used, and leaves out one that says no more than sRGB.
    pub fn new(icc: Option<&[u8]>) -> Space {
        let useful = |icc: &&[u8]| {
            let Ok(p) = ColorProfile::new_from_slice(icc) else { return false };
            p.color_space == DataColorSpace::Rgb && to(&p, &ColorProfile::new_srgb()).is_some()
        };
        Space(icc.filter(useful).map(<[u8]>::to_vec))
    }

    /// Display P3, which phones use, and its likes. `None` for colours of HDR, whose numbers mean light and not shades.
    pub fn of_numbers(primaries: u8, transfer: u8) -> Option<Space> {
        // What isn't said is sRGB, and so is the curve of video, which nobody applies to photos.
        let primaries = if matches!(primaries, 0 | 2) { 1 } else { primaries };
        let transfer = if matches!(transfer, 0 | 1 | 2 | 6 | 14 | 15) { 13 } else { transfer };
        if matches!(transfer, 16 | 18) {
            return None;
        }
        if (primaries, transfer) == (1, 13) {
            return Some(Space(None));
        }
        let profile = ColorProfile::new_from_cicp(CicpProfile {
            color_primaries: CicpColorPrimaries::try_from(primaries).ok()?,
            transfer_characteristics: TransferCharacteristics::try_from(transfer).ok()?,
            matrix_coefficients: MatrixCoefficients::Identity,
            full_range: true,
        });
        Some(Space(Some(profile.encode().ok()?)))
    }

    fn profile(&self) -> ColorProfile {
        self.0.as_ref().and_then(|icc| ColorProfile::new_from_slice(icc).ok()).unwrap_or_else(ColorProfile::new_srgb)
    }
}

fn options() -> TransformOptions {
    TransformOptions::default()
}

fn to(from: &ColorProfile, to: &ColorProfile) -> Option<()> {
    from.create_transform_8bit(Layout::Rgba, to, Layout::Rgba, options()).ok().map(|_| ())
}

/// Gives the pixels the colours of another space. Alpha stays.
pub fn convert(px: &mut Pixels, from: &Space, to: &Space) -> Option<()> {
    if from == to {
        return Some(());
    }
    let (from, to) = (from.profile(), to.profile());
    match px {
        Pixels::Eight(p) => {
            let t = from.create_transform_8bit(Layout::Rgba, &to, Layout::Rgba, options()).ok()?;
            rows(p, |a, b| t.transform(a, b).ok())
        }
        Pixels::Sixteen(p) => {
            let t = from.create_transform_16bit(Layout::Rgba, &to, Layout::Rgba, options()).ok()?;
            rows(p, |a, b| t.transform(a, b).ok())
        }
    }
}

fn rows<T: Copy>(p: &mut Raster<T>, each: impl Fn(&[T], &mut [T]) -> Option<()>) -> Option<()> {
    let mut before = Vec::new();
    for row in p.px.chunks_mut(p.w.max(1)) {
        before.clear();
        before.extend_from_slice(row);
        each(before.as_flattened(), row.as_flattened_mut())?;
        for (new, old) in row.iter_mut().zip(&before) {
            new[3] = old[3];
        }
    }
    Some(())
}

/// Grays with a profile of their own, as sRGB.
pub fn grays(px: &mut Pixels, icc: &[u8]) -> Option<()> {
    let from = ColorProfile::new_from_slice(icc).ok().filter(|p| p.color_space == DataColorSpace::Gray)?;
    let srgb = ColorProfile::new_srgb();
    // Every shade once. Sixteen bits have too many shades to be worth another way.
    let shades: Vec<u16> = (0..=u16::MAX).collect();
    let mut out = vec![0u16; shades.len() * 3];
    from.create_transform_16bit(Layout::Gray, &srgb, Layout::Rgb, options()).ok()?.transform(&shades, &mut out).ok()?;
    match px {
        Pixels::Eight(p) => p.px.iter_mut().for_each(|p| {
            let at = usize::from(p[0]) * 257 * 3;
            (0..3).for_each(|k| p[k] = ((u32::from(out[at + k]) + 128) / 257) as u8);
        }),
        Pixels::Sixteen(p) => p.px.iter_mut().for_each(|p| {
            let at = usize::from(p[0]) * 3;
            p[..3].copy_from_slice(&out[at..at + 3]);
        }),
    }
    Some(())
}

/// Inks as sRGB: cyan, magenta, yellow and black, where 255 is all of it. Without a profile that works they are mixed as light.
pub fn inks(all: &[[u8; 4]], icc: Option<&[u8]>) -> Vec<[u8; 4]> {
    let by_profile = || {
        let from = ColorProfile::new_from_slice(icc?).ok().filter(|p| p.color_space == DataColorSpace::Cmyk)?;
        let t = from.create_transform_8bit(Layout::Rgba, &ColorProfile::new_srgb(), Layout::Rgb, options()).ok()?;
        let mut out = vec![0u8; all.len() * 3];
        t.transform(all.as_flattened(), &mut out).ok()?;
        Some(out.as_chunks::<3>().0.iter().map(|p| [p[0], p[1], p[2], 255]).collect())
    };
    by_profile().unwrap_or_else(|| {
        let light = |ink: u8, black: u8| ((255 - u32::from(ink)) * (255 - u32::from(black)) / 255) as u8;
        all.iter().map(|p| [light(p[0], p[3]), light(p[1], p[3]), light(p[2], p[3]), 255]).collect()
    })
}

/// Pictures for HDR screens as sRGB. White paper stays as light as it is, and what is brighter gets the room that is left.
pub fn toned(px: &mut Raster<u16>, primaries: u8, transfer: u8) {
    /// How bright white paper is, in candelas for a square metre.
    const PAPER: f32 = 203.0;
    let light: Vec<f32> = (0..=4095u16)
        .map(|v| {
            let v = f32::from(v) / 4095.0;
            if transfer == 16 {
                let p = v.powf(1.0 / 78.843_75);
                ((p - 0.835_937_5).max(0.0) / (18.851_563 - 18.6875 * p)).powf(1.0 / 0.159_301_76) * 10_000.0 / PAPER
            } else {
                let scene = if v <= 0.5 { v * v / 3.0 } else { (((v - 0.559_910_7) / 0.178_832_77).exp() + 0.284_668_92) / 12.0 };
                scene.powf(1.2) * 1000.0 / PAPER
            }
        })
        .collect();
    let mix: [[f32; 3]; 3] = match primaries {
        9 => [[1.6605, -0.5876, -0.0728], [-0.1246, 1.1329, -0.0083], [-0.0182, -0.1006, 1.1187]],
        12 => [[1.2249, -0.2247, 0.0], [-0.0420, 1.0419, 0.0], [-0.0197, -0.0786, 1.0979]],
        _ => [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    };
    let shade = |v: f32| if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    for p in &mut px.px {
        let from = [p[0], p[1], p[2]].map(|v| light[usize::from(v >> 4)]);
        let mut lit = mix.map(|m| (m[0] * from[0] + m[1] * from[1] + m[2] * from[2]).max(0.0));
        let top = lit.into_iter().fold(0.0, f32::max);
        // From four fifths of white on, the rest of the light is pressed together.
        if top > 0.8 {
            let pressed = 0.8 + 0.2 * (1.0 - (-(top - 0.8) / 0.8).exp());
            lit = lit.map(|v| v * pressed / top);
        }
        for (to, v) in p.iter_mut().zip(lit) {
            *to = (shade(v.min(1.0)) * 65535.0).round() as u16;
        }
    }
}
