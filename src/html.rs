//! Writes pages for the web view: Markdown, code with colours, and terminal output.
//!
//! The pages run no scripts and load nothing from outside, whatever a file puts in them (see `web.rs`). What is raw HTML in a
//! file goes in a shadow root, where its styles stay by themselves.

use std::fmt::Write;
use std::ops::Range;

use rune_kit::syntax::{Paint, SessionConfig, Syntax, SyntaxSession, SyntaxTheme};
use rune_markdown::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

use crate::logs::plain;
use crate::math::mathml;
use crate::viewer::extension;

/// Longer code gets no colours.
const MOST_COLOURED: usize = 1 << 20;

pub const KINDS: [Syntax; 17] = [
    Syntax::Keyword,
    Syntax::String,
    Syntax::Number,
    Syntax::Comment,
    Syntax::Type,
    Syntax::Function,
    Syntax::Property,
    Syntax::Punctuation,
    Syntax::Inserted,
    Syntax::Deleted,
    Syntax::Parameter,
    Syntax::Heading,
    Syntax::Link,
    Syntax::Operator,
    Syntax::Regex,
    Syntax::Attribute,
    Syntax::Variable,
];

pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + s.len() / 8);
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

fn class(kind: Syntax) -> usize {
    kind as usize
}

/// The colours of `code`, for a light and a dark page. A theme puts its own in place of the variables (`theme::page_colours`).
pub fn colours() -> String {
    let mut out = String::new();
    for dark in [false, true] {
        let theme = SyntaxTheme::from_kit(&rune_kit::Kit::neutral(dark));
        out += if dark { ":root.dark{" } else { ":root{" };
        for kind in KINDS {
            let hex = theme.color(kind).hex();
            let _ = write!(out, "--s{}:{};", class(kind), &hex[..7]);
        }
        out.push('}');
    }
    for kind in KINDS {
        let n = class(kind);
        let _ = write!(out, ".s{n}{{color:var(--s{n})}}");
    }
    out
}

/// The language that the line above a piece of code names.
pub fn language(info: &str) -> String {
    info.split([' ', ',', '{']).next().unwrap_or_default().to_lowercase()
}

/// Source code in spans of `colours`.
pub fn code(source: &str, lang: &str) -> String {
    let mut out = String::with_capacity(source.len() * 3);
    let mut at = 0;
    spans(source, lang, &mut |r, kind| {
        out += &escape(&source[at..r.start]);
        let _ = write!(out, "<span class=s{kind}>{}</span>", escape(&source[r.clone()]));
        at = r.end;
    });
    out + &escape(&source[at..])
}

/// The parts of source code that have one of `colours`, one after the other.
pub fn spans(source: &str, lang: &str, f: &mut dyn FnMut(Range<usize>, usize)) {
    if lang.is_empty() || source.len() > MOST_COLOURED {
        return;
    }
    let mut session = SyntaxSession::with_config(Some(lang), source, SessionConfig::new().with_max_line_bytes(None));
    let mut found = Vec::new();
    let count = source.split_inclusive('\n').count();
    session.flush_through(count);
    let mut start = 0;
    for (i, line) in source.split_inclusive('\n').enumerate() {
        session.line_highlights_into(i, &mut found);
        let mut at = 0;
        for (r, paint) in &found {
            let (from, to) = (r.start.max(at), r.end.min(line.len()));
            let Paint::Kind(kind) = paint else { continue };
            if from >= to || !line.is_char_boundary(from) || !line.is_char_boundary(to) {
                continue;
            }
            f(start + from..start + to, class(*kind));
            at = to;
        }
        start += line.len();
    }
}

/// What a program wrote to a terminal, with its colours. A line that was written over shows as it was last.
pub fn terminal(text: &str) -> String {
    let mut out = String::new();
    for line in text.split_inclusive('\n') {
        let (body, end) = line.strip_suffix('\n').map_or((line, ""), |l| (l, "\n"));
        let last = body.trim_end_matches('\r').rsplit('\r').next().unwrap_or_default();
        let (words, colours) = plain(last);
        let mut at = 0;
        for (r, c) in colours {
            out += &escape(&words[at..r.start]);
            let _ = write!(out, "<span class=c{c}>{}</span>", escape(&words[r.clone()]));
            at = r.end;
        }
        out += &escape(&words[at..]);
        out += end;
    }
    out
}

/// HTML of a file, by itself: its styles don't reach the rest of the page, and nothing in it covers other parts.
pub fn alone(html: &str, css: &str) -> String {
    let mut inside = html.to_owned();
    // The only tag that could end it early.
    while let Some(i) = inside.to_ascii_lowercase().find("</template") {
        inside.replace_range(i..i + 10, "</span");
    }
    // Colours of its own were chosen for white paper.
    let paper = if inside.to_ascii_lowercase().contains("color") { " paper" } else { "" };
    format!("<div class='raw{paper}'><template shadowrootmode=open><style>{css}</style>{inside}</template></div>")
}

/// Whether a link may stay one. Others would need an app to open them, or lead nowhere.
fn leads(url: &str) -> bool {
    let low = url.trim().to_ascii_lowercase();
    low.starts_with('#') || ["http://", "https://", "mailto:"].iter().any(|s| low.starts_with(s))
}

/// Formulas outside dollar signs, as notebooks and TeX have them, put between dollar signs.
fn with_dollars(text: &str) -> String {
    if !text.contains("\\begin{") && !text.contains("\\[") && !text.contains("\\(") {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len() + 16);
    let (mut inside, mut fence) = (None::<String>, false);
    for line in text.split_inclusive('\n') {
        let start = line.trim_start();
        if start.starts_with("```") || start.starts_with("~~~") {
            fence ^= true;
        }
        if fence {
            out += line;
            continue;
        }
        if let Some(end) = &inside {
            if let Some(i) = line.find(end.as_str()) {
                let _ = write!(out, "{}$$\n{}", &line[..i + end.len()], &line[i + end.len()..]);
                inside = None;
            } else if !line.trim().is_empty() {
                // An empty line would end the formula in Markdown, and means nothing in it.
                out += line;
            }
            continue;
        }
        let name = start.strip_prefix("\\begin{").and_then(|r| r.split_once('}')).map(|(n, _)| n);
        match name {
            Some(n) if n.len() < 20 && !out.trim_end().ends_with("$$") => {
                let end = format!("\\end{{{n}}}");
                if let Some(i) = line.find(&end) {
                    let _ = write!(out, "$${}$$\n{}", line[..i + end.len()].trim_start(), &line[i + end.len()..]);
                } else {
                    let _ = write!(out, "$${start}");
                    inside = Some(end);
                }
            }
            _ => out += &line.replace("\\\\[", "$$").replace("\\\\]", "$$").replace("\\\\(", "$").replace("\\\\)", "$"),
        }
    }
    if inside.is_some() {
        out += "$$";
    }
    out
}

/// Markdown as HTML. `picture` turns the address of a picture into one that the page can load, or leaves it out.
pub fn markdown(text: &str, picture: &mut dyn FnMut(&str) -> Option<String>) -> String {
    let text = with_dollars(text);
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH
        | Options::ENABLE_GFM;
    let mut out = String::with_capacity(text.len() * 2);
    let mut sides: Vec<Alignment> = Vec::new();
    let (mut column, mut head) = (0, false);
    // The words of a picture, while they are read, and those of code.
    let mut words: Option<(String, String)> = None;
    let mut block: Option<(String, String)> = None;
    let mut links = Vec::new();
    for e in Parser::new_ext(&text, options) {
        if let Some((_, alt)) = &mut words {
            match e {
                Event::Text(t) | Event::Code(t) => alt.push_str(&t),
                Event::End(TagEnd::Image) => {
                    let (url, alt) = words.take().unwrap_or_default();
                    match picture(&url) {
                        Some(at) => _ = write!(out, "<img src=\"{}\" alt=\"{}\">", escape(&at), escape(&alt)),
                        None => _ = write!(out, "<span class=missing>{}</span>", escape(if alt.is_empty() { &url } else { &alt })),
                    }
                }
                _ => {}
            }
            continue;
        }
        if let Some((_, source)) = &mut block {
            match e {
                Event::Text(t) => source.push_str(&t),
                Event::End(TagEnd::CodeBlock) => {
                    let (lang, source) = block.take().unwrap_or_default();
                    let _ = write!(out, "<pre class=code>{}</pre>", code(source.trim_end_matches('\n'), &lang));
                }
                _ => {}
            }
            continue;
        }
        match e {
            Event::Start(tag) => match tag {
                Tag::Paragraph => out += "<p>",
                Tag::Heading { level, .. } => _ = write!(out, "<h{}>", level as u8),
                Tag::BlockQuote(_) => out += "<blockquote>",
                Tag::CodeBlock(kind) => {
                    let lang = match kind {
                        CodeBlockKind::Fenced(info) => language(&info),
                        CodeBlockKind::Indented => String::new(),
                    };
                    block = Some((lang, String::new()));
                }
                Tag::List(Some(n)) => _ = write!(out, "<ol start={n}>"),
                Tag::List(None) => out += "<ul>",
                Tag::Item => out += "<li>",
                Tag::FootnoteDefinition(name) => _ = write!(out, "<div class=note><sup>{}</sup> ", escape(&name)),
                Tag::Table(all) => {
                    sides = all;
                    out += "<table>";
                }
                Tag::TableHead => {
                    (column, head) = (0, true);
                    out += "<tr>";
                }
                Tag::TableRow => {
                    column = 0;
                    out += "<tr>";
                }
                Tag::TableCell => {
                    let side = match sides.get(column) {
                        Some(Alignment::Right) => " class=right",
                        Some(Alignment::Center) => " class=middle",
                        _ => "",
                    };
                    let _ = write!(out, "<{}{side}>", if head { "th" } else { "td" });
                    column += 1;
                }
                Tag::Emphasis => out += "<em>",
                Tag::Strong => out += "<strong>",
                Tag::Strikethrough => out += "<del>",
                Tag::Link { dest_url, .. } => {
                    links.push(leads(&dest_url));
                    if leads(&dest_url) {
                        let _ = write!(out, "<a href=\"{}\">", escape(&dest_url));
                    } else {
                        let _ = write!(out, "<span class=lost title=\"{}\">", escape(&dest_url));
                    }
                }
                Tag::Image { dest_url, .. } => words = Some((dest_url.into_owned(), String::new())),
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph => out += "</p>",
                TagEnd::Heading(level) => _ = write!(out, "</h{}>", level as u8),
                TagEnd::BlockQuote(_) => out += "</blockquote>",
                TagEnd::List(true) => out += "</ol>",
                TagEnd::List(false) => out += "</ul>",
                TagEnd::Item => out += "</li>",
                TagEnd::FootnoteDefinition => out += "</div>",
                TagEnd::Table => out += "</table>",
                TagEnd::TableHead => {
                    head = false;
                    out += "</tr>";
                }
                TagEnd::TableRow => out += "</tr>",
                TagEnd::TableCell => out += if head { "</th>" } else { "</td>" },
                TagEnd::Emphasis => out += "</em>",
                TagEnd::Strong => out += "</strong>",
                TagEnd::Strikethrough => out += "</del>",
                TagEnd::Link => out += if links.pop().unwrap_or(false) { "</a>" } else { "</span>" },
                _ => {}
            },
            Event::Text(t) => out += &escape(&t),
            Event::Code(t) => _ = write!(out, "<code>{}</code>", escape(&t)),
            Event::InlineMath(t) => out += &mathml(&t, false),
            Event::DisplayMath(t) => out += &mathml(&t, true),
            Event::Html(t) | Event::InlineHtml(t) => out += &with_pictures(&t, picture),
            Event::FootnoteReference(t) => _ = write!(out, "<sup>{}</sup>", escape(&t)),
            Event::SoftBreak => out.push('\n'),
            Event::HardBreak => out += "<br>",
            Event::Rule => out += "<hr>",
            Event::TaskListMarker(on) => out += if on { "<span class=task>☑</span> " } else { "<span class=task>☐</span> " },
        }
    }
    out
}

/// Whether Markdown has HTML of its own in it.
pub fn has_html(text: &str) -> bool {
    Parser::new_ext(text, Options::ENABLE_TABLES).any(|e| matches!(e, Event::Html(_) | Event::InlineHtml(_)))
}

/// HTML with the addresses of its pictures changed as in `markdown`.
fn with_pictures(html: &str, picture: &mut dyn FnMut(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(i) = rest.find("src=") {
        let (before, after) = rest.split_at(i + 4);
        out += before;
        let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''));
        let Some((url, end)) = quote.and_then(|q| after[1..].find(q).map(|n| (&after[1..=n], n + 1))) else {
            rest = after;
            continue;
        };
        let _ = write!(out, "\"{}\"", escape(&picture(url).unwrap_or_default()));
        rest = &after[end + 1..];
    }
    out + rest
}

/// Whether a file without the ending of Markdown is written in it. Notes and lists have some of its signs too, so it takes two kinds.
pub fn is_markdown(name: &str, text: &[u8]) -> bool {
    match &*extension(name) {
        "mdown" | "mkd" | "mkdn" | "mdwn" | "mdtxt" | "mdtext" | "rmd" | "qmd" => return true,
        "" | "txt" | "text" if !crate::code::reads(name) => {}
        _ => return false,
    }
    let start = &text[..text.len().min(32 << 10)];
    if start.contains(&0) {
        return false;
    }
    let start = String::from_utf8_lossy(start);
    let (mut heading, mut fences, mut link, mut table, mut bold, mut code, mut items) = (false, 0, false, false, false, false, 0);
    let lines: Vec<&str> = start.lines().collect();
    let remark = |i: Option<usize>| i.and_then(|i| lines.get(i)).is_some_and(|l| l.starts_with('#'));
    for (i, line) in lines.iter().enumerate() {
        // Markdown takes what is further in for code.
        if line.starts_with("    ") || line.starts_with('\t') {
            continue;
        }
        let line = line.trim();
        if line.starts_with("```") {
            fences += 1;
        }
        if fences % 2 == 1 {
            continue;
        }
        let title = line.trim_start_matches('#');
        // Lines of `#` under each other are remarks in some other language.
        let alone = !remark(i.checked_sub(1)) && !remark(Some(i + 1));
        heading |= alone && (1..=6).contains(&(line.len() - title.len())) && title.starts_with(' ') && title.contains(char::is_alphanumeric);
        items += usize::from(["- ", "* ", "+ "].iter().any(|m| line.starts_with(m)));
        table |= line.contains("--") && line.contains('|') && line.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '));
        link |= line.split("](").skip(1).any(|to| to.find(')').is_some_and(|end| end > 0 && !to[..end].contains(' ')));
        bold |= around(line, "**");
        code |= around(line, "`");
    }
    let clear = [heading, fences >= 2, link, table, bold].iter().filter(|x| **x).count();
    clear >= 2 || (clear == 1 && (code || items >= 2))
}

/// Words between two `mark`s, as in `a **b c** d`.
fn around(line: &str, mark: &str) -> bool {
    let parts: Vec<&str> = line.split(mark).collect();
    parts.windows(3).any(|p| {
        let opens = p[0].is_empty() || p[0].ends_with([' ', '(', '"', '_']);
        opens && p[1].starts_with(char::is_alphanumeric) && !p[1].ends_with(' ') && !p[2].starts_with(char::is_alphanumeric)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_is_known_without_its_ending() {
        for good in [
            "# Notes\n\n- one\n- two\n",
            "Read [this](https://a.b/c) and `run` it",
            "```\nx\n```\n\n**Careful** here",
            "| a | b |\n|---|:-:|\n| 1 | 2 |\n\n## More\n",
        ] {
            assert!(is_markdown("a.txt", good.as_bytes()), "{good}");
            assert!(is_markdown("README", good.as_bytes()), "{good}");
            assert!(!is_markdown("a.rs", good.as_bytes()), "{good}");
        }
        for bad in [
            "",
            "Buy tea\n- milk\n- bread\n",
            "# the packages\nflask==1.0\n# more\nnumpy\n",
            "a, b = f(x)[0](1)\n",
            "src/**/a/**/b\n- one\n- two\n",
            "Use:\n\n\t# go\n\tx **b**\n- one\n- two\n",
            "#\n# Options\n#\n- one\n- two\n",
            "```\n# one\n- two\n- three\n",
            "a | b\n--------\n1 | 2\n",
        ] {
            assert!(!is_markdown("a.txt", bad.as_bytes()), "{bad}");
        }
        assert!(!is_markdown("a.txt", b"# A\n**b**\0"));
        assert!(is_markdown("a.mkd", b"plain"));
    }

    fn md(text: &str) -> String {
        markdown(text, &mut |u| (u == "a.png").then(|| "p1".into()))
    }

    #[test]
    fn markdown_becomes_html() {
        assert_eq!(md("# A *b*"), "<h1>A <em>b</em></h1>");
        assert_eq!(
            md("|a|b|\n|-|-:|\n|1|<2|"),
            "<table><tr><th>a</th><th class=right>b</th></tr><tr><td>1</td><td class=right>&lt;2</td></tr></table>"
        );
        assert_eq!(md("![x](a.png) ![y](b.png)"), "<p><img src=\"p1\" alt=\"x\"> <span class=missing>y</span></p>");
        assert!(md("$x^2$").contains("<msup>") && md("\\begin{align}\na&=b\\\\\n\nc&=d\n\\end{align}").matches("<mtr>").count() == 2);
        assert_eq!(md("[a](javascript:x) [b](https://b.c)"), "<p><span class=lost title=\"javascript:x\">a</span> <a href=\"https://b.c\">b</a></p>");
        assert_eq!(md("<img src='a.png'>"), "<img src=\"p1\">");
        assert!(md("```python\ndef f(): pass\n```").contains("<span class=s"));
    }

    #[test]
    fn terminal_colours_and_lines_written_over() {
        assert_eq!(terminal("10%\r100%\n\u{1b}[31m<no>\u{1b}[0m"), "100%\n<span class=c1>&lt;no&gt;</span>");
    }

    #[test]
    fn raw_html_stays_in_its_place() {
        let a = alone("a</Template ></TEMPLATE>b", "");
        assert_eq!(a.to_lowercase().matches("</template").count(), 1);
    }

    #[test]
    fn code_is_all_there() {
        let source = "def f(x):\n    return \"<ü>\" + x  # ok\n";
        let bare = code(source, "python").replace("</span>", "");
        let bare: String = bare.split("<span").map(|p| p.split_once('>').filter(|(h, _)| h.starts_with(" class")).map_or(p, |(_, t)| t)).collect();
        assert_eq!(bare, escape(source));
    }
}
