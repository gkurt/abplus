//! Names for people: of characters, glyphs and the features of fonts.

use rune_font::{FontRef, GlyphId};

/// What a character is called in Unicode.
pub fn character(c: u32) -> Option<String> {
    char::from_u32(c).and_then(unicode_names2::name).map(|n| n.to_string())
}

/// What the font calls a glyph.
pub fn glyph(font: &FontRef, id: GlyphId) -> Option<String> {
    let post = font.table_data(rune_font::Tag::new(*b"post"))?;
    let two = |at: usize| post.get(at..at + 2).map(|b| usize::from(u16::from_be_bytes([b[0], b[1]])));
    // The first 258 names are those of the Mac's own fonts, which all have a character.
    if post.get(..4)? != [0, 2, 0, 0] || id.to_usize() >= two(32)? {
        return None;
    }
    let mut skip = two(34 + id.to_usize() * 2)?.checked_sub(258)?;
    let mut rest = post.get(34 + two(32)? * 2..)?;
    loop {
        let (long, more) = rest.split_first()?;
        let (name, more) = more.split_at_checked(usize::from(*long))?;
        if skip == 0 {
            return (!name.is_empty()).then(|| String::from_utf8_lossy(name).into_owned());
        }
        (skip, rest) = (skip - 1, more);
    }
}

pub fn axis(tag: [u8; 4]) -> String {
    match &tag {
        b"wght" => "Weight".into(),
        b"wdth" => "Width".into(),
        b"opsz" => "Optical size".into(),
        b"slnt" => "Slant".into(),
        b"ital" => "Italic".into(),
        _ => String::from_utf8_lossy(&tag).into_owned(),
    }
}

/// Features that scripts need, or that only programs use. Turning them on or off is no choice for a person.
const NEEDED: &[&[u8; 4]] = &[
    b"aalt", b"abvf", b"abvm", b"abvs", b"akhn", b"blwf", b"blwm", b"blws", b"ccmp", b"cfar", b"cjct", b"curs", b"dist", b"dtls", b"fin2", b"fin3",
    b"fina", b"flac", b"half", b"haln", b"init", b"isol", b"ljmo", b"locl", b"ltra", b"ltrm", b"mark", b"med2", b"medi", b"mkmk", b"mset", b"nukt",
    b"pref", b"pres", b"pstf", b"psts", b"rclt", b"rkrf", b"rlig", b"rphf", b"rtla", b"rtlm", b"rvrn", b"size", b"ssty", b"stch", b"tjmo", b"valt",
    b"vert", b"vjmo", b"vatu", b"vkrn", b"vpal", b"vrt2", b"vrtr",
];

const FEATURES: &[(&[u8; 4], &str)] = &[
    (b"afrc", "Alternative Fractions"),
    (b"c2pc", "Petite Capitals From Capitals"),
    (b"c2sc", "Small Capitals From Capitals"),
    (b"calt", "Contextual Alternates"),
    (b"case", "Case-Sensitive Forms"),
    (b"clig", "Contextual Ligatures"),
    (b"cpsp", "Capital Spacing"),
    (b"cswh", "Contextual Swash"),
    (b"dlig", "Discretionary Ligatures"),
    (b"dnom", "Denominators"),
    (b"expt", "Expert Forms"),
    (b"falt", "Final Glyph on Line"),
    (b"frac", "Fractions"),
    (b"fwid", "Full Widths"),
    (b"halt", "Alternate Half Widths"),
    (b"hist", "Historical Forms"),
    (b"hkna", "Horizontal Kana"),
    (b"hlig", "Historical Ligatures"),
    (b"hwid", "Half Widths"),
    (b"jp04", "JIS 2004 Forms"),
    (b"jp78", "JIS 78 Forms"),
    (b"jp83", "JIS 83 Forms"),
    (b"jp90", "JIS 90 Forms"),
    (b"kern", "Kerning"),
    (b"lfbd", "Left Bounds"),
    (b"liga", "Ligatures"),
    (b"lnum", "Lining Figures"),
    (b"mgrk", "Mathematical Greek"),
    (b"nalt", "Annotation Forms"),
    (b"numr", "Numerators"),
    (b"onum", "Old-Style Figures"),
    (b"opbd", "Optical Bounds"),
    (b"ordn", "Ordinals"),
    (b"ornm", "Ornaments"),
    (b"palt", "Proportional Alternate Widths"),
    (b"pcap", "Petite Capitals"),
    (b"pkna", "Proportional Kana"),
    (b"pnum", "Proportional Figures"),
    (b"pwid", "Proportional Widths"),
    (b"rand", "Randomize"),
    (b"rtbd", "Right Bounds"),
    (b"ruby", "Ruby Forms"),
    (b"salt", "Stylistic Alternates"),
    (b"sinf", "Scientific Inferiors"),
    (b"smcp", "Small Capitals"),
    (b"smpl", "Simplified Forms"),
    (b"subs", "Subscript"),
    (b"sups", "Superscript"),
    (b"swsh", "Swash"),
    (b"titl", "Titling"),
    (b"tnam", "Traditional Name Forms"),
    (b"tnum", "Tabular Figures"),
    (b"trad", "Traditional Forms"),
    (b"twid", "Third Widths"),
    (b"unic", "Unicase"),
    (b"vhal", "Alternate Vertical Half Metrics"),
    (b"zero", "Slashed Zero"),
];

/// The name of a feature, and whether it is on by itself. `None` for one that is no choice.
pub fn feature(tag: [u8; 4]) -> Option<(String, bool)> {
    if NEEDED.contains(&&tag) || !tag.iter().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let on = matches!(&tag, b"calt" | b"clig" | b"kern" | b"liga");
    let text = String::from_utf8_lossy(&tag).into_owned();
    let number = text[2..].parse::<u32>().ok();
    let name = match (&tag[..2], number) {
        (b"ss", Some(n)) => format!("Stylistic Set {n}"),
        (b"cv", Some(n)) => format!("Character Variant {n}"),
        _ => FEATURES.iter().find(|f| *f.0 == tag).map_or(text, |f| f.1.to_owned()),
    };
    Some((name, on))
}
