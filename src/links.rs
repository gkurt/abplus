//! Links in what a file says. Files are not to be trusted, so a link opens only when clicked, and only as a page, a mail or a
//! file on this Mac that AB+ shows itself.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use rune::{Color, ColorSpan, El, Link, LinkPaint, Tx};

use rune_kit::markdown::{Block, parse_cached};

use crate::State;
use crate::load::file_name;
use crate::pane::PaneId;

/// Links in a line after this many are only text.
const MOST: usize = 50;

/// The addresses in a text and where they are.
pub fn find(text: &str) -> Vec<(Range<usize>, String)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find("://").map(|i| i + from).filter(|_| out.len() < MOST) {
        from = at + 3;
        let Some(start) = ["https", "http"].iter().filter(|s| text[..at].ends_with(*s)).map(|s| at - s.len()).min() else { continue };
        if text[..start].ends_with(char::is_alphanumeric) {
            continue;
        }
        let stop = |c: char| c.is_whitespace() || c.is_control() || matches!(c, '"' | '\'' | '<' | '>' | '`' | '|' | '\\' | '^' | '{' | '}' | '…');
        let mut end = text[from..].find(stop).map_or(text.len(), |i| from + i);
        // The end of a sentence, or a bracket that opened before the address.
        while let Some(last) = text[from..end].chars().next_back() {
            let count = |c: char| text[start..end].matches(c).count();
            let extra = match last {
                '.' | ',' | ';' | ':' | '!' | '?' | '*' | '_' => true,
                ')' => count(')') > count('('),
                ']' => count(']') > count('['),
                _ => false,
            };
            if !extra {
                break;
            }
            end -= last.len_utf8();
        }
        if end > from {
            out.push((start..end, text[start..end].to_owned()));
            from = end;
        }
    }
    out
}

/// As `on`, for text that has no colours of its own: the addresses get `ink`.
pub fn plain(el: El, text: &str, pane: PaneId, ink: Color) -> El {
    if !text.contains("://") {
        return el;
    }
    let found = find(text);
    let spans: Rc<[ColorSpan]> = found.iter().map(|(r, _)| ColorSpan::new(r.start as u32, r.end as u32, ink)).collect();
    with(el.color_spans_shared(spans), found, pane, ink)
}

/// Makes the addresses in `el`, whose text is `text`, open when clicked.
pub fn on(el: El, text: &str, pane: PaneId, ink: Color) -> El {
    let found = if text.contains("://") { find(text) } else { Vec::new() };
    with(el, found, pane, ink)
}

/// As `on`, for links that are known already.
pub fn with(mut el: El, links: Vec<(Range<usize>, String)>, pane: PaneId, ink: Color) -> El {
    if links.is_empty() {
        return el;
    }
    let paint = LinkPaint::new().color(ink).underline(ink);
    for (range, url) in links {
        el = el.link(Link::new(range, url).hover(paint));
    }
    el.on_link(move |s: &mut State, url, tx| open(s, pane, url, tx))
}

/// What a link in a file leads to.
#[derive(Debug, PartialEq)]
enum Target {
    Page,
    File(PathBuf),
    /// A place in the same file.
    Here(String),
    No,
}

fn target(url: &str, file: Option<&Path>) -> Target {
    let scheme = url
        .split_once(':')
        .map(|(s, _)| s.to_ascii_lowercase())
        .filter(|s| s.len() > 1 && s.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)));
    match scheme.as_deref() {
        Some("http" | "https" | "mailto") => return Target::Page,
        Some("file") | None => {}
        Some(_) => return Target::No,
    }
    if let Some(place) = url.strip_prefix('#') {
        return Target::Here(decoded(place));
    }
    let path = url.strip_prefix("file://").unwrap_or(url);
    let path = decoded(path.split(['#', '?']).next().unwrap_or(path));
    match file.and_then(Path::parent) {
        Some(folder) if !path.is_empty() => Target::File(folder.join(path)),
        _ => Target::No,
    }
}

/// `%20` and the like as what they stand for.
pub fn decoded(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |at: usize| b.get(at).and_then(|c| (*c as char).to_digit(16));
        match (b[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(a), Some(c)) => {
                out.push((a * 16 + c) as u8);
                i += 3;
            }
            (other, ..) => {
                out.push(other);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn open(s: &mut State, pane: PaneId, url: &str, tx: &mut Tx) {
    let file = s.pane(pane).and_then(|p| p.open.as_ref()).map(|o| o.path.clone());
    let said = match target(url, file.as_deref()) {
        Target::Page => tx.open_url(url).err().map(|e| format!("Can't open this link: {e}")),
        Target::File(path) if path.exists() => {
            let w = s.window_of(tx.window_key());
            s.go_to(w, &path);
            None
        }
        Target::File(path) => Some(format!("{} does not exist.", file_name(&path))),
        Target::Here(place) => {
            let source = s.pane(pane).and_then(|p| p.open.as_ref()?.markdown.as_deref());
            if let Some(block) = source.and_then(|m| heading(m, &place)) {
                tx.scroll_center_in(format!("panel-{pane}"), format!("b{block}"));
            }
            None
        }
        Target::No => Some("This type of link is not supported.".into()),
    };
    if let Some(p) = s.pane_mut(pane) {
        p.stale = said;
    }
}

/// The block of a Markdown text whose heading has this anchor, as GitHub names them.
fn heading(source: &str, place: &str) -> Option<usize> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    parse_cached(source).iter().position(|b| {
        let Block::Heading(_, words) = b else { return false };
        let words = words.text.trim().to_lowercase();
        let name: String =
            words.chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_')).map(|c| if c == ' ' { '-' } else { c }).collect();
        let before = seen.entry(name.clone()).or_default();
        *before += 1;
        if *before == 1 { name == place.to_lowercase() } else { format!("{name}-{}", *before - 1) == place.to_lowercase() }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_end_where_the_sentence_does() {
        let urls = |t: &str| find(t).into_iter().map(|(r, u)| (r.start, u)).collect::<Vec<_>>();
        assert_eq!(urls("see https://a.b/c, or (http://x.y/z)."), [(4, "https://a.b/c".into()), (23, "http://x.y/z".into())]);
        assert_eq!(urls("https://e.org/Tea_(drink) \"https://q.w\""), [(0, "https://e.org/Tea_(drink)".into()), (27, "https://q.w".into())]);
        assert_eq!(urls("çay http://ç.com/ğ?a=1&b=2"), [(5, "http://ç.com/ğ?a=1&b=2".into())]);
        assert!(urls("ftp://a.b http:// xhttp://a ://").is_empty());
    }

    #[test]
    fn a_heading_is_found_by_its_anchor() {
        let text = "# A b!\n\ntext\n\n## Çay & su\n\n- x\n\n## A b\n";
        assert_eq!(["a-b", "çay--su", "a-b-1", "none"].map(|p| heading(text, p)), [Some(0), Some(2), Some(4), None]);
    }

    #[test]
    fn only_pages_mail_and_files_open() {
        let at = |url: &str| target(url, Some(Path::new("/a/b.md")));
        assert_eq!(at("HTTPS://x.y"), Target::Page);
        assert_eq!(at("mailto:a@b.c"), Target::Page);
        assert_eq!(at("../c%20d.md#top"), Target::File("/a/../c d.md".into()));
        assert_eq!(at("/x.txt"), Target::File("/x.txt".into()));
        assert_eq!(at("#a-b"), Target::Here("a-b".into()));
        for url in ["javascript:alert(1)", "ssh://a", "x-apple.systempreferences:a", ""] {
            assert_eq!(at(url), Target::No, "{url}");
        }
    }
}
