//! What documents, books and fonts say about themselves.

use super::Group;
use super::markup::value;
use super::photo::be;
use crate::book::{epub, markup};
use crate::core::{Listing, unpack};
use crate::view::thousands;
use crate::web::archive::latin;

/// Facts in XML are small. More is damage.
const LARGEST: u64 = 4 << 20;

pub fn office(file: &[u8]) -> Option<Group> {
    let list = Listing::read(file).ok().filter(|l| l.zip)?;
    let part = |name: &str| {
        let m = list.members.iter().find(|m| m.path == name && m.size < LARGEST)?;
        let mut out = Vec::new();
        unpack(file, true, m, &mut out).ok()?;
        Some(markup::text(&out))
    };
    let mut g = Group::new("Document");
    let mut say = |xml: &str, names: &[(&str, &str)]| {
        for (name, say) in names {
            // Some programs write a count of 0 instead of counting.
            let Some(v) = value(xml, name).filter(|v| v != "0") else { continue };
            let date = say.contains("on") && v.contains('T');
            let number = v.parse::<usize>().ok().filter(|_| !matches!(*say, "Title" | "Subject" | "Version"));
            g.say(say, if date { v.trim_end_matches('Z').replacen('T', " ", 1) } else { number.map_or(v, thousands) });
        }
    };
    if let Some(xml) = part("docProps/core.xml") {
        say(
            &xml,
            &[
                ("dc:title", "Title"),
                ("dc:subject", "Subject"),
                ("dc:creator", "Author"),
                ("cp:lastModifiedBy", "Last changed by"),
                ("dcterms:created", "Made on"),
                ("dcterms:modified", "Changed on"),
                ("cp:keywords", "Keywords"),
                ("dc:description", "Comment"),
            ],
        );
    }
    if let Some(xml) = part("docProps/app.xml") {
        say(&xml, &[("Application", "Made with"), ("Company", "Company"), ("Pages", "Pages"), ("Slides", "Slides"), ("Words", "Words")]);
    }
    if let Some(xml) = part("meta.xml") {
        say(
            &xml,
            &[
                ("dc:title", "Title"),
                ("dc:subject", "Subject"),
                ("meta:initial-creator", "Author"),
                ("dc:creator", "Last changed by"),
                ("meta:creation-date", "Made on"),
                ("dc:date", "Changed on"),
                ("meta:generator", "Made with"),
                ("meta:page-count", "Pages"),
                ("meta:word-count", "Words"),
            ],
        );
    }
    (!g.rows.is_empty()).then_some(g)
}

pub fn book(file: &[u8]) -> Option<Group> {
    let b = epub::read(file).ok()?;
    let mut g = Group::new("Book");
    g.say("Title", &b.title);
    g.say("Author", &b.author);
    let list = Listing::read(file).ok()?;
    let opf = list.members.iter().find(|m| m.path.to_lowercase().ends_with(".opf") && m.size < LARGEST);
    let mut xml = Vec::new();
    if opf.is_some_and(|m| unpack(file, true, m, &mut xml).is_ok()) {
        let xml = markup::text(&xml);
        for (name, say) in [("dc:publisher", "Publisher"), ("dc:date", "Date"), ("dc:language", "Language"), ("dc:rights", "Copyright")] {
            let v = value(&xml, name).unwrap_or_default();
            g.say(say, if say == "Language" { crate::media::film::language(&v).unwrap_or_default() } else { v });
        }
    }
    g.say("Chapters", thousands(b.chapters.len()));
    g.say("Words", thousands(b.chapters.iter().map(|c| c.words.split_whitespace().count()).sum()));
    Some(g)
}

/// The names in a TrueType or OpenType font.
pub fn font(b: &[u8]) -> Option<Group> {
    let start = if b.starts_with(b"ttcf") { be(b, 12, 4)? as usize } else { 0 };
    let table = |name: &[u8; 4]| {
        let at = (0..be(b, start + 4, 2)?.min(200) as usize).map(|i| start + 12 + i * 16).find(|at| b.get(*at..*at + 4) == Some(name))?;
        b.get(be(b, at + 8, 4)? as usize..)
    };
    let names = table(b"name")?;
    let mut g = Group::new("Font");
    let words = be(names, 4, 2)? as usize;
    let find = |id: u64| {
        let one = |i: usize| {
            let at = 6 + i * 12;
            let n = |j: usize| be(names, at + j * 2, 2);
            if n(3)? != id || (n(0)? == 3 && n(2)? != 0x409) {
                return None;
            }
            let from = words + n(5)? as usize;
            let part = names.get(from..from + n(4)? as usize)?;
            let wide = || String::from_utf16_lossy(&part.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c)).collect::<Vec<_>>());
            Some((n(0)?, if n(0)? == 1 { latin(part) } else { wide() }))
        };
        (0..be(names, 2, 2)?.min(2000) as usize).filter_map(one).max_by_key(|n| n.0).map(|n| n.1)
    };
    let all = [(1, "Family"), (2, "Style"), (5, "Version"), (6, "PostScript name"), (9, "Designer"), (8, "Maker"), (0, "Copyright"), (13, "License")];
    for (id, name) in all {
        g.say(name, find(id).unwrap_or_default());
    }
    if let Some(count) = table(b"maxp").and_then(|m| be(m, 4, 2)) {
        g.say("Glyphs", thousands(count as usize));
    }
    (!g.rows.is_empty()).then_some(g)
}
