//! Pages with their pictures in one file: MHTML, Safari's web archives, and mail. Each becomes a list of parts under
//! our own scheme, and the page's links to them are changed to match.

use std::collections::HashMap;

/// A mail can nest and repeat parts without end.
const MAX_PARTS: usize = 4000;
const MAX_DEPTH: usize = 12;

#[derive(Debug, PartialEq)]
pub struct Part {
    /// Where the web view asks for it.
    pub url: String,
    pub mime: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Mail {
    pub subject: String,
    /// From, To and the like, as they are in the mail.
    pub fields: Vec<(&'static str, String)>,
    pub attachments: Vec<(String, usize)>,
}

/// A page that is not on disk under its own name, such as one that was compressed.
pub fn single(html: &[u8]) -> Vec<Part> {
    vec![Part { url: ours("https://page/"), mime: "text/html".into(), bytes: html.to_vec() }]
}

/// The parts of an `.mhtml` file, the page first.
pub fn mhtml(file: &[u8]) -> Result<Vec<Part>, String> {
    let whole = Entity::parse(file, 0, &mut 0);
    let mut leaves = Vec::new();
    whole.leaves(&mut leaves);
    let page = leaves.iter().position(|e| matches!(&*e.mime(), "text/html" | "application/xhtml+xml")).ok_or("there is no page in this file")?;
    leaves.swap(0, page);
    let base = whole.header("snapshot-content-location").unwrap_or_else(|| "https://page/".into());
    let mut found = Vec::new();
    for (i, e) in leaves.iter().enumerate() {
        let place = e.header("content-location").or_else(|| (i == 0).then(|| base.clone()));
        let id = e.header("content-id").map(|c| format!("cid:{}", c.trim().trim_matches(['<', '>'])));
        let bytes = e.data();
        match (place, id) {
            (Some(p), Some(id)) => {
                found.push((p, e.served_as(), bytes.clone()));
                found.push((id, e.served_as(), bytes));
            }
            (Some(at), None) | (None, Some(at)) => found.push((at, e.served_as(), bytes)),
            (None, None) => {}
        }
    }
    Ok(link(found))
}

type Resource = (String, String, Vec<u8>);

/// The parts of a `.webarchive` file, the page first.
pub fn webarchive(file: &[u8]) -> Result<Vec<Part>, String> {
    let found = resources(file);
    if found.is_empty() { Err("this web archive is damaged, or empty".into()) } else { Ok(link(found)) }
}

#[cfg(target_os = "macos")]
fn resources(file: &[u8]) -> Vec<Resource> {
    use std::ffi::{CStr, c_char, c_void};
    unsafe extern "C" {
        fn web_archive(
            bytes: *const u8,
            length: usize,
            each: extern "C" fn(*mut c_void, *const c_char, *const c_char, *const c_char, *const u8, usize),
            to: *mut c_void,
        );
    }
    extern "C" fn each(to: *mut c_void, url: *const c_char, mime: *const c_char, charset: *const c_char, bytes: *const u8, length: usize) {
        // SAFETY: web.m passes `to` back as it got it, C strings, and `length` bytes that live through this call.
        unsafe {
            let found = &mut *to.cast::<Vec<Resource>>();
            let of = |s: *const c_char| CStr::from_ptr(s).to_string_lossy().into_owned();
            let bytes = if length == 0 { Vec::new() } else { std::slice::from_raw_parts(bytes, length).to_vec() };
            if found.len() < MAX_PARTS {
                found.push((of(url), served_as(&of(mime), &of(charset)), bytes));
            }
        }
    }
    let mut found: Vec<Resource> = Vec::new();
    // SAFETY: `each` runs only during the call.
    unsafe { web_archive(file.as_ptr(), file.len(), each, (&raw mut found).cast()) };
    found
}

#[cfg(not(target_os = "macos"))]
fn resources(file: &[u8]) -> Vec<Resource> {
    use super::plist::Plist;
    let Some(list) = Plist::read(file) else { return Vec::new() };
    let mut found = Vec::new();
    // Archives of frames are in those of their pages, and in a damaged file one can hold itself.
    let mut archives = vec![list.first()];
    let (mut seen, mut room) = (0, file.len().saturating_mul(4));
    while let Some(archive) = archives.get(seen).copied().filter(|_| seen < MAX_PARTS) {
        seen += 1;
        let all = list.get(archive, "WebMainResource").into_iter().chain(list.list(archive, "WebSubresources"));
        for r in all.take(MAX_PARTS - found.len().min(MAX_PARTS)) {
            let (Some(url), Some(mime)) = (list.text(r, "WebResourceURL"), list.text(r, "WebResourceMIMEType")) else { continue };
            // One resource can be in the list any number of times.
            let Some(data) = list.data(r, "WebResourceData").filter(|d| d.len() <= room) else { continue };
            room -= data.len();
            let charset = list.text(r, "WebResourceTextEncodingName").unwrap_or_default();
            found.push((url, served_as(&mime, &charset), data.to_vec()));
        }
        let more = list.list(archive, "WebSubframeArchives").into_iter().filter(|a| !archives.contains(a)).collect::<Vec<_>>();
        archives.extend(more);
    }
    found
}

/// The text of a mail as a page, with who sent it and what is attached.
pub fn mail(file: &[u8]) -> Result<(Vec<Part>, Mail), String> {
    let whole = Entity::parse(file, 0, &mut 0);
    if whole.header("from").is_none() && whole.header("subject").is_none() && whole.header("date").is_none() {
        return Err("this is not a mail: it has no From, Subject or Date line".into());
    }
    let mut mail = Mail { subject: whole.header("subject").unwrap_or_default(), ..Mail::default() };
    for (name, key) in [("From", "from"), ("To", "to"), ("Cc", "cc"), ("Date", "date")] {
        mail.fields.extend(whole.header(key).filter(|v| !v.is_empty()).map(|v| (name, v)));
    }
    let mut leaves = Vec::new();
    whole.leaves(&mut leaves);
    let body = |mime: &str| leaves.iter().position(|e| e.mime() == mime && !e.is_attachment());
    let shown = body("text/html").or_else(|| body("text/plain"));
    let mut found = Vec::new();
    match shown.map(|i| &leaves[i]) {
        Some(e) if e.mime() == "text/html" => found.push(("https://page/".into(), e.served_as(), e.data())),
        Some(e) => found.push((
            "https://page/".into(),
            served_as("text/html", &e.param("content-type", "charset").unwrap_or("utf-8".into())),
            as_page(&e.data()),
        )),
        None => found.push(("https://page/".into(), served_as("text/html", "utf-8"), as_page(b"This mail has no text."))),
    }
    let html = found[0].2.clone();
    for (i, e) in leaves.iter().enumerate() {
        if Some(i) == shown {
            continue;
        }
        let bytes = e.data();
        let id = e.header("content-id").map(|c| c.trim().trim_matches(['<', '>']).to_owned());
        let used = id.as_ref().is_some_and(|id| html.windows(id.len() + 4).any(|w| w.starts_with(b"cid:") && w.ends_with(id.as_bytes())));
        if let Some(name) = e.name().filter(|_| !used) {
            mail.attachments.push((name, bytes.len()));
        } else if e.is_attachment() && !used {
            mail.attachments.push((e.mime(), bytes.len()));
        }
        if let Some(id) = id {
            found.push((format!("cid:{id}"), e.served_as(), bytes));
        }
    }
    Ok((link(found), mail))
}

/// Plain text as a page that wraps, with links that can be clicked.
fn as_page(text: &[u8]) -> Vec<u8> {
    let mut out = b"<!DOCTYPE html><meta name=color-scheme content='light dark'><style>body{font:14px/1.5 -apple-system,sans-serif;\
        margin:20px 24px;white-space:pre-wrap;overflow-wrap:anywhere}</style><body>"
        .to_vec();
    let escape = |out: &mut Vec<u8>, b: u8| match b {
        b'<' => out.extend(b"&lt;"),
        b'>' => out.extend(b"&gt;"),
        b'&' => out.extend(b"&amp;"),
        b'"' => out.extend(b"&quot;"),
        _ => out.push(b),
    };
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        if rest.starts_with(b"http://") || rest.starts_with(b"https://") {
            let end = rest.iter().position(|b| b.is_ascii_whitespace() || b"<>\"".contains(b)).unwrap_or(rest.len());
            let end = end - rest[..end].iter().rev().take_while(|b| b".,;:!?)'".contains(b)).count();
            out.extend(b"<a href=\"");
            rest[..end].iter().for_each(|b| escape(&mut out, *b));
            out.extend(b"\">");
            rest[..end].iter().for_each(|b| escape(&mut out, *b));
            out.extend(b"</a>");
            at += end;
        } else {
            escape(&mut out, rest[0]);
            at += 1;
        }
    }
    out
}

/// Gives every resource its address in our scheme, and changes the pages and styles to use those.
fn link(found: Vec<Resource>) -> Vec<Part> {
    let map: HashMap<String, String> = found.iter().map(|(url, ..)| (without_fragment(url).to_owned(), ours(url))).collect();
    found
        .into_iter()
        .map(|(url, mime, bytes)| {
            let text = ["text/html", "text/css", "application/xhtml+xml", "image/svg+xml"].iter().any(|t| mime.starts_with(t));
            Part { url: ours(&url), mime, bytes: if text { relink(&bytes, &map) } else { bytes } }
        })
        .collect()
}

fn without_fragment(url: &str) -> &str {
    url.split('#').next().unwrap_or(url)
}

/// `https://a.com/b` becomes `abplus-part://a.com/b`, so links relative to it still work.
fn ours(url: &str) -> String {
    let url = without_fragment(url);
    let rest = match url.split_once("://") {
        Some(("http" | "https", rest)) => rest.to_owned(),
        Some(("file", rest)) => format!("file/{}", rest.trim_start_matches('/')),
        _ => match url.split_once(':') {
            Some(("cid", id)) => format!("cid/{id}"),
            Some((scheme, rest)) => format!("other/{scheme}/{rest}"),
            None => format!("page/{}", url.trim_start_matches('/')),
        },
    };
    let mut out = String::from("abplus-part://");
    for b in rest.bytes() {
        if b <= b' ' || b >= 0x7f || b"\"<>\\^`{|}".contains(&b) { out += &format!("%{b:02X}") } else { out.push(b as char) }
    }
    out
}

/// Replaces whole addresses in a page or a style sheet that are keys of `map`.
fn relink(text: &[u8], map: &HashMap<String, String>) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() + text.len() / 8);
    let mut at = 0;
    while at < text.len() {
        let starts = at == 0 || b"\"'(=, \t\r\n;".contains(&text[at - 1]);
        let rest = &text[at..];
        if starts && [&b"http"[..], b"cid:", b"file:"].iter().any(|s| rest.starts_with(s)) {
            let end = rest.iter().take(4096).position(|b| b"\"'()<> \t\r\n".contains(b)).unwrap_or(rest.len().min(4096));
            let end = end - rest[..end].iter().rev().take_while(|b| **b == b',').count();
            let url = String::from_utf8_lossy(&rest[..end]).replace("&amp;", "&");
            if let Some(to) = map.get(without_fragment(&url)) {
                out.extend(to.replace('&', "&amp;").bytes());
                if let Some((_, place)) = url.split_once('#') {
                    out.push(b'#');
                    out.extend(place.bytes());
                }
                at += end;
                continue;
            }
        }
        out.push(text[at]);
        at += 1;
    }
    out
}

fn served_as(mime: &str, charset: &str) -> String {
    let clean = |s: &str| -> String { s.chars().filter(|c| c.is_ascii_alphanumeric() || "/+-._".contains(*c)).collect() };
    let (mime, charset) = (clean(mime), clean(charset));
    if charset.is_empty() || !mime.starts_with("text/") { mime } else { format!("{mime}; charset={charset}") }
}

/// A MIME part, such as a whole mail or one of its attachments.
struct Entity<'a> {
    headers: Vec<(String, String)>,
    body: &'a [u8],
    parts: Vec<Entity<'a>>,
}

impl<'a> Entity<'a> {
    fn parse(bytes: &'a [u8], depth: usize, count: &mut usize) -> Entity<'a> {
        *count += 1;
        let mut headers: Vec<(String, String)> = Vec::new();
        let mut body = &bytes[bytes.len()..];
        let mut at = 0;
        while at < bytes.len() {
            let end = line_end(bytes, at);
            let line = trim_line(&bytes[at..end]);
            at = end;
            if line.is_empty() {
                body = &bytes[at..];
                break;
            }
            let line = String::from_utf8(line.to_vec()).unwrap_or_else(|e| latin(e.as_bytes()));
            if line.starts_with([' ', '\t']) {
                if let Some((_, v)) = headers.last_mut() {
                    v.push(' ');
                    v.push_str(line.trim());
                }
            } else if let Some((name, value)) = line.split_once(':') {
                headers.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
            }
        }
        let mut out = Entity { headers, body, parts: Vec::new() };
        if out.mime().starts_with("multipart/")
            && depth < MAX_DEPTH
            && let Some(edge) = out.param("content-type", "boundary").filter(|b| !b.is_empty())
        {
            let edge = format!("--{edge}");
            let (mut at, mut from) = (0, None);
            while at < body.len() {
                let end = line_end(body, at);
                if body[at..end].starts_with(edge.as_bytes()) {
                    if let Some(from) = from.filter(|_| *count < MAX_PARTS) {
                        out.parts.push(Entity::parse(trim_line(&body[from..at]), depth + 1, count));
                    }
                    from = Some(end);
                    if body[at + edge.len()..end].starts_with(b"--") {
                        from = None;
                        break;
                    }
                }
                at = end;
            }
            // The last one of a file that was cut short.
            if let Some(from) = from.filter(|_| *count < MAX_PARTS) {
                out.parts.push(Entity::parse(&body[from..], depth + 1, count));
            }
        }
        out
    }

    /// Every part that has no parts of its own.
    fn leaves<'b>(&'b self, out: &mut Vec<&'b Entity<'a>>) {
        if self.parts.is_empty() {
            out.push(self);
        }
        self.parts.iter().for_each(|p| p.leaves(out));
    }

    fn raw(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|h| h.0 == name).map(|h| h.1.as_str())
    }

    fn header(&self, name: &str) -> Option<String> {
        self.raw(name).map(words)
    }

    fn mime(&self) -> String {
        let kind = self.raw("content-type").unwrap_or("text/plain").split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
        if kind.contains('/') { kind } else { "text/plain".into() }
    }

    fn served_as(&self) -> String {
        served_as(&self.mime(), &self.param("content-type", "charset").unwrap_or_default())
    }

    fn is_attachment(&self) -> bool {
        self.raw("content-disposition").is_some_and(|d| d.trim_start().to_ascii_lowercase().starts_with("attachment"))
    }

    fn name(&self) -> Option<String> {
        self.param("content-disposition", "filename").or_else(|| self.param("content-type", "name")).filter(|n| !n.is_empty())
    }

    /// `charset` in `text/html; charset="utf-8"`. Long ones can be cut in pieces: `name*0`, `name*1`.
    fn param(&self, header: &str, name: &str) -> Option<String> {
        let value = self.raw(header)?;
        let mut pieces: Vec<String> = vec![String::new()];
        let mut quoted = false;
        for c in value.chars() {
            match c {
                '"' => quoted = !quoted,
                ';' if !quoted => pieces.push(String::new()),
                _ => pieces.last_mut()?.push(c),
            }
        }
        let mut out: Option<String> = None;
        for p in pieces.iter().skip(1) {
            let Some((key, value)) = p.split_once('=') else { continue };
            let (key, value) = (key.trim().to_ascii_lowercase(), value.trim());
            let mut bits = key.split('*');
            if bits.next() != Some(name) {
                continue;
            }
            let encoded = key.ends_with('*');
            let value = if !encoded {
                words(value)
            } else {
                // The first piece starts with the charset and the language.
                let mut cut = value.splitn(3, '\'');
                match (out.is_none(), cut.next(), cut.next(), cut.next()) {
                    (true, Some(charset), Some(_), Some(text)) => decode(charset, &percent(text)),
                    _ => decode("utf-8", &percent(value)),
                }
            };
            out.get_or_insert_default().push_str(&value);
        }
        out
    }

    fn data(&self) -> Vec<u8> {
        match self.raw("content-transfer-encoding").unwrap_or_default().trim().to_ascii_lowercase().as_str() {
            "base64" => base64(self.body),
            "quoted-printable" => quoted_printable(self.body, false),
            _ => self.body.to_vec(),
        }
    }
}

fn line_end(bytes: &[u8], from: usize) -> usize {
    bytes[from..].iter().position(|b| *b == b'\n').map_or(bytes.len(), |i| from + i + 1)
}

fn trim_line(line: &[u8]) -> &[u8] {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    line.strip_suffix(b"\r").unwrap_or(line)
}

fn base64(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut have) = (0u32, 0);
    for b in text {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => continue,
        };
        bits = bits << 6 | u32::from(v);
        have += 6;
        if have >= 8 {
            have -= 8;
            out.push((bits >> have) as u8);
            bits &= (1 << have) - 1;
        }
    }
    out
}

fn hex(pair: Option<&[u8]>) -> Option<u8> {
    let digit = |b: u8| (b as char).to_digit(16);
    let pair = pair?;
    Some((digit(pair[0])? << 4 | digit(pair[1])?) as u8)
}

/// In a header, an underscore is a space.
fn quoted_printable(text: &[u8], header: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut at = 0;
    while at < text.len() {
        match text[at] {
            b'=' => {
                if let Some(b) = hex(text.get(at + 1..at + 3)) {
                    out.push(b);
                    at += 3;
                    continue;
                }
                // A line that goes on in the next one.
                let end = line_end(text, at);
                if text[at + 1..end].iter().all(u8::is_ascii_whitespace) {
                    at = end;
                    continue;
                }
                out.push(b'=');
            }
            b'_' if header => out.push(b' '),
            b => out.push(b),
        }
        at += 1;
    }
    out
}

fn percent(text: &str) -> Vec<u8> {
    let text = text.as_bytes();
    let (mut out, mut at) = (Vec::new(), 0);
    while at < text.len() {
        match hex(text.get(at + 1..at + 3)).filter(|_| text[at] == b'%') {
            Some(b) => {
                out.push(b);
                at += 3;
            }
            None => {
                out.push(text[at]);
                at += 1;
            }
        }
    }
    out
}

/// The characters of Windows-1252.
pub fn latin(bytes: &[u8]) -> String {
    // What Windows has where Latin-1 has control codes.
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—',
        '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
    ];
    bytes.iter().map(|b| if (0x80..0xa0).contains(b) { HIGH[usize::from(b - 0x80)] } else { *b as char }).collect()
}

fn decode(charset: &str, bytes: &[u8]) -> String {
    match charset.to_ascii_lowercase().as_str() {
        "iso-8859-1" | "iso-8859-15" | "windows-1252" => latin(bytes),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// Decodes `=?utf-8?B?…?=` in a header.
fn words(value: &str) -> String {
    let mut out = String::new();
    let mut rest = value;
    let mut after_word = false;
    while let Some(start) = rest.find("=?") {
        let (before, word) = rest.split_at(start);
        let mut bits = word[2..].splitn(4, '?');
        let found = match (bits.next(), bits.next(), bits.next(), bits.next()) {
            (Some(charset), Some(how), Some(text), Some(tail)) if tail.starts_with('=') => {
                let bytes = if how.eq_ignore_ascii_case("b") { base64(text.as_bytes()) } else { quoted_printable(text.as_bytes(), true) };
                Some((decode(charset.split('*').next().unwrap_or(charset), &bytes), &tail[1..]))
            }
            _ => None,
        };
        // The space between two encoded words is not part of the text.
        if !(after_word && found.is_some() && before.trim().is_empty()) {
            out += before;
        }
        match found {
            Some((text, tail)) => {
                out += &text;
                rest = tail;
                after_word = true;
            }
            None => {
                out += "=?";
                rest = &word[2..];
                after_word = false;
            }
        }
    }
    out + rest
}

/// Whether a page has scripts, and whether it asks other sites for pictures, styles and the like.
pub fn wants(page: &[u8]) -> (bool, bool) {
    let page = page[..page.len().min(16 << 20)].to_ascii_lowercase();
    let mut scripts = false;
    let mut outside = false;
    for (at, b) in page.iter().enumerate() {
        let rest = &page[at..];
        scripts |= *b == b'<' && rest.starts_with(b"<script");
        if !outside
            && (rest.starts_with(b"http://")
                || rest.starts_with(b"https://")
                || (rest.starts_with(b"//") && at > 0 && b"\"'(=".contains(&page[at - 1])))
        {
            let before = page[at.saturating_sub(12)..at].trim_ascii_end();
            let before = before.strip_suffix(b"\"").or_else(|| before.strip_suffix(b"'")).unwrap_or(before).trim_ascii_end();
            outside = [&b"src="[..], b"srcset=", b"url(", b"background=", b"poster=", b"@import", b" data="].iter().any(|s| before.ends_with(s));
            if before.ends_with(b"href=") {
                let from = page[..at].iter().rposition(|b| *b == b'<').unwrap_or(0);
                let to = rest.iter().position(|b| *b == b'>').map_or(page.len(), |i| at + i);
                let tag = &page[from..to];
                outside |=
                    tag.starts_with(b"<link") && [&b"stylesheet"[..], b"icon", b"preload"].iter().any(|r| tag.windows(r.len()).any(|w| w == *r));
            }
        }
        if scripts && outside {
            break;
        }
    }
    (scripts, outside)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(name: &str) -> Vec<u8> {
        std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("samples").join(name)).unwrap()
    }

    fn text(p: &Part) -> String {
        String::from_utf8_lossy(&p.bytes).into_owned()
    }

    #[test]
    fn a_mail_shows_its_page_and_lists_what_is_attached() {
        let (parts, mail) = mail(&sample("mail.eml")).unwrap();
        assert_eq!(mail.subject, "Çay saati – Thursday");
        assert_eq!(mail.fields[0], ("From", "Ayşe Örnek <ayse@example.com>".into()));
        assert_eq!(mail.attachments, [("plan ü.csv".to_owned(), 16)]);
        assert_eq!(parts[0].mime, "text/html; charset=utf-8");
        assert!(text(&parts[0]).contains(r#"<img src="abplus-part://cid/logo@example.com""#), "{}", text(&parts[0]));
        assert_eq!((parts[1].url.as_str(), parts[1].mime.as_str()), ("abplus-part://cid/logo@example.com", "image/png"));
        assert!(parts[1].bytes.starts_with(b"\x89PNG"));
        assert_eq!(wants(&parts[0].bytes), (false, true));
    }

    #[test]
    fn plain_mail_becomes_a_page() {
        let (parts, m) = mail(b"From: a@b.c\nSubject: =?iso-8859-1?Q?caf=E9_?= =?utf-8?B?4pyT?=\n\n1 < 2, see https://a.com/x?y=1&z=2.\n").unwrap();
        assert_eq!(m.subject, "café ✓");
        assert!(
            text(&parts[0]).ends_with("1 &lt; 2, see <a href=\"https://a.com/x?y=1&amp;z=2\">https://a.com/x?y=1&amp;z=2</a>.\n"),
            "{}",
            text(&parts[0])
        );
        assert!(mail(b"hello\n\nworld").is_err());
    }

    #[test]
    fn saved_pages_find_their_parts() {
        let parts = mhtml(&sample("page.mhtml")).unwrap();
        assert_eq!(parts[0].url, "abplus-part://example.com/a/page.html");
        let page = text(&parts[0]);
        assert!(page.contains(r#"href="abplus-part://example.com/style.css?v=1&amp;w=2""#), "{page}");
        assert!(page.contains(r#"href="https://example.com/elsewhere""#));
        let saved = webarchive(&sample("page.webarchive")).unwrap();
        assert_eq!(saved[0].url, "abplus-part://example.com/a/page.html");
        assert!(webarchive(b"bplist00 nonsense").is_err());
        assert!(mhtml(b"Content-Type: multipart/related; boundary=x\n\n--x\n").is_err());
    }

    #[test]
    fn damaged_mail_does_no_harm() {
        let whole = sample("mail.eml");
        for cut in (0..whole.len()).step_by(37) {
            let _ = mail(&whole[..cut]);
            let _ = mhtml(&whole[cut..]);
        }
        let whole = sample("page.webarchive");
        for at in 0..whole.len() {
            let mut bad = whole.clone();
            bad[at] ^= 0x15;
            let _ = webarchive(&bad);
            let _ = webarchive(&whole[..at]);
        }
        // Parts inside parts without end.
        let deep = "Content-Type: multipart/mixed; boundary=x\n\n--x\n".repeat(500);
        let _ = mhtml(deep.as_bytes());
        assert_eq!(quoted_printable(b"a=\r\nb=3D=zz=", false), b"ab==zz");
        assert_eq!(base64(b"aGk=\r\n!"), b"hi");
    }

    #[test]
    fn pages_say_what_they_want() {
        assert_eq!(wants(b"<a href='https://a.com'>x</a>"), (false, false));
        assert_eq!(wants(b"<SCRIPT>1</SCRIPT><img src=\"HTTPS://a.com/x.png\">"), (true, true));
        assert_eq!(wants(b"<link rel=stylesheet href=//a.com/x.css>"), (false, true));
        assert_eq!(wants(b"<link rel=canonical href=https://a.com/>"), (false, false));
    }
}
