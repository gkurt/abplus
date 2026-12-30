//! The letters of marks and fields. PDF's own fonts lack those of many languages, so the font of the app goes into the file, with
//! only the letters that are used.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, LazyLock};

use rune_font::{FontRef, GlyphId};

use super::draft::Draft;
use super::object::{Data, Dict, Obj};

/// The name of the font in the resources of an appearance.
pub const NAME: &str = "AbF";

/// Parts of a letter that is made of others.
const DEEPEST: usize = 8;

pub struct Face {
    bytes: Arc<[u8]>,
    /// Units for the size of a letter.
    em: f64,
    /// Above and below the line, for a size of 1.
    pub up: f64,
    pub down: f64,
}

pub static FACE: LazyLock<Face> = LazyLock::new(|| {
    let bytes = rune_text_fonts::fonts::default_fonts::native_inter_bytes(0).clone();
    let font = FontRef::from_data(&bytes).expect("the font of the app is whole");
    let (em, h) = (f64::from(font.head().expect("it has a head").units_per_em), font.hhea().expect("it has lines"));
    Face { em, up: f64::from(h.ascender) / em, down: -f64::from(h.descender) / em, bytes }
});

impl Face {
    fn font(&self) -> FontRef<'_> {
        FontRef::from_data(&self.bytes).expect("it was read before")
    }

    fn glyph(&self, c: char) -> Option<u16> {
        self.font().cmap().ok()?.map(c).map(GlyphId::to_u16).filter(|g| *g != 0)
    }

    /// The characters of `text` that the font has no letters for.
    pub fn missing(&self, text: &str) -> BTreeSet<char> {
        text.chars().filter(|c| !c.is_control() && self.glyph(*c).is_none()).collect()
    }

    /// The width of `text` at a size of 1.
    pub fn wide(&self, text: &str) -> f64 {
        let font = self.font();
        let Ok(h) = font.hmtx() else { return 0.0 };
        text.chars().map(|c| f64::from(h.advance(GlyphId::new(self.glyph(c).unwrap_or(0))).unwrap_or(0))).sum::<f64>() / self.em
    }

    /// `text` as it is shown in the content of a page.
    pub fn shown(&self, text: &str) -> String {
        let codes: String = text.chars().map(|c| format!("{:04X}", self.glyph(c).unwrap_or(0))).collect();
        format!("<{codes}> Tj")
    }

    /// `text` in lines no wider than `wide` at a size of 1, broken between words where that is possible.
    pub fn lines(&self, text: &str, wide: f64) -> Vec<String> {
        let mut out = Vec::new();
        for whole in text.replace("\r\n", "\n").split(['\n', '\r']) {
            let (mut line, mut room) = (String::new(), wide);
            for word in whole.split_inclusive(' ') {
                let w = self.wide(word.trim_end());
                if w > room && !line.is_empty() {
                    out.push(std::mem::take(&mut line));
                    room = wide;
                }
                if w <= wide {
                    line += word;
                    room -= self.wide(word);
                    continue;
                }
                for c in word.chars() {
                    let w = self.wide(c.encode_utf8(&mut [0; 4]));
                    if w > room && !line.is_empty() {
                        out.push(std::mem::take(&mut line));
                        room = wide;
                    }
                    line.push(c);
                    room -= w;
                }
            }
            out.push(line);
        }
        out
    }

    /// The font with only these letters. They keep their numbers.
    fn cut(&self, glyphs: &BTreeSet<u16>) -> Vec<u8> {
        let font = self.font();
        let table = |name: &[u8; 4]| font.table_data(rune_font::Tag::new(*name)).unwrap_or_default();
        let (glyf, loca) = (table(b"glyf"), table(b"loca"));
        let long = font.head().is_ok_and(|h| h.index_to_loc_format != 0);
        let two = |b: &[u8], at: usize| b.get(at..at + 2).map_or(0, |b| usize::from(u16::from_be_bytes([b[0], b[1]])));
        let start = |g: usize| if long { two(loca, g * 4) << 16 | two(loca, g * 4 + 2) } else { two(loca, g * 2) * 2 };
        let outline = |g: u16| glyf.get(start(g.into())..start(usize::from(g) + 1)).unwrap_or_default();
        let mut all = glyphs.clone();
        all.insert(0);
        let mut todo: Vec<(u16, usize)> = all.iter().map(|g| (*g, 0)).collect();
        while let Some((g, depth)) = todo.pop() {
            let o = outline(g);
            if o.first().is_none_or(|b| *b < 0x80) || depth > DEEPEST {
                continue;
            }
            // It is made of others. Each has its flags and number, and then where it goes.
            let mut at = 10;
            loop {
                let (flags, part) = (two(o, at), two(o, at + 2) as u16);
                if all.insert(part) {
                    todo.push((part, depth + 1));
                }
                at += if flags & 1 != 0 { 8 } else { 6 };
                at += if flags & 8 != 0 {
                    2
                } else if flags & 0x40 != 0 {
                    4
                } else if flags & 0x80 != 0 {
                    8
                } else {
                    0
                };
                if flags & 0x20 == 0 || at >= o.len() {
                    break;
                }
            }
        }
        // What comes after the last one is left out.
        let count = usize::from(*all.last().unwrap_or(&0)) + 1;
        let (mut new_glyf, mut new_loca) = (Vec::new(), Vec::new());
        for g in 0..count {
            new_loca.extend((new_glyf.len() as u32).to_be_bytes());
            if all.contains(&(g as u16)) {
                new_glyf.extend(outline(g as u16));
                new_glyf.resize(new_glyf.len().next_multiple_of(4), 0);
            }
        }
        new_loca.extend((new_glyf.len() as u32).to_be_bytes());
        let metrics = font.hmtx().ok();
        let widths = (0..count).flat_map(|g| {
            let m = metrics.as_ref().and_then(|h| h.h_metrics(GlyphId::new(g as u16))).unwrap_or_default();
            [m.0.to_be_bytes(), m.1.to_be_bytes()].concat()
        });
        let put = |name: &[u8; 4], at: usize, value: u16| {
            let mut t = table(name).to_vec();
            if let Some(b) = t.get_mut(at..at + 2) {
                b.copy_from_slice(&value.to_be_bytes());
            }
            t
        };
        let mut head = put(b"head", 50, 1);
        head[8..12].fill(0);
        let tables: BTreeMap<[u8; 4], Vec<u8>> = [
            (*b"head", head),
            (*b"hhea", put(b"hhea", 34, count as u16)),
            (*b"maxp", put(b"maxp", 4, count as u16)),
            (*b"hmtx", widths.collect()),
            (*b"loca", new_loca),
            (*b"glyf", new_glyf),
        ]
        .into_iter()
        .chain([*b"cvt ", *b"fpgm", *b"prep"].map(|n| (n, table(&n).to_vec())))
        .filter(|(_, t)| !t.is_empty())
        .collect();
        join(&tables)
    }
}

/// Writes a TrueType file of these tables.
fn join(tables: &BTreeMap<[u8; 4], Vec<u8>>) -> Vec<u8> {
    let n = tables.len() as u16;
    let power = n.ilog2() as u16;
    let mut out =
        [0x0001_0000u32.to_be_bytes().to_vec(), [n, 16 << power, power, n * 16 - (16 << power)].iter().flat_map(|v| v.to_be_bytes()).collect()]
            .concat();
    let mut body = Vec::new();
    let from = 12 + tables.len() * 16;
    let sum = |b: &[u8]| b.chunks(4).fold(0u32, |s, c| s.wrapping_add((0..4).fold(0, |n, i| n << 8 | u32::from(*c.get(i).unwrap_or(&0)))));
    for (name, t) in tables {
        out.extend(name);
        out.extend([sum(t), (from + body.len()) as u32, t.len() as u32].iter().flat_map(|v| v.to_be_bytes()));
        body.extend(t);
        body.resize(body.len().next_multiple_of(4), 0);
    }
    out.extend(body);
    let whole = 0xb1b0_afba_u32.wrapping_sub(sum(&out));
    let head = tables.keys().position(|k| k == b"head").map(|i| 12 + i * 16 + 8);
    if let Some(at) = head {
        let head = u32::from_be_bytes([out[at], out[at + 1], out[at + 2], out[at + 3]]) as usize;
        out[head + 8..head + 12].copy_from_slice(&whole.to_be_bytes());
    }
    out
}

/// The font in a draft: its object, and the characters that it has.
#[derive(Clone, Default)]
pub struct Letters {
    num: Option<u32>,
    used: BTreeSet<char>,
}

impl Draft {
    /// Resources with the font, which gets the letters of `text`.
    pub fn letters(&mut self, text: &str) -> Dict {
        let had = self.letters.used.len();
        self.letters.used.extend(text.chars().filter(|c| FACE.glyph(*c).is_some()));
        let num = match self.letters.num {
            Some(n) => n,
            None => {
                let n = self.reserve();
                (0..4).for_each(|_| _ = self.reserve());
                n
            }
        };
        if self.letters.num.replace(num).is_none() || had < self.letters.used.len() {
            self.put_font(num);
        }
        Dict::default().with("Font", Obj::Dict(Dict::default().with(NAME, Obj::Ref(num, 0))))
    }

    fn put_font(&mut self, num: u32) {
        let glyphs: BTreeMap<u16, char> = self.letters.used.iter().rev().filter_map(|c| Some((FACE.glyph(*c)?, *c))).collect();
        let thousand = |v: f64| Obj::Int((v * 1000.0).round() as i64);
        // A font with parts of its letters has six capitals before its name.
        let name = Obj::name("ABPLUS+Inter-Regular");
        let widths = glyphs.iter().flat_map(|(g, c)| [Obj::Int((*g).into()), Obj::List(vec![thousand(FACE.wide(c.encode_utf8(&mut [0; 4])))])]);
        let descendant = Dict::default()
            .with("Type", Obj::name("Font"))
            .with("Subtype", Obj::name("CIDFontType2"))
            .with("BaseFont", name.clone())
            .with(
                "CIDSystemInfo",
                Obj::Dict(
                    Dict::default().with("Registry", Obj::words("Adobe")).with("Ordering", Obj::words("Identity")).with("Supplement", Obj::Int(0)),
                ),
            )
            .with("CIDToGIDMap", Obj::name("Identity"))
            .with("DW", Obj::Int(0))
            .with("W", Obj::List(widths.collect()))
            .with("FontDescriptor", Obj::Ref(num + 2, 0));
        let descriptor = Dict::default()
            .with("Type", Obj::name("FontDescriptor"))
            .with("FontName", name.clone())
            .with("Flags", Obj::Int(4))
            .with("FontBBox", Obj::List([-0.8, -0.3, 2.6, 1.1].map(thousand).to_vec()))
            .with("ItalicAngle", Obj::Int(0))
            .with("Ascent", thousand(FACE.up))
            .with("Descent", thousand(-FACE.down))
            .with("CapHeight", Obj::Int(728))
            .with("StemV", Obj::Int(80))
            .with("FontFile2", Obj::Ref(num + 3, 0));
        // What each letter means, for searching and copying.
        let mut map = String::from(
            "/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /Adobe-Identity-UCS def /CMapType 2 def\n\
             1 begincodespacerange <0000> <FFFF> endcodespacerange\n",
        );
        let all: Vec<_> = glyphs.iter().collect();
        for part in all.chunks(100) {
            map += &format!("{} beginbfchar\n", part.len());
            for (g, c) in part {
                let units: String = c.encode_utf16(&mut [0; 2]).iter().map(|u| format!("{u:04X}")).collect();
                map += &format!("<{g:04X}> <{units}>\n");
            }
            map += "endbfchar\n";
        }
        map += "endcmap CMapName currentdict /CMap defineresource pop end end";
        let file = FACE.cut(&glyphs.keys().copied().collect());
        let pack = |d: Dict, b: &[u8]| Obj::Stream(d.with("Filter", Obj::name("FlateDecode")), Data::new(rune_deflate::compress_zlib(b, 6)));
        let whole = Dict::default()
            .with("Type", Obj::name("Font"))
            .with("Subtype", Obj::name("Type0"))
            .with("BaseFont", name)
            .with("Encoding", Obj::name("Identity-H"))
            .with("DescendantFonts", Obj::List(vec![Obj::Ref(num + 1, 0)]))
            .with("ToUnicode", Obj::Ref(num + 4, 0));
        self.set(num, Obj::Dict(whole));
        self.set(num + 1, Obj::Dict(descendant));
        self.set(num + 2, Obj::Dict(descriptor));
        self.set(num + 3, pack(Dict::default().with("Length1", Obj::Int(file.len() as i64)), &file));
        self.set(num + 4, pack(Dict::default(), map.as_bytes()));
    }
}
