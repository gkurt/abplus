//! Documents as the page has them: ProseMirror's JSON, with the names in `src/rich/source/schema.ts`.

use std::fmt::Write as _;
use std::sync::Arc;

use rune_json::{ParseOptions, Value, write_escaped_str};

use super::tree::{ALERTS, Block, Image, KINDS, Link, Marks, Node, Run, Side, What};

const SIDES: [(Side, &str); 3] = [(Side::Left, "left"), (Side::Middle, "middle"), (Side::Right, "right")];
/// Lists and quotes can be 128 deep, and each takes a few levels.
const DEPTH: usize = 2000;

/// A text as JSON and JavaScript have it.
pub fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    write_escaped_str(&mut out, text);
    out
}

/// `ids` say which block of the file each one is, and are for the file itself.
pub fn document(blocks: &[Block], ids: bool) -> String {
    let mut out = String::from(r#"{"type":"doc","content":"#);
    list(&mut out, blocks, ids);
    out + "}"
}

fn list(out: &mut String, blocks: &[Block], ids: bool) {
    if blocks.is_empty() {
        // The page needs a place for the caret.
        *out += r#"[{"type":"paragraph","attrs":{"id":null},"content":[]}]"#;
        return;
    }
    each(out, blocks, |out, b| block(out, b, ids));
}

fn each<T>(out: &mut String, all: &[T], mut f: impl FnMut(&mut String, &T)) {
    out.push('[');
    for (i, one) in all.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        f(out, one);
    }
    out.push(']');
}

fn block(out: &mut String, b: &Block, ids: bool) {
    let id = b.id.filter(|_| ids).map_or("null".to_owned(), |id| id.to_string());
    let mut start = |name: &str, more: String| _ = write!(out, r#"{{"type":"{name}","attrs":{{"id":{id}{more}}},"content":"#);
    match &b.node {
        Node::Text(t) => {
            start("paragraph", String::new());
            line(out, t);
        }
        Node::Heading(n, t) => {
            start("heading", format!(r#","level":{n}"#));
            line(out, t);
        }
        Node::Quote(alert, all) => {
            let alert = alert.and_then(|a| ALERTS.get(a)).map_or("null".into(), |a| quoted(a));
            start("quote", format!(r#","alert":{alert}"#));
            list(out, all, ids);
        }
        Node::Code { info, text } => {
            start("code", format!(r#","info":{}"#, quoted(info)));
            plain(out, text);
        }
        Node::Source { kind, text } => {
            let name = KINDS.iter().find(|k| k.0 == *kind).map_or("html", |k| k.1);
            start("source", format!(r#","kind":"{name}""#));
            plain(out, text);
        }
        Node::List { start: from, tight, items } => {
            match from {
                Some(n) => start("numbers", format!(r#","tight":{tight},"start":{n}"#)),
                None => start("bullets", format!(r#","tight":{tight}"#)),
            }
            each(out, items, |out, b| block(out, b, ids));
        }
        Node::Item { checked, blocks } => {
            start("item", format!(r#","checked":{}"#, checked.map_or("null".into(), |c| c.to_string())));
            list(out, blocks, ids);
        }
        Node::Table { sides, rows } => {
            start("table", String::new());
            let mut head = true;
            each(out, rows, |out, row| {
                *out += r#"{"type":"row","content":"#;
                let cells: Vec<_> = row.iter().zip(sides).collect();
                each(out, &cells, |out, (cell, side)| {
                    let side = SIDES.iter().find(|s| s.0 == **side).map_or("null".into(), |s| quoted(s.1));
                    let _ = write!(out, r#"{{"type":"{}","attrs":{{"side":{side}}},"content":"#, if head { "header" } else { "cell" });
                    line(out, cell);
                    out.push('}');
                });
                out.push('}');
                head = false;
            });
        }
        Node::Rule => {
            let _ = write!(out, r#"{{"type":"rule","attrs":{{"id":{id}}}"#);
        }
    }
    out.push('}');
}

fn plain(out: &mut String, text: &str) {
    if text.is_empty() {
        *out += "[]";
    } else {
        let _ = write!(out, r#"[{{"type":"text","text":{}}}]"#, quoted(text));
    }
}

fn line(out: &mut String, text: &[Run]) {
    each(out, text, |out, r| {
        *out += &match &r.what {
            What::Text(t) => format!(r#"{{"type":"text","text":{}"#, quoted(t)),
            What::Break => r#"{"type":"break""#.into(),
            What::Raw(t) => format!(r#"{{"type":"raw","attrs":{{"text":{}}}"#, quoted(t)),
            What::Image(i) => {
                format!(r#"{{"type":"image","attrs":{{"src":{},"alt":{},"title":{}}}"#, quoted(&i.src), quoted(&i.alt), quoted(&i.title))
            }
        };
        let m = &r.marks;
        let mut marks: Vec<String> = Vec::new();
        if let Some(l) = &m.link {
            marks.push(format!(r#"{{"type":"link","attrs":{{"href":{},"title":{},"bare":{}}}}}"#, quoted(&l.href), quoted(&l.title), l.bare));
        }
        for (on, name) in [(m.strong, "strong"), (m.em, "em"), (m.strike, "strike"), (m.code, "literal")] {
            marks.extend(on.then(|| format!(r#"{{"type":"{name}"}}"#)));
        }
        if !marks.is_empty() {
            let _ = write!(out, r#","marks":[{}]"#, marks.join(","));
        }
        out.push('}');
    });
}

/// The document that the page sent: numbers for the blocks of `old` that are as they were, and the others whole.
pub fn read(json: &[u8], old: &[Block]) -> Option<Vec<Block>> {
    let text = std::str::from_utf8(json).ok()?;
    let all = rune_json::parse_owned_with(text, ParseOptions { max_depth: DEPTH, ..ParseOptions::default() }).ok()?;
    all.as_array()?
        .iter()
        .filter_map(|v| match v.as_u64() {
            // An empty file has no first block.
            Some(0) if old.is_empty() => None,
            Some(n) => Some(old.get(n as usize).cloned()),
            None => Some(node(v)),
        })
        .collect()
}

fn content(v: &Value) -> &[Value] {
    v.get("content").and_then(Value::as_array).unwrap_or_default()
}

fn nodes(v: &Value) -> Option<Vec<Block>> {
    content(v).iter().map(node).collect()
}

fn words(v: &Value) -> String {
    content(v).iter().filter_map(|t| t.get("text")?.as_str()).collect()
}

fn node(v: &Value) -> Option<Block> {
    let attr = |name: &str| v.get("attrs").and_then(|a| a.get(name));
    let text = |name: &str| attr(name).and_then(Value::as_str);
    let id = attr("id").and_then(Value::as_u64).map(|n| n as usize);
    let tight = attr("tight").and_then(Value::as_bool).unwrap_or(true);
    let node = match v.get("type")?.as_str()? {
        "paragraph" => Node::Text(run(v)?),
        "heading" => Node::Heading(attr("level")?.as_u64()?.clamp(1, 6) as u8, run(v)?),
        "quote" => Node::Quote(text("alert").and_then(|a| ALERTS.iter().position(|b| *b == a)), nodes(v)?),
        "code" => Node::Code { info: text("info").unwrap_or_default().into(), text: words(v) },
        "source" => {
            let kind = text("kind")?;
            Node::Source { kind: KINDS.iter().find(|k| k.1 == kind)?.0, text: words(v) }
        }
        "rule" => Node::Rule,
        "bullets" => Node::List { start: None, tight, items: nodes(v)? },
        "numbers" => Node::List { start: Some(attr("start").and_then(Value::as_u64).unwrap_or(1).min(999_999_999)), tight, items: nodes(v)? },
        "item" => Node::Item { checked: attr("checked").and_then(Value::as_bool), blocks: nodes(v)? },
        "table" => {
            let side = |c: &Value| {
                let side = c.get("attrs").and_then(|a| a.get("side")).and_then(Value::as_str);
                SIDES.iter().find(|s| Some(s.1) == side).map_or(Side::None, |s| s.0)
            };
            let sides = content(content(v).first()?).iter().map(side).collect();
            let rows = content(v).iter().map(|r| content(r).iter().map(run).collect::<Option<_>>()).collect::<Option<_>>()?;
            Node::Table { sides, rows }
        }
        _ => return None,
    };
    Some(Block { id, node })
}

fn run(v: &Value) -> Option<Vec<Run>> {
    content(v)
        .iter()
        .map(|v| {
            let attr = |name: &str| v.get("attrs").and_then(|a| a.get(name)).and_then(Value::as_str).unwrap_or_default().to_owned();
            let what = match v.get("type")?.as_str()? {
                "text" => What::Text(v.get("text")?.as_str()?.to_owned()),
                "break" => What::Break,
                "raw" => What::Raw(attr("text").into()),
                "image" => What::Image(Arc::new(Image { src: attr("src"), alt: attr("alt"), title: attr("title") })),
                _ => return None,
            };
            let mut marks = Marks::default();
            for m in v.get("marks").and_then(Value::as_array).unwrap_or_default() {
                match m.get("type")?.as_str()? {
                    "strong" => marks.strong = true,
                    "em" => marks.em = true,
                    "strike" => marks.strike = true,
                    "literal" => marks.code = true,
                    "link" => {
                        let attr = |name: &str| m.get("attrs").and_then(|a| a.get(name));
                        let text = |name: &str| attr(name).and_then(Value::as_str).unwrap_or_default().to_owned();
                        let bare = attr("bare").and_then(Value::as_bool).unwrap_or(false);
                        marks.link = Some(Arc::new(Link { href: text("href"), title: text("title"), bare }));
                    }
                    _ => return None,
                }
            }
            Some(Run { marks, what })
        })
        .collect()
}
