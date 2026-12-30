//! Finds the time, the level and the message in the lines of a log. There is no one format, so this looks for what most have.

use std::ops::Range;

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Level {
    None,
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

/// What a line starts with. Places are in bytes of the line.
#[derive(Clone, Debug, PartialEq)]
pub struct Head {
    pub time: Range<usize>,
    /// Milliseconds on the clock that the log shows. Without a date, or without a year, it counts from a made-up one.
    pub at: Option<i64>,
    pub level: Level,
    /// The word that says so, when it is near the start.
    pub word: Range<usize>,
}

/// Days from 1970 to a date.
pub fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let of_era = y - era * 400;
    let of_year = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// The date of a day after 1970.
pub fn date(day: i64) -> (i64, i64, i64) {
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let of_era = z - era * 146_097;
    let y = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * y + y / 4 - y / 100);
    let m = (5 * of_year + 2) / 153;
    let month = if m < 10 { m + 3 } else { m - 9 };
    (y + era * 400 + i64::from(month <= 2), month, of_year - (153 * m + 2) / 5 + 1)
}

struct Scan<'a> {
    b: &'a [u8],
    at: usize,
}

impl Scan<'_> {
    fn number(&mut self, digits: usize) -> Option<i64> {
        let part = self.b.get(self.at..self.at + digits)?;
        part.iter().all(u8::is_ascii_digit).then_some(())?;
        self.at += digits;
        Some(part.iter().fold(0, |n, d| n * 10 + i64::from(d - b'0')))
    }

    fn one_of(&mut self, any: &[u8]) -> Option<u8> {
        let c = *self.b.get(self.at)?;
        any.contains(&c).then(|| self.at += 1)?;
        Some(c)
    }

    fn month(&mut self) -> Option<i64> {
        const NAMES: &[u8] = b"JanFebMarAprMayJunJulAugSepOctNovDec";
        let name = self.b.get(self.at..self.at + 3)?;
        let i = NAMES.chunks(3).position(|n| n == name)?;
        self.at += 3;
        Some(i as i64 + 1)
    }

    /// `14:30:00`, a fraction, and a zone. The zone is read but not used: the log shows its own clock.
    fn clock(&mut self) -> Option<i64> {
        let h = self.number(2)?;
        self.one_of(b":")?;
        let m = self.number(2)?;
        self.one_of(b":")?;
        let s = self.number(2)?;
        if h > 24 || m > 59 || s > 60 {
            return None;
        }
        let mut ms = 0;
        let fraction = self.at;
        if self.one_of(b".,").is_some() {
            let mut unit = 100;
            while let Some(d) = self.number(1) {
                ms += d * unit;
                unit /= 10;
            }
            if self.at == fraction + 1 {
                self.at = fraction;
            }
        }
        let end = self.at;
        if self.one_of(b"Z").is_none() {
            let space = self.one_of(b" ").is_some();
            let zone = self.one_of(b"+-").is_some() && self.number(2).is_some() && {
                self.one_of(b":");
                self.number(2).is_some()
            };
            // `14:30:00 -1234 5` has a number after the clock, not a zone.
            if !zone || (space && self.b.get(self.at).is_some_and(u8::is_ascii_digit)) {
                self.at = end;
            }
        }
        Some(((h * 60 + m) * 60 + s) * 1000 + ms)
    }

    /// A time that starts here.
    fn time(&mut self) -> Option<i64> {
        let start = self.at;
        let c = *self.b.get(self.at)?;
        let day = |y, m, d| ((1..=12).contains(&m) && (1..=31).contains(&d)).then(|| days(y, m, d) * 86_400_000);
        if c.is_ascii_digit() {
            // 2026-12-29T14:30:00
            let whole = (|| {
                let y = self.number(4)?;
                let dash = self.one_of(b"-/.")?;
                let m = self.number(2)?;
                self.one_of(&[dash])?;
                let d = self.number(2)?;
                self.one_of(b"T _")?;
                Some(day(y, m, d)? + self.clock()?)
            })();
            if whole.is_some() {
                return whole;
            }
            // 29/Dec/2026:14:30:00
            self.at = start;
            let web = (|| {
                let d = self.number(2)?;
                self.one_of(b"/ -")?;
                let m = self.month()?;
                self.one_of(b"/ -")?;
                let y = self.number(4)?;
                self.one_of(b": ")?;
                Some(day(y, m, d)? + self.clock()?)
            })();
            if web.is_some() {
                return web;
            }
            self.at = start;
            let alone = self.clock();
            if alone.is_none() {
                self.at = start;
            }
            return alone;
        }
        if c.is_ascii_uppercase() {
            // Dec 29 14:30:00, after the day of the week or not, and with a year or not.
            let mail = (|| {
                if self.b.get(self.at + 3) == Some(&b' ') && self.b.get(self.at + 4).is_some_and(u8::is_ascii_uppercase) {
                    self.at += 4;
                }
                let m = self.month()?;
                self.one_of(b" ")?;
                let d = if self.one_of(b" ").is_some() { self.number(1)? } else { self.number(2)? };
                self.one_of(b" ")?;
                let clock = self.clock()?;
                let here = self.at;
                let year = self.one_of(b" ").and_then(|_| self.number(4)).filter(|y| (1970..2200).contains(y));
                if year.is_none() || self.b.get(self.at).is_some_and(|c| !c.is_ascii_whitespace() && *c != b']') {
                    self.at = here;
                    return Some(day(2000, m, d)? + clock);
                }
                Some(day(year?, m, d)? + clock)
            })();
            if mail.is_none() {
                self.at = start;
            }
            return mail;
        }
        None
    }
}

/// The first time in the start of a line.
fn time(b: &[u8]) -> Option<(Range<usize>, i64)> {
    // Google's logs: I1229 14:30:00.123456
    if b.len() > 14 && b"IWEF".contains(&b[0]) {
        let mut s = Scan { b, at: 1 };
        let read = (|| {
            let (m, d) = (s.number(2)?, s.number(2)?);
            s.one_of(b" ")?;
            let ms = s.clock()?;
            ((1..=12).contains(&m) && (1..=31).contains(&d)).then(|| days(2000, m, d) * 86_400_000 + ms)
        })();
        if let Some(ms) = read {
            return Some((1..s.at, ms));
        }
    }
    let end = b.len().min(160);
    let mut i = 0;
    while i < end {
        let edge = i == 0 || !b[i - 1].is_ascii_alphanumeric();
        if edge && (b[i].is_ascii_digit() || b[i].is_ascii_uppercase()) {
            let mut s = Scan { b, at: i };
            if let Some(ms) = s.time() {
                return Some((i..s.at, ms));
            }
        }
        i += 1;
    }
    None
}

pub fn level_of(word: &[u8]) -> Level {
    let is = |names: &[&str]| names.iter().any(|n| n.as_bytes().eq_ignore_ascii_case(word));
    if is(&["error", "err", "erro", "fatal", "critical", "crit", "panic", "emerg", "emergency", "alert", "severe", "failure", "fault", "ftl"]) {
        Level::Error
    } else if is(&["warn", "warning", "wrn"]) {
        Level::Warn
    } else if is(&["info", "notice", "inf", "information", "default", "note"]) {
        Level::Info
    } else if is(&["debug", "dbg", "debu", "fine", "finer"]) {
        Level::Debug
    } else if is(&["trace", "trc", "verbose", "finest", "silly", "vrb"]) {
        Level::Trace
    } else {
        Level::None
    }
}

/// A word near the start that says how bad it is. In small letters it has to stand out, as `[error]`, `error:` or
/// `level=error`, because a message can have the same words.
fn level(b: &[u8], from: usize) -> Option<(Level, Range<usize>)> {
    let end = b.len().min(from + 120);
    let mut i = from.min(end);
    let mut words = 0;
    while i < end {
        if !b[i].is_ascii_alphabetic() {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && b[i].is_ascii_alphanumeric() {
            i += 1;
        }
        let word = &b[start..i];
        if start > 0 && matches!(b[start - 1], b'.' | b'/' | b'_') || b.get(i).is_some_and(|c| matches!(c, b'_' | b'/')) {
            continue;
        }
        words += 1;
        let level = level_of(word);
        if level == Level::None {
            continue;
        }
        let before = start.checked_sub(1).map_or(b' ', |p| b[p]);
        let after = b.get(i).copied().unwrap_or(b' ');
        let loud = word.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
        let framed = matches!((before, after), (b'[', b']') | (b'<', b'>') | (b'(', b')') | (b'|', _) | (_, b'|'));
        let named = before == b'=' || (before == b'"' && start > 1 && matches!(b[start - 2], b'=' | b':'));
        if loud && words <= 8 || framed || named || (words == 1 && (after == b':' || word[0].is_ascii_uppercase())) || (words <= 4 && after == b':') {
            return Some((level, start..i));
        }
    }
    None
}

/// The status of a request in a web server's log, as a level.
fn status(b: &[u8]) -> Option<(Level, Range<usize>)> {
    let i = b.windows(2).position(|w| w == b"\" ")? + 2;
    let code = b.get(i..i + 3)?;
    if !code.iter().all(u8::is_ascii_digit) || b.get(i + 3).is_some_and(|c| *c != b' ') || !b[..i].windows(6).any(|w| w == b" HTTP/") {
        return None;
    }
    let level = match code[0] {
        b'5' => Level::Error,
        b'4' => Level::Warn,
        b'1'..=b'3' => Level::Info,
        _ => return None,
    };
    Some((level, i..i + 3))
}

/// `line` without colour codes.
pub fn head(line: &[u8]) -> Head {
    if line.first() == Some(&b'{')
        && let Some(fields) = json(line)
    {
        return json_head(line, &fields);
    }
    let when = time(line);
    let after = when.as_ref().map_or(0, |(r, _)| r.end);
    let mut found = None;
    if let Some((r, _)) = &when {
        if r.start == 1 && b"IWEF".contains(&line[0]) {
            found = Some((
                match line[0] {
                    b'I' => Level::Info,
                    b'W' => Level::Warn,
                    _ => Level::Error,
                },
                0..1,
            ));
        } else {
            found = status(line).or_else(|| level(&line[..r.start], 0));
        }
    }
    let (level, word) = found.or_else(|| level(line, after)).unwrap_or((Level::None, 0..0));
    let (time, at) = when.map_or((0..0, None), |(r, ms)| (r, Some(ms)));
    Head { time, at, level, word }
}

/// A key and a value of a JSON object. Texts are without their quotes.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub key: Range<usize>,
    pub value: Range<usize>,
    pub text: bool,
}

/// The outermost keys of a JSON object on one line. `None` when it isn't one.
pub fn json(b: &[u8]) -> Option<Vec<Field>> {
    let mut out = Vec::new();
    let mut i = 1;
    let skip = |i: &mut usize| {
        while b.get(*i).is_some_and(u8::is_ascii_whitespace) {
            *i += 1;
        }
    };
    let string = |i: &mut usize| -> Option<Range<usize>> {
        (b.get(*i)? == &b'"').then_some(())?;
        let start = *i + 1;
        *i = start;
        loop {
            match b.get(*i)? {
                b'"' => break,
                b'\\' => *i += 2,
                _ => *i += 1,
            }
        }
        *i += 1;
        Some(start..*i - 1)
    };
    loop {
        skip(&mut i);
        if b.get(i)? == &b'}' {
            break;
        }
        let key = string(&mut i)?;
        skip(&mut i);
        (b.get(i)? == &b':').then_some(())?;
        i += 1;
        skip(&mut i);
        let start = i;
        if b.get(i)? == &b'"' {
            let value = string(&mut i)?;
            out.push(Field { key, value, text: true });
        } else {
            let mut depth = 0;
            loop {
                match b.get(i)? {
                    b'"' if depth == 0 => return None,
                    b'"' => {
                        string(&mut i)?;
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' if depth > 0 => depth -= 1,
                    b',' | b'}' if depth == 0 => break,
                    _ => {}
                }
                i += 1;
            }
            let end = start + b[start..i].trim_ascii_end().len();
            out.push(Field { key, value: start..end, text: false });
        }
        skip(&mut i);
        match b.get(i)? {
            b',' => i += 1,
            b'}' => break,
            _ => return None,
        }
    }
    b[i + 1..].trim_ascii().is_empty().then_some(out)
}

/// The field with one of these names, the first name first.
pub fn named<'a>(b: &[u8], fields: &'a [Field], names: &[&str]) -> Option<&'a Field> {
    names.iter().find_map(|n| fields.iter().find(|f| b[f.key.clone()].eq_ignore_ascii_case(n.as_bytes())))
}

pub const MESSAGE: [&str; 5] = ["msg", "message", "event", "text", "body"];
pub const LEVEL: [&str; 7] = ["level", "severity", "lvl", "loglevel", "log.level", "levelname", "severityText"];
pub const TIME: [&str; 8] = ["time", "timestamp", "ts", "@timestamp", "datetime", "date", "t", "eventTime"];

fn json_head(b: &[u8], fields: &[Field]) -> Head {
    let mut out = Head { time: 0..0, at: None, level: Level::None, word: 0..0 };
    if let Some(f) = named(b, fields, &TIME) {
        let value = &b[f.value.clone()];
        out.at = time(value).map(|t| t.1).or_else(|| {
            let n: f64 = std::str::from_utf8(value).ok()?.parse().ok()?;
            // Seconds, or thousandths, millionths or billionths of one.
            let ms = [(1e17, 1e-6), (1e14, 1e-3), (1e11, 1.0), (1e8, 1e3)].iter().find(|(least, _)| n >= *least)?.1;
            Some((n * ms) as i64)
        });
        if out.at.is_some() {
            out.time = f.value.clone();
        }
    }
    if let Some(f) = named(b, fields, &LEVEL) {
        let value = &b[f.value.clone()];
        out.word = f.value.clone();
        out.level = match std::str::from_utf8(value).ok().and_then(|v| v.parse::<u32>().ok()) {
            // As Pino and Bunyan number them.
            Some(50..) => Level::Error,
            Some(40..) => Level::Warn,
            Some(30..) => Level::Info,
            Some(20..) => Level::Debug,
            Some(10..) => Level::Trace,
            _ => level_of(value),
        };
    }
    out
}

/// A text without the codes that colour it in a terminal, and where each colour was: 1 to 7 are red to white.
pub fn plain(line: &str) -> (String, Vec<(Range<usize>, u8)>) {
    let mut out = String::with_capacity(line.len());
    let mut colours = Vec::new();
    let (mut colour, mut from) = (0u8, 0);
    let mut rest = line;
    while let Some(i) = rest.find('\u{1b}') {
        out.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        let Some(code) = rest.strip_prefix('[') else { continue };
        let Some(end) = code.find(|c: char| ('@'..='~').contains(&c)) else {
            rest = "";
            break;
        };
        if code.as_bytes()[end] == b'm' {
            let mut next = colour;
            let mut parts = code[..end].split([';', ':']).map(|p| p.parse::<u32>().unwrap_or(0));
            while let Some(p) = parts.next() {
                match p {
                    0 | 39 => next = 0,
                    31..=37 => next = (p - 30) as u8,
                    91..=97 => next = (p - 90) as u8,
                    // Colours by number take more parts, which aren't codes of their own.
                    38 | 48 => {
                        let more = if parts.next() == Some(5) { 1 } else { 3 };
                        parts.by_ref().take(more).for_each(drop);
                    }
                    _ => {}
                }
            }
            if next != colour {
                if colour > 0 && out.len() > from {
                    colours.push((from..out.len(), colour));
                }
                (colour, from) = (next, out.len());
            }
        }
        rest = &code[end + 1..];
    }
    out.push_str(rest);
    if colour > 0 && out.len() > from {
        colours.push((from..out.len(), colour));
    }
    (out, colours)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_go_both_ways() {
        for day in [-719_468, -1, 0, 59, 60, 11_016, 20_816, 100_000] {
            let (y, m, d) = date(day);
            assert_eq!(days(y, m, d), day);
        }
        assert_eq!(date(20_816), (2026, 12, 29));
    }

    /// The time as text, the milliseconds of its day, the level and the word for it.
    fn of(line: &str) -> (&str, Option<i64>, Level, &str) {
        let h = head(line.as_bytes());
        (&line[h.time], h.at.map(|t| t.rem_euclid(86_400_000)), h.level, &line[h.word])
    }

    #[test]
    fn times_and_levels_of_common_logs() {
        const AT: Option<i64> = Some(52_200_000);
        use Level::*;
        assert_eq!(of("2026-12-29T14:30:00Z INFO up"), ("2026-12-29T14:30:00Z", AT, Info, "INFO"));
        assert_eq!(of("2026-12-29 14:30:00,250 - app.db - ERROR - down"), ("2026-12-29 14:30:00,250", Some(52_200_250), Error, "ERROR"));
        assert_eq!(of("[2026-12-29 14:30:00.000 +0300] [warn] slow"), ("2026-12-29 14:30:00.000 +0300", AT, Warn, "warn"));
        assert_eq!(of("Dec 29 14:30:00 host app[12]: hello"), ("Dec 29 14:30:00", AT, None, ""));
        assert_eq!(of("Dec  9 14:30:00 host kernel: error: disk"), ("Dec  9 14:30:00", AT, Error, "error"));
        assert_eq!(of("[Tue Dec 29 14:30:00 2026] [error] x"), ("Tue Dec 29 14:30:00 2026", AT, Error, "error"));
        assert_eq!(of("I1229 14:30:00.000000 1 main.go:3] ready"), ("1229 14:30:00.000000", AT, Info, "I"));
        assert_eq!(of("14:30:00 DEBUG tick"), ("14:30:00", AT, Debug, "DEBUG"));
        assert_eq!(of("time=2026-12-29T14:30:00Z level=warning msg=\"x\""), ("2026-12-29T14:30:00Z", AT, Warn, "warning"));
        assert_eq!(
            of(r#"1.2.3.4 - - [29/Dec/2026:14:30:00 +0300] "GET /a HTTP/1.1" 503 12 "-" "curl""#),
            ("29/Dec/2026:14:30:00 +0300", AT, Error, "503")
        );
        assert_eq!(of("WARNING: no config"), ("", Option::None, Warn, "WARNING"));
        assert_eq!(of(r#"{"level":"error","ts":1798554600,"msg":"a \"b\"","o":{"level":"x"}}"#), ("1798554600", AT, Error, "error"));
        assert_eq!(of(r#"{"time":1798554600000,"level":30}"#), ("1798554600000", AT, Info, "30"));
    }

    #[test]
    fn words_in_a_message_are_not_a_level() {
        for line in
            ["2026-12-29 14:30:00 found no error in the file", "2026-12-29 14:30:00 done with 0 errors", "src/error/info.rs", "99:99:99 x", ""]
        {
            assert_eq!(head(line.as_bytes()).level, Level::None, "{line}");
        }
        assert_eq!(head(b"99:99:99 x").at, None);
    }

    #[test]
    fn json_lines_are_read_or_left() {
        let line = br#"{"a": 1, "b":"x\"y", "c": {"d": [1, "}"]}}"#;
        let values: Vec<&[u8]> = json(line).unwrap().iter().map(|f| &line[f.value.clone()]).collect();
        assert_eq!(values, [&b"1"[..], br#"x\"y"#, br#"{"d": [1, "}"]}"#]);
        for bad in ["{", "{\"a\"", "{\"a\":1", "{\"a\":\"\\", "{} x", "{\"a\":1 \"b\":2}"] {
            assert_eq!(json(bad.as_bytes()), None, "{bad}");
        }
    }

    #[test]
    fn colour_codes_are_taken_out() {
        assert_eq!(plain("\u{1b}[1;31mERR\u{1b}[0m x"), ("ERR x".into(), vec![(0..3, 1)]));
        assert_eq!(plain("a\u{1b}[38;5;33mb\u{1b}[2Kc\u{1b}[92md"), ("abcd".into(), vec![(3..4, 2)]));
        assert_eq!(plain("a\u{1b}["), ("a".into(), vec![]));
    }

    #[test]
    fn odd_bytes_do_no_harm() {
        let samples =
            ["2026-12-29T14:30:00.1Z [warn] x", "Tue Dec 29 14:30:00 2026", r#"{"level":"error","ts":17,"m":[{"a":"b"}]}"#, "I1229 14:30:00.1 x"];
        for s in samples {
            for i in 0..s.len() {
                head(&s.as_bytes()[..i]);
                for with in [0, b'"', b':', b' ', b'9', 0xff] {
                    let mut odd = s.as_bytes().to_vec();
                    odd[i] = with;
                    head(&odd);
                }
            }
        }
    }
}
