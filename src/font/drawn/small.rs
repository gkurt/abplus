//! A small picture of a font: two of its letters on white.

use rune_font::{FontRef, GlyphScratch, OutlineSink};

/// How much of each pixel is covered. Each edge adds what is to its right, and going through a row sums that up.
struct Cover {
    side: usize,
    sums: Vec<f32>,
    /// The start of the outline, and where the pen is.
    start: [f32; 2],
    pen: [f32; 2],
    scale: f32,
    at: [f32; 2],
    left: usize,
}

impl Cover {
    fn place(&self, x: f32, y: f32) -> [f32; 2] {
        [self.at[0] + x * self.scale, self.at[1] - y * self.scale]
    }

    fn line(&mut self, to: [f32; 2]) {
        let from = std::mem::replace(&mut self.pen, to);
        let most = self.side as f32;
        if from[1] == to[1] || self.left == 0 || !(from[0] + from[1] + to[0] + to[1]).is_finite() {
            return;
        }
        self.left -= 1;
        let (way, a, b) = if from[1] < to[1] { (1.0, from, to) } else { (-1.0, to, from) };
        let slope = (b[0] - a[0]) / (b[1] - a[1]);
        let (top, bottom) = (a[1].clamp(0.0, most), b[1].clamp(0.0, most));
        for row in top as usize..(bottom.ceil() as usize).min(self.side) {
            let (y0, y1) = (top.max(row as f32), bottom.min(row as f32 + 1.0));
            if y1 <= y0 {
                continue;
            }
            let x = |y: f32| (a[0] + (y - a[1]) * slope).clamp(0.0, most - 1.0);
            // An edge that goes over many pixels in a row is taken in parts, so that each has its share.
            let (x0, x1) = (x(y0), x(y1));
            let parts = ((x1 - x0).abs().ceil() as usize).max(1);
            let share = way * (y1 - y0) / parts as f32;
            for i in 0..parts {
                let middle = x0 + (x1 - x0) * (i as f32 + 0.5) / parts as f32;
                let (cell, over) = (middle as usize, middle.fract());
                self.sums[row * self.side + cell] += share * (1.0 - over);
                if cell + 1 < self.side {
                    self.sums[row * self.side + cell + 1] += share * over;
                }
            }
        }
    }

    fn curve(&mut self, at: impl Fn(f32) -> [f32; 2]) {
        (1..=8).for_each(|i| self.line(at(i as f32 / 8.0)));
    }
}

impl OutlineSink for Cover {
    fn move_to(&mut self, x: f32, y: f32) {
        self.close();
        (self.start, self.pen) = (self.place(x, y), self.place(x, y));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.line(self.place(x, y));
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (a, b, c) = (self.pen, self.place(cx, cy), self.place(x, y));
        self.curve(|t| [0, 1].map(|i| a[i] * (1.0 - t) * (1.0 - t) + 2.0 * b[i] * t * (1.0 - t) + c[i] * t * t));
    }

    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        let (a, b, c, d) = (self.pen, self.place(ax, ay), self.place(bx, by), self.place(x, y));
        self.curve(|t| {
            let u = 1.0 - t;
            [0, 1].map(|i| a[i] * u * u * u + 3.0 * b[i] * t * u * u + 3.0 * c[i] * t * t * u + d[i] * t * t * t)
        });
    }

    fn close(&mut self) {
        self.line(self.start);
    }
}

fn has_shape(f: &FontRef, glyph: u16) -> bool {
    let mut lines = 0;
    let _ = f.outline_glyph(rune_font::GlyphId::new(glyph), &[], &mut GlyphScratch::new(), &mut Count(&mut lines));
    lines > 0
}

struct Count<'a>(&'a mut usize);

impl OutlineSink for Count<'_> {
    fn move_to(&mut self, _: f32, _: f32) {}
    fn line_to(&mut self, _: f32, _: f32) {
        *self.0 += 1;
    }
    fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {
        *self.0 += 1;
    }
    fn curve_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {
        *self.0 += 1;
    }
    fn close(&mut self) {}
}

/// Red, green, blue and alpha of `side` rows of `side` pixels.
pub fn picture(bytes: &[u8], side: u32) -> Option<Vec<u8>> {
    let (read, _) = super::Read::open(bytes).ok()?;
    let f = FontRef::from_index(read.font.data(), 0).ok()?;
    let cmap = f.cmap().ok()?;
    let named = ['A', 'g'].map(|c| cmap.map(c).filter(|g| g.to_u16() > 0));
    // A font without letters shows its first signs.
    let ids: Vec<u16> = match named {
        [Some(a), Some(g)] => vec![a.to_u16(), g.to_u16()],
        _ => {
            let is_letter = |c: &&(u32, u16)| char::from_u32(c.0).is_some_and(char::is_alphanumeric);
            let letters: Vec<u16> = read.cells.iter().filter(is_letter).map(|c| c.1).take(2).collect();
            if letters.is_empty() { read.cells.iter().map(|c| c.1).filter(|g| has_shape(&f, *g)).take(2).collect() } else { letters }
        }
    };
    let em = f32::from(f.head().ok()?.units_per_em.max(1));
    let m = f.scaled_metrics(None, &[]);
    let wide: Vec<f32> = ids.iter().map(|g| f.advance_width(rune_font::GlyphId::new(*g), Some(em), &[]).unwrap_or(0.0).max(0.0)).collect();
    let (all, high) = (wide.iter().sum::<f32>().max(1.0), (m.ascent + m.descent.abs()).max(1.0));
    let room = side as f32 * 0.8;
    let scale = (room / all).min(room / high);
    let n = side as usize;
    let mut cover = Cover {
        side: n,
        sums: vec![0.0; n * n],
        start: [0.0; 2],
        pen: [0.0; 2],
        scale,
        at: [(side as f32 - all * scale) / 2.0, side as f32 / 2.0 + (m.ascent - m.descent.abs()) / 2.0 * scale],
        left: 200_000,
    };
    let mut scratch = GlyphScratch::new();
    for (g, w) in ids.iter().zip(&wide) {
        let _ = f.outline_glyph(rune_font::GlyphId::new(*g), &[], &mut scratch, &mut cover);
        cover.close();
        cover.at[0] += w * scale;
        (cover.start, cover.pen) = (cover.at, cover.at);
    }
    // Nothing to see, as in a font of pictures.
    if !cover.sums.iter().any(|s| s.abs() > 0.01) {
        return None;
    }
    let mut out = Vec::with_capacity(n * n * 4);
    for row in cover.sums.chunks_exact(n) {
        let mut sum = 0.0;
        for s in row {
            sum += s;
            let ink = (255.0 - sum.abs().min(1.0) * 230.0).round() as u8;
            out.extend([ink, ink, ink, 255]);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn letters_are_dark_on_white() {
        let all = super::picture(rune_text_fonts::fonts::default_fonts::native_inter_bytes(0), 64).unwrap();
        let dark = all.as_chunks::<4>().0.iter().filter(|p| p[0] < 60).count();
        assert_eq!(all.len(), 64 * 64 * 4);
        assert!((150..1500).contains(&dark), "{dark}");
        assert_eq!(all[..4], [255; 4]);
        assert!(super::picture(b"no font", 64).is_none());
    }
}
