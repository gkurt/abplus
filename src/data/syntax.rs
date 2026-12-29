//! What a row of the tree says: a line of the file's own format, with a colour for each part.

use std::ops::Range;

use super::{CLOSE, Data, Needle, data_size, is_json_number, link, quote};
use crate::core::NodeKind;

/// Values and attributes that stand for a closed part, and characters of each.
const IN_HINT: usize = 4;
const HINT: usize = 40;
/// Attributes in the tag of an element.
const ATTRIBUTES: usize = 12;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Style {
    Json,
    Yaml,
    Toml,
    Ini,
    Env,
    Xml,
    Plist,
}

impl Style {
    pub fn of(format: &str) -> Style {
        match format {
            "YAML" => Style::Yaml,
            "TOML" => Style::Toml,
            "INI" | "Properties" => Style::Ini,
            "Environment" => Style::Env,
            "XML" => Style::Xml,
            "Property list" => Style::Plist,
            _ => Style::Json,
        }
    }

    /// The brackets around the whole file have rows. The outermost tag of XML is an element like any other.
    pub fn wraps(self) -> bool {
        matches!(self, Style::Json | Style::Plist)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Mark,
    Key,
    Tag,
    Alias,
    Link,
    Value(NodeKind),
}

#[derive(Default, Debug)]
pub struct Line {
    pub text: String,
    pub parts: Vec<(Range<usize>, Role)>,
    pub links: Vec<(Range<usize>, String)>,
}

impl Line {
    fn put(&mut self, text: &str, role: Role) {
        let from = self.text.len();
        self.text.push_str(text);
        if from < self.text.len() {
            self.parts.push((from..self.text.len(), role));
        }
    }

    fn mark(&mut self, text: &str) {
        self.put(text, Role::Mark);
    }
}

/// How much of a value a line has.
#[derive(Clone, Copy)]
pub struct Limit<'a> {
    pub most: usize,
    /// A long value shows the part around this.
    pub(super) needle: &'a Needle,
}

/// Up to `limit` characters, and whether something is missing before and after them.
fn part(bytes: &[u8], limit: Limit) -> (bool, String, bool) {
    if bytes.len() <= limit.most {
        return (false, String::from_utf8_lossy(bytes).into_owned(), false);
    }
    let from = limit.needle.find(bytes).map_or(0, |(at, _)| if at > limit.most / 3 { at.saturating_sub(30) } else { 0 });
    // A character has up to four bytes, and one may be cut in two.
    let piece = &bytes[from..bytes.len().min(from.saturating_add(limit.most.saturating_mul(4)))];
    let skip = piece.iter().take(3).take_while(|&&b| from > 0 && b & 0xc0 == 0x80).count();
    let text = String::from_utf8_lossy(&piece[skip..]);
    let end = text.char_indices().nth(limit.most).map_or(text.len(), |(i, _)| i);
    (from > 0, text[..end].to_owned(), end < text.len() || from + piece.len() < bytes.len())
}

/// Shows what would break a row as a sign.
fn flat(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c == '\n' {
                '⏎'
            } else if c.is_control() {
                ' '
            } else {
                c
            }
        })
        .collect()
}

fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    quote(text, &mut out);
    out
}

fn escaped(text: &str, attribute: bool) -> String {
    let out = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    if attribute { out.replace('"', "&quot;").replace('\n', "&#10;") } else { out }
}

/// YAML would read this text back as the same text without quotes.
pub fn is_plain(v: &str) -> bool {
    let odd = |c: char| "-?:,[]{}#&*!|>'\"%@`".contains(c);
    let word = matches!(&*v.to_ascii_lowercase(), "true" | "false" | "yes" | "no" | "on" | "off" | "null" | "~");
    // `-` and the like are fine when a letter follows.
    let start = v.starts_with(odd) && !(v.starts_with(['-', '?', ':']) && v.chars().nth(1).is_some_and(char::is_alphanumeric));
    let end = v.ends_with([' ', ':']) || v.starts_with(' ');
    !(v.is_empty()
        || word
        || start
        || end
        || v.contains(": ")
        || v.contains(" #")
        || v.chars().any(char::is_control)
        || v.replace('_', "").parse::<f64>().is_ok())
}

/// A key of TOML, with quotes when it needs them.
pub fn toml_key(key: &str) -> String {
    let bare = !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if bare { key.to_owned() } else { quoted(key) }
}

/// The tag of a value in a property list.
fn plist_tag(kind: NodeKind, value: &[u8]) -> &'static str {
    match kind {
        NodeKind::Map => "dict",
        NodeKind::List => "array",
        NodeKind::Number if value.iter().any(|b| matches!(b, b'.' | b'e' | b'E' | b'n')) => "real",
        NodeKind::Number => "integer",
        NodeKind::Date => "date",
        NodeKind::Data => "data",
        _ => "string",
    }
}

impl Data {
    /// The attributes of an XML element, which are in its tag and have no rows.
    pub fn attributes(&self, node: usize) -> usize {
        if self.style != Style::Xml { 0 } else { self.children(node).take_while(|&i| self.nodes()[i].attribute()).count() }
    }

    /// Whether a part has rows of its own inside.
    pub fn folds(&self, node: usize) -> bool {
        let n = &self.nodes()[node];
        n.count() > 0 && (self.style != Style::Xml || self.children(node).any(|i| !self.nodes()[i].attribute()))
    }

    /// Whether an open part ends with a row for its bracket or tag.
    pub fn closes(&self, node: usize) -> bool {
        match self.style {
            Style::Json => node > 0,
            Style::Xml | Style::Plist => true,
            Style::Toml => self.nodes()[node].kind() == NodeKind::List && !self.has_tables(node),
            _ => false,
        }
    }

    /// The items of a list in TOML are tables with a head of their own.
    fn has_tables(&self, node: usize) -> bool {
        self.children(node).next().is_some_and(|i| self.nodes()[i].kind() == NodeKind::Map)
    }

    fn is_document(&self, node: usize) -> bool {
        self.top == 0 && self.nodes()[node].depth() == 1
    }

    /// Another item follows this one in the same part.
    fn goes_on(&self, node: usize) -> bool {
        let n = &self.nodes()[node];
        !self.is_document(node) && node != self.top && self.nodes().get(n.end as usize).is_some_and(|next| next.depth() == n.depth())
    }

    fn name_of(&self, node: usize) -> String {
        String::from_utf8_lossy(self.key(&self.nodes()[node])).into_owned()
    }

    /// The head of a table in TOML: the keys that lead to it.
    fn head(&self, node: usize) -> String {
        let keys = self.above(node).into_iter().chain([node]).filter(|&i| !self.nodes()[i].in_list());
        keys.map(|i| toml_key(&self.name_of(i))).collect::<Vec<_>>().join(".")
    }

    /// `row` is a node, or `CLOSE` and the node that ends there.
    pub fn line(&self, row: u32, open: bool, limit: Limit) -> Line {
        let node = (row & !CLOSE) as usize;
        let mut out = Line::default();
        if row & CLOSE != 0 {
            let kind = self.nodes()[node].kind();
            match self.style {
                Style::Xml => self.tag(&mut out, "</", &self.name_of(node), ">"),
                Style::Plist => self.tag(&mut out, "</", plist_tag(kind, b""), ">"),
                _ => out.mark(if kind == NodeKind::Map { "}" } else { "]" }),
            }
            self.comma(&mut out, node);
            return out;
        }
        match self.style {
            Style::Json => self.json(&mut out, node, open, limit),
            Style::Yaml => self.yaml(&mut out, node, open, limit),
            Style::Toml => self.toml(&mut out, node, open, limit),
            Style::Ini | Style::Env => self.ini(&mut out, node, open, limit),
            Style::Xml => self.xml(&mut out, node, open, limit),
            Style::Plist => self.plist(&mut out, node, open, limit),
        }
        out
    }

    fn tag(&self, out: &mut Line, before: &str, name: &str, after: &str) {
        out.mark(before);
        out.put(name, Role::Tag);
        out.mark(after);
    }

    fn comma(&self, out: &mut Line, node: usize) {
        let lists = match self.style {
            Style::Json => true,
            Style::Toml => self.nodes()[node].in_list(),
            _ => false,
        };
        if lists && self.goes_on(node) {
            out.mark(",");
        }
    }

    /// A value that holds no others, as the format writes it.
    fn value_part(&self, out: &mut Line, node: usize, limit: Limit) {
        let (n, bytes) = (&self.nodes()[node], self.value(&self.nodes()[node]));
        let kind = n.kind();
        let url = link(bytes);
        let role = if url.is_some() { Role::Link } else { Role::Value(kind) };
        if kind == NodeKind::Data {
            return out.put(&format!("{} bytes", data_size(bytes)), role);
        }
        let (before, text, after) = part(bytes, limit);
        let text = match (self.style, kind) {
            (Style::Json, NodeKind::Null) => "null".into(),
            (_, NodeKind::Null) if bytes.is_empty() => "null".into(),
            (Style::Json, NodeKind::Number) if !is_json_number(&text) => text,
            (Style::Json | Style::Toml, NodeKind::Text) => quoted(&text),
            (Style::Yaml, NodeKind::Text) if !is_plain(&text) => quoted(&text),
            (Style::Env, NodeKind::Text) if text.contains([' ', '"', '\'', '#', '\n']) => quoted(&text),
            (Style::Xml | Style::Plist, _) => flat(&escaped(&text, n.attribute())),
            _ => flat(&text),
        };
        let from = out.text.len();
        if before {
            out.mark("…");
        }
        out.put(&text, role);
        if after {
            out.mark("…");
        }
        if let Some(url) = url {
            out.links.push((from..out.text.len(), url.to_owned()));
        }
    }

    /// A few of the values in a closed part, to tell items apart.
    fn hint(&self, out: &mut Line, node: usize, limit: Limit, between: &str) {
        let nodes = self.nodes();
        let keyed = nodes[node].kind() == NodeKind::Map;
        let limit = Limit { most: limit.most.min(HINT), ..limit };
        let mut left = nodes[node].count();
        let mut shown = 0;
        for i in self.children(node).take(IN_HINT * 2).filter(|&i| !nodes[i].holds()).take(IN_HINT) {
            if shown > 0 {
                out.mark(", ");
            }
            if keyed {
                let (_, key, more) = part(self.key(&nodes[i]), limit);
                let key = if more { key + "…" } else { key };
                out.put(&if self.style == Style::Json { quoted(&key) } else { flat(&key) }, Role::Key);
                out.mark(between);
            }
            self.value_part(out, i, limit);
            (shown, left) = (shown + 1, left - 1);
        }
        if left > 0 {
            out.mark(if shown > 0 { ", …" } else { "…" });
        }
    }

    /// A map or list in brackets: what it holds, or only how it starts when that has rows of its own.
    fn brackets(&self, out: &mut Line, node: usize, open: bool, limit: Limit, between: &str) {
        let n = &self.nodes()[node];
        let map = n.kind() == NodeKind::Map;
        out.mark(if map { "{" } else { "[" });
        if open {
            return;
        }
        let room = if map && n.count() > 0 { " " } else { "" };
        out.mark(room);
        self.hint(out, node, limit, between);
        out.mark(room);
        out.mark(if map { "}" } else { "]" });
    }

    fn json(&self, out: &mut Line, node: usize, open: bool, limit: Limit) {
        let n = &self.nodes()[node];
        if node != self.top && !n.in_list() {
            let (_, key, more) = part(self.key(n), limit);
            out.put(&quoted(&if more { key + "…" } else { key }), Role::Key);
            out.mark(": ");
        }
        if n.holds() {
            self.brackets(out, node, open, limit, ": ")
        } else {
            self.value_part(out, node, limit)
        }
        if !open {
            self.comma(out, node);
        }
    }

    fn yaml(&self, out: &mut Line, node: usize, open: bool, limit: Limit) {
        let n = &self.nodes()[node];
        let document = self.is_document(node);
        if document {
            out.mark("---");
        } else if n.in_list() {
            out.mark("-");
        } else if node != self.top {
            let (_, key, more) = part(self.key(n), limit);
            let key = if more { key + "…" } else { key };
            out.put(&if is_plain(&key) || key == "<<" || key.parse::<f64>().is_ok() { key } else { quoted(&key) }, Role::Key);
            out.mark(":");
        }
        let space = |out: &mut Line| {
            if !out.text.is_empty() {
                out.mark(" ");
            }
        };
        if let Some(mark) = self.tree.mark(self.text(), node) {
            space(out);
            out.put(&flat(&part(mark, limit).1), Role::Alias);
        }
        if n.holds() {
            if !open {
                space(out);
                self.brackets(out, node, false, limit, ": ");
            }
        } else {
            space(out);
            self.value_part(out, node, limit);
        }
    }

    fn toml(&self, out: &mut Line, node: usize, open: bool, limit: Limit) {
        let n = &self.nodes()[node];
        let tables = n.kind() == NodeKind::List && self.has_tables(node);
        if n.kind() == NodeKind::Map || tables {
            let twice = tables || n.in_list();
            let (from, to) = if twice { ("[[", "]]") } else { ("[", "]") };
            self.tag(out, from, &self.head(node), to);
            if !open && !tables && n.count() > 0 {
                out.mark("  ");
                self.hint(out, node, limit, " = ");
            }
            return;
        }
        if node != self.top && !n.in_list() {
            out.put(&toml_key(&self.name_of(node)), Role::Key);
            out.mark(" = ");
        }
        if n.holds() {
            self.brackets(out, node, open, limit, " = ")
        } else {
            self.value_part(out, node, limit)
        }
        if !open {
            self.comma(out, node);
        }
    }

    fn ini(&self, out: &mut Line, node: usize, open: bool, limit: Limit) {
        let n = &self.nodes()[node];
        let equals = if self.style == Style::Env { "=" } else { " = " };
        if n.holds() {
            self.tag(out, "[", &self.name_of(node), "]");
            if !open && n.count() > 0 {
                out.mark("  ");
                self.hint(out, node, limit, equals);
            }
            return;
        }
        if !n.in_list() {
            out.put(&flat(&self.name_of(node)), Role::Key);
            out.mark(equals);
        }
        self.value_part(out, node, limit);
    }

    fn xml(&self, out: &mut Line, node: usize, open: bool, limit: Limit) {
        let n = &self.nodes()[node];
        let name = self.name_of(node);
        if name == "#text" {
            return self.value_part(out, node, limit);
        }
        self.tag(out, "<", &name, "");
        if !n.holds() {
            if self.value(n).is_empty() {
                return out.mark("/>");
            }
            out.mark(">");
            self.value_part(out, node, limit);
            return self.tag(out, "</", &name, ">");
        }
        for (i, a) in self.children(node).take_while(|&i| self.nodes()[i].attribute()).enumerate() {
            if i == ATTRIBUTES && limit.most < usize::MAX {
                out.mark(" …");
                break;
            }
            out.mark(" ");
            out.put(&self.name_of(a), Role::Key);
            out.mark("=\"");
            self.value_part(out, a, limit);
            out.mark("\"");
        }
        if !self.folds(node) {
            out.mark("/>");
        } else if open {
            out.mark(">");
        } else {
            out.mark(">…");
            self.tag(out, "</", &name, ">");
        }
    }

    fn plist(&self, out: &mut Line, node: usize, open: bool, limit: Limit) {
        let n = &self.nodes()[node];
        let value = self.value(n);
        if node != self.top && !n.in_list() {
            self.tag(out, "<", "key", ">");
            out.put(&escaped(&flat(&self.name_of(node)), false), Role::Key);
            self.tag(out, "</", "key", "> ");
        }
        let tag = plist_tag(n.kind(), value);
        if n.kind() == NodeKind::Bool {
            out.mark("<");
            out.put(&String::from_utf8_lossy(value), Role::Value(NodeKind::Bool));
            return out.mark("/>");
        }
        if n.holds() && n.count() == 0 {
            return self.tag(out, "<", tag, "/>");
        }
        self.tag(out, "<", tag, ">");
        if n.holds() {
            if open {
                return;
            }
            out.mark("…");
        } else {
            self.value_part(out, node, limit);
        }
        self.tag(out, "</", tag, ">");
    }
}
