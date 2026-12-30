//! What is in an EPUB: a ZIP of web pages, with one file that lists them in order and one with the contents.

use std::collections::{HashMap, HashSet};
use std::fmt::Write;

use super::markup::{Piece, attribute, pieces, plain, text, tidy, words};
use crate::core::{Listing, MemberKind, Tree, unpack};
use crate::web::Part;

const HOME: &str = "abplus-part://book/";
/// Of all its files unpacked, which are kept in memory.
const LARGEST: u64 = 512 << 20;
const MOST_ENTRIES: usize = 5000;

pub struct Chapter {
    pub url: String,
    /// In lower case, for the search.
    pub words: String,
}

/// A line of the table of contents.
pub struct Entry {
    pub name: String,
    pub depth: usize,
    pub chapter: usize,
    pub url: String,
}

pub struct Epub {
    pub parts: Vec<Part>,
    pub chapters: Vec<Chapter>,
    pub entries: Vec<Entry>,
    pub title: String,
    pub author: String,
    /// Its pages have a set size, as in a picture book.
    pub fixed: bool,
    /// It runs from right to left.
    pub backwards: bool,
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    /// CommonCrypto's, which is part of every program on macOS.
    fn CC_SHA1(data: *const std::ffi::c_void, len: u32, out: *mut u8) -> *mut u8;
}

#[cfg(target_os = "macos")]
fn sha1(bytes: &[u8]) -> [u8; 20] {
    let mut out = [0; 20];
    // SAFETY: SHA-1 has 20 bytes.
    unsafe { CC_SHA1(bytes.as_ptr().cast(), bytes.len() as u32, out.as_mut_ptr()) };
    out
}

#[cfg(not(target_os = "macos"))]
fn sha1(bytes: &[u8]) -> [u8; 20] {
    let mut state = [0x6745_2301u32, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476, 0xc3d2_e1f0];
    let mut all = [bytes, &[0x80]].concat();
    all.resize((all.len() + 8).next_multiple_of(64) - 8, 0);
    all.extend((bytes.len() as u64 * 8).to_be_bytes());
    for block in all.as_chunks::<64>().0 {
        let mut words = [0u32; 80];
        for (w, b) in words.iter_mut().zip(block.as_chunks::<4>().0) {
            *w = u32::from_be_bytes(*b);
        }
        for i in 16..80 {
            words[i] = (words[i - 3] ^ words[i - 8] ^ words[i - 14] ^ words[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = state;
        for (i, w) in words.iter().enumerate() {
            let (f, k) = match i / 20 {
                0 => (b & c | !b & d, 0x5a82_7999),
                1 => (b ^ c ^ d, 0x6ed9_eba1),
                2 => (b & c | b & d | c & d, 0x8f1b_bcdc),
                _ => (b ^ c ^ d, 0xca62_c1d6u32),
            };
            let next = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*w);
            (e, d, c, b, a) = (d, c, b.rotate_left(30), a, next);
        }
        for (s, v) in state.iter_mut().zip([a, b, c, d, e]) {
            *s = s.wrapping_add(v);
        }
    }
    let mut out = [0; 20];
    out.as_chunks_mut::<4>().0.iter_mut().zip(state).for_each(|(o, s)| *o = s.to_be_bytes());
    out
}

/// How a font was made useless outside its book.
#[derive(Clone, Copy, PartialEq)]
enum Scramble {
    Idpf,
    Adobe,
}

/// The path that `link` means in the file `from`, without the place in the page.
fn resolve(from: &str, link: &str) -> String {
    let link = crate::links::decoded(link.split(['#', '?']).next().unwrap_or_default());
    let mut at: Vec<&str> =
        if link.starts_with('/') { Vec::new() } else { from.rsplit_once('/').map_or(Vec::new(), |(d, _)| d.split('/').collect()) };
    for part in link.split('/') {
        match part {
            "" | "." => {}
            ".." => _ = at.pop(),
            p => at.push(p),
        }
    }
    at.join("/")
}

fn address(path: &str) -> String {
    let mut out = HOME.to_owned();
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) { out.push(b as char) } else { _ = write!(out, "%{b:02X}") }
    }
    out
}

/// The address that a link in the page at `from` means.
pub fn beside(from: &str, link: &str) -> String {
    address(&resolve(&crate::links::decoded(from.strip_prefix(HOME).unwrap_or(from)), link))
}

fn mime(path: &str) -> &'static str {
    match path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).as_deref() {
        Some("xhtml" | "html" | "htm" | "xml") => "application/xhtml+xml",
        Some("css") => "text/css",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("ttf") => "font/ttf",
        Some("otf") => "font/otf",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("mp3") => "audio/mpeg",
        Some("mp4" | "m4a" | "m4v") => "video/mp4",
        _ => "application/octet-stream",
    }
}

/// WebKit stops at the first mistake in XML, and forgives all of them in HTML.
fn page_type(page: &str) -> &'static str {
    // XML knows no names for characters but its own, unless the page says that it is XHTML of old.
    let named = !page.contains("//W3C//DTD XHTML")
        && page.split('&').skip(1).any(|r| {
            r.split_once(';').is_some_and(|(n, _)| n.len() < 10 && !n.starts_with('#') && !matches!(n, "amp" | "lt" | "gt" | "quot" | "apos"))
        });
    let whole = !named && page.contains("http://www.w3.org/1999/xhtml") && Tree::read(page.as_bytes(), "a.xml").is_ok_and(|t| t.error.is_none());
    if whole { "application/xhtml+xml" } else { "text/html; charset=utf-8" }
}

fn unscramble(bytes: &mut [u8], how: Scramble, id: &str) {
    let (key, most) = match how {
        Scramble::Idpf => {
            let id: String = id.chars().filter(|c| !matches!(c, ' ' | '\t' | '\r' | '\n')).collect();
            (sha1(id.as_bytes()).to_vec(), 1040)
        }
        Scramble::Adobe => {
            let digits: Vec<u32> = id.rsplit(':').next().unwrap_or_default().chars().filter_map(|c| c.to_digit(16)).collect();
            if digits.len() != 32 {
                return;
            }
            (digits.chunks(2).map(|d| (d[0] * 16 + d[1]) as u8).collect::<Vec<u8>>(), 1024)
        }
    };
    bytes.iter_mut().take(most).zip(key.iter().cycle()).for_each(|(b, k)| *b ^= k);
}

/// A link of the contents: its name, depth and address.
type Line = (String, usize, String);

/// The contents of EPUB 3, a page with a list in it.
fn from_page(page: &str) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    let (mut inside, mut depth) = (false, 0usize);
    let mut open: Option<(String, String)> = None;
    for p in pieces(page) {
        match p {
            Piece::Open("nav", a, _) => inside = attribute(a, "type").is_none_or(|t| t.split_whitespace().any(|t| t == "toc")) && out.is_empty(),
            Piece::Close("nav") => inside = false,
            _ if !inside => {}
            Piece::Open("ol", ..) => depth += 1,
            Piece::Close("ol") => depth = depth.saturating_sub(1),
            Piece::Open("a", a, false) => open = Some((String::new(), attribute(a, "href").unwrap_or_default())),
            Piece::Open("span", _, false) if open.is_none() && depth > 0 => open = Some((String::new(), String::new())),
            Piece::Text(t) => {
                if let Some((name, _)) = &mut open {
                    name.push_str(&plain(t));
                }
            }
            Piece::Close(tag @ ("a" | "span")) if (tag == "a" || open.as_ref().is_some_and(|o| o.1.is_empty())) => {
                out.extend(open.take().map(|(name, url)| (tidy(&name), depth.saturating_sub(1), url)));
            }
            _ => {}
        }
    }
    out
}

/// The contents of EPUB 2, in XML of their own.
fn from_ncx(page: &str) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    let (mut depth, mut naming) = (0usize, false);
    for p in pieces(page) {
        match p {
            Piece::Open("navPoint", ..) => {
                depth += 1;
                out.push((String::new(), depth - 1, String::new()));
            }
            Piece::Close("navPoint") => depth = depth.saturating_sub(1),
            Piece::Open("navLabel", ..) => naming = depth > 0,
            Piece::Close("navLabel") => naming = false,
            Piece::Text(t) if naming => {
                if let Some(last) = out.last_mut() {
                    last.0 = tidy(&format!("{}{}", last.0, plain(t)));
                }
            }
            Piece::Open("content", a, _) if depth > 0 => {
                if let Some(last) = out.last_mut().filter(|l| l.2.is_empty()) {
                    last.2 = attribute(a, "src").unwrap_or_default();
                }
            }
            _ => {}
        }
    }
    out
}

pub fn read(bytes: &[u8]) -> Result<Epub, String> {
    let list = Listing::read(bytes)?;
    if !list.zip {
        return Err("it is not a ZIP".into());
    }
    let files: Vec<_> = list.members.iter().filter(|m| m.kind == MemberKind::File).collect();
    if files.iter().try_fold(0u64, |sum, m| sum.checked_add(m.size)).is_none_or(|all| all > LARGEST) {
        return Err("it is larger than 512 MB when unpacked, which is over the limit".into());
    }
    let find = |path: &str| files.iter().rev().find(|m| m.path == path).or_else(|| files.iter().find(|m| m.path.eq_ignore_ascii_case(path)));
    let load = |path: &str| -> Option<Vec<u8>> {
        let mut out = Vec::new();
        unpack(bytes, list.zip, find(path)?, &mut out).ok()?;
        Some(out)
    };
    let main = load("META-INF/container.xml").and_then(|c| {
        pieces(&text(&c)).find_map(|p| match p {
            Piece::Open("rootfile", a, _) => attribute(a, "full-path"),
            _ => None,
        })
    });
    // Some books lack the file that names the list.
    let main = main.filter(|m| find(m).is_some()).or_else(|| files.iter().find(|m| m.path.ends_with(".opf")).map(|m| m.path.clone()));
    let main = main.ok_or("it has no list of its pages")?;
    let opf = text(&load(&main).ok_or("the list of its pages is damaged")?);

    let mut types = HashMap::new();
    let mut by_id = HashMap::new();
    let (mut order, mut ids) = (Vec::new(), HashMap::new());
    let (mut title, mut author, mut id) = (String::new(), String::new(), String::new());
    let (mut contents, mut ncx, mut wanted_id, mut fixed, mut backwards) = (None, None, None, false, false);
    let mut within = (String::new(), String::new());
    for p in pieces(&opf) {
        match p {
            Piece::Open(name, a, alone) => {
                let get = |key: &str| attribute(a, key).unwrap_or_default();
                match name {
                    "package" => wanted_id = attribute(a, "unique-identifier"),
                    "item" => {
                        let path = resolve(&main, &get("href"));
                        if get("properties").split_whitespace().any(|p| p == "nav") {
                            contents = Some(path.clone());
                        }
                        let kind = get("media-type");
                        if kind == "application/x-dtbncx+xml" {
                            ncx = Some(path.clone());
                        }
                        types.insert(path.clone(), kind);
                        by_id.insert(get("id"), path);
                    }
                    "spine" => {
                        backwards = get("page-progression-direction") == "rtl";
                        ncx = by_id.get(&get("toc")).cloned().or(ncx);
                    }
                    "itemref" => order.extend(by_id.get(&get("idref")).cloned()),
                    "meta" if get("name") == "fixed-layout" => fixed = get("content") == "true",
                    _ => {}
                }
                let key = if name == "meta" { get("property") } else { name.to_owned() };
                within = if alone { Default::default() } else { (key, get("id")) };
            }
            Piece::Text(t) => match &*within.0 {
                "title" if title.is_empty() => title = tidy(&plain(t)),
                "creator" if author.is_empty() => author = tidy(&plain(t)),
                "identifier" => _ = ids.insert(within.1.clone(), plain(t).trim().to_owned()),
                "rendition:layout" => fixed = t.trim() == "pre-paginated",
                _ => {}
            },
            Piece::Close(_) => within = Default::default(),
        }
    }
    if let Some(i) = wanted_id.and_then(|w| ids.remove(&w)).or_else(|| ids.into_values().next()) {
        id = i;
    }

    let mut scrambled = HashMap::new();
    let mut how = None;
    for p in load("META-INF/encryption.xml").as_deref().map(text).iter().flat_map(|t| pieces(t)) {
        match p {
            Piece::Open("EncryptedData", ..) => how = None,
            // A key has a method of its own, inside that of the file.
            Piece::Open("EncryptionMethod", a, _) if how.is_none() => {
                how = Some(match attribute(a, "Algorithm").unwrap_or_default().as_str() {
                    "http://www.idpf.org/2008/embedding" => Some(Scramble::Idpf),
                    "http://ns.adobe.com/pdf/enc#RC" => Some(Scramble::Adobe),
                    _ => None,
                });
            }
            Piece::Open("CipherReference", a, _) => {
                scrambled.insert(resolve("", &attribute(a, "URI").unwrap_or_default()), how.flatten());
            }
            _ => {}
        }
    }

    let mut seen = HashSet::new();
    order.retain(|p| find(p).is_some() && seen.insert(p.clone()));
    if order.is_empty() {
        return Err("it has no pages".into());
    }
    if order.iter().any(|p| scrambled.get(p) == Some(&None)) {
        return Err("it has copy protection".into());
    }

    let mut parts = Vec::with_capacity(files.len());
    let mut chapters = Vec::with_capacity(order.len());
    let mut add = |path: &str, chapter: bool| {
        let Some(mut data) = load(path) else { return };
        if let Some(Some(how)) = scrambled.get(path) {
            unscramble(&mut data, *how, &id);
        }
        let said = types.get(path).filter(|t| t.contains('/')).map_or(mime(path), |t| &**t);
        let page = matches!(said, "application/xhtml+xml" | "text/html" | "application/x-dtbook+xml") || (chapter && !said.starts_with("image/"));
        let mut kind = said.to_owned();
        let mut found = String::new();
        if page || chapter {
            let t = text(&data);
            if page {
                kind = page_type(&t).to_owned();
                if kind.starts_with("text/html") {
                    data = t.clone().into_bytes();
                }
            }
            if chapter {
                found = words(&t);
            }
        }
        parts.push(Part { url: address(path), mime: kind, bytes: data });
        if chapter {
            chapters.push(Chapter { url: address(path), words: found });
        }
    };
    for p in &order {
        add(p, true);
    }
    for m in &files {
        if !seen.contains(&m.path) && !m.path.starts_with("META-INF/") {
            add(&m.path, false);
        }
    }
    if chapters.is_empty() {
        return Err("its pages are damaged".into());
    }

    let at: HashMap<&str, usize> = chapters.iter().enumerate().map(|(i, c)| (&*c.url, i)).collect();
    let lines = |path: &Option<String>, of: fn(&str) -> Vec<Line>| -> Vec<Entry> {
        let Some((path, t)) = path.as_ref().and_then(|p| Some((p, text(&load(p)?)))) else { return Vec::new() };
        let all = of(&t).into_iter().take(MOST_ENTRIES).collect::<Vec<_>>();
        let mut out = Vec::new();
        for (i, (name, depth, link)) in all.iter().enumerate() {
            // The name of a group leads to the first thing in it.
            let link = if link.is_empty() { all[i..].iter().map(|l| &l.2).find(|l| !l.is_empty()).unwrap_or(link) } else { link };
            let mut url = address(&resolve(path, link));
            let Some(&chapter) = at.get(&*url) else { continue };
            if let Some((_, place)) = link.split_once('#') {
                let _ = write!(url, "#{place}");
            }
            if !name.is_empty() {
                out.push(Entry { name: name.clone(), depth: *depth, chapter, url });
            }
        }
        out
    };
    let mut entries = lines(&contents, from_page);
    if entries.is_empty() {
        entries = lines(&ncx, from_ncx);
    }
    Ok(Epub { entries, parts, chapters, title, author, fixed, backwards })
}
