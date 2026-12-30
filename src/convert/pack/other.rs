pub use rune_deflate::crc32 as crc;

pub use crate::core::brotli;

pub fn deflate(bytes: &[u8]) -> Option<Vec<u8>> {
    Some(rune_deflate::compress_raw(bytes, 6))
}
