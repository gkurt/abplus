//! Which lines fold.

use rune_kit::syntax::Syntax;

use super::text::{Colours, Text};

/// A line that can hide the lines after it, up to and including `last`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fold {
    pub line: u32,
    pub last: u32,
}

/// Languages with blocks that end in a word or with their indentation.
const INDENTED: [&str; 32] = [
    "ada",
    "applescript",
    "clojure",
    "cobol",
    "coffee",
    "common-lisp",
    "elixir",
    "elm",
    "erlang",
    "fish",
    "fortran-fixed-form",
    "fortran-free-form",
    "fsharp",
    "gdscript",
    "haml",
    "haskell",
    "julia",
    "just",
    "lua",
    "make",
    "matlab",
    "nim",
    "ocaml",
    "pascal",
    "pug",
    "python",
    "ruby",
    "sass",
    "shellscript",
    "sql",
    "stylus",
    "vb",
];
const TAGGED: [&str; 14] =
    ["angular-html", "astro", "blade", "erb", "handlebars", "html", "jinja", "liquid", "mediawiki", "razor", "svelte", "twig", "vue", "xml"];
const EMPTY_TAGS: [&str; 14] = ["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];
/// How far back to look for what a bracket or tag closes.
const DEPTH: usize = 2000;

/// The folds of a file, by line. Without colours only the indentation can be trusted.
pub fn folds(text: &Text, colours: Option<&Colours>, lang: &str) -> Vec<Fold> {
    let mut out = Vec::new();
    match colours {
        None => indents(text, &Colours::default(), lang == "yaml", &mut out),
        Some(c) => {
            if TAGGED.contains(&lang) {
                tags(text, c, lang != "xml", &mut out);
            } else if lang == "yaml" || INDENTED.contains(&lang) {
                indents(text, c, lang == "yaml", &mut out);
            } else {
                brackets(text, c, 0..text.count(), &mut out);
            }
            comments(text, c, &mut out);
        }
    }
    // One fold for each line: the longest.
    out.sort_unstable_by_key(|f| (f.line, u32::MAX - f.last));
    out.dedup_by_key(|f| f.line);
    out
}

/// Adds the fold from `line` to the one before `closing`.
fn between(line: usize, closing: usize, out: &mut Vec<Fold>) {
    if closing > line + 1 {
        out.push(Fold { line: line as u32, last: closing as u32 - 1 });
    }
}

fn brackets(text: &Text, colours: &Colours, lines: std::ops::Range<usize>, out: &mut Vec<Fold>) {
    let mut open: Vec<(u8, usize)> = Vec::new();
    for line in lines {
        let tokens = colours.line(line);
        let mut t = 0;
        for (i, b) in text.line(line).bytes().enumerate() {
            let opener = match b {
                b'{' | b'[' | b'(' => 0,
                b'}' => b'{',
                b']' => b'[',
                b')' => b'(',
                _ => continue,
            };
            while tokens.get(t).is_some_and(|t| t.end as usize <= i) {
                t += 1;
            }
            let quoted = |t: &super::text::Token| t.start as usize <= i && matches!(t.kind, Syntax::String | Syntax::Comment | Syntax::Regex);
            if tokens.get(t).is_some_and(quoted) {
                continue;
            }
            if opener == 0 {
                open.push((b, line));
            } else if let Some(at) = open.iter().rev().take(DEPTH).position(|o| o.0 == opener) {
                // What was opened inside and never closed goes too.
                let at = open.len() - 1 - at;
                between(open[at].1, line, out);
                open.truncate(at);
            }
        }
    }
}

fn indents(text: &Text, colours: &Colours, yaml: bool, out: &mut Vec<Fold>) {
    let mut open: Vec<(usize, usize)> = Vec::new();
    let mut last = 0;
    let mut close = |open: &mut Vec<(usize, usize)>, depth: usize, last: usize| {
        while let Some((line, _)) = open.pop_if(|o| o.1 >= depth) {
            between(line, last + 1, out);
        }
    };
    let mut in_string = false;
    for line in 0..text.count() {
        let s = text.line(line);
        let body = s.trim_start();
        let kind = colours.kind(line, s.len() - body.len());
        // A comment's indentation says little, and that of a line inside a string says nothing.
        if body.is_empty() || kind == Some(Syntax::Comment) {
            continue;
        }
        let inside = in_string && kind == Some(Syntax::String);
        in_string = colours.kind(line, s.trim_end().len() - 1) == Some(Syntax::String);
        if inside {
            last = line;
            continue;
        }
        let mut depth = super::text::width(&s[..s.len() - body.len()]) * 2;
        // YAML allows a list at the indentation of its key.
        if yaml && (body.starts_with("- ") || body == "-") {
            depth += 1;
        }
        close(&mut open, depth, last);
        open.push((line, depth));
        last = line;
    }
    close(&mut open, 0, last);
}

/// Three or more lines of comment in a row.
fn comments(text: &Text, colours: &Colours, out: &mut Vec<Fold>) {
    let mut first = None;
    for line in 0..=text.count() {
        let is = line < text.count() && {
            let s = text.line(line);
            colours.kind(line, s.len() - s.trim_start().len()) == Some(Syntax::Comment)
        };
        match (is, first) {
            (true, None) => first = Some(line),
            (false, Some(f)) => {
                if line - f > 2 {
                    between(f, line, out);
                }
                first = None;
            }
            _ => {}
        }
    }
}

fn tags(text: &Text, colours: &Colours, html: bool, out: &mut Vec<Fold>) {
    let s = &text.all[..];
    let bytes = s.as_bytes();
    let mut open: Vec<(&str, usize)> = Vec::new();
    let mut i = 0;
    let past = |from: usize, what: &str| s[from..].find(what).map_or(s.len(), |n| from + n + what.len());
    while let Some(n) = s[i..].find('<') {
        let at = i + n;
        i = at + 1;
        let rest = &s[i..];
        if rest.starts_with("!--") {
            i = past(i, "-->");
        } else if rest.starts_with("![CDATA[") {
            i = past(i, "]]>");
        } else if rest.starts_with(['!', '?']) {
            i = past(i, ">");
        } else if let Some(name) = rest.strip_prefix('/').map(tag_name).filter(|n| !n.is_empty()) {
            let same = |o: &(&str, usize)| if html { o.0.eq_ignore_ascii_case(name) } else { o.0 == name };
            if let Some(back) = open.iter().rev().take(DEPTH).position(same) {
                let k = open.len() - 1 - back;
                between(open[k].1, text.line_at(at), out);
                open.truncate(k);
            }
            i += 1 + name.len();
        } else if !tag_name(rest).is_empty() {
            let name = tag_name(rest);
            i = tag_end(bytes, i + name.len());
            let line = text.line_at(at);
            if bytes[..i].ends_with(b"/>") || (html && EMPTY_TAGS.iter().any(|t| name.eq_ignore_ascii_case(t))) {
                continue;
            }
            open.push((name, line));
            // What is inside these is not markup.
            if let Some(end) = ["script", "style"].iter().find(|t| html && name.eq_ignore_ascii_case(t)) {
                let inside = i;
                while let Some(n) = s[i..].find("</") {
                    i += n;
                    if s.get(i + 2..i + 2 + end.len()).is_some_and(|t| t.eq_ignore_ascii_case(end)) {
                        break;
                    }
                    i += 2;
                }
                let (a, b) = (text.line_at(inside), text.line_at(i));
                if b > a + 1 {
                    brackets(text, colours, a + 1..b, out);
                }
            }
        }
    }
}

fn tag_name(s: &str) -> &str {
    if !s.starts_with(|c: char| c.is_alphabetic() || c == '_') {
        return "";
    }
    &s[..s.find(|c: char| !c.is_alphanumeric() && !"_-.:".contains(c)).unwrap_or(s.len())]
}

/// Past the `>` of a tag, skipping those in quotes.
fn tag_end(bytes: &[u8], from: usize) -> usize {
    let mut quote = None;
    for (i, b) in bytes.iter().enumerate().skip(from) {
        match (quote, b) {
            (None, b'>') => return i + 1,
            (None, b'"' | b'\'') => quote = Some(b),
            (Some(q), _) if q == b => quote = None,
            _ => {}
        }
    }
    bytes.len()
}
