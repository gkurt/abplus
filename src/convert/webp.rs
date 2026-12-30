//! Writes WebP without loss, which macOS can read but not write. See RFC 9649.

/// Each block of this many pixels, as a power of two, has a way of its own to guess the next pixel.
const BLOCK: u32 = 4;
const WINDOW: usize = (1 << 20) - 120;
const LONGEST: usize = 4096;
const TRIES: usize = 24;

#[derive(Default)]
struct Bits {
    out: Vec<u8>,
    now: u64,
    count: u32,
}

impl Bits {
    fn put(&mut self, value: u32, count: u32) {
        self.now |= u64::from(value) << self.count;
        self.count += count;
        while self.count >= 8 {
            self.out.push(self.now as u8);
            self.now >>= 8;
            self.count -= 8;
        }
    }
}

type Pixel = [u8; 4];

fn mean(a: Pixel, b: Pixel) -> Pixel {
    std::array::from_fn(|i| ((u16::from(a[i]) + u16::from(b[i])) / 2) as u8)
}

fn apart(a: Pixel, b: Pixel) -> u32 {
    (0..4).map(|i| u32::from(a[i].abs_diff(b[i]))).sum()
}

/// Guesses a pixel from its neighbours: left, above, above right and above left.
fn guess(mode: u8, l: Pixel, t: Pixel, tr: Pixel, tl: Pixel) -> Pixel {
    let clamp = |v: i32| v.clamp(0, 255) as u8;
    match mode {
        0 => [0, 0, 0, 255],
        1 => l,
        2 => t,
        3 => tr,
        4 => tl,
        5 => mean(mean(l, tr), t),
        6 => mean(l, tl),
        7 => mean(l, t),
        8 => mean(tl, t),
        9 => mean(t, tr),
        10 => mean(mean(l, tl), mean(t, tr)),
        11 => {
            if apart(t, tl) < apart(l, tl) {
                l
            } else {
                t
            }
        }
        12 => std::array::from_fn(|i| clamp(i32::from(l[i]) + i32::from(t[i]) - i32::from(tl[i]))),
        _ => {
            let m = mean(l, t);
            std::array::from_fn(|i| clamp(i32::from(m[i]) + (i32::from(m[i]) - i32::from(tl[i])) / 2))
        }
    }
}

/// The code of a length or a distance, with the bits that follow it.
fn prefix(v: usize) -> (usize, u32, u32) {
    if v <= 4 {
        return (v - 1, 0, 0);
    }
    let v = v - 1;
    let high = v.ilog2();
    (2 * high as usize + (v >> (high - 1) & 1), high - 1, (v & ((1 << (high - 1)) - 1)) as u32)
}

/// How long the code of each symbol is, none longer than `most`.
fn lengths(counts: &[u32], most: u8) -> Vec<u8> {
    let mut floor = 1;
    loop {
        let mut out = vec![0u8; counts.len()];
        let mut heap = std::collections::BinaryHeap::new();
        // A node is its weight and its symbols.
        let mut above: Vec<usize> = Vec::new();
        let mut leaves = Vec::new();
        for (s, &c) in counts.iter().enumerate().filter(|(_, c)| **c > 0) {
            heap.push(std::cmp::Reverse((u64::from(c.max(floor)), above.len())));
            leaves.push(s);
            above.push(usize::MAX);
        }
        while heap.len() > 1 {
            let (Some(a), Some(b)) = (heap.pop(), heap.pop()) else { break };
            let new = above.len();
            above.push(usize::MAX);
            (above[a.0.1], above[b.0.1]) = (new, new);
            heap.push(std::cmp::Reverse((a.0.0 + b.0.0, new)));
        }
        let mut deep = vec![0u8; above.len()];
        for i in (0..above.len()).rev() {
            if above[i] != usize::MAX {
                deep[i] = deep[above[i]].saturating_add(1);
            }
        }
        leaves.iter().enumerate().for_each(|(i, s)| out[*s] = deep[i]);
        if out.iter().all(|l| *l <= most) {
            return out;
        }
        // Rare symbols count for more until the codes are short enough.
        floor *= 2;
    }
}

/// The codes, with their first bit last, as they are written.
fn codes(lengths: &[u8]) -> Vec<u32> {
    let mut next = 0u32;
    let mut out = vec![0; lengths.len()];
    for l in 1..=15u8 {
        for (i, _) in lengths.iter().enumerate().filter(|(_, x)| **x == l) {
            out[i] = next.reverse_bits() >> (32 - u32::from(l));
            next += 1;
        }
        next <<= 1;
    }
    out
}

struct Code {
    lengths: Vec<u8>,
    codes: Vec<u32>,
}

impl Code {
    /// Makes the code for these counts and writes it down.
    fn write(counts: &[u32], bits: &mut Bits) -> Code {
        let used: Vec<usize> = counts.iter().enumerate().filter(|(_, c)| **c > 0).map(|(i, _)| i).collect();
        if used.len() <= 2 && used.iter().all(|u| *u < 256) {
            let first = used.first().copied().unwrap_or(0) as u32;
            bits.put(1, 1);
            bits.put(u32::from(used.len() == 2), 1);
            bits.put(1, 1);
            bits.put(first, 8);
            let mut lengths = vec![0; counts.len()];
            if let [a, b] = used[..] {
                bits.put(b as u32, 8);
                (lengths[a], lengths[b]) = (1, 1);
            }
            let codes = codes(&lengths);
            return Code { lengths, codes };
        }
        let lengths = lengths(counts, 15);
        bits.put(0, 1);
        // The lengths have a code too, in which rows of zeros are short.
        let mut said: Vec<(u8, u32, u32)> = Vec::new();
        let mut i = 0;
        while i < lengths.len() {
            let run = lengths[i..].iter().take_while(|l| **l == lengths[i]).count();
            if lengths[i] == 0 && run >= 3 {
                let run = run.min(138);
                said.push(if run <= 10 { (17, run as u32 - 3, 3) } else { (18, run as u32 - 11, 7) });
                i += run;
            } else {
                said.push((lengths[i], 0, 0));
                i += 1;
            }
        }
        let mut counts = [0u32; 19];
        said.iter().for_each(|s| counts[s.0 as usize] += 1);
        // A code with a single symbol has no bits, which readers don't agree on here.
        if counts.iter().filter(|c| **c > 0).count() == 1 {
            counts[if counts[0] == 0 { 0 } else { 1 }] = 1;
        }
        let own = self::lengths(&counts, 7);
        let own_codes = codes(&own);
        const ORDER: [usize; 19] = [17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
        let count = ORDER.iter().rposition(|s| own[*s] > 0).map_or(4, |p| (p + 1).max(4));
        bits.put(count as u32 - 4, 4);
        ORDER[..count].iter().for_each(|s| bits.put(u32::from(own[*s]), 3));
        bits.put(0, 1);
        for (s, extra, n) in said {
            bits.put(own_codes[s as usize], u32::from(own[s as usize]));
            bits.put(extra, n);
        }
        let codes = codes(&lengths);
        Code { lengths, codes }
    }

    fn put(&self, s: usize, bits: &mut Bits) {
        bits.put(self.codes[s], u32::from(self.lengths[s]));
    }
}

enum Token {
    One(Pixel),
    /// Pixels that were there before: how many, and the code of how far back.
    Copy(usize, usize),
}

fn tokens(pixels: &[Pixel], width: usize) -> Vec<Token> {
    let mut out = Vec::new();
    let hash = |i: usize| {
        let (a, b) = (u32::from_le_bytes(pixels[i]), u32::from_le_bytes(pixels[i + 1]));
        (a.wrapping_mul(0x9e37_79b1) ^ b.wrapping_mul(0x85eb_ca6b)) as usize >> 16
    };
    let mut head = vec![usize::MAX; 1 << 16];
    let mut before = vec![usize::MAX; pixels.len()];
    let mut i = 0;
    while i < pixels.len() {
        let (mut best, mut far) = (0, 0);
        if i + 3 < pixels.len() {
            let mut at = head[hash(i)];
            for _ in 0..TRIES {
                if at == usize::MAX || i - at > WINDOW {
                    break;
                }
                let long = pixels[at..].iter().zip(&pixels[i..]).take(LONGEST).take_while(|(a, b)| a == b).count();
                if long > best {
                    (best, far) = (long, i - at);
                }
                at = before[at];
            }
        }
        let step = if best >= 3 {
            let code = if far == width {
                1
            } else if far == 1 {
                2
            } else if far == width + 1 {
                3
            } else if far + 1 == width {
                4
            } else {
                far + 120
            };
            out.push(Token::Copy(best, code));
            best
        } else {
            out.push(Token::One(pixels[i]));
            1
        };
        let last = (i + step).min(pixels.len().saturating_sub(1));
        for (k, b) in before.iter_mut().enumerate().take(last).skip(i) {
            *b = std::mem::replace(&mut head[hash(k)], k);
        }
        i += step;
    }
    out
}

/// Writes pixels with one set of codes. `main` is for the picture, not for what helps to read it.
fn image(pixels: &[Pixel], width: usize, main: bool, bits: &mut Bits) {
    let all = tokens(pixels, width);
    let mut counts = [vec![0u32; 280], vec![0; 256], vec![0; 256], vec![0; 256], vec![0; 40]];
    for t in &all {
        match t {
            Token::One([r, g, b, a]) => [g, r, b, a].into_iter().enumerate().for_each(|(i, v)| counts[i][*v as usize] += 1),
            Token::Copy(long, far) => {
                counts[0][256 + prefix(*long).0] += 1;
                counts[4][prefix(*far).0] += 1;
            }
        }
    }
    bits.put(0, 1);
    if main {
        bits.put(0, 1);
    }
    let codes = counts.map(|c| Code::write(&c, bits));
    for t in &all {
        match t {
            Token::One([r, g, b, a]) => [g, r, b, a].into_iter().enumerate().for_each(|(i, v)| codes[i].put(*v as usize, bits)),
            Token::Copy(long, far) => {
                for (code, base, v) in [(&codes[0], 256, *long), (&codes[4], 0, *far)] {
                    let (s, n, extra) = prefix(v);
                    code.put(base + s, bits);
                    bits.put(extra, n);
                }
            }
        }
    }
}

/// `rgba` has four bytes for each pixel.
pub fn write(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let (w, h) = (width as usize, height as usize);
    if width > 16383 || height > 16383 || w * h == 0 || rgba.len() < w * h * 4 {
        return Err("WebP can't hold more than 16,383 pixels on a side. Pick a smaller size".into());
    }
    let clear = rgba.as_chunks::<4>().0.iter().any(|p| p[3] < 255);
    // Red and blue go mostly with green, so what is left of them is small.
    let less: Vec<Pixel> = rgba.as_chunks::<4>().0[..w * h]
        .iter()
        // What can't be seen need not differ.
        .map(|&[r, g, b, a]| if a == 0 { [0; 4] } else { [r.wrapping_sub(g), g, b.wrapping_sub(g), a] })
        .collect();
    let mut bits = Bits::default();
    bits.put(0x2f, 8);
    bits.put(width - 1, 14);
    bits.put(height - 1, 14);
    bits.put(u32::from(clear), 1);
    bits.put(0, 3);
    bits.put(1, 1);
    bits.put(2, 2);
    // Then each pixel is what its neighbours don't say about it.
    let side = 1usize << BLOCK;
    let (bw, bh) = (w.div_ceil(side), h.div_ceil(side));
    let around = |i: usize| (less[i - 1], less[i - w], less[i - w + 1], less[i - w - 1]);
    let mut modes = Vec::with_capacity(bw * bh);
    let mut rest = vec![[0u8; 4]; w * h];
    for by in 0..bh {
        for bx in 0..bw {
            let inside = || (by * side..((by + 1) * side).min(h)).flat_map(|y| (bx * side..((bx + 1) * side).min(w)).map(move |x| (x, y)));
            let cost = |mode: u8| -> u64 {
                inside()
                    .filter(|(x, y)| *x > 0 && *y > 0)
                    .map(|(x, y)| {
                        let i = y * w + x;
                        let (l, t, tr, tl) = around(i);
                        let g = guess(mode, l, t, tr, tl);
                        (0..4).map(|k| u64::from((less[i][k].wrapping_sub(g[k]) as i8).unsigned_abs())).sum::<u64>()
                    })
                    .sum()
            };
            let mode = (1..14).min_by_key(|m| cost(*m)).unwrap_or(1);
            modes.push([0, mode, 0, 255]);
            for (x, y) in inside() {
                let i = y * w + x;
                let g = match (x, y) {
                    (0, 0) => [0, 0, 0, 255],
                    (_, 0) => less[i - 1],
                    (0, _) => less[i - w],
                    _ => {
                        let (l, t, tr, tl) = around(i);
                        guess(mode, l, t, tr, tl)
                    }
                };
                rest[i] = std::array::from_fn(|k| less[i][k].wrapping_sub(g[k]));
            }
        }
    }
    bits.put(1, 1);
    bits.put(0, 2);
    bits.put(BLOCK - 2, 3);
    image(&modes, bw, false, &mut bits);
    bits.put(0, 1);
    image(&rest, w, true, &mut bits);
    bits.put(0, 7);
    let mut data = bits.out;
    let size = data.len() as u32;
    if data.len() % 2 == 1 {
        data.push(0);
    }
    let mut out = b"RIFF".to_vec();
    out.extend((data.len() as u32 + 12).to_le_bytes());
    out.extend(b"WEBPVP8L");
    out.extend(size.to_le_bytes());
    out.extend(data);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::native::pixels;

    fn same(w: u32, h: u32, rgba: &[u8]) -> usize {
        let file = write(w, h, rgba).unwrap();
        let (rw, rh, read) = pixels(&file, false, None).expect("macOS reads it");
        assert_eq!((rw, rh), (w, h));
        // macOS multiplies colours with their alpha, so what is see-through comes back a little different.
        let off = read.as_chunks::<4>().0.iter().zip(rgba.as_chunks::<4>().0).filter(|(a, b)| b[3] == 255 && a != b || a[3] != b[3]).count();
        assert_eq!(off, 0, "{w}x{h}");
        file.len()
    }

    #[test]
    #[cfg_attr(not(target_os = "macos"), ignore = "later: pictures")]
    fn pictures_come_back_as_they_were() {
        let mut seed = 7u32;
        let mut any = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 24) as u8
        };
        same(1, 1, &[10, 20, 30, 255]);
        same(2, 1, &[10, 20, 30, 255, 10, 20, 30, 255]);
        same(1, 40, &(0..40).flat_map(|i| [i, i * 2, 0, 255]).collect::<Vec<u8>>());
        let noise: Vec<u8> = (0..70 * 33).flat_map(|_| [any(), any(), any(), 255]).collect();
        same(70, 33, &noise);
        let smooth: Vec<u8> = (0..200u32 * 150).flat_map(|i| [(i % 200) as u8, (i / 200) as u8, ((i % 200 + i / 200) / 2) as u8, 255]).collect();
        assert!(same(200, 150, &smooth) < 2_000);
        let clear: Vec<u8> = (0..64u32 * 64).flat_map(|i| [200, 100, 50, if i % 64 < 32 { 255 } else { (i / 64 * 4) as u8 }]).collect();
        same(64, 64, &clear);
        assert!(same(500, 500, &[90, 120, 200, 255].repeat(250_000)) < 400);
        assert!(write(20_000, 1, &[0; 80_000]).is_err());
    }
}
