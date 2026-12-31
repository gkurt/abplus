//! Subtitles: SubRip, WebVTT, ASS and the timed text of MP4 files, as text with bold and italic parts. All of it is untrusted, so anything
//! that isn't text or a known mark is left out.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::{fs, mem};

use crate::viewer::extension;
use crate::web::archive::latin;

pub const BOLD: u8 = 1;
pub const ITALIC: u8 = 2;
pub const UNDERLINE: u8 = 4;

/// No subtitles are larger, so more is damage.
const LARGEST: u64 = 16 << 20;
const MOST: usize = 200_000;
/// Characters in one of them.
const LONGEST: usize = 2000;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Cue {
    /// Seconds.
    pub from: f64,
    pub to: f64,
    pub text: String,
    /// Parts of the text and how they are set.
    pub marks: Vec<(Range<usize>, u8)>,
    /// At the top of the picture.
    pub top: bool,
}

/// A piece of a text track as the file has it. Times are in milliseconds.
pub struct Line {
    pub from: u64,
    pub lasts: Option<u64>,
    pub said: Vec<u8>,
}

/// One part of a SubRip or WebVTT file. Times are in milliseconds.
pub struct Block {
    pub from: u64,
    pub to: u64,
    /// What follows the times, such as a place on the picture.
    pub how: String,
    pub said: String,
}

pub fn is_subtitles(name: &str) -> bool {
    matches!(&*extension(name), "sup" | "idx" | "sub") || is_text(name)
}

pub fn is_text(name: &str) -> bool {
    matches!(&*extension(name), "srt" | "vtt" | "ass" | "ssa")
}

/// The files beside a video that are named after it, such as `film.srt` and `film.en.srt`, with what is between the names.
pub fn beside(video: &Path) -> Vec<(PathBuf, String)> {
    let (Some(folder), Some(stem)) = (video.parent(), video.file_stem()) else { return Vec::new() };
    let start = format!("{}.", stem.to_string_lossy()).to_lowercase();
    let named = |e: fs::DirEntry| {
        let name = e.file_name().to_string_lossy().into_owned();
        // Small letters can have more bytes than large ones.
        let rest = name.to_lowercase().strip_prefix(&start)?.to_owned();
        let more = rest.rsplit_once('.').map(|r| r.0.to_owned()).unwrap_or_default();
        let ext = extension(&name);
        if ext == "sub" || ext == "idx" && !e.path().with_extension("sub").is_file() {
            return None;
        }
        is_subtitles(&name).then(|| (e.path(), more))
    };
    let mut out: Vec<_> = fs::read_dir(folder).map(|d| d.flatten().filter_map(named).take(100).collect()).unwrap_or_default();
    out.sort();
    out
}

pub fn read(path: &Path) -> Result<Vec<Cue>, String> {
    if fs::metadata(path).map_err(|e| e.to_string())?.len() > LARGEST {
        return Err("This file is too large for subtitles.".into());
    }
    read_bytes(&fs::read(path).map_err(|e| e.to_string())?, &extension(&path.to_string_lossy()))
}

pub fn read_bytes(bytes: &[u8], ending: &str) -> Result<Vec<Cue>, String> {
    if bytes.len() as u64 > LARGEST {
        return Err("This file is too large for subtitles.".into());
    }
    let cues = parse(&decode(bytes), ending);
    if cues.is_empty() { Err("There are no subtitles in this file.".into()) } else { Ok(cues) }
}

/// UTF-8 or UTF-16, or else the characters of older Windows files.
pub(super) fn decode(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(t) => t.trim_start_matches('\u{feff}').to_owned(),
        Err(_) if matches!(bytes, [0xff, 0xfe, ..] | [0xfe, 0xff, ..]) => crate::book::markup::text(bytes),
        Err(_) => latin(bytes),
    }
}

pub fn parse(text: &str, ending: &str) -> Vec<Cue> {
    let mut out = if matches!(ending, "ass" | "ssa") {
        ass(text)
    } else {
        blocks(text).into_iter().filter_map(|b| cue(b.from, b.to, styled(&b.said, 0), is_high(&b.how))).collect()
    };
    out.sort_by(|a, b| a.from.total_cmp(&b.from));
    out
}

/// The parts of a SubRip or WebVTT file, which differ in little.
pub fn blocks(text: &str) -> Vec<Block> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines = text.lines();
    let mut out = Vec::new();
    while let Some(line) = lines.next().filter(|_| out.len() < MOST) {
        let Some((from, rest)) = line.split_once("-->") else { continue };
        let (to, how) = rest.trim_start().split_once(char::is_whitespace).unwrap_or((rest.trim(), ""));
        let (Some(from), Some(to)) = (clock(from), clock(to)) else { continue };
        let said: Vec<&str> = lines.by_ref().take_while(|l| !l.trim().is_empty()).collect();
        out.push(Block { from, to, how: how.trim().to_owned(), said: said.join("\n") });
    }
    out
}

/// `1:02:03,450` or `02:03.4` in milliseconds.
fn clock(t: &str) -> Option<u64> {
    let (clock, part) = t.trim().split_once([',', '.']).unwrap_or((t.trim(), ""));
    let parts: Vec<u64> = clock.split(':').map(|p| p.trim().parse::<u32>().ok().map(u64::from)).collect::<Option<_>>()?;
    let seconds = match parts[..] {
        [h, m, s] => h * 3600 + m * 60 + s,
        [m, s] => m * 60 + s,
        _ => return None,
    };
    let digits: String = part.chars().take_while(char::is_ascii_digit).chain("000".chars()).take(3).collect();
    Some(seconds * 1000 + digits.parse::<u64>().ok()?)
}

/// Whether WebVTT puts a cue in the upper half.
fn is_high(how: &str) -> bool {
    let line = how.split_whitespace().find_map(|p| p.strip_prefix("line:"));
    line.and_then(|l| l.split(',').next()).is_some_and(|l| match l.strip_suffix('%') {
        Some(part) => part.parse::<f32>().is_ok_and(|p| p < 50.0),
        None => l.parse::<i32>().is_ok_and(|n| (0..6).contains(&n)),
    })
}

/// Text while its marks are read.
#[derive(Default)]
struct Styled {
    text: String,
    marks: Vec<(Range<usize>, u8)>,
    since: usize,
    now: u8,
    /// A place from 1 to 9 as on a number pad.
    place: Option<u8>,
}

impl Styled {
    fn set(&mut self, style: u8) {
        if style == self.now {
            return;
        }
        if self.now != 0 && self.since < self.text.len() {
            self.marks.push((self.since..self.text.len(), self.now));
        }
        (self.since, self.now) = (self.text.len(), style);
    }

    fn push(&mut self, c: char) {
        // Marks for the direction of text could turn around what is beside it.
        let harmful = c.is_control() && c != '\n' || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}');
        if !harmful && self.text.len() < LONGEST * 4 {
            self.text.push(c);
        }
    }

    fn with(&mut self, style: u8, on: bool) {
        self.set(if on { self.now | style } else { self.now & !style });
    }

    /// What is between `{` and `}` in ASS, which SubRip files have too. Returns whether shapes follow instead of text.
    fn command(&mut self, inner: &str, usual: u8) -> Option<bool> {
        let mut draws = None;
        for c in inner.split('\\').skip(1) {
            let name: String = c.chars().take_while(char::is_ascii_alphabetic).collect();
            let value = c[name.len()..].trim();
            let number = value.parse::<u32>().ok();
            match &*name {
                "b" | "i" | "u" => {
                    let style = if name == "b" {
                        BOLD
                    } else if name == "i" {
                        ITALIC
                    } else {
                        UNDERLINE
                    };
                    self.with(style, number.map_or(usual & style != 0, |n| n != 0));
                }
                "an" => self.place = self.place.or(number.filter(|n| (1..=9).contains(n)).map(|n| n as u8)),
                "a" => self.place = self.place.or(number.and_then(old_place)),
                "r" => self.set(usual),
                "p" => draws = Some(number.unwrap_or(0) > 0),
                _ => {}
            }
        }
        draws
    }
}

/// The first versions of SSA counted places in another way.
fn old_place(n: u32) -> Option<u8> {
    match n {
        1..=3 => Some(n as u8),
        5..=7 => Some(n as u8 + 2),
        9..=11 => Some(n as u8 - 5),
        _ => None,
    }
}

/// Text with the tags of SubRip and WebVTT.
fn styled(said: &str, usual: u8) -> Styled {
    let mut out = Styled::default();
    out.set(usual);
    let mut rest = said;
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        if c == '<'
            && after.starts_with(|n: char| n.is_ascii_alphanumeric() || n == '/')
            && let Some(end) = after.find('>').filter(|e| *e < 300)
        {
            let tag = after[..end].to_lowercase();
            let name = tag.trim_start_matches('/').split([' ', '.', '\t', '\n']).next().unwrap_or_default();
            let on = !tag.starts_with('/');
            match name {
                "b" => out.with(BOLD, on),
                "i" | "em" => out.with(ITALIC, on),
                "u" => out.with(UNDERLINE, on),
                "br" => out.push('\n'),
                _ => {}
            }
            rest = &after[end + 1..];
        } else if c == '{'
            && after.starts_with('\\')
            && let Some(end) = after.find('}')
        {
            out.command(&after[..end], usual);
            rest = &after[end + 1..];
        } else if c == '&'
            && let Some((name, sign)) = [
                ("amp;", "&"),
                ("lt;", "<"),
                ("gt;", ">"),
                ("nbsp;", "\u{a0}"),
                ("quot;", "\""),
                ("apos;", "'"),
                ("#39;", "'"),
                ("lrm;", ""),
                ("rlm;", ""),
            ]
            .iter()
            .find(|(n, _)| after.starts_with(n))
        {
            out.text.push_str(sign);
            rest = &after[name.len()..];
        } else {
            out.push(c);
            rest = after;
        }
    }
    out.set(0);
    out
}

/// The text of an event of ASS.
fn ass_styled(said: &str, usual: u8) -> Styled {
    let mut out = Styled::default();
    out.set(usual);
    let (mut rest, mut draws) = (said, false);
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        rest = after;
        match c {
            '{' if after.contains('}') => {
                let (inner, tail) = after.split_once('}').unwrap_or_default();
                draws = out.command(inner, usual).unwrap_or(draws);
                rest = tail;
            }
            '\\' if after.starts_with(['N', 'n', 'h']) => {
                out.push(if after.starts_with('N') { '\n' } else { ' ' });
                rest = &after[1..];
            }
            _ if draws => {}
            _ => out.push(c),
        }
    }
    out.set(0);
    out
}

fn cue(from: u64, to: u64, s: Styled, top: bool) -> Option<Cue> {
    let Styled { mut text, mut marks, place, .. } = s;
    let end = text.trim_end().char_indices().nth(LONGEST).map_or(text.trim_end().len(), |(i, _)| i);
    text.truncate(end);
    for m in &mut marks {
        m.0.end = m.0.end.min(end);
    }
    marks.retain(|m| m.0.start < m.0.end);
    let top = place.map_or(top, |p| p > 6);
    (to > from && !text.trim().is_empty()).then_some(Cue { from: from as f64 / 1000.0, to: to as f64 / 1000.0, text, marks, top })
}

/// How a style of ASS sets its text, and whether that is at the top.
type Looks = HashMap<String, (u8, bool)>;

fn looks(head: &str) -> Looks {
    let (mut out, mut order, mut old) = (Looks::new(), Vec::new(), false);
    for line in head.lines().take(20_000) {
        let line = line.trim();
        if line.starts_with('[') {
            old = line.eq_ignore_ascii_case("[V4 Styles]");
            order.clear();
        }
        let Some((key, value)) = line.split_once(':') else { continue };
        let values = value.split(',').map(str::trim);
        if key.eq_ignore_ascii_case("format") {
            order = values.map(str::to_lowercase).collect();
        } else if key.eq_ignore_ascii_case("style") {
            let row: HashMap<&str, &str> = order.iter().map(String::as_str).zip(values).collect();
            let on = |name: &str, style: u8| if row.get(name).is_some_and(|v| !matches!(*v, "0" | "")) { style } else { 0 };
            let place = row.get("alignment").and_then(|v| v.parse::<u32>().ok()).unwrap_or(2);
            let place = if old { old_place(place).unwrap_or(2).into() } else { place };
            let name = row.get("name").copied().unwrap_or_default().trim_start_matches('*').to_owned();
            out.insert(name, (on("bold", BOLD) | on("italic", ITALIC) | on("underline", UNDERLINE), place > 6));
        }
    }
    out
}

fn ass(text: &str) -> Vec<Cue> {
    let looks = looks(text);
    let (mut out, mut order) = (Vec::new(), Vec::new());
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            order.clear();
        }
        let Some((key, value)) = line.split_once(':') else { continue };
        if key.eq_ignore_ascii_case("format") {
            order = value.split(',').map(|v| v.trim().to_lowercase()).collect::<Vec<_>>();
        }
        if !key.eq_ignore_ascii_case("dialogue") || order.is_empty() || out.len() >= MOST {
            continue;
        }
        // Only the last part, the text, can have commas.
        let row: HashMap<&str, &str> = order.iter().map(String::as_str).zip(value.splitn(order.len(), ',')).collect();
        let time = |name: &str| row.get(name).and_then(|v| clock(v));
        let (Some(from), Some(to), Some(said)) = (time("start"), time("end"), row.get("text")) else { continue };
        let (usual, top) = look(&looks, row.get("style").copied().unwrap_or_default());
        out.extend(cue(from, to, ass_styled(said, usual), top));
    }
    out
}

fn look(looks: &Looks, name: &str) -> (u8, bool) {
    let name = name.trim().trim_start_matches('*');
    looks.get(name).or(looks.get("Default")).copied().unwrap_or_default()
}

// From films -------------------------------------------------------------------------------------

/// When a line of a film ends: when the file says, or else with the next one.
fn timed_lines(lines: &[Line], of: impl Fn(&[u8]) -> (Styled, bool)) -> Vec<Cue> {
    let mut out: Vec<Cue> = Vec::new();
    for (i, l) in lines.iter().take(MOST).enumerate() {
        let next = || lines.get(i + 1).map(|n| n.from.saturating_sub(l.from)).filter(|n| *n > 0).unwrap_or(5000).min(10_000);
        let to = l.from.saturating_add(l.lasts.unwrap_or_else(next));
        let (said, top) = of(&l.said);
        out.extend(cue(l.from, to, said, top));
    }
    out.sort_by(|a, b| a.from.total_cmp(&b.from));
    out
}

/// SubRip and WebVTT in Matroska.
pub fn plain_lines(lines: &[Line]) -> Vec<Cue> {
    timed_lines(lines, |b| (styled(&String::from_utf8_lossy(b).replace("\r\n", "\n"), 0), false))
}

/// ASS in Matroska: its order, layer, style, name, three margins, effect and text. The styles are in the track.
pub fn ass_lines(head: &str, lines: &[Line]) -> Vec<Cue> {
    let looks = looks(head);
    timed_lines(lines, |b| {
        let said = String::from_utf8_lossy(b);
        let parts: Vec<&str> = said.splitn(9, ',').collect();
        let (usual, top) = look(&looks, parts.get(2).copied().unwrap_or_default());
        (ass_styled(parts.get(8).copied().unwrap_or_default(), usual), top)
    })
}

/// The text after its length, as MP4 files have it, and the rest.
pub fn counted(b: &[u8]) -> (String, &[u8]) {
    let Some((len, rest)) = b.split_first_chunk::<2>() else { return (String::new(), b) };
    let (text, rest) = rest.split_at(usize::from(u16::from_be_bytes(*len)).min(rest.len()));
    (decode(text), rest)
}

/// The timed text of MP4, whose styles count characters.
pub fn timed(lines: &[Line]) -> Vec<Cue> {
    timed_lines(lines, |b| {
        let (text, rest) = counted(b);
        let places: Vec<usize> = text.char_indices().map(|c| c.0).chain([text.len()]).collect();
        let mut out = Styled::default();
        let mut parts = Vec::new();
        let at = rest.windows(4).position(|w| w == b"styl").map_or(rest.len(), |i| i + 6);
        for s in rest[at.min(rest.len())..].as_chunks::<12>().0.iter().take(500) {
            let place = |i: usize| places[usize::from(u16::from_be_bytes([s[i], s[i + 1]])).min(places.len() - 1)];
            parts.push((place(0)..place(2), s[6] & 7));
        }
        parts.sort_by_key(|p| p.0.start);
        for (i, c) in text.char_indices() {
            out.set(parts.iter().find(|p| p.0.contains(&i)).map_or(0, |p| p.1));
            out.push(if c == '\r' { '\n' } else { c });
        }
        out.set(0);
        (out, false)
    })
}

/// WebVTT in MP4: boxes with the text, and empty ones for the time between.
pub fn boxed(lines: &[Line]) -> Vec<Cue> {
    fn part<'a>(mut b: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
        while let Some((head, _)) = b.split_first_chunk::<8>() {
            let size = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
            let whole = b.get(..size).filter(|w| w.len() >= 8)?;
            if &head[4..] == name {
                return Some(&whole[8..]);
            }
            b = &b[size..];
        }
        None
    }
    timed_lines(lines, |b| {
        let one = part(b, b"vttc").unwrap_or_default();
        let said = String::from_utf8_lossy(part(one, b"payl").unwrap_or_default()).into_owned();
        (styled(&said, 0), is_high(&String::from_utf8_lossy(part(one, b"sttg").unwrap_or_default())))
    })
}

/// Text from a file without what can't be shown.
pub fn tidy(text: &str) -> String {
    let mut out = Styled::default();
    text.chars().for_each(|c| out.push(c));
    mem::take(&mut out.text)
}

/// What is said at a time, the earliest first.
pub fn at(cues: &[Cue], time: f64) -> Vec<&Cue> {
    let end = cues.partition_point(|c| c.from <= time);
    let mut out: Vec<&Cue> = cues[..end].iter().rev().take(500).filter(|c| time < c.to).take(8).collect();
    out.reverse();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subrip_and_webvtt_are_read() {
        let srt = "\u{feff}1\r\n00:00:01,500 --> 00:00:02,000 X1:0\r\n<i>Hi</i> {\\an8}you <font color=\"red\">3 < 4</font>\r\n\r\n2\r\n0:1:0,5 --> 0:1:2\r\n&lt;b&gt;\r\n";
        let c = parse(&decode(srt.as_bytes()), "srt");
        assert_eq!((c.len(), &*c[0].text, c[0].from, c[0].to, c[0].top), (2, "Hi you 3 < 4", 1.5, 2.0, true));
        assert_eq!(c[0].marks, [(0..2, ITALIC)]);
        assert_eq!((&*c[1].text, c[1].from, c[1].to), ("<b>", 60.5, 62.0));
        let vtt = "WEBVTT\n\nNOTE x\n\n00:01.000 --> 00:02.000 line:0 align:start\n<v Ann><b>A</b> <00:01.500><c.loud>b</c>\n\n00:03.000 --> 00:02.000\nback\n";
        let c = parse(vtt, "vtt");
        assert_eq!((c.len(), &*c[0].text, c[0].top), (1, "A b", true));
        assert_eq!(c[0].marks, [(0..1, BOLD)]);
    }

    #[test]
    fn ass_is_plain_text_with_its_styles() {
        let head = "[V4+ Styles]\nFormat: Name, Bold, Italic, Alignment\nStyle: Default,0,0,2\nStyle: Up,-1,0,8\n[Events]\nFormat: Start, End, Style, Text\n";
        let events = "Dialogue: 0:00:02.00,0:00:03.00,Up,Top, {\\i1}yes{\\r}\\Nmore\nComment: 0:00:01.00,0:00:02.00,Default,no\nDialogue: 0:00:01.00,0:00:02.00,Default,{\\p1}m 0 0 l 5 5{\\p0}shape\n";
        let c = parse(&format!("{head}{events}"), "ass");
        assert_eq!(c.iter().map(|c| (&*c.text, c.top)).collect::<Vec<_>>(), [("shape", false), ("Top, yes\nmore", true)]);
        assert_eq!(c[1].marks, [(0..5, BOLD), (5..8, BOLD | ITALIC), (8..13, BOLD)]);
    }

    #[test]
    fn harmful_text_is_left_out() {
        let c = parse(&format!("0:01.0 --> 0:02.0\na\u{202e}b\u{0}c{}", "é".repeat(5000)), "srt");
        assert!(c[0].text.starts_with("abc") && c[0].text.chars().count() == LONGEST);
        assert!(parse("--> -->\n99:99:99:99 --> 1\nx\n4294967296:00 --> 5:00\nx", "srt").is_empty());
        for end in 0..60 {
            let _ = parse(&"{\\an8<i>\\p1}&amp;{<".repeat(3)[..end.min(50)], "ass");
            let _ = styled(&"{\\an8<i>\\p1}&amp;{<b".repeat(3)[..end], 0);
            let _ = ass_styled(&"{\\an8<i>\\p1}\\N&amp;{\\".repeat(3)[..end], 0);
        }
    }

    #[test]
    fn older_encodings_and_files_beside_a_film_are_found() {
        assert_eq!(decode(b"caf\xe9 \x93hi\x94"), "café “hi”");
        assert_eq!(decode(b"\xff\xfeh\0i\0"), "hi");
        let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples");
        let found: Vec<_> = beside(&samples.join("tracks.mkv")).into_iter().map(|(p, m)| (crate::load::file_name(&p), m)).collect();
        assert_eq!(found, [("tracks.en.srt".into(), "en".into()), ("tracks.fr.ass".into(), "fr".into())]);
        assert!(beside(&samples.join("clip.mkv")).is_empty());
        assert_eq!(read(&samples.join("tracks.fr.ass")).unwrap().len(), 2);
    }

    #[test]
    fn several_are_said_at_once() {
        let c = parse("0:01.0 --> 0:05.0\na\n\n0:02.0 --> 0:03.0\nb\n", "srt");
        let said = |t: f64| at(&c, t).iter().map(|c| c.text.clone()).collect::<String>();
        assert_eq!([0.5, 1.0, 2.5, 3.0, 5.0].map(said), ["", "a", "ab", "a", ""]);
    }
}
