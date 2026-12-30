//! What is searched for, and how it is found in a piece of text. Everything is matched line by line, whatever the text is from.

use std::ops::ControlFlow;

use regex::bytes::{Regex, RegexBuilder};
use regex_syntax::hir::{Class, ClassBytes, ClassBytesRange, ClassUnicode, ClassUnicodeRange, Hir, HirKind};

/// A regular expression that needs more memory than this is refused, since the time for a piece of text grows with it.
const LARGEST: usize = 2 << 20;
/// Text before a match, and the longest text of a result, in bytes.
const BEFORE: usize = 48;
const SHOWN: usize = 240;
/// The longest text that the find field of a viewer gets.
const NEEDLE: usize = 200;

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Query {
    pub text: String,
    pub case: bool,
    pub words: bool,
    pub regex: bool,
}

/// A line, or a part of a long one, with what was found in it.
#[derive(Clone, PartialEq, Debug)]
pub struct Found {
    /// From 0, in the text that was searched.
    pub line: u64,
    pub text: String,
    /// Places in `text`.
    pub marks: Vec<(u32, u32)>,
    /// The first match itself.
    pub needle: String,
}

pub struct Matcher {
    regex: Regex,
}

impl Matcher {
    pub fn new(q: &Query) -> Result<Matcher, String> {
        let plain = if q.regex { q.text.clone() } else { regex::escape(&q.text) };
        let pattern = if q.words { format!(r"\b{{start-half}}(?:{plain})\b{{end-half}}") } else { plain };
        // Without the words around it, so that a mistake is shown as it was typed.
        let checked = if q.words && q.regex { q.text.as_str() } else { &pattern };
        parse(checked, q.case)?;
        let within = in_line(parse(&pattern, q.case)?)?;
        let regex = RegexBuilder::new(&within.to_string()).size_limit(LARGEST).dfa_size_limit(8 << 20).build().map_err(|e| match e {
            regex::Error::CompiledTooBig(_) => "This regular expression is too large.".to_owned(),
            e => e.to_string(),
        })?;
        Ok(Matcher { regex })
    }

    /// Finds the matches in whole lines, the first of which has the number `line`. Returns how many matches there are.
    pub fn scan(&self, text: &[u8], mut line: u64, each: &mut dyn FnMut(Found) -> ControlFlow<()>, go_on: &dyn Fn() -> bool) -> (u64, bool) {
        let (mut count, mut counted, mut from) = (0, 0, 0);
        while let Some(m) = self.next(text, from, text.len()) {
            let start = text[..m.0].iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1).max(counted);
            let end = m.1 + text[m.1..].iter().position(|b| *b == b'\n').unwrap_or(text.len() - m.1);
            line += text[counted..start].iter().filter(|b| **b == b'\n').count() as u64;
            counted = start;
            let mut next = Some(m);
            while let Some(first) = next {
                let mut marks = vec![first];
                let window = excerpt(text, (start, end), first);
                next = self.next(text, first.1, end);
                while let Some(m) = next.filter(|m| m.1 <= window.1) {
                    marks.push(m);
                    next = self.next(text, m.1, end);
                }
                count += marks.len() as u64;
                if each(found(text, (start, end), window, line, &marks)).is_break() || !go_on() {
                    return (count, false);
                }
            }
            from = end;
        }
        (count, true)
    }

    /// The next match that is not empty and ends before `end`.
    fn next(&self, text: &[u8], mut from: usize, end: usize) -> Option<(usize, usize)> {
        loop {
            let m = self.regex.find_at(&text[..end], from).filter(|_| from <= end)?;
            if !m.is_empty() {
                return Some((m.start(), m.end()));
            }
            from = m.end() + 1;
            if from > end {
                return None;
            }
        }
    }
}

fn parse(pattern: &str, case: bool) -> Result<Hir, String> {
    let mut parser = regex_syntax::ParserBuilder::new().utf8(false).multi_line(true).crlf(true).case_insensitive(!case).nest_limit(100).build();
    parser.parse(pattern).map_err(|e| {
        let why = match &e {
            regex_syntax::Error::Parse(e) => e.kind().to_string(),
            regex_syntax::Error::Translate(e) => e.kind().to_string(),
            _ => "it can't be read".into(),
        };
        format!("This regular expression has a mistake: {why}.")
    })
}

/// The same expression without the end of a line in anything that it takes. Otherwise something like `[^a]*` would take in the whole
/// file from every line, over and over.
fn in_line(hir: Hir) -> Result<Hir, String> {
    Ok(match hir.into_kind() {
        HirKind::Empty => Hir::empty(),
        HirKind::Look(l) => Hir::look(l),
        HirKind::Literal(l) if l.0.contains(&b'\n') => return Err("The end of a line can't be searched for.".into()),
        HirKind::Literal(l) => Hir::literal(l.0),
        HirKind::Class(Class::Unicode(mut c)) => {
            c.difference(&ClassUnicode::new([ClassUnicodeRange::new('\n', '\n')]));
            Hir::class(Class::Unicode(c))
        }
        HirKind::Class(Class::Bytes(mut c)) => {
            c.difference(&ClassBytes::new([ClassBytesRange::new(b'\n', b'\n')]));
            Hir::class(Class::Bytes(c))
        }
        HirKind::Repetition(mut r) => {
            r.sub = Box::new(in_line(*r.sub)?);
            Hir::repetition(r)
        }
        HirKind::Capture(c) => in_line(*c.sub)?,
        HirKind::Concat(all) => Hir::concat(all.into_iter().map(in_line).collect::<Result<_, _>>()?),
        HirKind::Alternation(all) => Hir::alternation(all.into_iter().map(in_line).collect::<Result<_, _>>()?),
    })
}

/// The part of a line that is shown around a match, cut between characters.
fn excerpt(text: &[u8], line: (usize, usize), m: (usize, usize)) -> (usize, usize) {
    let inside = |i: usize| i < line.1 && text[i] & 0xc0 == 0x80;
    let blank = text[line.0..m.0].iter().take_while(|b| b.is_ascii_whitespace()).count();
    let first = line.0 + blank;
    let mut from = first;
    if m.0 - first > BEFORE && m.1 - first > SHOWN / 2 {
        from = m.0 - BEFORE;
        while inside(from) {
            from += 1;
        }
    }
    let mut to = line.1.min(from + SHOWN);
    while to > from && inside(to) {
        to -= 1;
    }
    (from.min(m.0), to)
}

fn found(text: &[u8], line: (usize, usize), window: (usize, usize), number: u64, marks: &[(usize, usize)]) -> Found {
    let mut out = String::new();
    let skipped = text[line.0..window.0].iter().any(|b| !b.is_ascii_whitespace());
    if skipped {
        out.push('…');
    }
    let mut places = Vec::with_capacity(marks.len());
    let mut at = window.0;
    for &(from, to) in marks {
        let to = to.min(window.1);
        push(&mut out, &text[at..from]);
        let start = out.len() as u32;
        push(&mut out, &text[from..to]);
        places.push((start, out.len() as u32));
        at = to;
    }
    push(&mut out, text[at..window.1].trim_ascii_end());
    if window.1 < line.1 {
        out.push('…');
    }
    let first = marks[0];
    let mut needle = String::from_utf8_lossy(&text[first.0..first.1.min(first.0 + NEEDLE)]).into_owned();
    if first.1 - first.0 > NEEDLE {
        needle = needle.trim_end_matches(char::REPLACEMENT_CHARACTER).to_owned();
    }
    Found { line: number, text: out, marks: places, needle }
}

/// Control characters could do things in a terminal, and take no room or too much in a window.
fn push(out: &mut String, part: &[u8]) {
    out.extend(String::from_utf8_lossy(part).chars().map(|c| if c.is_control() || is_direction(c) { ' ' } else { c }));
}

/// These turn the text around them, so that it reads as something else.
fn is_direction(c: char) -> bool {
    matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{2028}' | '\u{2029}')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query(text: &str) -> Query {
        Query { text: text.into(), ..Query::default() }
    }

    fn all(q: &Query, text: &str) -> Vec<Found> {
        let mut out = Vec::new();
        let (count, whole) = Matcher::new(q).unwrap().scan(
            text.as_bytes(),
            0,
            &mut |f| {
                out.push(f);
                ControlFlow::Continue(())
            },
            &|| true,
        );
        assert!(whole && count == out.iter().map(|f| f.marks.len() as u64).sum::<u64>());
        out
    }

    /// The line, and the matches as they are marked.
    fn marked(q: &Query, text: &str) -> Vec<(u64, Vec<String>)> {
        let cut = |f: &Found| f.marks.iter().map(|m| f.text[m.0 as usize..m.1 as usize].to_owned()).collect();
        all(q, text).iter().map(|f| (f.line, cut(f))).collect()
    }

    #[test]
    fn options_change_what_is_found() {
        let text = "Cat cat\nconcat (cat)\r\n\nCAT_1 café Café\n";
        let of = |q: &Query| marked(q, text).iter().map(|(l, m)| format!("{l}:{}", m.join("|"))).collect::<Vec<_>>().join(" ");
        assert_eq!(of(&query("cat")), "0:Cat|cat 1:cat|cat 3:CAT");
        assert_eq!(of(&Query { case: true, ..query("cat") }), "0:cat 1:cat|cat");
        assert_eq!(of(&Query { words: true, ..query("cat") }), "0:Cat|cat 1:cat");
        assert_eq!(of(&Query { words: true, ..query("(cat)") }), "1:(cat)");
        assert_eq!(of(&query("CAFÉ")), "3:café|Café");
        assert_eq!(of(&query("c.t")), "");
        assert_eq!(of(&Query { regex: true, ..query("c.t") }), "0:Cat|cat 1:cat|cat 3:CAT");
        assert_eq!(of(&Query { regex: true, ..query("^cat$|\\)$") }), "1:)");
        assert_eq!(of(&Query { regex: true, words: true, ..query("con|cat") }), "0:Cat|cat 1:cat");
        assert_eq!(of(&Query { regex: true, case: true, ..query("[^a-z\\s]+") }), "0:C 1:(|) 3:CAT_1|é|C|é");
    }

    #[test]
    fn matches_stay_in_their_line() {
        let q = |t: &str| Query { regex: true, ..query(t) };
        assert_eq!(marked(&q("a\\s*b"), "a\nb\na b\n"), [(2, vec!["a b".to_owned()])]);
        assert_eq!(marked(&q("[^x]+"), "one\ntwo\n").len(), 2);
        assert_eq!(marked(&q("(?s).+"), "one\ntwo").len(), 2);
        assert!(marked(&q("x*"), "one\ntwo\n").is_empty(), "nothing at all is no match");
        assert!(Matcher::new(&q("a\\nb")).is_err());
        assert!(Matcher::new(&query("a\nb")).is_err());
    }

    #[test]
    fn mistakes_are_told() {
        let why = |t: &str| Matcher::new(&Query { regex: true, words: true, ..query(t) }).err().unwrap();
        assert!(why("(a").starts_with("This regular expression has a mistake: unclosed group"), "{}", why("(a"));
        assert!(why("a)(b").contains("unopened group"));
        assert!(why("(\\w{500}){500}").contains("too large"));
        assert!(!why(&"(".repeat(10_000)).is_empty());
    }

    #[test]
    fn long_lines_are_shown_in_parts() {
        let text = format!("{}needle and needle{}needle\n", "é".repeat(5000), "ü".repeat(5000));
        let found = all(&query("needle"), &text);
        assert_eq!(found.iter().map(|f| f.marks.len()).collect::<Vec<_>>(), [2, 1]);
        assert!(found.iter().all(|f| f.text.len() < SHOWN + 10 && f.text.starts_with('…')));
        assert!(found[0].text.ends_with('…') && !found[1].text.ends_with('…'));
        let whole = all(&Query { regex: true, ..query(".+") }, &text);
        assert!(whole[0].needle.len() <= NEEDLE && whole[0].text.len() < SHOWN + 10);
    }

    #[test]
    fn odd_text_does_no_harm() {
        assert_eq!(all(&query("b"), "\u{1b}[31mb\u{7}\u{202e}c")[0].text, " [31mb  c");
        let bytes = [b"\xff\xfe needle \xff".as_slice(), &[0xc3; 600]].concat();
        let mut out = Vec::new();
        let _ = Matcher::new(&query("needle")).unwrap().scan(&bytes, 0, &mut |f| (out.push(f), ControlFlow::Continue(())).1, &|| true);
        assert_eq!(out.len(), 1);
    }

    /// The worst that a small expression can do to one piece of text.
    #[test]
    fn no_expression_takes_long() {
        let text = "a".repeat(256 << 10);
        for t in ["(a+)+b", "(a|a)*b", "(a|aa)+$b", "a{0,200}a{200}b", "(.*)(.*)(.*)(.*)x", ".*.*=.*"] {
            let start = std::time::Instant::now();
            let _ = Matcher::new(&Query { regex: true, ..query(t) }).unwrap().scan(text.as_bytes(), 0, &mut |_| ControlFlow::Continue(()), &|| true);
            assert!(start.elapsed().as_secs() < 20, "{t}: {:?}", start.elapsed());
        }
    }
}
