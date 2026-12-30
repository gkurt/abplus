//! Reads the packed shapes of `EXT_meshopt_compression`, as its specification describes them. `src/meshopt.h` does so on macOS.

struct Packed<'a> {
    rest: &'a [u8],
}

impl<'a> Packed<'a> {
    fn byte(&mut self) -> Option<u8> {
        let (b, rest) = self.rest.split_first()?;
        self.rest = rest;
        Some(*b)
    }

    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (own, rest) = self.rest.split_at_checked(count)?;
        self.rest = rest;
        Some(own)
    }

    fn number(&mut self) -> Option<u32> {
        let mut v = 0u32;
        for shift in (0..35).step_by(7) {
            let b = self.byte()?;
            v |= u32::from(b & 127) << shift;
            if b < 128 {
                break;
            }
        }
        Some(v)
    }

    fn step(&mut self, last: u32) -> Option<u32> {
        self.number().map(|v| last.wrapping_add(signed(v)))
    }
}

/// Even numbers count up, and odd ones down.
fn signed(v: u32) -> u32 {
    v >> 1 ^ (v & 1).wrapping_neg()
}

/// Numbers in groups of 16 that differ little from the ones before them, byte by byte.
pub fn attributes(from: &[u8], count: usize, stride: usize) -> Option<Vec<u8>> {
    let tail = stride.max(32);
    if stride == 0 || stride > 256 || !stride.is_multiple_of(4) || from.len() < 1 + tail || from[0] != 0xa0 {
        return None;
    }
    let mut out = vec![0; count.checked_mul(stride)?];
    let mut last = from[from.len() - stride..].to_vec();
    let mut p = Packed { rest: &from[1..from.len() - tail] };
    let most = ((8192 / stride) & !15).min(256);
    for start in (0..count).step_by(most) {
        let here = most.min(count - start);
        let groups = here.div_ceil(16);
        for (k, last) in last.iter_mut().enumerate() {
            let modes = p.take(groups.div_ceil(4))?;
            for g in 0..groups {
                let mode = modes[g / 4] >> (g % 4 * 2) & 3;
                let mut all = [0; 16];
                match mode {
                    0 => {}
                    3 => all.copy_from_slice(p.take(16)?),
                    _ => {
                        let bits = if mode == 1 { 2 } else { 4 };
                        let (each, top) = (8 / bits, (1u8 << bits) - 1);
                        let small = p.take(bits * 2)?;
                        for (i, out) in all.iter_mut().enumerate() {
                            let v = small[i / each] >> (8 - bits - i % each * bits) & top;
                            *out = if v == top { p.byte()? } else { v };
                        }
                    }
                }
                for (i, v) in all.iter().enumerate().take(here - g * 16) {
                    *last = last.wrapping_add(v >> 1 ^ (v & 1).wrapping_neg());
                    out[(start + g * 16 + i) * stride + k] = *last;
                }
            }
        }
    }
    Some(out)
}

struct Recent {
    edges: [[u32; 2]; 16],
    corners: [u32; 16],
    edge: usize,
    corner: usize,
}

impl Recent {
    fn keep_edge(&mut self, a: u32, b: u32) {
        self.edges[self.edge & 15] = [a, b];
        self.edge += 1;
    }

    fn keep(&mut self, v: u32, on: bool) {
        self.corners[self.corner & 15] = v;
        self.corner += usize::from(on);
    }

    fn corner(&self, back: usize) -> u32 {
        self.corners[self.corner.wrapping_sub(back) & 15]
    }
}

/// The next corner that no triangle had yet.
fn new(next: &mut u32) -> u32 {
    std::mem::replace(next, next.wrapping_add(1))
}

/// Triangles that share edges and corners with those just before them.
pub fn triangles(from: &[u8], count: usize) -> Option<Vec<u32>> {
    if !count.is_multiple_of(3) || from.len() < 1 + count / 3 + 16 || from[0] & 0xfe != 0xe0 {
        return None;
    }
    let (codes, rest) = from[1..].split_at(count / 3);
    let (data, table) = rest.split_at(rest.len() - 16);
    let steps = if from[0] == 0xe1 { 13 } else { 15 };
    let mut p = Packed { rest: data };
    let mut r = Recent { edges: [[u32::MAX; 2]; 16], corners: [u32::MAX; 16], edge: 0, corner: 0 };
    let (mut next, mut last) = (0u32, 0u32);
    let mut out = Vec::with_capacity(count);
    for code in codes.iter().map(|c| usize::from(*c)) {
        let (a, b, c);
        if code < 0xf0 {
            [a, b] = r.edges[r.edge.wrapping_sub(1 + (code >> 4)) & 15];
            let how = code & 15;
            if how < steps {
                c = if how > 0 { r.corner(1 + how) } else { new(&mut next) };
                r.keep(c, how == 0);
            } else {
                last = match how {
                    15 => p.step(last)?,
                    13 => last.wrapping_sub(1),
                    _ => last.wrapping_add(1),
                };
                c = last;
                r.keep(c, true);
            }
        } else {
            let far = code >= 0xfe;
            let more = usize::from(if far { p.byte()? } else { table[code & 15] });
            let (x, y) = (more >> 4, more & 15);
            if far && more == 0 {
                next = 0;
            }
            let mut a1 = if code == 0xff { 0 } else { new(&mut next) };
            let mut b1 = if x > 0 { r.corner(x) } else { new(&mut next) };
            let mut c1 = if y > 0 { r.corner(y) } else { new(&mut next) };
            if code == 0xff {
                last = p.step(last)?;
                a1 = last;
            }
            if far && x == 15 {
                last = p.step(last)?;
                b1 = last;
            }
            if far && y == 15 {
                last = p.step(last)?;
                c1 = last;
            }
            (a, b, c) = (a1, b1, c1);
            r.keep(a, true);
            r.keep(b, x == 0 || far && x == 15);
            r.keep(c, y == 0 || far && y == 15);
            r.keep_edge(b, a);
        }
        r.keep_edge(c, b);
        r.keep_edge(a, c);
        out.extend([a, b, c]);
    }
    Some(out)
}

pub fn indices(from: &[u8], count: usize) -> Option<Vec<u32>> {
    if from.len() < 1 + count + 4 || from[0] & 0xfe != 0xd0 {
        return None;
    }
    let mut p = Packed { rest: &from[1..from.len() - 4] };
    let mut last = [0u32; 2];
    let one = |_| {
        let v = p.number()?;
        let own = &mut last[(v & 1) as usize];
        *own = own.wrapping_add(signed(v >> 1));
        Some(*own)
    };
    (0..count).map(one).collect()
}

/// Directions kept as a point on an eight-sided shape. The fourth number stays.
pub fn directions(all: &mut [u8], stride: usize) {
    let small = stride == 4;
    let top = if small { 127.0 } else { 32767.0 };
    for one in all.chunks_exact_mut(stride) {
        let get = |i: usize| if small { f32::from(one[i] as i8) } else { f32::from(i16::from_le_bytes([one[i * 2], one[i * 2 + 1]])) };
        let (mut x, mut y) = (get(0), get(1));
        let z = get(2) - x.abs() - y.abs();
        let fold = z.min(0.0);
        x += if x >= 0.0 { fold } else { -fold };
        y += if y >= 0.0 { fold } else { -fold };
        let long = (x * x + y * y + z * z).sqrt();
        let by = if long > 0.0 { top / long } else { 0.0 };
        for (i, v) in [x, y, z].into_iter().enumerate() {
            let v = (v * by).round();
            if small {
                one[i] = v as i8 as u8;
            } else {
                one[i * 2..i * 2 + 2].copy_from_slice(&(v as i16).to_le_bytes());
            }
        }
    }
}

/// Turns without their largest number, which follows from the others.
pub fn turns(all: &mut [u8]) {
    for one in all.as_chunks_mut::<8>().0 {
        let q = [0, 1, 2, 3].map(|i| i16::from_le_bytes([one[i * 2], one[i * 2 + 1]]));
        let by = std::f32::consts::FRAC_1_SQRT_2 / f32::from(q[3] | 3);
        let most = (q[3] & 3) as usize;
        let v = [q[0], q[1], q[2]].map(|n| f32::from(n) * by);
        let rest = 1.0 - v.iter().map(|v| v * v).sum::<f32>();
        let mut put = |i: usize, v: f32| one[(i & 3) * 2..(i & 3) * 2 + 2].copy_from_slice(&((v * 32767.0).round() as i16).to_le_bytes());
        (0..3).for_each(|k| put(most + 1 + k, v[k].clamp(-1.0, 1.0)));
        put(most, rest.max(0.0).sqrt());
    }
}

/// Numbers as a power of two and what it is taken by.
pub fn powers(all: &mut [u8]) {
    for one in all.as_chunks_mut::<4>().0 {
        let v = i32::from_le_bytes(*one);
        let f = (f64::from(v << 8 >> 8) * f64::from(v >> 24).exp2()) as f32;
        *one = f.to_le_bytes();
    }
}

#[cfg(test)]
mod tests {
    /// Bytes that are the same each time. Few of them are large, as in real files.
    fn bytes(first: u8, count: usize) -> Vec<u8> {
        let mut now = 7u32;
        let mut next = || {
            now = now.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let v = (now >> 24) as u8;
            if v < 200 { v & 0x11 } else { v }
        };
        std::iter::once(first).chain((1..count).map(|_| next())).collect()
    }

    fn sum(all: impl IntoIterator<Item = u8>) -> u32 {
        all.into_iter().fold(0x811c_9dc5, |s, b| (s ^ u32::from(b)).wrapping_mul(0x0100_0193))
    }

    /// The sums are of what `src/meshopt.h` makes of the same bytes.
    #[test]
    fn packed_shapes_read_as_on_macos() {
        let whole = |all: Option<Vec<u32>>| sum(all.unwrap().into_iter().flat_map(u32::to_le_bytes));
        let shapes = [
            sum(super::attributes(&bytes(0xa0, 9000), 700, 12).unwrap()),
            whole(super::triangles(&bytes(0xe1, 4000), 900)),
            whole(super::indices(&bytes(0xd1, 4000), 900)),
        ];
        assert_eq!(shapes, [0xcf47_13a3, 0x901f_ed8c, 0xeee8_2700]);
        assert!(super::attributes(&bytes(0xa0, 60), 700, 12).is_none());
        assert!(super::triangles(&bytes(0xe1, 60), 900).is_none());
        assert!(super::indices(&bytes(0xa0, 4000), 900).is_none());
    }
}
