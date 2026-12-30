//! What a film or sound says about itself, for people: its tracks and its tags. MP3, FLAC, Ogg, WAV and AIFF have readers here, and
//! `media/film.rs` and the core read the others.

use super::photo::{be, le};
use super::{Cover, Group};
use crate::core::Bytes;
use crate::media::film::{Film, Kind, Track, language};
use crate::media::{self, clock, speakers};
use crate::web::archive::latin;

/// Tags longer than this are cut.
const LONGEST: usize = 2000;
const MOST: usize = 2000;

#[derive(Debug, Default)]
pub struct Tags {
    pub all: Vec<(String, String)>,
    pub cover: Option<Cover>,
    pub place: Option<(f64, f64)>,
}

impl Tags {
    pub fn say(&mut self, name: &str, what: &str) {
        let what = media::subtitles::tidy(what).split_whitespace().collect::<Vec<_>>().join(" ");
        if !what.is_empty() && self.all.len() < 200 && !self.all.iter().any(|t| t.0 == name) {
            self.all.push((name.to_owned(), what.chars().take(LONGEST).collect()));
        }
    }

    fn picture(&mut self, bytes: &[u8]) {
        let known = bytes.starts_with(b"\xff\xd8\xff") || bytes.starts_with(b"\x89PNG");
        if self.cover.is_none() && known && bytes.len() < 20 << 20 {
            self.cover = Some(Cover(bytes.into()));
        }
    }

    /// Tags by the names of Vorbis and Matroska.
    pub fn named(&mut self, key: &str, what: &str) {
        let name = match &*key.to_ascii_uppercase() {
            "TITLE" => "Title",
            "ARTIST" => "Artist",
            "ALBUM" => "Album",
            "ALBUMARTIST" | "ALBUM_ARTIST" => "Album artist",
            "DATE" | "DATE_RELEASED" | "YEAR" => "Date",
            "GENRE" => "Genre",
            "TRACKNUMBER" | "PART_NUMBER" | "TRACK" => "Track",
            "DISCNUMBER" => "Disc",
            "COMPOSER" => "Composer",
            "DIRECTOR" => "Director",
            "COMMENT" | "DESCRIPTION" | "SYNOPSIS" => "Comment",
            "COPYRIGHT" => "Copyright",
            "MAKER" => "Camera maker",
            "CAMERA" => "Camera",
            "TAKEN" => "Taken",
            "BPM" => "Beats a minute",
            "LANGUAGE" => "Language",
            "ENCODER" | "ENCODED_BY" | "ENCODED-BY" | "WRITING_APP" => "Made with",
            _ => return,
        };
        self.say(name, what);
    }
}

pub fn read(file: &Bytes, path: &std::path::Path, seconds: Option<f64>) -> (Vec<Group>, Tags) {
    let mut film = Film::read(file);
    let mut tags = Tags::default();
    for (name, what) in std::mem::take(&mut film.tags) {
        tags.named(&name, &what);
    }
    tags.place = film.place;
    if let Some(c) = film.cover.take().and_then(|r| file.get(r)) {
        tags.picture(c);
    }
    let plain = film.tracks.is_empty();
    match &**file {
        [b'I', b'D', b'3', ..] => id3(file, &mut tags),
        [b'f', b'L', b'a', b'C', ..] => flac(file, &mut film, &mut tags),
        [b'O', b'g', b'g', b'S', ..] => ogg(file, &mut tags),
        [b'R', b'I', b'F', b'F', ..] => riff(file, &mut film, &mut tags),
        [b'F', b'O', b'R', b'M', ..] => aiff(file, &mut tags),
        _ => {}
    }
    old_id3(file, &mut tags);
    if film.tracks.is_empty() && plain {
        film.tracks.extend(media::sound_of(path));
        if let Some(t) = film.tracks.first().filter(|t| t.rate > 0 && file.starts_with(b"OggS")) {
            film.seconds = ogg_samples(file) as f64 / f64::from(if t.codec == "Opus" { 48_000 } else { t.rate });
        }
    }
    let seconds = seconds.filter(|s| *s > 0.0).or(Some(film.seconds).filter(|s| *s > 0.0));
    let cover = tags.cover.as_ref().map_or(0, |c| c.0.len());
    let mut whole = Group::new(if film.of(Kind::Video).next().is_some() { "Video" } else { "Sound" });
    if let Some(s) = seconds {
        whole.say("Length", clock(s));
        whole.say("Bit rate", rate((file.len() - cover) as f64 * 8.0 / s));
    }
    if let Some(date) = film.date.filter(|d| *d > 0) {
        whole.say("Made on", super::when(date));
    }
    if !film.chapters.is_empty() {
        whole.say("Chapters", film.chapters.len().to_string());
    }
    let mut out = vec![whole];
    let several = |kind: Kind| film.of(kind).count() > 1;
    let mut seen = [0; 3];
    for t in film.tracks.iter().take(100) {
        let (name, i) = match t.kind {
            Kind::Video => ("Picture", 0),
            Kind::Sound => ("Sound track", 1),
            Kind::Text => ("Subtitles", 2),
            Kind::Other => continue,
        };
        seen[i] += 1;
        let title = if several(t.kind) { format!("{name} {}", seen[i]) } else { name.to_owned() };
        out.push(track(t, title, seconds));
    }
    (out.into_iter().filter(|g| !g.rows.is_empty()).collect(), tags)
}

fn track(t: &Track, title: String, seconds: Option<f64>) -> Group {
    let mut g = Group::new(title);
    g.say("Codec", &t.codec);
    if t.size.0 > 0 && t.kind == Kind::Video {
        g.say("Size", format!("{} × {} pixels", t.size.0, t.size.1));
    }
    if t.fps > 0.0 {
        g.say("Pictures a second", format!("{}", (t.fps * 100.0).round() / 100.0));
    }
    if t.kind == Kind::Video {
        g.say("Colours", colour(t.colour).unwrap_or_default());
    }
    if t.rate > 0 && t.kind == Kind::Sound {
        g.say("Samples a second", format!("{} kHz", f64::from(t.rate) / 1000.0));
    }
    if t.channels > 0 && t.kind == Kind::Sound {
        g.say("Channels", speakers(t.channels));
    }
    if t.bits > 0 && matches!(&*t.codec, "PCM" | "FLAC" | "Apple Lossless") {
        g.say("Bits a sample", t.bits.to_string());
    }
    if let Some(s) = seconds.filter(|_| t.bytes > 0) {
        g.say("Bit rate", rate(t.bytes as f64 * 8.0 / s));
    }
    g.say("Language", language(&t.language).unwrap_or_default());
    g.say("Name", &t.name);
    g
}

fn rate(bits: f64) -> String {
    if bits >= 1e6 { format!("{:.1} Mbit/s", bits / 1e6) } else { format!("{:.0} kbit/s", bits / 1e3) }
}

/// Colours by the numbers of ITU-T H.273: primaries, transfer and matrix.
pub fn colour([primaries, transfer, _]: [u8; 3]) -> Option<String> {
    let space = match primaries {
        1 => "Rec. 709",
        5 | 6 => "Rec. 601",
        9 => "Rec. 2020",
        11 => "DCI-P3",
        12 => "Display P3",
        _ => "",
    };
    let light = match transfer {
        16 => "HDR (PQ)",
        18 => "HDR (HLG)",
        _ => "",
    };
    let all: Vec<&str> = [light, space].into_iter().filter(|p| !p.is_empty()).collect();
    (!all.is_empty()).then(|| all.join(", "))
}

// Tags -------------------------------------------------------------------------------------------

/// The tags at the start of MP3 files.
fn id3(b: &[u8], out: &mut Tags) {
    let (Some(version), Some(flags)) = (b.get(3).copied(), b.get(5).copied()) else { return };
    let seven = |b: &[u8], at: usize| Some(b.get(at..at + 4)?.iter().fold(0usize, |all, x| all << 7 | usize::from(x & 127)));
    let Some(size) = seven(b, 6) else { return };
    let mut all = b[10..(10 + size).min(b.len())].to_vec();
    // Zeros were put after some bytes so that old players don't take them for sound.
    if flags & 0x80 != 0 && version < 4 {
        let mut last = 0;
        all.retain(|c| {
            let keep = last != 0xff || *c != 0;
            last = *c;
            keep
        });
    }
    let old = version == 2;
    let (name_len, head) = if old { (3, 6) } else { (4, 10) };
    let mut at = 0;
    if flags & 0x40 != 0 && !old {
        at = if version == 4 { seven(&all, 0).unwrap_or(0) } else { be(&all, 0, 4).unwrap_or(0) as usize + 4 };
    }
    for _ in 0..MOST {
        let Some(name) = all.get(at..at + name_len).filter(|n| n[0] != 0) else { break };
        let size = match version {
            2 => be(&all, at + 3, 3).map(|n| n as usize),
            4 => seven(&all, at + 4),
            _ => be(&all, at + 4, 4).map(|n| n as usize),
        };
        let Some(part) = size.and_then(|s| all.get(at + head..(at + head).checked_add(s)?)) else { break };
        let say = match name {
            b"TIT2" | b"TT2" => "Title",
            b"TPE1" | b"TP1" => "Artist",
            b"TALB" | b"TAL" => "Album",
            b"TPE2" | b"TP2" => "Album artist",
            b"TDRC" | b"TYER" | b"TYE" | b"TDRL" => "Date",
            b"TRCK" | b"TRK" => "Track",
            b"TPOS" | b"TPA" => "Disc",
            b"TCON" | b"TCO" => "Genre",
            b"TCOM" | b"TCM" => "Composer",
            b"TCOP" | b"TCR" => "Copyright",
            b"TBPM" | b"TBP" => "Beats a minute",
            b"TSSE" | b"TSS" | b"TENC" => "Made with",
            _ => "",
        };
        if let Some((how, words)) = part.split_first() {
            if !say.is_empty() {
                let words = id3_text(*how, words).trim_matches('\0').replace('\0', ", ");
                out.say(say, &if say == "Genre" { genre(&words) } else { words });
            } else if matches!(name, b"APIC" | b"PIC") {
                // After its type and a description. The start of the picture is easier to find than their ends.
                let start = part.windows(3).take(1000).position(|w| w == b"\xff\xd8\xff" || w == b"\x89PN");
                out.picture(start.map_or(&[], |s| &part[s..]));
            } else if matches!(name, b"COMM" | b"COM") {
                let words = id3_text(*how, words.get(3..).unwrap_or_default());
                // The first part is a name for the comment, mostly empty.
                if let Some(("", said)) = words.split_once('\0') {
                    out.say("Comment", said);
                }
            }
        }
        at += head + size.unwrap_or(0);
    }
}

fn id3_text(how: u8, b: &[u8]) -> String {
    let b = &b[..b.len().min(LONGEST * 4)];
    match how {
        1 | 2 => {
            let small = b.starts_with(b"\xff\xfe");
            let units = b.as_chunks::<2>().0.iter().map(|c| if small { u16::from_le_bytes(*c) } else { u16::from_be_bytes(*c) });
            String::from_utf16_lossy(&units.filter(|u| *u != 0xfeff && *u != 0xfffe).collect::<Vec<_>>())
        }
        3 => String::from_utf8_lossy(b).into_owned(),
        _ => latin(b),
    }
}

/// Older tags have a number for the kind of music.
fn genre(words: &str) -> String {
    const NAMES: [&str; 32] = [
        "Blues",
        "Classic Rock",
        "Country",
        "Dance",
        "Disco",
        "Funk",
        "Grunge",
        "Hip-Hop",
        "Jazz",
        "Metal",
        "New Age",
        "Oldies",
        "Other",
        "Pop",
        "R&B",
        "Rap",
        "Reggae",
        "Rock",
        "Techno",
        "Industrial",
        "Alternative",
        "Ska",
        "Death Metal",
        "Pranks",
        "Soundtrack",
        "Euro-Techno",
        "Ambient",
        "Trip-Hop",
        "Vocal",
        "Jazz+Funk",
        "Fusion",
        "Trance",
    ];
    let number = words.trim_start_matches('(').split(')').next().and_then(|n| n.parse::<usize>().ok());
    number.and_then(|n| NAMES.get(n)).map_or(words.to_owned(), |n| (*n).to_owned())
}

/// The oldest kind of tag, at the end.
fn old_id3(b: &[u8], out: &mut Tags) {
    let Some(t) = b.len().checked_sub(128).map(|at| &b[at..]).filter(|t| t.starts_with(b"TAG")) else { return };
    for (name, r) in [("Title", 3..33), ("Artist", 33..63), ("Album", 63..93), ("Date", 93..97)] {
        out.say(name, latin(&t[r]).split('\0').next().unwrap_or_default());
    }
}

fn flac(b: &[u8], film: &mut Film, out: &mut Tags) {
    let mut at = 4;
    while let (Some(kind), Some(len)) = (b.get(at), be(b, at + 1, 3)) {
        let Some(part) = b.get(at + 4..at + 4 + len as usize) else { break };
        match kind & 127 {
            0 => {
                let bits = be(part, 10, 8).unwrap_or(0);
                let mut t = Track::new(1, Kind::Sound);
                (t.codec, t.rate) = ("FLAC".into(), (bits >> 44) as u32);
                (t.channels, t.bits) = ((bits >> 41 & 7) as u32 + 1, (bits >> 36 & 31) as u32 + 1);
                if t.rate > 0 {
                    film.seconds = (bits & 0xf_ffff_ffff) as f64 / f64::from(t.rate);
                }
                film.tracks.push(t);
            }
            4 => vorbis(part, out),
            6 => {
                let kind = be(part, 4, 4).unwrap_or(0) as usize + 8;
                let words = kind.checked_add(4).and_then(|k| k.checked_add(be(part, kind, 4)? as usize));
                out.picture(words.and_then(|w| part.get(w.checked_add(20)?..)).unwrap_or_default());
            }
            _ => {}
        }
        at += 4 + len as usize;
        if kind & 128 != 0 {
            break;
        }
    }
}

/// `NAME=value`, each with its length before it.
fn vorbis(b: &[u8], out: &mut Tags) {
    let Some(maker) = le(b, 0, 4).map(|n| n as usize) else { return };
    let count = le(b, maker.saturating_add(4), 4).unwrap_or(0).min(MOST as u64);
    let mut at = maker.saturating_add(8);
    for _ in 0..count {
        let Some(one) = le(b, at, 4).and_then(|len| b.get(at + 4..(at + 4).checked_add(len as usize)?)) else { break };
        at += 4 + one.len();
        // A picture in letters would be long, and is left out.
        if let Some((name, what)) = String::from_utf8_lossy(&one[..one.len().min(LONGEST * 4)]).split_once('=') {
            out.named(name, what);
        }
    }
}

/// The last page says how many samples there are up to its end.
fn ogg_samples(b: &[u8]) -> u64 {
    let from = b.len().saturating_sub(70_000);
    let last = b[from..].windows(4).rposition(|w| w == b"OggS");
    last.and_then(|at| le(b, from + at + 6, 8)).filter(|n| *n < 1 << 48).unwrap_or(0)
}

fn ogg(b: &[u8], out: &mut Tags) {
    // The second packet has the tags. It can go over several pages.
    let (mut at, mut packet, mut number) = (0, Vec::new(), 0);
    while b.get(at..at + 4) == Some(b"OggS") && packet.len() < 4 << 20 {
        let count = usize::from(b.get(at + 26).copied().unwrap_or(0));
        let Some(sizes) = b.get(at + 27..at + 27 + count) else { return };
        let mut from = at + 27 + count;
        for size in sizes {
            let Some(part) = b.get(from..from + usize::from(*size)) else { return };
            from += part.len();
            if number == 1 {
                packet.extend_from_slice(part);
            }
            if *size < 255 {
                number += 1;
                if number == 2 {
                    let start = match packet.first() {
                        Some(b'O') => 8,
                        // FLAC in Ogg has the head of its own block.
                        Some(0x04 | 0x84) => 4,
                        _ => 7,
                    };
                    return vorbis(packet.get(start..).unwrap_or_default(), out);
                }
            }
        }
        at = from;
    }
}

fn riff(b: &[u8], film: &mut Film, out: &mut Tags) {
    let mut at = 12;
    let mut steps = 0;
    while let (Some(kind), Some(len)) = (b.get(at..at + 4), le(b, at + 4, 4)) {
        steps += 1;
        let start = at + 8;
        let part = &b[start.min(b.len())..start.saturating_add(len as usize).min(b.len())];
        match kind {
            b"LIST" if part.starts_with(b"INFO") => {
                let mut i = 4;
                while let (Some(name), Some(len)) = (part.get(i..i + 4), le(part, i + 4, 4)) {
                    let Some(words) = part.get(i + 8..(i + 8).saturating_add(len as usize)) else { break };
                    let words = String::from_utf8(words.to_vec()).unwrap_or_else(|_| latin(words));
                    let say = match name {
                        b"INAM" => "Title",
                        b"IART" => "Artist",
                        b"IPRD" => "Album",
                        b"ICRD" => "Date",
                        b"IGNR" => "Genre",
                        b"ICMT" => "Comment",
                        b"ICOP" => "Copyright",
                        b"ISFT" => "Made with",
                        _ => "",
                    };
                    if !say.is_empty() {
                        out.say(say, words.trim_matches('\0'));
                    }
                    i += 8 + len as usize + (len as usize & 1);
                }
            }
            b"id3 " | b"ID3 " => id3(part, out),
            b"fmt " if b.get(8..12) == Some(b"WAVE") => {
                let n = |at: usize, count: usize| le(part, at, count).unwrap_or(0) as u32;
                let mut t = Track::new(1, Kind::Sound);
                t.codec = match if n(0, 2) == 0xfffe { n(24, 2) } else { n(0, 2) } {
                    1 | 3 => "PCM",
                    2 | 17 => "ADPCM",
                    6 => "A-law",
                    7 => "µ-law",
                    0x55 => "MP3",
                    _ => "Another codec",
                }
                .into();
                (t.channels, t.rate, t.bits) = (n(2, 2), n(4, 4), n(14, 2));
                film.tracks.push(t);
            }
            _ => {}
        }
        if steps > MOST {
            break;
        }
        at = start.saturating_add(len as usize).saturating_add(len as usize & 1);
    }
}

fn aiff(b: &[u8], out: &mut Tags) {
    let mut at = 12;
    for _ in 0..MOST {
        let (Some(kind), Some(len)) = (b.get(at..at + 4), be(b, at + 4, 4)) else { break };
        let part = b.get(at + 8..(at + 8).saturating_add(len as usize)).unwrap_or_default();
        match kind {
            b"NAME" => out.say("Title", &latin(&part[..part.len().min(LONGEST)])),
            b"AUTH" => out.say("Artist", &latin(&part[..part.len().min(LONGEST)])),
            b"ANNO" => out.say("Comment", &latin(&part[..part.len().min(LONGEST)])),
            b"(c) " => out.say("Copyright", &latin(&part[..part.len().min(LONGEST)])),
            b"ID3 " => id3(part, out),
            _ => {}
        }
        at = (at + 8).saturating_add(len as usize).saturating_add(len as usize & 1);
    }
}
