//! Finds what would take too much memory before a page is drawn. The renderer unpacks whatever a file has, so a small file could
//! ask for more than the computer has.

use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};

use hayro::hayro_syntax::Filter;
use hayro::hayro_syntax::object::{MaybeRef, Object, ObjectIdentifier, Stream};
use hayro::hayro_syntax::page::Page;
use regex::bytes::Regex;
use rune_deflate::ZlibInflater;

/// The most that a stream may unpack to.
const MOST: usize = 256 << 20;
/// A byte of zlib is at most this many.
const FLATE: usize = 1032;
/// Pixels of a picture.
const PIXELS: u64 = 200_000_000;
/// Objects of a page that are looked at.
const OBJECTS: usize = 200_000;
/// These lead away from the page.
const AWAY: [&str; 10] = ["Parent", "P", "Dest", "A", "AA", "B", "Popup", "IRT", "Metadata", "PieceInfo"];

pub const TOO_MUCH: &str = "This page unpacks to more than can be shown";
const TOO_LARGE: &str = "This page has a picture that is too large to show";

/// The objects that have been looked at, for all pages of a file.
#[derive(Default)]
pub struct Guard(Mutex<HashSet<ObjectIdentifier>>);

impl Guard {
    pub fn check(&self, page: &Page<'_>) -> Result<(), &'static str> {
        let mut seen = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let mut found = Vec::new();
        let mut open: Vec<MaybeRef<Object<'_>>> = page.raw().entries().filter(|(k, _)| !AWAY.contains(&k.as_str())).map(|(_, v)| v).collect();
        for _ in 0..OBJECTS {
            let Some(next) = open.pop() else { break };
            let object = match next {
                MaybeRef::NotRef(o) => o,
                MaybeRef::Ref(r) => {
                    let id = r.into();
                    if !seen.insert(id) {
                        continue;
                    }
                    found.push(id);
                    let Some(o) = page.xref().get::<Object<'_>>(id) else { continue };
                    o
                }
            };
            let dict = match object {
                Object::Array(a) => {
                    // A list of numbers has nothing in it to look at.
                    open.extend(a.raw_iter().filter(|o| !matches!(o, MaybeRef::NotRef(Object::Number(_)))));
                    continue;
                }
                Object::Stream(s) => {
                    if let Err(why) = stream(&s) {
                        // Another page with it has to find it again.
                        found.iter().for_each(|id| _ = seen.remove(id));
                        return Err(why);
                    }
                    s.dict().clone()
                }
                Object::Dict(d) => d,
                _ => continue,
            };
            open.extend(dict.entries().filter(|(k, _)| !AWAY.contains(&k.as_str())).map(|(_, v)| v));
        }
        Ok(())
    }
}

fn stream(s: &Stream<'_>) -> Result<(), &'static str> {
    let filters = s.filters();
    let number = |long: &str, short: &str| s.dict().get::<u32>(long).or_else(|| s.dict().get::<u32>(short)).unwrap_or(0);
    let large = |w: u32, h: u32| u64::from(w) * u64::from(h) > PIXELS;
    if large(number("Width", "W"), number("Height", "H")) {
        return Err(TOO_LARGE);
    }
    let raw = s.raw_data();
    if filters.is_empty() || filters[..] == [Filter::FlateDecode] && raw.len() * FLATE <= MOST {
        return Ok(());
    }
    let mut data = raw.into_owned();
    for (i, f) in filters.iter().enumerate() {
        let most = match f {
            Filter::AsciiHexDecode => {
                data = from_hex(&data);
                continue;
            }
            Filter::Ascii85Decode => {
                data = from_85(&data);
                continue;
            }
            Filter::DctDecode | Filter::JpxDecode => {
                let size = if *f == Filter::DctDecode { jpeg(&data) } else { jpeg_2000(&data) };
                return if size.is_some_and(|(w, h)| large(w, h)) { Err(TOO_LARGE) } else { Ok(()) };
            }
            Filter::FlateDecode if data.len() * FLATE > MOST => unpacked(&data),
            Filter::FlateDecode => data.len() * FLATE,
            // Old files have pictures of some megabytes in these.
            Filter::LzwDecode | Filter::RunLengthDecode => data.len() * 16,
            _ => return Ok(()),
        };
        let more = i + 1 < filters.len();
        if most > MOST || more && *f != Filter::FlateDecode {
            return Err(TOO_MUCH);
        }
        if more {
            data = inflate(&data);
        }
    }
    Ok(())
}

/// Whether the parts that a file is read from unpack to something that fits.
pub fn opens(file: &[u8]) -> bool {
    static PARTS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"/(?:ObjStm|XRef)\b").expect("a valid expression"));
    static START: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"stream\r?\n").expect("a valid expression"));
    static END: LazyLock<Regex> = LazyLock::new(|| Regex::new("endstream").expect("a valid expression"));
    PARTS.find_iter(file).all(|m| {
        let near = &file[m.end()..file.len().min(m.end() + 4096)];
        let Some(from) = START.find(near).map(|s| m.end() + s.end()) else { return true };
        let to = END.find(&file[from..]).map_or(file.len(), |e| from + e.start());
        (to - from) * FLATE <= MOST || unpacked(&file[from..to]) <= MOST
    })
}

/// How long the data is once it is unpacked. Stops counting a little after the most.
fn unpacked(data: &[u8]) -> usize {
    let mut count = 0;
    each_part(data, |part| count += part.len());
    count
}

fn inflate(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    each_part(data, |part| out.extend_from_slice(part));
    out
}

fn each_part(data: &[u8], mut each: impl FnMut(&[u8])) {
    let mut z = ZlibInflater::new_with_limit(MOST as u64 + (1 << 20));
    let (mut at, mut count, mut room) = (0, 0, vec![0; 64 << 10]);
    while let Ok(step) = z.decompress(&data[at..], &mut room) {
        each(&room[..step.written]);
        at += step.consumed;
        count += step.written;
        if step.done || count > MOST || step.written == 0 && step.consumed == 0 {
            break;
        }
    }
}

fn from_hex(data: &[u8]) -> Vec<u8> {
    let digits: Vec<u8> = data.iter().take_while(|b| **b != b'>').filter_map(|b| (*b as char).to_digit(16)).map(|d| d as u8).collect();
    digits.chunks(2).map(|c| c[0] << 4 | c.get(1).unwrap_or(&0)).collect()
}

fn from_85(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() / 5 * 4);
    let (mut sum, mut count) = (0u32, 0);
    for b in data {
        match b {
            b'z' if count == 0 => out.extend([0; 4]),
            b'!'..=b'u' => {
                sum = sum.wrapping_mul(85).wrapping_add(u32::from(b - b'!'));
                count += 1;
                if count == 5 {
                    out.extend(sum.to_be_bytes());
                    (sum, count) = (0, 0);
                }
            }
            b'~' => break,
            _ => {}
        }
    }
    if count > 1 {
        (count..5).for_each(|_| sum = sum.wrapping_mul(85).wrapping_add(84));
        out.extend(&sum.to_be_bytes()[..count - 1]);
    }
    out
}

/// Width and height of a JPEG, which can be others than the PDF says.
fn jpeg(data: &[u8]) -> Option<(u32, u32)> {
    let two = |at: usize| Some(u32::from(*data.get(at)?) << 8 | u32::from(*data.get(at + 1)?));
    let mut at = 2;
    loop {
        if *data.get(at)? != 0xff {
            return None;
        }
        match *data.get(at + 1)? {
            0xff => at += 1,
            0xc4 | 0xc8 | 0xcc => at += 2 + two(at + 2)? as usize,
            0xc0..=0xcf => return Some((two(at + 7)?, two(at + 5)?)),
            0xd0..=0xd9 | 0x01 => at += 2,
            _ => at += 2 + two(at + 2)? as usize,
        }
    }
}

fn jpeg_2000(data: &[u8]) -> Option<(u32, u32)> {
    // The start of the picture itself: its marker and the one for its size.
    let at = data.windows(4).take(1 << 20).position(|w| w == [0xff, 0x4f, 0xff, 0x51])?;
    let four = |at: usize| Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?));
    Some((four(at + 8)?, four(at + 12)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_are_undone() {
        assert_eq!(from_hex(b"48 65 6C6c 6F7>zz"), b"Hellop");
        assert_eq!(from_85(b"87cURD]i,\"Ebo80~>"), b"Hello World!");
        assert_eq!(from_85(b"z"), [0; 4]);
        let packed = rune_deflate::compress_zlib(&vec![7; 3 << 20], 6);
        assert_eq!((unpacked(&packed), inflate(&packed).len()), (3 << 20, 3 << 20));
        assert_eq!(jpeg(include_bytes!("../../edit/pdf/dot.jpg")).map(|(w, h)| w > 0 && h > 0), Some(true));
    }

    #[test]
    fn a_file_that_unpacks_to_too_much_is_refused() {
        let bomb = rune_deflate::compress_zlib(&vec![0; MOST + (2 << 20)], 9);
        let file = |kind: &str| [format!("1 0 obj <</Type/{kind}/Length 9>>stream\n").as_bytes(), &bomb, b"\nendstream"].concat();
        assert!(!opens(&file("ObjStm")) && !opens(&file("XRef")) && opens(&file("Other")));
    }
}
