//! Writes ZIP files, which many formats are inside, and the compression that they and fonts use.

use std::io::Write;

const DEFLATE: i32 = 0x205;
const BROTLI: i32 = 0xb02;

unsafe extern "C" {
    fn compression_encode_buffer(to: *mut u8, room: usize, from: *const u8, size: usize, scratch: *mut u8, how: i32) -> usize;
    #[link_name = "crc32"]
    fn z_crc32(crc: usize, bytes: *const u8, length: u32) -> usize;
}

pub fn crc(bytes: &[u8]) -> u32 {
    // zlib counts in 32 bits.
    bytes.chunks(1 << 30).fold(0, |c, b| unsafe { z_crc32(c, b.as_ptr(), b.len() as u32) }) as u32
}

fn packed(bytes: &[u8], how: i32) -> Option<Vec<u8>> {
    let mut out = vec![0; bytes.len() + bytes.len() / 8 + 1024];
    // SAFETY: both buffers are as long as they say, and without scratch space it takes its own.
    let size = unsafe { compression_encode_buffer(out.as_mut_ptr(), out.len(), bytes.as_ptr(), bytes.len(), std::ptr::null_mut(), how) };
    out.truncate(size);
    (size > 0).then_some(out)
}

pub fn deflate(bytes: &[u8]) -> Option<Vec<u8>> {
    packed(bytes, DEFLATE)
}

pub fn brotli(bytes: &[u8]) -> Option<Vec<u8>> {
    packed(bytes, BROTLI)
}

/// With the frame that zlib puts around it, as in a web font.
pub fn zlib(bytes: &[u8]) -> Option<Vec<u8>> {
    let (mut a, mut b) = (1u32, 0u32);
    for part in bytes.chunks(5552) {
        for &x in part {
            a += u32::from(x);
            b += a;
        }
        (a, b) = (a % 65521, b % 65521);
    }
    Some([&[0x78, 0x9c], &*deflate(bytes)?, &(b << 16 | a).to_be_bytes()].concat())
}

pub fn gzip(bytes: &[u8]) -> Option<Vec<u8>> {
    let head = [0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff];
    Some([&head, &*deflate(bytes)?, &crc(bytes).to_le_bytes(), &(bytes.len() as u32).to_le_bytes()].concat())
}

#[derive(Default)]
pub struct Zip {
    out: Vec<u8>,
    list: Vec<u8>,
    count: u16,
}

impl Zip {
    pub fn add(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        // Pictures are packed already.
        let small = deflate(bytes).filter(|d| d.len() < bytes.len());
        self.put(name, bytes, small)
    }

    /// As it is, which some formats want for their first file.
    pub fn store(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.put(name, bytes, None)
    }

    fn put(&mut self, name: &str, bytes: &[u8], small: Option<Vec<u8>>) -> Result<(), String> {
        let (method, body) = small.as_deref().map_or((0u16, bytes), |s| (8, s));
        let at = u32::try_from(self.out.len()).ok().filter(|_| self.out.len() + body.len() < u32::MAX as usize && bytes.len() < u32::MAX as usize);
        let at = at.ok_or("The file would be larger than 4 GB, which its format can't hold")?;
        self.count = self.count.checked_add(1).ok_or("There are more files than its format can hold")?;
        let mut same = Vec::new();
        for n in [20, 0x800, method, 0, 0x21] {
            same.extend(n.to_le_bytes());
        }
        for n in [crc(bytes), body.len() as u32, bytes.len() as u32] {
            same.extend(n.to_le_bytes());
        }
        same.extend((name.len() as u16).to_le_bytes());
        same.extend([0, 0]);
        self.out.extend(b"PK\x03\x04");
        self.out.extend(&same);
        self.out.extend(name.as_bytes());
        self.out.extend(body);
        self.list.extend(b"PK\x01\x02\x14\0");
        self.list.extend(&same);
        self.list.extend([0; 10]);
        self.list.extend(at.to_le_bytes());
        self.list.extend(name.as_bytes());
        Ok(())
    }

    pub fn finish(mut self) -> Vec<u8> {
        let at = self.out.len() as u32;
        self.out.extend(&self.list);
        self.out.extend(b"PK\x05\x06\0\0\0\0");
        for n in [self.count; 2] {
            self.out.extend(n.to_le_bytes());
        }
        let _ = self.out.write_all(&(self.list.len() as u32).to_le_bytes());
        self.out.extend(at.to_le_bytes());
        self.out.extend([0, 0]);
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Listing, unpack};

    #[test]
    fn what_is_packed_comes_back() {
        let long = "one two three ".repeat(9000);
        let mut z = Zip::default();
        z.store("mimetype", b"a/b").unwrap();
        z.add("dir/ü.txt", long.as_bytes()).unwrap();
        z.add("empty", b"").unwrap();
        let file = z.finish();
        assert!(file.len() < 2000);
        let list = Listing::read(&file).unwrap();
        let read = |i: usize| {
            let mut out = Vec::new();
            unpack(&file, true, &list.members[i], &mut out).unwrap();
            out
        };
        assert_eq!(list.members.iter().map(|m| &*m.path).collect::<Vec<_>>(), ["mimetype", "dir/ü.txt", "empty"]);
        assert_eq!((read(0), read(1), read(2)), (b"a/b".to_vec(), long.into_bytes(), Vec::new()));
        assert_eq!(crc(b"123456789"), 0xcbf4_3926);
        assert!(zlib(b"abc").unwrap().ends_with(&0x024d_0127u32.to_be_bytes()));
    }
}
