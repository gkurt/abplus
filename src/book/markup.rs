//! Just enough of XML and HTML for the lists in a book, and for the words of its chapters. Never fails: what makes no
//! sense is text or left out.

/// A tag or what is between two.
pub enum Piece<'a> {
    Text(&'a str),
    /// A name without its prefix, the attributes as they are written, and whether it closes itself.
    Open(&'a str, &'a str, bool),
    Close(&'a str),
}

pub struct Pieces<'a>(&'a str);

pub fn pieces(text: &str) -> Pieces<'_> {
    Pieces(text)
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

impl<'a> Iterator for Pieces<'a> {
    type Item = Piece<'a>;

    fn next(&mut self) -> Option<Piece<'a>> {
        loop {
            let s = self.0;
            if s.is_empty() {
                return None;
            }
            let Some(rest) = s.strip_prefix('<') else {
                let end = s.find('<').unwrap_or(s.len());
                self.0 = &s[end..];
                return Some(Piece::Text(&s[..end]));
            };
            let until = |s: &'a str, end: &str| s.find(end).map_or("", |i| &s[i + end.len()..]);
            if let Some(inside) = rest.strip_prefix("!--") {
                self.0 = until(inside, "-->");
                continue;
            }
            if let Some(inside) = rest.strip_prefix("![CDATA[") {
                let end = inside.find("]]>").unwrap_or(inside.len());
                self.0 = inside.get(end + 3..).unwrap_or("");
                return Some(Piece::Text(&inside[..end]));
            }
            if rest.starts_with('?') {
                self.0 = until(rest, "?>");
                continue;
            }
            if rest.starts_with('!') {
                // A DOCTYPE may have a list of its own between brackets.
                let (close, open) = (rest.find('>').unwrap_or(rest.len()), rest.find('[').unwrap_or(rest.len()));
                self.0 = if open < close { until(rest, "]>") } else { rest.get(close + 1..).unwrap_or("") };
                continue;
            }
            // A quoted `>` doesn't end a tag.
            let mut quote = None;
            let end = rest.bytes().position(|b| {
                match quote {
                    Some(q) if b == q => quote = None,
                    None if b == b'"' || b == b'\'' => quote = Some(b),
                    None if b == b'>' => return true,
                    _ => {}
                }
                false
            });
            let end = end.or_else(|| rest.find('>')).unwrap_or(rest.len());
            let tag = &rest[..end];
            self.0 = rest.get(end + 1..).unwrap_or("");
            if let Some(name) = tag.strip_prefix('/') {
                return Some(Piece::Close(local(name.trim())));
            }
            let (tag, alone) = tag.strip_suffix('/').map_or((tag, false), |t| (t, true));
            let at = tag.find(|c: char| c.is_ascii_whitespace()).unwrap_or(tag.len());
            if tag[..at].starts_with(|c: char| c.is_alphabetic() || c == '_') {
                return Some(Piece::Open(local(&tag[..at]), &tag[at..], alone));
            }
        }
    }
}

/// The value of an attribute, whatever the prefix of its name.
pub fn attribute(all: &str, name: &str) -> Option<String> {
    let mut rest = all;
    loop {
        let (key, after) = rest.split_once('=')?;
        let after = after.trim_start();
        let quote = after.chars().next()?;
        let (value, next) = if matches!(quote, '"' | '\'') { after[1..].split_once(quote)? } else { after.split_once(' ').unwrap_or((after, "")) };
        if local(key.split_whitespace().last().unwrap_or_default()).eq_ignore_ascii_case(name) {
            return Some(plain(value));
        }
        rest = next;
    }
}

/// Text with its entities read.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        let name = rest.get(..rest.len().min(12)).or_else(|| rest.split('&').next()).and_then(|s| s.split_once(';')).map(|(n, _)| n);
        let c = name.and_then(|n| match n {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some('\u{a0}'),
            "ndash" => Some('–'),
            "mdash" => Some('—'),
            "hellip" => Some('…'),
            "lsquo" => Some('‘'),
            "rsquo" => Some('’'),
            "ldquo" => Some('“'),
            "rdquo" => Some('”'),
            "copy" => Some('©'),
            "eacute" => Some('é'),
            n => {
                let n = n.strip_prefix('#')?;
                let code = n.strip_prefix(['x', 'X']).map_or_else(|| n.parse().ok(), |h| u32::from_str_radix(h, 16).ok());
                code.and_then(char::from_u32)
            }
        });
        match (c, name) {
            (Some(c), Some(n)) => {
                out.push(c);
                rest = &rest[n.len() + 1..];
            }
            _ => out.push('&'),
        }
    }
    out + rest
}

/// On one line, without spaces to spare.
pub fn tidy(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The words of a page in lower case, each block on a line of its own.
pub fn words(page: &str) -> String {
    let mut out = String::with_capacity(page.len() / 2);
    let mut hidden = 0usize;
    for p in pieces(page) {
        match p {
            Piece::Open("head" | "style" | "script", _, false) => hidden += 1,
            Piece::Close("head" | "style" | "script") => hidden = hidden.saturating_sub(1),
            Piece::Open("p" | "div" | "li" | "td" | "th" | "pre" | "br" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "text", ..)
            | Piece::Close("p" | "div" | "li" | "td" | "th" | "pre" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "text") => out.push('\n'),
            Piece::Text(t) if hidden == 0 => {
                out.extend(plain(t).chars().map(|c| if c.is_whitespace() { ' ' } else { c }).flat_map(char::to_lowercase))
            }
            _ => {}
        }
    }
    out
}

/// The text of a file, in UTF-8 or UTF-16.
pub fn text(bytes: &[u8]) -> String {
    let wide = |of: fn([u8; 2]) -> u16| String::from_utf16_lossy(&bytes[2..].as_chunks::<2>().0.iter().map(|c| of([c[0], c[1]])).collect::<Vec<_>>());
    match bytes {
        [0xff, 0xfe, ..] => wide(u16::from_le_bytes),
        [0xfe, 0xff, ..] => wide(u16::from_be_bytes),
        _ => String::from_utf8_lossy(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)).into_owned(),
    }
}
