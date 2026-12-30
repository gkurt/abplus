//! What is in a font file: its faces, whatever they are packed in, and what they say about themselves.

use std::sync::Arc;

use rune::ExternalFont;
use rune_font::{FontRef, Name, Tag, face_count};

use super::super::{Axis, Face, Feature};
use super::names;
use crate::system::NAME;

/// A font that unpacks to more than this isn't read.
const LARGEST: usize = 256 << 20;
const FACES: u32 = 200;

/// A character, or 0, and its glyph.
pub type Cell = (u32, u16);

/// A font on its way from the worker that read it to the window.
pub struct Read {
    pub font: ExternalFont,
    /// All that the first face has.
    pub cells: Arc<[Cell]>,
}

fn two(b: &[u8], at: usize) -> Option<usize> {
    Some(usize::from(u16::from_be_bytes(*b.get(at..)?.first_chunk()?)))
}

fn four(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_be_bytes(*b.get(at..)?.first_chunk()?) as usize)
}

/// Puts tables together as a font file does.
fn assemble(kind: [u8; 4], mut tables: Vec<([u8; 4], Vec<u8>)>) -> Option<Vec<u8>> {
    tables.sort_by_key(|t| t.0);
    let count = u16::try_from(tables.len()).ok().filter(|n| *n > 0)?;
    let log = count.ilog2();
    let mut out = kind.to_vec();
    for n in [count, 16 << log, log as u16, (count - (1 << log)) * 16] {
        out.extend(n.to_be_bytes());
    }
    let sum = |b: &[u8]| {
        let whole = b.chunks(4).map(|c| u32::from_be_bytes(std::array::from_fn(|i| c.get(i).copied().unwrap_or(0))));
        whole.fold(0, u32::wrapping_add)
    };
    let mut body: Vec<u8> = Vec::new();
    let start = 12 + 16 * tables.len();
    let mut head = None;
    for (tag, bytes) in &mut tables {
        if tag == b"head" {
            // The sum of the whole file goes here at the end.
            bytes.get_mut(8..12)?.fill(0);
            head = Some(start + body.len());
        }
        out.extend(*tag);
        for n in [sum(bytes), (start + body.len()) as u32, bytes.len() as u32] {
            out.extend(n.to_be_bytes());
        }
        body.extend(&*bytes);
        body.resize(body.len().next_multiple_of(4), 0);
    }
    out.extend(body);
    let all = 0xb1b0_afbau32.wrapping_sub(sum(&out));
    out.get_mut(head? + 8..head? + 12)?.copy_from_slice(&all.to_be_bytes());
    Some(out)
}

fn woff(b: &[u8]) -> Option<Vec<u8>> {
    let count = two(b, 12)?;
    let mut room = LARGEST;
    let mut tables = Vec::new();
    for at in (0..count).map(|i| 44 + i * 20) {
        let tag = *b.get(at..)?.first_chunk()?;
        let (from, packed, long) = (four(b, at + 4)?, four(b, at + 8)?, four(b, at + 12)?);
        let bytes = b.get(from..from.checked_add(packed)?)?;
        room = room.checked_sub(long)?;
        let bytes = if packed == long { bytes.to_vec() } else { rune_deflate::decompress_zlib_limit(bytes, long).ok()? };
        if bytes.len() != long {
            return None;
        }
        tables.push((tag, bytes));
    }
    assemble(*b.get(4..)?.first_chunk()?, tables)
}

/// The bytes of a font as TrueType or OpenType has them, or a collection of those.
fn unpacked(b: &[u8]) -> Option<Vec<u8>> {
    match b.get(..4)? {
        b"wOFF" => woff(b),
        b"wOF2" => rune_text_fonts::fonts::woff2::decode_woff2_with_limit(b, LARGEST).ok(),
        _ if b.len() <= LARGEST => Some(b.to_vec()),
        _ => None,
    }
}

/// Whether there is anything to draw in a face.
fn is_whole(f: &FontRef) -> bool {
    let has = |tag: &[u8; 4]| f.table_data(Tag::new(*tag)).is_some_and(|t| !t.is_empty());
    let shapes = has(b"glyf") && has(b"loca") || has(b"CFF ") || has(b"CFF2") || has(b"CBDT") || has(b"sbix") || has(b"EBDT");
    shapes && f.head().is_ok_and(|h| h.units_per_em > 0) && f.hhea().is_ok() && f.maxp().is_ok_and(|m| m.num_glyphs > 0)
}

/// A face as a file of its own. For conversions.
pub fn plain(bytes: &[u8], face: usize) -> Option<Vec<u8>> {
    let all = unpacked(bytes)?;
    let f = FontRef::from_index(&all, u32::try_from(face).ok()?).ok().filter(is_whole)?;
    let table = |t: rune_font::TableRecord| Some((t.tag.to_bytes(), f.table_data(t.tag)?.to_vec()));
    // A signature no longer fits the file.
    let tables: Vec<_> = f.table_records().filter(|t| t.tag.to_bytes() != *b"DSIG").filter_map(table).collect();
    let drawn = tables.iter().any(|t| matches!(&t.0, b"CFF " | b"CFF2"));
    assemble(if drawn { *b"OTTO" } else { [0, 1, 0, 0] }, tables)
}

/// Every character of a face with its glyph, and then the glyphs that no character has.
pub fn cells(f: &FontRef) -> Arc<[Cell]> {
    let count = f.maxp().map_or(0, |m| m.num_glyphs);
    let mut had = vec![false; usize::from(count)];
    let mut out: Vec<Cell> = Vec::new();
    if let Ok(cmap) = f.cmap() {
        for c in (0x20..0xd800).chain(0xe000..0x11_0000) {
            let Some(id) = cmap.map_codepoint(c).map(|g| g.to_u16()).filter(|g| *g > 0 && *g < count) else { continue };
            had[usize::from(id)] = true;
            out.push((c, id));
        }
    }
    out.extend((1..count).filter(|g| !had[usize::from(*g)]).map(|g| (0, g)));
    out.into()
}

fn said(names: Option<&Name>, id: u16) -> Option<String> {
    let text = names?.localized_strings(id).english_or_first()?.to_string();
    let clean: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    Some(clean.trim().to_owned()).filter(|t| !t.is_empty())
}

fn about(f: &FontRef) -> Face {
    let names = f.name().ok();
    let names = names.as_ref();
    let say = |ids: &[u16]| ids.iter().find_map(|id| said(names, *id));
    let mut facts = Vec::new();
    for (name, ids) in [
        ("Family", &[16, 1][..]),
        ("Style", &[17, 2]),
        ("Version", &[5]),
        ("PostScript name", &[6]),
        ("Designer", &[9]),
        ("Maker", &[8]),
        ("About", &[10]),
        ("Copyright", &[0]),
        ("License", &[13]),
    ] {
        facts.extend(say(ids).map(|v| (name, v)));
    }
    let mut axes = Vec::new();
    if let Ok(Some(fvar)) = f.fvar() {
        for a in fvar.axes().filter(|a| !a.is_hidden()).take(64) {
            let (least, usual, most) = (a.min_value.to_f32(), a.default_value.to_f32(), a.max_value.to_f32());
            let name = said(names, a.axis_name_id).unwrap_or_else(|| names::axis(a.tag.to_bytes()));
            if least < most {
                axes.push(Axis { tag: a.tag.to_u32(), name, least, usual: usual.clamp(least, most), most });
            }
        }
    }
    let name = if axes.is_empty() { say(&[4, 16, 1]) } else { say(&[16, 1, 4]) };
    Face {
        name: name.unwrap_or_else(|| "Font without a name".into()),
        facts,
        glyphs: f.maxp().map_or(0, |m| m.num_glyphs.into()),
        axes,
        features: features(f),
    }
}

fn features(f: &FontRef) -> Vec<Feature> {
    let mut tags: Vec<[u8; 4]> = Vec::new();
    for table in [b"GSUB", b"GPOS"].iter().filter_map(|t| f.table_data(Tag::new(**t))) {
        let Some(list) = two(table, 6).and_then(|at| table.get(at..)) else { continue };
        let count = two(list, 0).unwrap_or(0);
        tags.extend((0..count).filter_map(|i| list.get(2 + i * 6..)?.first_chunk::<4>().copied()));
    }
    tags.sort_unstable();
    tags.dedup();
    let one = |tag: [u8; 4]| names::feature(tag).map(|(name, on)| Feature { tag: String::from_utf8_lossy(&tag).into_owned(), name, on });
    tags.into_iter().filter_map(one).collect()
}

impl Read {
    pub fn open(bytes: &[u8]) -> Result<(Read, Vec<Face>), String> {
        let why = || format!("{NAME} can't read this font. It may be damaged");
        let all = unpacked(bytes).ok_or_else(why)?;
        let count = face_count(&all).map_err(|_| why())?.min(FACES);
        let faces: Vec<FontRef> = (0..count).map_while(|i| FontRef::from_index(&all, i).ok().filter(is_whole)).collect();
        let cells = cells(faces.first().ok_or_else(why)?);
        let about = faces.iter().map(about).collect();
        Ok((Read { font: ExternalFont::from_vec(all), cells }, about))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHAPES: &[u8] = include_bytes!("../../../samples/shapes.ttf");

    #[test]
    fn a_font_is_put_together_again() {
        let all = plain(SHAPES, 0).unwrap();
        assert!(plain(SHAPES, 1).is_none());
        let (read, faces) = Read::open(&all).unwrap();
        assert_eq!((faces.len(), &*faces[0].name, faces[0].glyphs), (1, "AB Shapes", 6));
        assert_eq!(read.cells, Read::open(SHAPES).unwrap().0.cells);
        // The sum of the whole file is always this.
        let sum = all.as_chunks::<4>().0.iter().fold(0u32, |s, c| s.wrapping_add(u32::from_be_bytes(*c)));
        assert_eq!(sum, 0xb1b0_afba);
    }

    #[test]
    fn a_collection_has_several_faces() {
        // Two faces that share all their tables.
        let mut all = b"ttcf\0\x01\0\0\0\0\0\x02".to_vec();
        let at = 20u32;
        all.extend([at.to_be_bytes(), at.to_be_bytes()].concat());
        let mut one = SHAPES.to_vec();
        let count = two(SHAPES, 4).unwrap();
        for e in (0..count).map(|i| 12 + i * 16 + 8) {
            let moved = four(SHAPES, e).unwrap() as u32 + at;
            one[e..e + 4].copy_from_slice(&moved.to_be_bytes());
        }
        all.extend(one);
        assert_eq!(Read::open(&all).unwrap().1.len(), 2);
        assert!(plain(&all, 1).is_some() && plain(&all, 2).is_none());
    }
}
