//! MD5, SHA-1 and SHA-256, which tell whether two files are the same.

use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;

/// Follows a sum that is being made.
#[derive(Default)]
pub struct Progress {
    pub stop: AtomicBool,
    pub done: AtomicU64,
}

/// The three sums of a file in hexadecimal digits. `told` runs now and then.
pub fn of_file(path: &Path, progress: &Progress, told: &dyn Fn()) -> Result<[String; 3], String> {
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    let (mut md5, mut sha1, mut sha256) = (Md5::new(), Sha1::new(), Sha256::new());
    let mut piece = vec![0; 4 << 20];
    loop {
        if progress.stop.load(Ordering::Relaxed) {
            return Err("Stopped".into());
        }
        let mut full = 0;
        while full < piece.len() {
            match file.read(&mut piece[full..]).map_err(|e| e.to_string())? {
                0 => break,
                n => full += n,
            }
        }
        let now = &piece[..full];
        if full < 1 << 16 {
            md5.push(now);
            sha1.push(now);
            sha256.push(now);
        } else {
            thread::scope(|s| {
                s.spawn(|| md5.push(now));
                s.spawn(|| sha1.push(now));
                sha256.push(now);
            });
        }
        progress.done.fetch_add(full as u64, Ordering::Relaxed);
        told();
        if full < piece.len() {
            break;
        }
    }
    Ok([md5.end(), sha1.end(), sha256.end()])
}

/// The name that desktops of Linux give to the small picture of an address.
#[cfg(target_os = "linux")]
pub fn md5(text: &str) -> String {
    let mut sum = Md5::new();
    sum.push(text.as_bytes());
    sum.end()
}

/// What the three have in common: blocks of 64 bytes, with the count of bits at the end.
struct Sum<const N: usize> {
    state: [u32; N],
    rest: Vec<u8>,
    size: u64,
    /// MD5 writes its numbers from the small end.
    small: bool,
    step: fn(&mut [u32; N], &[u8; 64]),
}

type Md5 = Sum<4>;
type Sha1 = Sum<5>;
type Sha256 = Sum<8>;

const START: [u32; 5] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476, 0xc3d2_e1f0];

impl<const N: usize> Sum<N> {
    fn with(state: [u32; N], small: bool, step: fn(&mut [u32; N], &[u8; 64])) -> Self {
        Sum { state, rest: Vec::new(), size: 0, small, step }
    }

    fn push(&mut self, mut bytes: &[u8]) {
        self.size = self.size.wrapping_add(bytes.len() as u64);
        if !self.rest.is_empty() {
            let (first, more) = bytes.split_at(bytes.len().min(64 - self.rest.len()));
            self.rest.extend_from_slice(first);
            bytes = more;
            let Ok(block) = <&[u8; 64]>::try_from(&self.rest[..]) else { return };
            (self.step)(&mut self.state, block);
            self.rest.clear();
        }
        let (blocks, rest) = bytes.as_chunks::<64>();
        blocks.iter().for_each(|b| (self.step)(&mut self.state, b));
        self.rest.extend_from_slice(rest);
    }

    fn end(mut self) -> String {
        let bits = self.size.wrapping_mul(8);
        let zeros = (119 - self.rest.len() % 64) % 64;
        let mut last = vec![0x80];
        last.resize(1 + zeros, 0);
        last.extend(if self.small { bits.to_le_bytes() } else { bits.to_be_bytes() });
        self.push(&last);
        let small = self.small;
        self.state.iter().flat_map(|w| if small { w.to_le_bytes() } else { w.to_be_bytes() }).map(|b| format!("{b:02x}")).collect()
    }
}

impl Md5 {
    fn new() -> Self {
        Sum::with([START[0], START[1], START[2], START[3]], true, |state, block| {
            const TURNS: [[u32; 4]; 4] = [[7, 12, 17, 22], [5, 9, 14, 20], [4, 11, 16, 23], [6, 10, 15, 21]];
            let words: [u32; 16] = std::array::from_fn(|i| u32::from_le_bytes([block[i * 4], block[i * 4 + 1], block[i * 4 + 2], block[i * 4 + 3]]));
            let [mut a, mut b, mut c, mut d] = *state;
            for i in 0..64 {
                let (f, at) = match i / 16 {
                    0 => (b & c | !b & d, i),
                    1 => (d & b | !d & c, (5 * i + 1) % 16),
                    2 => (b ^ c ^ d, (3 * i + 5) % 16),
                    _ => (c ^ (b | !d), 7 * i % 16),
                };
                let sum = a.wrapping_add(f).wrapping_add(SINES[i]).wrapping_add(words[at]);
                (a, d, c, b) = (d, c, b, b.wrapping_add(sum.rotate_left(TURNS[i / 16][i % 4])));
            }
            for (s, n) in state.iter_mut().zip([a, b, c, d]) {
                *s = s.wrapping_add(n);
            }
        })
    }
}

impl Sha1 {
    fn new() -> Self {
        Sum::with(START, false, |state, block| {
            let mut w = [0u32; 80];
            for i in 0..16 {
                w[i] = u32::from_be_bytes([block[i * 4], block[i * 4 + 1], block[i * 4 + 2], block[i * 4 + 3]]);
            }
            for i in 16..80 {
                w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
            }
            let [mut a, mut b, mut c, mut d, mut e] = *state;
            for (i, word) in w.iter().enumerate() {
                let (f, k) = match i / 20 {
                    0 => (b & c | !b & d, 0x5a82_7999),
                    1 => (b ^ c ^ d, 0x6ed9_eba1),
                    2 => (b & c | b & d | c & d, 0x8f1b_bcdc),
                    _ => (b ^ c ^ d, 0xca62_c1d6u32),
                };
                let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*word);
                (e, d, c, b, a) = (d, c, b.rotate_left(30), a, t);
            }
            for (s, n) in state.iter_mut().zip([a, b, c, d, e]) {
                *s = s.wrapping_add(n);
            }
        })
    }
}

impl Sha256 {
    fn new() -> Self {
        let state = [0x6a09_e667, 0xbb67_ae85, 0x3c6e_f372, 0xa54f_f53a, 0x510e_527f, 0x9b05_688c, 0x1f83_d9ab, 0x5be0_cd19];
        Sum::with(state, false, |state, block| {
            let mut w = [0u32; 64];
            for i in 0..16 {
                w[i] = u32::from_be_bytes([block[i * 4], block[i * 4 + 1], block[i * 4 + 2], block[i * 4 + 3]]);
            }
            for i in 16..64 {
                let a = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
                let b = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
                w[i] = w[i - 16].wrapping_add(a).wrapping_add(w[i - 7]).wrapping_add(b);
            }
            let mut v = *state;
            for i in 0..64 {
                let [a, b, c, d, e, f, g, h] = v;
                let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
                let t1 = h.wrapping_add(s1).wrapping_add(e & f ^ !e & g).wrapping_add(ROOTS[i]).wrapping_add(w[i]);
                let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
                let t2 = s0.wrapping_add(a & b ^ a & c ^ b & c);
                v = [t1.wrapping_add(t2), a, b, c, d.wrapping_add(t1), e, f, g];
            }
            for (s, n) in state.iter_mut().zip(v) {
                *s = s.wrapping_add(n);
            }
        })
    }
}

/// From the sine of 1 to 64.
#[rustfmt::skip]
const SINES: [u32; 64] = [
    0xd76a_a478, 0xe8c7_b756, 0x2420_70db, 0xc1bd_ceee, 0xf57c_0faf, 0x4787_c62a, 0xa830_4613, 0xfd46_9501,
    0x6980_98d8, 0x8b44_f7af, 0xffff_5bb1, 0x895c_d7be, 0x6b90_1122, 0xfd98_7193, 0xa679_438e, 0x49b4_0821,
    0xf61e_2562, 0xc040_b340, 0x265e_5a51, 0xe9b6_c7aa, 0xd62f_105d, 0x0244_1453, 0xd8a1_e681, 0xe7d3_fbc8,
    0x21e1_cde6, 0xc337_07d6, 0xf4d5_0d87, 0x455a_14ed, 0xa9e3_e905, 0xfcef_a3f8, 0x676f_02d9, 0x8d2a_4c8a,
    0xfffa_3942, 0x8771_f681, 0x6d9d_6122, 0xfde5_380c, 0xa4be_ea44, 0x4bde_cfa9, 0xf6bb_4b60, 0xbebf_bc70,
    0x289b_7ec6, 0xeaa1_27fa, 0xd4ef_3085, 0x0488_1d05, 0xd9d4_d039, 0xe6db_99e5, 0x1fa2_7cf8, 0xc4ac_5665,
    0xf429_2244, 0x432a_ff97, 0xab94_23a7, 0xfc93_a039, 0x655b_59c3, 0x8f0c_cc92, 0xffef_f47d, 0x8584_5dd1,
    0x6fa8_7e4f, 0xfe2c_e6e0, 0xa301_4314, 0x4e08_11a1, 0xf753_7e82, 0xbd3a_f235, 0x2ad7_d2bb, 0xeb86_d391,
];
/// From the cube roots of the first 64 primes.
#[rustfmt::skip]
const ROOTS: [u32; 64] = [
    0x428a_2f98, 0x7137_4491, 0xb5c0_fbcf, 0xe9b5_dba5, 0x3956_c25b, 0x59f1_11f1, 0x923f_82a4, 0xab1c_5ed5,
    0xd807_aa98, 0x1283_5b01, 0x2431_85be, 0x550c_7dc3, 0x72be_5d74, 0x80de_b1fe, 0x9bdc_06a7, 0xc19b_f174,
    0xe49b_69c1, 0xefbe_4786, 0x0fc1_9dc6, 0x240c_a1cc, 0x2de9_2c6f, 0x4a74_84aa, 0x5cb0_a9dc, 0x76f9_88da,
    0x983e_5152, 0xa831_c66d, 0xb003_27c8, 0xbf59_7fc7, 0xc6e0_0bf3, 0xd5a7_9147, 0x06ca_6351, 0x1429_2967,
    0x27b7_0a85, 0x2e1b_2138, 0x4d2c_6dfc, 0x5338_0d13, 0x650a_7354, 0x766a_0abb, 0x81c2_c92e, 0x9272_2c85,
    0xa2bf_e8a1, 0xa81a_664b, 0xc24b_8b70, 0xc76c_51a3, 0xd192_e819, 0xd699_0624, 0xf40e_3585, 0x106a_a070,
    0x19a4_c116, 0x1e37_6c08, 0x2748_774c, 0x34b0_bcb5, 0x391c_0cb3, 0x4ed8_aa4a, 0x5b9c_ca4f, 0x682e_6ff3,
    0x748f_82ee, 0x78a5_636f, 0x84c8_7814, 0x8cc7_0208, 0x90be_fffa, 0xa450_6ceb, 0xbef9_a3f7, 0xc671_78f2,
];

#[cfg(test)]
mod tests {
    use super::*;

    fn all(bytes: &[u8]) -> [String; 3] {
        let (mut a, mut b, mut c) = (Md5::new(), Sha1::new(), Sha256::new());
        for p in bytes.chunks(37) {
            a.push(p);
            b.push(p);
            c.push(p);
        }
        [a.end(), b.end(), c.end()]
    }

    #[test]
    fn sums_are_those_of_the_standards() {
        assert_eq!(
            all(b"abc"),
            [
                "900150983cd24fb0d6963f7d28e17f72",
                "a9993e364706816aba3e25717850c26c9cd0d89d",
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
            ]
        );
        assert_eq!(all(b"")[0], "d41d8cd98f00b204e9800998ecf8427e");
        let long = vec![b'a'; 1_000_000];
        assert_eq!(
            all(&long),
            [
                "7707d6ae4e027c70eea2a935c2296f21",
                "34aa973cd4c4daa4f61eeb2bdbad27316534016f",
                "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
            ]
        );
        // Every length around the end of a block.
        for n in 50..70 {
            let mut whole = Sha256::new();
            whole.push(&long[..n]);
            assert_eq!(whole.end(), all(&long[..n])[2]);
        }
    }

    #[test]
    fn a_file_is_summed_and_can_be_stopped() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/dot.png");
        let p = Progress::default();
        assert_eq!(of_file(&path, &p, &|| ()).unwrap(), all(&std::fs::read(&path).unwrap()));
        assert_eq!(p.done.load(Ordering::Relaxed), std::fs::metadata(&path).unwrap().len());
        p.stop.store(true, Ordering::Relaxed);
        assert!(of_file(&path, &p, &|| ()).is_err());
    }
}
