//! What a film or sound says about itself: its tracks, chapters and subtitles. The core reads Matroska and AVI, and this reads MP4 and
//! QuickTime. It also hides all but one of the sounds of an MP4 file, for players that only take the first.

use std::ops::Range;
use std::sync::Arc;

use rune::ByteStream;

use super::subtitles::{self, Cue, Line};
use crate::core::{self, Doc};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Video,
    Sound,
    Text,
    Other,
}

/// How the text of a track is written.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Words {
    Srt,
    Ass,
    Vtt,
    /// The kind that is only in MP4 files.
    Timed,
    /// Subtitles that are pictures.
    Pictures,
    #[default]
    Unknown,
}

#[derive(Clone, Debug)]
pub struct Track {
    pub id: u64,
    pub kind: Kind,
    /// The name of its codec for people.
    pub codec: String,
    /// Its four characters in an MP4 file, or 0.
    #[cfg(windows)]
    pub code: u32,
    pub words: Words,
    /// A code such as `eng`, `en` or `pt-BR`, or nothing.
    pub language: String,
    pub name: String,
    /// The file says that this one comes first.
    pub preferred: bool,
    pub forced: bool,
    pub sealed: bool,
    pub size: (u32, u32),
    /// Pictures in a second.
    pub fps: f64,
    pub rate: u32,
    pub channels: u32,
    pub bits: u32,
    /// Primaries, transfer and matrix by the numbers of ITU-T H.273, 2 when not known.
    pub colour: [u8; 3],
    /// The styles of its subtitles.
    pub setup: Vec<u8>,
    /// How much of the file it takes, or 0 when the file doesn't say.
    pub bytes: u64,
}

impl Track {
    pub fn new(id: u64, kind: Kind) -> Track {
        Track {
            id,
            kind,
            codec: String::new(),
            #[cfg(windows)]
            code: 0,
            words: Words::Unknown,
            language: String::new(),
            name: String::new(),
            preferred: false,
            forced: false,
            sealed: false,
            size: (0, 0),
            fps: 0.0,
            rate: 0,
            channels: 0,
            bits: 0,
            colour: [2; 3],
            setup: Vec::new(),
            bytes: 0,
        }
    }

    /// `French · Signs`, or the codec when the file says neither.
    pub fn label(&self) -> String {
        let mut out: Vec<String> = Vec::new();
        out.extend(language(&self.language));
        out.extend((!self.name.is_empty() && out.first() != Some(&self.name)).then(|| self.name.clone()));
        if self.forced && !self.name.to_lowercase().contains("forced") {
            out.push("forced".into());
        }
        if out.is_empty() { self.codec.clone() } else { out.join(" · ") }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Chapter {
    pub at: f64,
    pub name: String,
}

#[derive(Clone, Debug, Default)]
pub struct Film {
    pub seconds: f64,
    pub tracks: Vec<Track>,
    pub chapters: Vec<Chapter>,
    /// By the names that Matroska and Vorbis use.
    pub tags: Vec<(String, String)>,
    /// When it was made, in seconds since 1970.
    pub date: Option<i64>,
    /// Where it was taken: degrees north and east.
    pub place: Option<(f64, f64)>,
    /// Where in the file the picture for its cover is.
    pub cover: Option<Range<usize>>,
    pub fonts: Vec<Range<usize>>,
}

impl Film {
    /// Nothing for a file of another kind, or a damaged one.
    pub fn read(file: &[u8]) -> Film {
        let mut out = if is_matroska(file) || is_avi(file) { core::film(file).unwrap_or_default() } else { mp4(file).unwrap_or_default() };
        for (i, c) in out.chapters.iter_mut().enumerate() {
            c.name = subtitles::tidy(&c.name).replace('\n', " ");
            if c.name.trim().is_empty() {
                c.name = format!("Chapter {}", i + 1);
            }
        }
        out.chapters.sort_by(|a, b| a.at.total_cmp(&b.at));
        for t in &mut out.tracks {
            t.name = subtitles::tidy(&t.name).replace('\n', " ").trim().to_owned();
        }
        out
    }

    pub fn of(&self, kind: Kind) -> impl Iterator<Item = &Track> {
        self.tracks.iter().filter(move |t| t.kind == kind)
    }
}

pub fn is_matroska(file: &[u8]) -> bool {
    file.starts_with(b"\x1a\x45\xdf\xa3")
}

pub fn is_avi(file: &[u8]) -> bool {
    file.starts_with(b"RIFF") && file.get(8..12) == Some(b"AVI ")
}

pub(super) fn packets(file: &[u8], track: &Track) -> Result<Vec<Line>, String> {
    if track.sealed {
        return Err("These subtitles are encrypted.".into());
    }
    if is_matroska(file) { core::film_text(file, track.id) } else { Ok(mp4_text(file, track.id).unwrap_or_default()) }
}

/// The text of a track, for the basic renderer.
pub fn cues(file: &[u8], track: &Track) -> Result<Vec<Cue>, String> {
    let kind = &track.codec;
    match track.words {
        Words::Pictures => return Err(format!("{kind} subtitles contain pictures instead of text.")),
        Words::Unknown => return Err(format!("{kind} subtitles can't be shown.")),

        _ => {}
    }
    let lines = packets(file, track)?;
    let out = match track.words {
        Words::Ass => subtitles::ass_lines(&String::from_utf8_lossy(&track.setup), &lines),
        Words::Timed => subtitles::timed(&lines),
        Words::Vtt if !is_matroska(file) => subtitles::boxed(&lines),
        _ => subtitles::plain_lines(&lines),
    };
    if out.is_empty() { Err("There is no text in these subtitles.".into()) } else { Ok(out) }
}

/// The names of the codecs of Matroska.
pub fn matroska_codec(id: &str) -> (String, Words) {
    let (name, words) = match id {
        "S_TEXT/UTF8" | "S_TEXT/ASCII" => ("SubRip", Words::Srt),
        "S_TEXT/ASS" | "S_ASS" => ("ASS", Words::Ass),
        "S_TEXT/SSA" | "S_SSA" => ("SSA", Words::Ass),
        "S_TEXT/WEBVTT" | "D_WEBVTT/SUBTITLES" | "D_WEBVTT/CAPTIONS" => ("WebVTT", Words::Vtt),
        "S_HDMV/PGS" => ("PGS", Words::Pictures),
        "S_VOBSUB" => ("VobSub", Words::Pictures),
        "S_DVBSUB" => ("DVB", Words::Pictures),
        "S_HDMV/TEXTST" => ("Blu-ray text", Words::Unknown),
        "V_MPEG4/ISO/AVC" => ("H.264", Words::Unknown),
        "V_MPEGH/ISO/HEVC" => ("HEVC", Words::Unknown),
        "V_MPEG4/ISO/SP" | "V_MPEG4/ISO/ASP" | "V_MPEG4/ISO/AP" => ("MPEG-4", Words::Unknown),
        "V_MJPEG" => ("Motion JPEG", Words::Unknown),
        "V_PRORES" => ("ProRes", Words::Unknown),
        "V_THEORA" => ("Theora", Words::Unknown),
        "V_MS/VFW/FOURCC" => ("a Windows codec", Words::Unknown),
        "A_VORBIS" => ("Vorbis", Words::Unknown),
        "A_OPUS" => ("Opus", Words::Unknown),
        "A_ALAC" => ("Apple Lossless", Words::Unknown),
        "A_AC3" => ("Dolby Digital", Words::Unknown),
        "A_EAC3" => ("Dolby Digital Plus", Words::Unknown),
        "A_TRUEHD" => ("Dolby TrueHD", Words::Unknown),
        "A_MPEG/L3" => ("MP3", Words::Unknown),
        "A_MPEG/L2" | "A_MPEG/L1" => ("MP2", Words::Unknown),
        "A_MS/ACM" => ("a Windows codec", Words::Unknown),
        _ if id.starts_with("A_AAC") => ("AAC", Words::Unknown),
        _ if id.starts_with("A_DTS") => ("DTS", Words::Unknown),
        _ if id.starts_with("A_PCM") => ("PCM", Words::Unknown),
        _ => (id.trim_start_matches(['V', 'A', 'S']).trim_start_matches('_'), Words::Unknown),
    };
    (name.to_owned(), words)
}

// MP4 --------------------------------------------------------------------------------------------

/// No list in a header is longer, so more is damage.
const MOST: usize = 200_000;

fn number(b: &[u8], at: usize, count: usize) -> Option<u64> {
    Some(b.get(at..at.checked_add(count)?)?.iter().fold(0, |all, x| all << 8 | u64::from(*x)))
}

/// The boxes in `file[within]`: their type, where they start, and where their content is.
pub fn boxes(file: &[u8], within: Range<usize>) -> impl Iterator<Item = ([u8; 4], usize, Range<usize>)> {
    let mut at = within.start;
    std::iter::from_fn(move || {
        let kind: [u8; 4] = file.get(at + 4..at + 8)?.try_into().ok()?;
        if at + 8 > within.end {
            return None;
        }
        let (head, size) = match number(file, at, 4)? {
            0 => (8, within.end - at),
            1 => (16, usize::try_from(number(file, at + 8, 8)?).ok()?),
            n => (8, n as usize),
        };
        let end = at.checked_add(size)?.min(within.end);
        if size < head || at + head > end {
            return None;
        }
        let out = (kind, at, at + head..end);
        at = end;
        Some(out)
    })
}

fn inside(file: &[u8], within: Range<usize>, path: &[&[u8; 4]]) -> Option<Range<usize>> {
    path.iter().try_fold(within, |r, name| boxes(file, r).find(|b| b.0 == **name).map(|b| b.2))
}

struct Trak {
    id: u64,
    kind: [u8; 4],
    /// Where its box starts, and its content.
    at: usize,
    all: Range<usize>,
    table: Range<usize>,
    /// Ticks in a second.
    scale: u64,
}

fn moov(file: &[u8]) -> Option<Range<usize>> {
    if !matches!(file.get(4..8)?, b"ftyp" | b"moov" | b"mdat" | b"wide" | b"free" | b"skip" | b"pnot") {
        return None;
    }
    inside(file, 0..file.len(), &[b"moov"])
}

fn traks(file: &[u8], moov: Range<usize>) -> Vec<Trak> {
    let one = |(_, at, all): ([u8; 4], usize, Range<usize>)| {
        let head = inside(file, all.clone(), &[b"tkhd"])?.start;
        let id = number(file, head + if file.get(head) == Some(&1) { 20 } else { 12 }, 4)?;
        let time = inside(file, all.clone(), &[b"mdia", b"mdhd"])?.start;
        let scale = number(file, time + if file.get(time) == Some(&1) { 20 } else { 12 }, 4)?.max(1);
        let said = inside(file, all.clone(), &[b"mdia", b"hdlr"])?.start;
        let kind = file.get(said + 8..said + 12)?.try_into().ok()?;
        let table = inside(file, all.clone(), &[b"mdia", b"minf", b"stbl"])?;
        Some(Trak { id, kind, at, all, table, scale })
    };
    boxes(file, moov).filter(|b| &b.0 == b"trak").take(1000).filter_map(one).collect()
}

fn mp4(file: &[u8]) -> Option<Film> {
    let moov = moov(file)?;
    let all = traks(file, moov.clone());
    let head = inside(file, moov.clone(), &[b"mvhd"])?.start;
    let long = file.get(head) == Some(&1);
    let scale = number(file, head + if long { 20 } else { 12 }, 4)?.max(1);
    let lasts = if long { number(file, head + 24, 8)? } else { number(file, head + 16, 4)? };
    // Text tracks that hold the names of chapters.
    let named: Vec<u64> = all
        .iter()
        .filter_map(|t| inside(file, t.all.clone(), &[b"tref", b"chap"]))
        .flat_map(|r| file[r].as_chunks::<4>().0.iter().map(|c| u64::from(u32::from_be_bytes(*c))).collect::<Vec<_>>())
        .collect();
    let mut out = Film { seconds: lasts as f64 / scale as f64, ..Film::default() };
    for t in &all {
        if named.contains(&t.id) {
            if out.chapters.is_empty() && matches!(&t.kind, b"text" | b"sbtl") {
                out.chapters = samples(file, t, scale)
                    .into_iter()
                    .take(10_000)
                    .map(|l| Chapter { at: l.from as f64 / 1000.0, name: subtitles::counted(&l.said).0 })
                    .collect();
            }
            continue;
        }
        out.tracks.push(about(file, t));
    }
    // Seconds since 1904.
    let made = if long { number(file, head + 4, 8) } else { number(file, head + 4, 4) };
    out.date = made.and_then(|t| i64::try_from(t).ok()).map(|t| t - 2_082_844_800).filter(|t| *t > 0);
    itunes(file, moov.clone(), &mut out);
    if out.chapters.is_empty() {
        out.chapters = inside(file, moov, &[b"udta", b"chpl"]).map(|r| short_chapters(&file[r])).unwrap_or_default();
    }
    Some(out)
}

/// The tags of iTunes, and those that cameras and phones write.
fn itunes(file: &[u8], moov: Range<usize>, out: &mut Film) {
    let words = |r: Range<usize>| String::from_utf8_lossy(&file[r.start..r.end.min(r.start + 8000)]).into_owned();
    let user = inside(file, moov.clone(), &[b"udta"]);
    for (kind, _, r) in user.clone().into_iter().flat_map(|u| boxes(file, u)).take(1000) {
        // A length and a language come first.
        let short = (r.start + 4).min(r.end)..r.end;
        match &kind {
            b"\xa9xyz" => out.place = out.place.or(iso_place(&words(short))),
            b"\xa9nam" => out.tags.push(("TITLE".into(), words(short))),
            b"\xa9mod" => out.tags.push(("CAMERA".into(), words(short))),
            b"\xa9swr" => out.tags.push(("ENCODER".into(), words(short))),
            _ => {}
        }
    }
    let one = |r: Range<usize>| inside(file, r, &[b"data"]).filter(|d| d.len() > 8).map(|d| d.start + 8..d.end);
    // This box has a version in MP4, and none in QuickTime.
    let list = user
        .and_then(|u| inside(file, u, &[b"meta"]))
        .and_then(|m| inside(file, m.start + 4..m.end, &[b"ilst"]).or_else(|| inside(file, m, &[b"ilst"])));
    for (kind, _, r) in list.into_iter().flat_map(|l| boxes(file, l)).take(1000) {
        let Some(d) = one(r) else { continue };
        let name = match &kind {
            b"\xa9nam" => "TITLE",
            b"\xa9ART" => "ARTIST",
            b"\xa9alb" => "ALBUM",
            b"aART" => "ALBUMARTIST",
            b"\xa9day" => "DATE",
            b"\xa9gen" => "GENRE",
            b"\xa9wrt" => "COMPOSER",
            b"\xa9cmt" | b"desc" => "COMMENT",
            b"cprt" => "COPYRIGHT",
            b"\xa9too" => "ENCODER",
            b"trkn" => {
                let (n, of) = (number(file, d.start + 2, 2).unwrap_or(0), number(file, d.start + 4, 2).unwrap_or(0));
                out.tags.push(("TRACK".into(), if of > 0 { format!("{n}/{of}") } else { n.to_string() }));
                continue;
            }
            b"covr" => {
                out.cover = out.cover.take().or(Some(d));
                continue;
            }
            _ => continue,
        };
        out.tags.push((name.into(), words(d)));
    }
    // Names and values in two lists.
    let Some(meta) = inside(file, moov, &[b"meta"]) else { return };
    let (Some(keys), Some(list)) = (inside(file, meta.clone(), &[b"keys"]), inside(file, meta, &[b"ilst"])) else { return };
    let names: Vec<String> = boxes(file, (keys.start + 8).min(keys.end)..keys.end).take(1000).map(|k| words(k.2)).collect();
    for (kind, _, r) in boxes(file, list).take(1000) {
        let Some((name, d)) = names.get((u32::from_be_bytes(kind) as usize).wrapping_sub(1)).zip(one(r)) else { continue };
        let key = match name.trim_start_matches("com.apple.quicktime.") {
            "location.ISO6709" => {
                out.place = out.place.or(iso_place(&words(d)));
                continue;
            }
            "make" => "MAKER",
            "model" => "CAMERA",
            "software" => "ENCODER",
            "creationdate" => "TAKEN",
            "title" => "TITLE",
            "artist" | "author" => "ARTIST",
            "album" => "ALBUM",
            "comment" | "description" => "COMMENT",
            _ => continue,
        };
        out.tags.push((key.into(), words(d)));
    }
}

/// `+41.0082+028.9784+012.000/`
fn iso_place(text: &str) -> Option<(f64, f64)> {
    let signs: Vec<usize> = text.char_indices().filter(|(_, c)| matches!(c, '+' | '-')).map(|c| c.0).take(3).collect();
    let (first, second) = (*signs.first()?, *signs.get(1)?);
    let end = signs.get(2).copied().or(text.find('/')).unwrap_or(text.len());
    let place: (f64, f64) = (text.get(first..second)?.parse().ok()?, text.get(second..end)?.parse().ok()?);
    (place.0.abs() <= 90.0 && place.1.abs() <= 180.0 && place != (0.0, 0.0)).then_some(place)
}

/// The list of chapters that Nero invented.
fn short_chapters(b: &[u8]) -> Vec<Chapter> {
    let mut at = if b.first() == Some(&0) { 4 } else { 8 };
    let count = b.get(at).copied().unwrap_or(0);
    at += 1;
    let mut out = Vec::new();
    for _ in 0..count {
        let (Some(start), Some(len)) = (number(b, at, 8), b.get(at + 8)) else { break };
        let Some(name) = b.get(at + 9..at + 9 + usize::from(*len)) else { break };
        out.push(Chapter { at: start as f64 / 1e7, name: String::from_utf8_lossy(name).into_owned() });
        at += 9 + usize::from(*len);
    }
    out
}

fn about(file: &[u8], t: &Trak) -> Track {
    let kind = match &t.kind {
        b"vide" => Kind::Video,
        b"soun" => Kind::Sound,
        b"text" | b"sbtl" | b"subt" | b"subp" | b"clcp" => Kind::Text,
        _ => Kind::Other,
    };
    let mut out = Track::new(t.id, kind);
    let entry = inside(file, t.table.clone(), &[b"stsd"]).and_then(|r| boxes(file, r.start + 8..r.end.max(r.start + 8)).next());
    let (code, body) = entry.map_or((*b"    ", 0..0), |(code, _, body)| (code, body));
    #[cfg(windows)]
    if !matches!(kind, Kind::Text | Kind::Other) {
        out.code = u32::from_be_bytes(code);
    }
    (out.codec, out.words) = match &code {
        b"tx3g" | b"text" => ("Timed text".into(), Words::Timed),
        b"wvtt" => ("WebVTT".into(), Words::Vtt),
        b"stpp" => ("TTML".into(), Words::Unknown),
        b"c608" | b"c708" => ("Closed caption".into(), Words::Unknown),
        b"mp4s" => ("VobSub".into(), Words::Pictures),
        _ => (super::codec_name(u32::from_be_bytes(code)), Words::Unknown),
    };
    let at = |offset: usize, count: usize| number(&file[body.clone()], offset, count).unwrap_or(0) as u32;
    if kind == Kind::Video {
        out.size = (at(24, 2), at(26, 2));
        if let Some(c) = inside(file, (body.start + 78).min(body.end)..body.end, &[b"colr"]).map(|r| &file[r])
            && matches!(c.get(..4), Some(b"nclx" | b"nclc"))
        {
            out.colour = [4, 6, 8].map(|i| number(c, i, 2).map_or(2, |n| n.min(255) as u8));
        }
        let steps = inside(file, t.table.clone(), &[b"stts"]).map(|r| table::<2>(file, r)).unwrap_or_default();
        let (count, ticks) = steps.iter().fold((0u64, 0u64), |(n, all), [c, each]| (n + u64::from(*c), all + u64::from(*c) * u64::from(*each)));
        if ticks > 0 {
            out.fps = count as f64 * t.scale as f64 / ticks as f64;
        }
    }
    if kind == Kind::Sound {
        (out.channels, out.bits, out.rate) = (at(16, 2), at(18, 2), at(24, 4) >> 16);
    }
    if let Some(r) = inside(file, t.table.clone(), &[b"stsz"]) {
        let (same, count) = (number(file, r.start + 4, 4).unwrap_or(0), number(file, r.start + 8, 4).unwrap_or(0));
        let sizes = file.get(r.start + 12..r.end).unwrap_or_default().as_chunks::<4>().0;
        // One size is for sound without codec, whose samples have it for each channel.
        out.bytes = if same > 1 { same * count } else { sizes.iter().map(|s| u64::from(u32::from_be_bytes(*s))).sum() };
    }
    let head = inside(file, t.all.clone(), &[b"tkhd"]).map_or(0, |r| r.start);
    out.preferred = number(file, head + 1, 3).is_some_and(|flags| flags & 1 != 0);
    let time = inside(file, t.all.clone(), &[b"mdia", b"mdhd"]).map_or(0, |r| r.start);
    let packed = number(file, time + if file.get(time) == Some(&1) { 32 } else { 20 }, 2).unwrap_or(0);
    // Three letters of five bits. Small numbers are QuickTime's own, and 0 there is English.
    let letters = [10, 5, 0].map(|s| char::from((packed >> s & 31) as u8 + 0x60));
    if packed >= 0x400 && letters.iter().all(char::is_ascii_lowercase) {
        out.language = String::from_iter(letters);
    }
    if let Some(r) = inside(file, t.all.clone(), &[b"mdia", b"elng"]) {
        out.language = String::from_utf8_lossy(file[r].get(4..).unwrap_or_default()).trim_end_matches('\0').to_owned();
    }
    if let Some(r) = inside(file, t.all.clone(), &[b"udta", b"name"]) {
        out.name = String::from_utf8_lossy(&file[r]).trim_matches('\0').to_owned();
    }
    out
}

/// The rows of `N` numbers in a table that starts with their count.
fn table<const N: usize>(file: &[u8], r: Range<usize>) -> Vec<[u32; N]> {
    let count = number(file, r.start + 4, 4).unwrap_or(0) as usize;
    let rows = file.get(r.start + 8..r.end).unwrap_or_default().chunks_exact(4 * N);
    rows.take(count.min(MOST))
        .map(|row| std::array::from_fn(|i| u32::from_be_bytes([row[i * 4], row[i * 4 + 1], row[i * 4 + 2], row[i * 4 + 3]])))
        .collect()
}

/// The samples of a text track with their times.
fn samples(file: &[u8], t: &Trak, movie: u64) -> Vec<Line> {
    let find = |name: &[u8; 4]| inside(file, t.table.clone(), &[name]);
    let places: Vec<u64> = match (find(b"stco"), find(b"co64")) {
        (Some(r), _) => table::<1>(file, r).into_iter().map(|[p]| p.into()).collect(),
        (_, Some(r)) => table::<2>(file, r).into_iter().map(|[a, b]| u64::from(a) << 32 | u64::from(b)).collect(),
        _ => return Vec::new(),
    };
    let Some(sizes) = find(b"stsz") else { return Vec::new() };
    let same = number(file, sizes.start + 4, 4).unwrap_or(0) as u32;
    let count = (number(file, sizes.start + 8, 4).unwrap_or(0) as usize).min(MOST);
    let sizes: Vec<u32> = if same > 0 { vec![same; count] } else { table::<1>(file, sizes.start + 4..sizes.end).into_iter().map(|[n]| n).collect() };
    let steps = find(b"stts").map(|r| table::<2>(file, r)).unwrap_or_default();
    let mut lasts = steps.iter().flat_map(|[n, each]| std::iter::repeat_n(u64::from(*each), *n as usize));
    let groups = find(b"stsc").map(|r| table::<3>(file, r)).unwrap_or_default();
    // The track can start later than the film.
    let mut shift = 0.0;
    if let Some(r) = inside(file, t.all.clone(), &[b"edts", b"elst"]) {
        let wide = if file.get(r.start) == Some(&1) { 8 } else { 4 };
        for e in file.get(r.start + 8..r.end).unwrap_or_default().chunks_exact(wide * 2 + 4).take(100) {
            let (long, from) = (number(e, 0, wide).unwrap_or(0), number(e, wide, wide).unwrap_or(0));
            if from == u64::MAX >> (64 - 8 * wide) {
                shift += long as f64 / movie as f64;
                continue;
            }
            shift -= from as f64 / t.scale as f64;
            break;
        }
    }
    let mut bytes = 0;
    let (mut out, mut i, mut time, mut group) = (Vec::new(), 0, 0u64, 0);
    for (chunk, place) in places.iter().enumerate() {
        while groups.get(group + 1).is_some_and(|g| g[0] as usize <= chunk + 1) {
            group += 1;
        }
        let mut at = *place;
        for _ in 0..groups.get(group).map_or(0, |g| g[1]) {
            let (Some(size), Some(each)) = (sizes.get(i), lasts.next()) else { return out };
            let said = usize::try_from(at).ok().and_then(|a| file.get(a..a.checked_add(*size as usize)?)).unwrap_or_default();
            bytes += said.len().min(1 << 16);
            if bytes > 64 << 20 {
                return Vec::new();
            }
            let when = |ticks: u64| ((ticks as f64 / t.scale as f64 + shift).max(0.0) * 1000.0).round() as u64;
            out.push(Line {
                from: when(time),
                lasts: Some(when(time.saturating_add(each)) - when(time)),
                said: said[..said.len().min(1 << 16)].to_vec(),
            });
            time = time.saturating_add(each);
            at = at.saturating_add(u64::from(*size));
            i += 1;
        }
    }
    out
}

fn mp4_text(file: &[u8], id: u64) -> Option<Vec<Line>> {
    let moov = moov(file)?;
    let head = inside(file, moov.clone(), &[b"mvhd"])?.start;
    let scale = number(file, head + if file.get(head) == Some(&1) { 20 } else { 12 }, 4)?.max(1);
    let all = traks(file, moov);
    Some(samples(file, all.iter().find(|t| t.id == id)?, scale))
}

/// The elements of Matroska in `file[within]`: their names, where they start, and where their content is.
fn elements(file: &[u8], within: Range<usize>) -> impl Iterator<Item = (u64, usize, Range<usize>)> {
    let mut at = within.start;
    std::iter::from_fn(move || {
        let wide = |at: usize| file.get(at).map(|b| b.leading_zeros() as usize + 1).filter(|n| *n <= 8);
        let (start, name) = (at, wide(at)?);
        let size = wide(at + name)?;
        let all = u64::MAX >> (64 - 7 * size);
        let long = number(file, at + name, size)? & all;
        let from = at + name + size;
        // All ones mean that it isn't known.
        let end = if long == all { within.end } else { from.checked_add(usize::try_from(long).ok()?)?.min(within.end) };
        if from > end {
            return None;
        }
        at = end;
        Some((number(file, start, name)?, start, from..end))
    })
}

/// Where each track of a Matroska file is described, its number and its type.
fn matroska_tracks(file: &[u8]) -> Vec<(usize, u64, u64)> {
    let find = |within, name| elements(file, within).take(MOST).find(|e| e.0 == name).map(|e| e.2);
    let tracks = find(0..file.len(), 0x1853_8067).and_then(|segment| find(segment, 0x1654_ae6b));
    let one = |(name, at, r): (u64, usize, Range<usize>)| {
        let value = |name| find(r.clone(), name).and_then(|v| number(file, v.start, v.len().min(8)));
        (name == 0xae).then(|| Some((at, value(0xd7)?, value(0x83)?))).flatten()
    };
    tracks.map(|t| elements(file, t).take(1000).filter_map(one).collect()).unwrap_or_default()
}

/// An MP4 or Matroska file in which every sound but one is marked as free space, so that any player takes that one.
pub struct OneSound {
    doc: Arc<Doc>,
    /// Its type and ending.
    mime: (&'static str, &'static str),
    /// Bytes that differ from the file's.
    changes: Vec<(usize, u8)>,
}

impl OneSound {
    pub fn new(doc: Arc<Doc>, sound: u64) -> Option<OneSound> {
        let file = doc.file();
        let mut changes = Vec::new();
        if is_matroska(file) {
            // An element of the kind `Void` has a name of one byte too.
            let all: Vec<_> = matroska_tracks(file).into_iter().filter(|t| t.2 == 2).collect();
            all.iter().find(|t| t.1 == sound)?;
            changes.extend(all.iter().filter(|t| t.1 != sound).map(|t| (t.0, 0xec)));
            return Some(OneSound { doc, mime: ("video/x-matroska", "mkv"), changes });
        }
        let all = traks(file, moov(file)?);
        all.iter().find(|t| t.id == sound && &t.kind == b"soun")?;
        for t in all.iter().filter(|t| &t.kind == b"soun") {
            if t.id != sound {
                changes.extend(b"free".iter().enumerate().map(|(i, b)| (t.at + 4 + i, *b)));
                continue;
            }
            // Switched on.
            let flags = inside(file, t.all.clone(), &[b"tkhd"])?.start + 3;
            changes.push((flags, file.get(flags)? | 1));
        }
        let mime = if file.get(8..12) == Some(b"qt  ") { ("video/quicktime", "mov") } else { ("video/mp4", "mp4") };
        Some(OneSound { doc, mime, changes })
    }
}

impl ByteStream for OneSound {
    fn len(&self) -> u64 {
        self.doc.file().len() as u64
    }

    fn mime(&self) -> &str {
        self.mime.0
    }

    fn ext(&self) -> &str {
        self.mime.1
    }

    fn read_at(&self, offset: u64, out: &mut [u8]) -> std::io::Result<usize> {
        let from = usize::try_from(offset).unwrap_or(usize::MAX);
        let Some(rest) = self.doc.file().get(from..) else { return Ok(0) };
        let count = rest.len().min(out.len());
        out[..count].copy_from_slice(&rest[..count]);
        for (at, byte) in &self.changes {
            if let Some(b) = at.checked_sub(from).and_then(|i| out[..count].get_mut(i)) {
                *b = *byte;
            }
        }
        Ok(count)
    }
}

/// The English name of a language, or its code when that isn't in the list.
pub fn language(code: &str) -> Option<String> {
    const NAMES: [(&str, &str, &str); 60] = [
        ("ar", "ara", "Arabic"),
        ("az", "aze", "Azerbaijani"),
        ("bg", "bul", "Bulgarian"),
        ("bn", "ben", "Bengali"),
        ("bs", "bos", "Bosnian"),
        ("ca", "cat", "Catalan"),
        ("cs", "cze", "Czech"),
        ("cs", "ces", "Czech"),
        ("cy", "wel", "Welsh"),
        ("da", "dan", "Danish"),
        ("de", "ger", "German"),
        ("de", "deu", "German"),
        ("el", "gre", "Greek"),
        ("el", "ell", "Greek"),
        ("en", "eng", "English"),
        ("es", "spa", "Spanish"),
        ("et", "est", "Estonian"),
        ("eu", "baq", "Basque"),
        ("fa", "per", "Persian"),
        ("fa", "fas", "Persian"),
        ("fi", "fin", "Finnish"),
        ("fr", "fre", "French"),
        ("fr", "fra", "French"),
        ("ga", "gle", "Irish"),
        ("gl", "glg", "Galician"),
        ("he", "heb", "Hebrew"),
        ("hi", "hin", "Hindi"),
        ("hr", "hrv", "Croatian"),
        ("hu", "hun", "Hungarian"),
        ("hy", "arm", "Armenian"),
        ("id", "ind", "Indonesian"),
        ("is", "ice", "Icelandic"),
        ("it", "ita", "Italian"),
        ("ja", "jpn", "Japanese"),
        ("ka", "geo", "Georgian"),
        ("ko", "kor", "Korean"),
        ("lt", "lit", "Lithuanian"),
        ("lv", "lav", "Latvian"),
        ("mk", "mac", "Macedonian"),
        ("ms", "may", "Malay"),
        ("nl", "dut", "Dutch"),
        ("nl", "nld", "Dutch"),
        ("no", "nor", "Norwegian"),
        ("nb", "nob", "Norwegian"),
        ("pl", "pol", "Polish"),
        ("pt", "por", "Portuguese"),
        ("ro", "rum", "Romanian"),
        ("ro", "ron", "Romanian"),
        ("ru", "rus", "Russian"),
        ("sk", "slo", "Slovak"),
        ("sl", "slv", "Slovenian"),
        ("sq", "alb", "Albanian"),
        ("sr", "srp", "Serbian"),
        ("sv", "swe", "Swedish"),
        ("ta", "tam", "Tamil"),
        ("th", "tha", "Thai"),
        ("tr", "tur", "Turkish"),
        ("uk", "ukr", "Ukrainian"),
        ("vi", "vie", "Vietnamese"),
        ("zh", "chi", "Chinese"),
    ];
    let code = code.trim().to_lowercase();
    let mut parts = code.splitn(2, ['-', '_']);
    let first = parts.next().filter(|c| !matches!(*c, "" | "und" | "mul" | "zxx" | "mis"))?;
    let first = if first == "zho" { "zh" } else { first };
    let Some(name) = NAMES.iter().find(|n| n.0 == first || n.1 == first || n.2.to_lowercase() == first).map(|n| n.2) else {
        return Some(code.chars().take(20).collect());
    };
    Some(parts.next().map_or(name.to_owned(), |more| format!("{name} ({})", more.chars().take(20).collect::<String>().to_uppercase())))
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::atomic::AtomicBool;

    use super::*;
    use crate::core::{Bytes, Mode, Movie};

    fn sample(name: &str) -> Vec<u8> {
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("samples").join(name)).unwrap()
    }

    #[test]
    fn tracks_and_chapters_are_listed() {
        for name in ["tracks.mkv", "tracks.mp4"] {
            let file = sample(name);
            let film = Film::read(&file);
            assert!((film.seconds - 2.0).abs() < 0.05, "{name}: {}", film.seconds);
            let chapters: Vec<_> = film.chapters.iter().map(|c| ((c.at * 10.0).round() as i32, &*c.name)).collect();
            assert_eq!(chapters, [(0, "The start"), (7, "The middle"), (14, "The end")], "{name}");
            let sounds: Vec<_> = film.of(Kind::Sound).map(|t| (t.label(), t.channels, t.rate)).collect();
            assert_eq!(sounds, [("English · Silence".into(), 1, 44100), ("French · Tone".into(), 1, 44100)], "{name}");
            let video = film.of(Kind::Video).next().unwrap();
            assert_eq!((&*video.codec, video.size, video.fps.round()), ("H.264", (320, 180), 24.0), "{name}");
            let texts: Vec<&Track> = film.of(Kind::Text).collect();
            assert_eq!(texts.iter().map(|t| t.label()).collect::<Vec<_>>(), ["English", "French · Signs"], "{name}");
            let english = cues(&file, texts[0]).unwrap();
            assert_eq!((english.len(), &*english[0].text, &*english[1].text), (2, "Hello there", "Two lines\nof text & more"), "{name}");
            assert_eq!(english[0].marks, [(0..5, subtitles::ITALIC)], "{name}");
            assert!((english[0].from - 0.2).abs() < 0.002 && (english[0].to - 0.9).abs() < 0.002, "{name}: {:?}", english[0]);
            let french = cues(&file, texts[1]).unwrap();
            assert_eq!((&*french[0].text, &*french[1].text), ("Bonjour, le monde", "Une enseigne\nen haut"), "{name}");
            assert_eq!(french[0].marks, [(0..7, subtitles::BOLD)], "{name}");
        }
        let film = Film::read(&sample("clip.avi"));
        assert_eq!(film.tracks.iter().map(|t| &*t.codec).collect::<Vec<_>>(), ["MPEG-4", "MP3"]);
        assert!(Film::read(&sample("people.csv")).tracks.is_empty());
    }

    /// The first sound is silent and the second is a tone, so how loud a file is says which one plays.
    #[test]
    fn another_sound_can_be_heard() {
        let loudest = |name: &str, bytes: &[u8]| {
            let path = std::env::temp_dir().join(format!("abplus-sound-{}-{name}", std::process::id()));
            std::fs::write(&path, bytes).unwrap();
            let mut peaks = vec![0.0f32; 10];
            let c = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
            // SAFETY: as in `media::wave`.
            assert!(unsafe { super::super::media_wave(c.as_ptr(), peaks.as_mut_ptr(), 10, &AtomicBool::new(false)) }, "{name}");
            let _ = std::fs::remove_file(&path);
            peaks.into_iter().fold(0.0, f32::max)
        };
        let open = |name: &str| Doc::open(Bytes::Owned(sample(name)), name, 0, Mode::Auto).unwrap();
        let doc = open("tracks.mp4");
        let ids: Vec<u64> = Film::read(doc.file()).of(Kind::Sound).map(|t| t.id).collect();
        for (id, loud) in ids.iter().zip([false, true]) {
            let one = OneSound::new(doc.clone(), *id).unwrap();
            let mut all = vec![0; one.len() as usize];
            assert_eq!(one.read_at(0, &mut all).unwrap(), all.len());
            // In pieces it is the same.
            for at in (0..all.len()).step_by(997) {
                let mut part = [0; 1200];
                let n = one.read_at(at as u64, &mut part).unwrap();
                assert_eq!(part[..n], all[at..at + n]);
            }
            assert_eq!(loudest("one.mp4", &all) > 0.05, loud, "mp4 {id}");
        }
        assert!(OneSound::new(doc, 99).is_none());
        for (id, loud) in [(0, false), (2, false), (3, true)] {
            let movie = Movie::read(open("tracks.mkv"), true, id).unwrap();
            assert_eq!(movie.heard, id.max(2));
            let mut all = vec![0; movie.size as usize];
            movie.copy(0, &mut all);
            assert_eq!(loudest("one.mov", &all) > 0.05, loud, "mkv {id}");
        }
        let doc = open("tracks.mkv");
        for (id, loud) in [(2, false), (3, true)] {
            let one = OneSound::new(doc.clone(), id).unwrap();
            let mut all = vec![0; one.len() as usize];
            one.read_at(0, &mut all).unwrap();
            let left: Vec<u64> = Film::read(&all).of(Kind::Sound).map(|t| t.id).collect();
            assert_eq!(left, [id]);
            // AVFoundation has no reader for these.
            if cfg!(target_os = "linux") {
                assert_eq!(loudest("one.mkv", &all) > 0.05, loud, "mkv {id}");
            }
        }
        assert!(OneSound::new(doc, 99).is_none());
    }

    #[test]
    fn pictures_as_subtitles_are_named() {
        let mut file = sample("tracks.mkv");
        let at = file.windows(11).position(|w| w == b"S_TEXT/UTF8").unwrap();
        file[at..at + 11].copy_from_slice(b"S_HDMV/PGS\0");
        let film = Film::read(&file);
        let why = cues(&file, film.of(Kind::Text).next().unwrap()).unwrap_err();
        assert_eq!(why, "PGS subtitles contain pictures instead of text.");
    }

    #[test]
    fn damaged_films_do_not_crash() {
        for name in ["tracks.mkv", "tracks.mp4", "clip.avi"] {
            let whole = sample(name);
            let mut files: Vec<Vec<u8>> = (0..60).map(|i| whole[..whole.len() * i / 60].to_vec()).collect();
            for i in 0..400usize {
                let mut bad = whole.clone();
                // Most of what is read is at the start of one kind and at the end of the other.
                let near = (i * 7919) % 3000;
                let at = if i % 2 == 0 { near } else { whole.len() - 1 - near };
                bad[at] ^= (i as u8) | 0x81;
                bad[(at + i) % whole.len()] = 0xff;
                files.push(bad);
            }
            for file in files {
                let film = Film::read(&file);
                for t in film.of(Kind::Text) {
                    let _ = cues(&file, t);
                }
            }
        }
    }

    #[test]
    fn languages_have_names() {
        assert_eq!(language("fre").as_deref(), Some("French"));
        assert_eq!(language("pt-BR").as_deref(), Some("Portuguese (BR)"));
        assert_eq!(language("English").as_deref(), Some("English"));
        assert_eq!(language("tlh").as_deref(), Some("tlh"));
        assert_eq!((language("und"), language("")), (None, None));
    }
}
