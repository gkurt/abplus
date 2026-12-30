//! What a PDF is made of: reading its objects from bytes, and writing them.

use std::ops::Range;
use std::sync::Arc;

/// Objects in objects, more than any program writes.
const DEEPEST: usize = 100;

#[derive(Clone, Debug, PartialEq)]
pub enum Obj {
    Null,
    Bool(bool),
    Int(i64),
    Real(f64),
    Name(Vec<u8>),
    Text(Vec<u8>),
    List(Vec<Obj>),
    Dict(Dict),
    Stream(Dict, Data),
    Ref(u32, u16),
}

/// The bytes of a stream as they are in a file, still packed. They share the file they came from.
#[derive(Clone, Debug)]
pub struct Data {
    file: Arc<[u8]>,
    range: Range<usize>,
}

impl PartialEq for Data {
    fn eq(&self, other: &Data) -> bool {
        self.bytes() == other.bytes()
    }
}

impl Data {
    pub fn new(bytes: Vec<u8>) -> Data {
        Data { range: 0..bytes.len(), file: bytes.into() }
    }

    pub fn part(file: &Arc<[u8]>, range: Range<usize>) -> Data {
        Data { file: file.clone(), range }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.file[self.range.clone()]
    }
}

/// Keys and values, in their order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dict(Vec<(Vec<u8>, Obj)>);

impl Dict {
    pub fn get(&self, key: &str) -> Option<&Obj> {
        self.0.iter().find(|(k, _)| k == key.as_bytes()).map(|(_, v)| v)
    }

    pub fn has(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    pub fn set(&mut self, key: &str, value: Obj) {
        self.put(key.as_bytes().to_vec(), value);
    }

    pub fn put(&mut self, key: Vec<u8>, value: Obj) {
        match self.0.iter_mut().find(|(k, _)| *k == key) {
            Some((_, v)) => *v = value,
            None => self.0.push((key, value)),
        }
    }

    pub fn with(mut self, key: &str, value: Obj) -> Dict {
        self.set(key, value);
        self
    }

    pub fn remove(&mut self, key: &str) {
        self.0.retain(|(k, _)| k != key.as_bytes());
    }

    pub fn iter(&self) -> impl Iterator<Item = (&[u8], &Obj)> {
        self.0.iter().map(|(k, v)| (&**k, v))
    }

    pub fn is(&self, key: &str, name: &str) -> bool {
        self.get(key).is_some_and(|v| v.is_name(name))
    }
}

impl Obj {
    pub fn name(name: &str) -> Obj {
        Obj::Name(name.as_bytes().to_vec())
    }

    /// Text that a person reads, in the first encoding that has all of it.
    pub fn words(text: &str) -> Obj {
        if text.bytes().all(|b| matches!(b, b' '..=b'~' | b'\n' | b'\r' | b'\t')) {
            return Obj::Text(text.as_bytes().to_vec());
        }
        Obj::Text([0xfe, 0xff].into_iter().chain(text.encode_utf16().flat_map(u16::to_be_bytes)).collect())
    }

    pub fn numbers(all: &[f64]) -> Obj {
        Obj::List(all.iter().map(|n| Obj::real(*n)).collect())
    }

    /// A number to a thousandth, which is finer than anyone sees.
    pub fn real(n: f64) -> Obj {
        let n = (n * 1000.0).round() / 1000.0;
        if n.fract() == 0.0 && n.abs() < 1e9 { Obj::Int(n as i64) } else { Obj::Real(n) }
    }

    pub fn is_name(&self, name: &str) -> bool {
        matches!(self, Obj::Name(n) if n == name.as_bytes())
    }

    pub fn as_name(&self) -> Option<&[u8]> {
        if let Obj::Name(n) = self { Some(n) } else { None }
    }

    pub fn int(&self) -> Option<i64> {
        match self {
            Obj::Int(n) => Some(*n),
            Obj::Real(n) => Some(*n as i64),
            _ => None,
        }
    }

    pub fn number(&self) -> Option<f64> {
        match self {
            Obj::Int(n) => Some(*n as f64),
            Obj::Real(n) => Some(*n),
            _ => None,
        }
    }

    pub fn list(&self) -> Option<&[Obj]> {
        if let Obj::List(l) = self { Some(l) } else { None }
    }

    /// The keys of a dictionary, or those of a stream.
    pub fn dict(&self) -> Option<&Dict> {
        match self {
            Obj::Dict(d) | Obj::Stream(d, _) => Some(d),
            _ => None,
        }
    }

    pub fn dict_mut(&mut self) -> Option<&mut Dict> {
        match self {
            Obj::Dict(d) | Obj::Stream(d, _) => Some(d),
            _ => None,
        }
    }

    pub fn reference(&self) -> Option<u32> {
        if let Obj::Ref(n, _) = self { Some(*n) } else { None }
    }

    /// The text of a string, from UTF-16, UTF-8 or the encoding that PDF has for documents.
    pub fn text(&self) -> Option<String> {
        let Obj::Text(b) = self else { return None };
        Some(match &b[..] {
            [0xfe, 0xff, rest @ ..] => String::from_utf16_lossy(&rest.as_chunks().0.iter().map(|c| u16::from_be_bytes(*c)).collect::<Vec<_>>()),
            [0xff, 0xfe, rest @ ..] => String::from_utf16_lossy(&rest.as_chunks().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>()),
            [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
            all => all.iter().map(|b| document_char(*b)).collect(),
        })
    }

    pub fn write(&self, out: &mut Vec<u8>) {
        match self {
            Obj::Null => out.extend(b"null"),
            Obj::Bool(b) => out.extend(b.to_string().bytes()),
            Obj::Int(n) => out.extend(n.to_string().bytes()),
            Obj::Real(n) => out.extend(if n.is_finite() { n.to_string() } else { "0".into() }.bytes()),
            Obj::Name(n) => write_name(n, out),
            Obj::Text(t) => {
                out.push(b'(');
                for b in t {
                    match b {
                        b'(' | b')' | b'\\' => out.extend([b'\\', *b]),
                        b'\r' => out.extend(b"\\r"),
                        _ => out.push(*b),
                    }
                }
                out.push(b')');
            }
            Obj::List(l) => {
                out.push(b'[');
                for (i, o) in l.iter().enumerate() {
                    if i > 0 {
                        out.push(b' ');
                    }
                    o.write(out);
                }
                out.push(b']');
            }
            Obj::Dict(d) => write_dict(d, out),
            Obj::Stream(d, data) => {
                let d = d.clone().with("Length", Obj::Int(data.bytes().len() as i64));
                write_dict(&d, out);
                out.extend(b"\nstream\n");
                out.extend(data.bytes());
                out.extend(b"\nendstream");
            }
            Obj::Ref(n, g) => out.extend(format!("{n} {g} R").bytes()),
        }
    }
}

fn write_dict(d: &Dict, out: &mut Vec<u8>) {
    out.extend(b"<<");
    for (k, v) in d.iter() {
        write_name(k, out);
        out.push(b' ');
        v.write(out);
    }
    out.extend(b">>");
}

fn write_name(n: &[u8], out: &mut Vec<u8>) {
    out.push(b'/');
    for b in n {
        if b.is_ascii_graphic() && !is_mark(*b) && *b != b'#' { out.push(*b) } else { out.extend(format!("#{b:02X}").bytes()) }
    }
}

fn document_char(b: u8) -> char {
    const LOW: [char; 8] = ['˘', 'ˇ', 'ˆ', '˙', '˝', '˛', '˚', '˜'];
    const HIGH: [char; 33] = [
        '•', '†', '‡', '…', '—', '–', 'ƒ', '⁄', '‹', '›', '−', '‰', '„', '“', '”', '‘', '’', '‚', '™', 'ﬁ', 'ﬂ', 'Ł', 'Œ', 'Š', 'Ÿ', 'Ž', 'ı', 'ł',
        'œ', 'š', 'ž', '\u{fffd}', '€',
    ];
    match b {
        0x18..=0x1f => LOW[b as usize - 0x18],
        0x80..=0xa0 => HIGH[b as usize - 0x80],
        _ => b as char,
    }
}

pub fn is_space(b: u8) -> bool {
    matches!(b, 0 | b'\t' | b'\n' | 12 | b'\r' | b' ')
}

fn is_mark(b: u8) -> bool {
    matches!(b, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

/// Reads objects from a place in some bytes.
pub struct Reader<'a> {
    pub bytes: &'a [u8],
    pub at: usize,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8], at: usize) -> Reader<'a> {
        Reader { bytes, at: at.min(bytes.len()) }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    pub fn skip_space(&mut self) {
        while let Some(b) = self.peek() {
            if b == b'%' {
                while self.peek().is_some_and(|b| b != b'\n' && b != b'\r') {
                    self.at += 1;
                }
            } else if !is_space(b) {
                return;
            }
            self.at += 1;
        }
    }

    /// Goes past `word` if it is next.
    pub fn takes(&mut self, word: &[u8]) -> bool {
        self.skip_space();
        let next = self.bytes.get(self.at..).is_some_and(|b| b.starts_with(word));
        if next {
            self.at += word.len();
        }
        next
    }

    /// The characters up to a space or a mark.
    pub fn token(&mut self) -> &'a [u8] {
        self.skip_space();
        let from = self.at;
        while self.peek().is_some_and(|b| !is_space(b) && !is_mark(b)) {
            self.at += 1;
        }
        &self.bytes[from..self.at]
    }

    pub fn whole(&mut self) -> Option<u64> {
        std::str::from_utf8(self.token()).ok()?.parse().ok()
    }

    pub fn object(&mut self) -> Option<Obj> {
        self.value(0)
    }

    fn value(&mut self, depth: usize) -> Option<Obj> {
        if depth > DEEPEST {
            return None;
        }
        self.skip_space();
        match self.peek()? {
            b'/' => self.name().map(Obj::Name),
            b'(' => self.string().map(Obj::Text),
            b'<' if self.bytes.get(self.at + 1) == Some(&b'<') => {
                self.at += 2;
                let mut out = Dict::default();
                while !self.takes(b">>") {
                    let key = self.name()?;
                    let value = self.value(depth + 1)?;
                    // Leaving one out is the same as null.
                    if value != Obj::Null {
                        out.0.push((key, value));
                    }
                }
                Some(Obj::Dict(out))
            }
            b'<' => self.hex().map(Obj::Text),
            b'[' => {
                self.at += 1;
                let mut out = Vec::new();
                while !self.takes(b"]") {
                    out.push(self.value(depth + 1)?);
                }
                Some(Obj::List(out))
            }
            _ => match self.token() {
                b"null" => Some(Obj::Null),
                b"true" => Some(Obj::Bool(true)),
                b"false" => Some(Obj::Bool(false)),
                word => self.numeral(word),
            },
        }
    }

    /// A number, or a reference, which starts like one.
    fn numeral(&mut self, word: &[u8]) -> Option<Obj> {
        let word = std::str::from_utf8(word).ok()?;
        if let Ok(n) = word.parse::<u32>() {
            let back = self.at;
            if let Some(g) = self.whole().and_then(|g| u16::try_from(g).ok())
                && self.token() == b"R"
            {
                return Some(Obj::Ref(n, g));
            }
            self.at = back;
        }
        if let Ok(n) = word.parse::<i64>() {
            return Some(Obj::Int(n));
        }
        if !word.starts_with(['+', '-', '.', '0', '1', '2', '3', '4', '5', '6', '7', '8', '9']) {
            return None;
        }
        // Some programs write `--5` and `5-3`, which others read as `-5` and `5`.
        let plain = word.trim_start_matches('-');
        let cut = plain.split('-').next()?;
        let n: f64 = if cut.is_empty() || cut == "." { 0.0 } else { cut.parse().ok()? };
        Some(Obj::Real(if plain.len() < word.len() { -n } else { n }))
    }

    pub fn name(&mut self) -> Option<Vec<u8>> {
        if !self.takes(b"/") {
            return None;
        }
        let from = self.at;
        while self.peek().is_some_and(|b| !is_space(b) && !is_mark(b)) {
            self.at += 1;
        }
        let raw = &self.bytes[from..self.at];
        let mut out = Vec::with_capacity(raw.len());
        let mut i = 0;
        while i < raw.len() {
            let code = (raw[i] == b'#').then(|| raw.get(i + 1..i + 3).and_then(|h| Some(digit(h[0])? << 4 | digit(h[1])?))).flatten();
            out.push(code.unwrap_or(raw[i]));
            i += if code.is_some() { 3 } else { 1 };
        }
        Some(out)
    }

    fn string(&mut self) -> Option<Vec<u8>> {
        self.at += 1;
        let (mut out, mut open) = (Vec::new(), 1);
        loop {
            let b = self.peek()?;
            self.at += 1;
            match b {
                b'(' => open += 1,
                b')' => {
                    open -= 1;
                    if open == 0 {
                        return Some(out);
                    }
                }
                b'\\' => {
                    let e = self.peek()?;
                    self.at += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'0'..=b'7' => {
                            let mut code = u32::from(e - b'0');
                            for _ in 0..2 {
                                let Some(d) = self.peek().filter(|b| matches!(b, b'0'..=b'7')) else { break };
                                code = code * 8 + u32::from(d - b'0');
                                self.at += 1;
                            }
                            out.push(code as u8);
                        }
                        b'\r' => {
                            if self.peek() == Some(b'\n') {
                                self.at += 1;
                            }
                        }
                        b'\n' => {}
                        other => out.push(other),
                    }
                    continue;
                }
                b'\r' => {
                    if self.peek() == Some(b'\n') {
                        self.at += 1;
                    }
                    out.push(b'\n');
                    continue;
                }
                _ => {}
            }
            out.push(b);
        }
    }

    fn hex(&mut self) -> Option<Vec<u8>> {
        self.at += 1;
        let mut digits = Vec::new();
        loop {
            let b = self.peek()?;
            self.at += 1;
            match b {
                b'>' => break,
                b if is_space(b) => {}
                b => digits.push(digit(b)?),
            }
        }
        Some(digits.chunks(2).map(|d| d[0] << 4 | d.get(1).unwrap_or(&0)).collect())
    }
}

fn digit(b: u8) -> Option<u8> {
    (b as char).to_digit(16).map(|d| d as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(s: &[u8]) -> Option<Obj> {
        Reader::new(s, 0).object()
    }

    #[test]
    fn objects_are_read_and_written() {
        let text = br"<</A#20b [1 -2.5 .5 +3 --4.5 true null 12 0 R(a\(b\)\101\
c(d))<48 6>]/Off false>>";
        let o = read(text).unwrap();
        let list = o.dict().unwrap().get("A b").unwrap().list().unwrap();
        assert_eq!(list[..5], [Obj::Int(1), Obj::Real(-2.5), Obj::Real(0.5), Obj::Int(3), Obj::Real(-4.5)]);
        assert_eq!(list[5..], [Obj::Bool(true), Obj::Null, Obj::Ref(12, 0), Obj::Text(b"a(b)Ac(d)".into()), Obj::Text(b"H`".into())]);
        let mut out = Vec::new();
        o.write(&mut out);
        assert_eq!(read(&out).unwrap(), o);
    }

    #[test]
    fn text_is_in_the_encoding_that_fits() {
        for t in ["plain", "Şeker ağacı", "日本 😀", "a\rb"] {
            let mut out = Vec::new();
            Obj::words(t).write(&mut out);
            assert_eq!(read(&out).unwrap().text().unwrap(), t);
        }
        assert_eq!(Obj::Text(vec![0x80, b'a', 0xa0]).text().unwrap(), "•a€");
    }

    #[test]
    fn damage_ends() {
        for bad in [&b"<</A"[..], b"[1 2", b"(abc", b"<4", b"<<1 2>>", b"/", b"]", b"", b"xyz", b"<zz>"] {
            let _ = read(bad);
        }
        assert!(read(&b"[".repeat(5000)).is_none());
        assert!(read(b"<</A 1").is_none());
    }
}
