//! Draws a page, or a part of a large one, into pixels.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use hayro::hayro_interpret::InterpreterWarning;
use hayro::kurbo::Affine;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{RenderCache, RenderSettings, render_into};

use super::doc::Doc;
use super::words::{DAMAGED, note, settings};

/// The longest side of a picture.
pub const SIDE: u32 = 16_000;

/// Pixels of a page that is `whole` pixels in size, from `at` on and `size` large, without see-through ones. Whoever asks has gone through
/// the page with `words::read` first, which finds what must not be drawn.
pub fn part<'d>(
    doc: &'d Doc,
    i: usize,
    cache: &RenderCache<'d>,
    whole: [u32; 2],
    at: [u32; 2],
    size: [u32; 2],
) -> Result<(Vec<u8>, Vec<&'static str>), &'static str> {
    let (Some(page), Some(sheet)) = (doc.page(i), doc.sheets.get(i)) else { return Err(DAMAGED) };
    if size.iter().any(|s| *s == 0 || *s > SIDE) {
        return Err("This page is too large to show");
    }
    let failed = Arc::new(AtomicU8::new(0));
    let heard = failed.clone();
    let mut settings = settings();
    settings.warning_sink = Arc::new(move |w| {
        let bit = match w {
            InterpreterWarning::UnsupportedFont => 1,
            InterpreterWarning::ImageDecodeFailure => 2,
            _ => 4,
        };
        heard.fetch_or(bit, Ordering::Relaxed);
    });
    let look = RenderSettings { hinting: false, ..RenderSettings::default() };
    let scale = |k: usize| f64::from(whole[k]) / sheet.size[k];
    let to = Affine::translate((-f64::from(at[0]), -f64::from(at[1]))) * Affine::scale_non_uniform(scale(0), scale(1)) * sheet.matrix;
    let drawn = catch_unwind(AssertUnwindSafe(|| {
        let mut context = RenderContext::new(size[0] as u16, size[1] as u16);
        render_into(page, cache, &settings, &look, &mut context, to);
        context.flush();
        let mut out = Pixmap::new(size[0] as u16, size[1] as u16);
        let how = RasterizerSettings { target_init: TargetInit::Clear(WHITE), ..RasterizerSettings::default() };
        context.render_with(&mut out, &mut Resources::default(), how);
        out.data_as_u8_slice().to_vec()
    }))
    .map_err(|_| DAMAGED)?;
    let mut notes = Vec::new();
    let failed = failed.load(Ordering::Relaxed);
    for (bit, what) in [
        (1, "A font of this page can't be read, so its text looks different"),
        (2, "A picture on this page can't be read"),
        (4, "A mark on this page can't be shown"),
    ] {
        if failed & bit != 0 {
            note(&mut notes, what);
        }
    }
    Ok((drawn, notes))
}
