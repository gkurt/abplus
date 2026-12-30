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
