//! Data as names and values, whatever file it was in, and that data as JSON, YAML, TOML, XML and property lists.

use std::collections::HashMap;
use std::fmt::Write;

use crate::core::{NodeKind, Tree};
use crate::data::syntax::{is_plain, toml_key};
use crate::data::{is_json_number, quote};
use crate::html::escape;

/// Names in YAML that stand for other parts can make a small file endless.
const MOST: usize = 5_000_000;

#[derive(Clone, PartialEq, Debug)]
pub enum Value {
    Map(Vec<(String, Value)>),
    List(Vec<Value>),
    Text(String),
    /// As it is written.
    Number(String),
    Bool(bool),
    Null,
    Date(String),
    /// Bytes in base64.
    Data(String),
}

pub fn read(text: &[u8], name: &str) -> Result<Value, String> {
    let tree = Tree::read(text, name)?;
    if let Some((_, why)) = &tree.error {
        return Err(format!("The file has a mistake: {why}"));
    }
    if tree.cut {
        return Err("The file has too many values to convert".into());
    }
    let xml = tree.format == "XML";
    let mut r = Read { tree: &tree, text, xml, anchors: HashMap::new(), left: MOST };
    let top = if tree.nodes.first().is_some_and(|n| n.count() == 1) { 1 } else { 0 };
    if tree.nodes.len() <= top {
        return Err("The file is empty".into());
    }
    let value = r.value(top)?;
    // The outermost tag of XML has a name too.
    let n = &tree.nodes[top];
    let name = String::from_utf8_lossy(tree.key(text, n)).into_owned();
    Ok(if xml && top == 1 && !name.is_empty() { Value::Map(vec![(name, value)]) } else { value })
}

struct Read<'a> {
    tree: &'a Tree,
    text: &'a [u8],
    xml: bool,
    anchors: HashMap<String, Value>,
    left: usize,
}

impl Read<'_> {
    fn value(&mut self, at: usize) -> Result<Value, String> {
        self.left = self.left.checked_sub(1).ok_or("The file has too many values to convert")?;
        let n = self.tree.nodes[at];
        let said = String::from_utf8_lossy(self.tree.value(self.text, &n)).into_owned();
        let value = match n.kind() {
            NodeKind::Map => {
                let mut out: Vec<(String, Value)> = Vec::with_capacity(n.count());
                let mut places: HashMap<String, usize> = HashMap::new();
                let mut lists: Vec<bool> = Vec::new();
                let mut from = Vec::new();
                let mut i = at + 1;
                while i < n.end as usize {
                    let c = self.tree.nodes[i];
                    let key = String::from_utf8_lossy(self.tree.key(self.text, &c)).into_owned();
                    let key = if c.attribute() { format!("@{key}") } else { key };
                    let value = self.value(i)?;
                    i = c.end as usize;
                    if key == "<<" {
                        match value {
                            Value::List(all) => from.extend(all),
                            v => from.push(v),
                        }
                        continue;
                    }
                    match places.get(&key) {
                        // XML says the same name again for each item of a list.
                        Some(&p) if self.xml => {
                            if !lists[p] {
                                let first = std::mem::replace(&mut out[p].1, Value::Null);
                                out[p].1 = Value::List(vec![first]);
                                lists[p] = true;
                            }
                            if let Value::List(l) = &mut out[p].1 {
                                l.push(value);
                            }
                        }
                        Some(&p) => out[p].1 = value,
                        None => {
                            places.insert(key.clone(), out.len());
                            lists.push(false);
                            out.push((key, value));
                        }
                    }
                }
                // What `<<` brings in gives way to what is there.
                for (key, value) in from.into_iter().flat_map(|v| if let Value::Map(m) = v { m } else { Vec::new() }) {
                    if !places.contains_key(&key) {
                        places.insert(key.clone(), out.len());
                        out.push((key, value));
                    }
                }
                Value::Map(out)
            }
            NodeKind::List => {
                let mut out = Vec::with_capacity(n.count());
                let mut i = at + 1;
                while i < n.end as usize {
                    out.push(self.value(i)?);
                    i = self.tree.nodes[i].end as usize;
                }
                Value::List(out)
            }
            // TOML and YAML may group the digits.
            NodeKind::Number => Value::Number(if said.starts_with("0x") { said } else { said.replace('_', "") }),
            NodeKind::Bool => Value::Bool(matches!(&*said.to_ascii_lowercase(), "true" | "yes" | "on")),
            NodeKind::Null => Value::Null,
            NodeKind::Date => Value::Date(said),
            NodeKind::Data => Value::Data(said.split_whitespace().collect()),
            NodeKind::Text => Value::Text(said),
            NodeKind::Alias => {
                let v = self.anchors.get(said.trim_start_matches('*')).cloned().unwrap_or(Value::Null);
                self.left = self.left.checked_sub(v.size()).ok_or("The file has too many values to convert")?;
                v
            }
        };
        if let Some(mark) = self.tree.mark(self.text, at) {
            let mark = String::from_utf8_lossy(mark).into_owned();
            for name in mark.split_whitespace().filter_map(|w| w.strip_prefix('&')) {
                self.anchors.insert(name.to_owned(), value.clone());
            }
        }
        Ok(value)
    }
}

/// A number that JSON can hold, from the ways that other formats write one.
fn json_number(v: &str) -> Option<String> {
    let plain = v.replace('_', "");
    if is_json_number(&plain) {
        return Some(plain);
    }
    let (sign, digits) = plain.strip_prefix('-').map_or(("", plain.trim_start_matches('+')), |d| ("-", d));
    let whole = [("0x", 16), ("0X", 16), ("0o", 8), ("0b", 2)].into_iter().find_map(|(p, r)| i128::from_str_radix(digits.strip_prefix(p)?, r).ok());
    if let Some(n) = whole {
        return Some(format!("{sign}{n}"));
    }
    let n: f64 = digits.parse().ok().filter(|n: &f64| n.is_finite())?;
    let out = format!("{sign}{n}");
    is_json_number(&out).then_some(out)
}

impl Value {
    pub fn size(&self) -> usize {
        match self {
            Value::Map(m) => 1 + m.iter().map(|(_, v)| v.size()).sum::<usize>(),
            Value::List(l) => 1 + l.iter().map(Value::size).sum::<usize>(),
            _ => 1,
        }
    }

    fn holds(&self) -> bool {
        match self {
            Value::Map(m) => !m.is_empty(),
            Value::List(l) => !l.is_empty(),
            _ => false,
        }
    }

    /// A value that holds no others, as text.
    fn plain(&self) -> String {
        match self {
            Value::Text(t) | Value::Number(t) | Value::Date(t) | Value::Data(t) => t.clone(),
            Value::Bool(b) => b.to_string(),
            _ => String::new(),
        }
    }

    pub fn json(&self) -> String {
        let mut out = String::new();
        self.put_json(0, false, &mut out);
        out + "\n"
    }

    /// On one line.
    pub fn json_line(&self) -> String {
        let mut out = String::new();
        self.put_json(0, true, &mut out);
        out
    }

    fn put_json(&self, deep: usize, flat: bool, out: &mut String) {
        let line = |out: &mut String, deep: usize| {
            if !flat {
                out.push('\n');
                out.extend(std::iter::repeat_n("  ", deep));
            }
        };
        match self {
            Value::Map(m) => {
                out.push('{');
                for (i, (key, v)) in m.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    line(out, deep + 1);
                    quote(key, out);
                    out.push_str(if flat { ":" } else { ": " });
                    v.put_json(deep + 1, flat, out);
                }
                if !m.is_empty() {
                    line(out, deep);
                }
                out.push('}');
            }
            Value::List(l) => {
                out.push('[');
                for (i, v) in l.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    line(out, deep + 1);
                    v.put_json(deep + 1, flat, out);
                }
                if !l.is_empty() {
                    line(out, deep);
                }
                out.push(']');
            }
            Value::Number(n) => match json_number(n) {
                Some(n) => out.push_str(&n),
                None => quote(n, out),
            },
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Null => out.push_str("null"),
            v => quote(&v.plain(), out),
        }
    }

    pub fn yaml(&self) -> String {
        let mut out = String::new();
        self.put_yaml(0, &mut out);
        out
    }

    fn put_yaml(&self, deep: usize, out: &mut String) {
        let pad = "  ".repeat(deep);
        match self {
            Value::Map(m) if !m.is_empty() => {
                for (i, (key, v)) in m.iter().enumerate() {
                    // The first follows the dash of a list.
                    if i > 0 || !out.ends_with("- ") {
                        out.push_str(&pad);
                    }
                    out.push_str(&yaml_word(key));
                    out.push(':');
                    v.put_yaml_under(deep, out);
                }
            }
            Value::List(l) if !l.is_empty() => {
                for (i, v) in l.iter().enumerate() {
                    if i > 0 || !out.ends_with("- ") {
                        out.push_str(&pad);
                    }
                    out.push_str("- ");
                    if v.holds() { v.put_yaml(deep + 1, out) } else { v.put_yaml_leaf(deep, out) }
                }
            }
            v => v.put_yaml_leaf(deep, out),
        }
    }

    fn put_yaml_under(&self, deep: usize, out: &mut String) {
        if self.holds() {
            out.push('\n');
            return self.put_yaml(deep + 1, out);
        }
        out.push(' ');
        self.put_yaml_leaf(deep, out);
    }

    fn put_yaml_leaf(&self, deep: usize, out: &mut String) {
        match self {
            Value::Map(_) => out.push_str("{}"),
            Value::List(_) => out.push_str("[]"),
            Value::Null => out.push_str("null"),
            Value::Data(d) => _ = write!(out, "!!binary {d}"),
            Value::Text(t) if t.trim_end_matches('\n').contains('\n') && reads_back_as_block(t) => {
                out.push_str(match t.bytes().rev().take_while(|b| *b == b'\n').count() {
                    0 => "|-",
                    1 => "|",
                    _ => "|+",
                });
                for line in t.strip_suffix('\n').unwrap_or(t).split('\n') {
                    out.push('\n');
                    if !line.is_empty() {
                        out.push_str(&"  ".repeat(deep + 1));
                        out.push_str(line);
                    }
                }
            }
            Value::Text(t) => out.push_str(&yaml_word(t)),
            v => out.push_str(&v.plain()),
        }
        out.push('\n');
    }

    /// TOML has tables at its top, and no word for nothing.
    pub fn toml(&self) -> String {
        let mut out = String::new();
        match self {
            Value::Map(m) => put_toml(m, "", &mut out),
            v => put_toml(&[("items".into(), v.clone())], "", &mut out),
        }
        out
    }

    fn toml_value(&self) -> String {
        match self {
            Value::Map(m) => {
                let all: Vec<_> = m.iter().filter(|(_, v)| *v != Value::Null).map(|(k, v)| format!("{} = {}", toml_key(k), v.toml_value())).collect();
                if all.is_empty() { "{}".into() } else { format!("{{ {} }}", all.join(", ")) }
            }
            Value::List(l) => format!("[{}]", l.iter().filter(|v| **v != Value::Null).map(Value::toml_value).collect::<Vec<_>>().join(", ")),
            Value::Number(n) => json_number(n).unwrap_or_else(|| {
                let mut out = String::new();
                quote(n, &mut out);
                out
            }),
            Value::Bool(b) => b.to_string(),
            Value::Date(d) if is_toml_date(d) => d.clone(),
            v => {
                let mut out = String::new();
                quote(&v.plain(), &mut out);
                out
            }
        }
    }

    /// The text between the tags of an XML element, which is a list when tags come between.
    fn words(&self) -> Option<String> {
        match self {
            Value::List(l) if !l.iter().any(Value::holds) => Some(l.iter().map(Value::plain).collect::<Vec<_>>().join(" ")),
            v => (!v.holds()).then(|| v.plain()),
        }
    }

    pub fn xml(&self) -> String {
        let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        match self {
            Value::Map(m) if m.len() == 1 && !matches!(m[0].1, Value::List(_)) && !m[0].0.starts_with(['@', '#']) => {
                m[0].1.put_xml(&m[0].0, 0, &mut out)
            }
            Value::List(_) => Value::Map(vec![("item".into(), self.clone())]).put_xml("items", 0, &mut out),
            v => v.put_xml("root", 0, &mut out),
        }
        out
    }

    fn put_xml(&self, name: &str, deep: usize, out: &mut String) {
        let pad = "  ".repeat(deep);
        let tag = xml_name(name);
        match self {
            Value::List(l) => l.iter().for_each(|v| match v {
                // A list in a list needs a tag of its own.
                Value::List(_) => Value::Map(vec![("item".into(), v.clone())]).put_xml(name, deep, out),
                v => v.put_xml(name, deep, out),
            }),
            Value::Map(m) => {
                let _ = write!(out, "{pad}<{tag}");
                for (k, v) in m.iter().filter(|(k, v)| k.starts_with('@') && !v.holds()) {
                    let _ = write!(out, " {}=\"{}\"", xml_name(&k[1..]), xml_text(&v.plain()).replace('\n', "&#10;"));
                }
                let inside: Vec<_> = m.iter().filter(|(k, v)| !k.starts_with('@') || v.holds()).collect();
                match &inside[..] {
                    [] => out.push_str("/>\n"),
                    [(k, v)] if k == "#text" && v.words().is_some() => _ = writeln!(out, ">{}</{tag}>", xml_text(&v.words().unwrap_or_default())),
                    all => {
                        out.push_str(">\n");
                        for (k, v) in all {
                            if let Some(t) = v.words().filter(|_| k == "#text") {
                                let _ = writeln!(out, "{pad}  {}", xml_text(&t));
                            } else {
                                v.put_xml(k, deep + 1, out);
                            }
                        }
                        let _ = writeln!(out, "{pad}</{tag}>");
                    }
                }
            }
            Value::Null => _ = writeln!(out, "{pad}<{tag}/>"),
            v => _ = writeln!(out, "{pad}<{tag}>{}</{tag}>", xml_text(&v.plain())),
        }
    }

    pub fn plist(&self) -> String {
        let mut out = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
             \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n",
        );
        self.put_plist(0, &mut out);
        out + "</plist>\n"
    }

    fn put_plist(&self, deep: usize, out: &mut String) {
        let pad = "\t".repeat(deep);
        let mut one = |tag: &str, text: &str| _ = writeln!(out, "{pad}<{tag}>{text}</{tag}>");
        match self {
            Value::Map(m) => {
                let _ = writeln!(out, "{pad}<dict>");
                for (k, v) in m.iter().filter(|(_, v)| *v != Value::Null) {
                    let _ = writeln!(out, "{pad}\t<key>{}</key>", xml_text(k));
                    v.put_plist(deep + 1, out);
                }
                let _ = writeln!(out, "{pad}</dict>");
            }
            Value::List(l) => {
                let _ = writeln!(out, "{pad}<array>");
                l.iter().filter(|v| **v != Value::Null).for_each(|v| v.put_plist(deep + 1, out));
                let _ = writeln!(out, "{pad}</array>");
            }
            Value::Number(n) => match json_number(n) {
                Some(n) if n.parse::<i64>().is_ok() || n.parse::<u64>().is_ok() => one("integer", &n),
                Some(n) => one("real", &n),
                None => one("string", &xml_text(n)),
            },
            Value::Bool(b) => _ = writeln!(out, "{pad}<{b}/>"),
            Value::Date(d) if d.len() == 20 && d.ends_with('Z') && d.as_bytes()[10] == b'T' => one("date", d),
            Value::Data(d) => one("data", d),
            v => one("string", &xml_text(&v.plain())),
        }
    }
}

/// XML has no place for most control characters, however they are written.
pub fn xml_text(text: &str) -> String {
    escape(&text.replace(|c: char| (c < ' ' && !matches!(c, '\n' | '\t' | '\r')) || matches!(c, '\u{fffe}' | '\u{ffff}'), ""))
}

fn xml_name(name: &str) -> String {
    let mut out: String = name.chars().map(|c| if c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ':') { c } else { '_' }).collect();
    if !out.starts_with(|c: char| c.is_alphabetic() || c == '_') {
        out.insert(0, '_');
    }
    out
}

fn yaml_word(t: &str) -> String {
    // A date without quotes would no longer be text.
    let like_date = t.len() >= 8 && t.as_bytes()[4] == b'-' && t.bytes().take(4).all(|b| b.is_ascii_digit());
    if is_plain(t) && !like_date && !t.starts_with("0x") && !t.starts_with("0o") {
        return t.to_owned();
    }
    let mut out = String::new();
    quote(t, &mut out);
    out
}

fn reads_back_as_block(t: &str) -> bool {
    !t.starts_with([' ', '\n', '\t']) && !t.chars().any(|c| c.is_control() && c != '\n') && !t.contains(" \n")
}

fn is_toml_date(d: &str) -> bool {
    let b = d.as_bytes();
    let digits = |r: std::ops::Range<usize>| b.get(r).is_some_and(|s| s.iter().all(u8::is_ascii_digit));
    let day = digits(0..4) && b.get(4) == Some(&b'-') && digits(5..7) && b.get(7) == Some(&b'-') && digits(8..10);
    day && (b.len() == 10 || (matches!(b[10], b'T' | b' ') && b.len() >= 19 && b[13] == b':' && b[16] == b':'))
}

fn put_toml(m: &[(String, Value)], path: &str, out: &mut String) {
    let tables = |v: &Value| matches!(v, Value::List(l) if !l.is_empty() && l.iter().all(|v| matches!(v, Value::Map(_))));
    let (inside, own): (Vec<_>, Vec<_>) = m.iter().filter(|(_, v)| *v != Value::Null).partition(|(_, v)| matches!(v, Value::Map(_)) || tables(v));
    for (k, v) in own {
        let _ = writeln!(out, "{} = {}", toml_key(k), v.toml_value());
    }
    for (k, v) in inside {
        let path = if path.is_empty() { toml_key(k) } else { format!("{path}.{}", toml_key(k)) };
        let mut table = |head: String, m: &[(String, Value)]| {
            if !out.is_empty() {
                out.push('\n');
            }
            let _ = writeln!(out, "{head}");
            put_toml(m, &path, out);
        };
        match v {
            Value::Map(m) => table(format!("[{path}]"), m),
            Value::List(l) => l.iter().for_each(|v| {
                if let Value::Map(m) = v {
                    table(format!("[[{path}]]"), m);
                }
            }),
            _ => {}
        }
    }
}

/// Java properties files can be read as Latin-1. Keep non-ASCII characters as UTF-16 escapes.
fn property(out: &mut String, text: &str, key: bool) {
    for (i, c) in text.char_indices() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\\' => out.push_str("\\\\"),
            ' ' if key || i == 0 => out.push_str("\\ "),
            '=' | ':' | '#' | '!' if key => {
                out.push('\\');
                out.push(c);
            }
            c if !c.is_ascii() || c.is_control() => {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    write!(out, "\\u{unit:04x}").unwrap();
                }
            }
            c => out.push(c),
        }
    }
}

impl Value {
    pub fn fits_config(&self, id: &str) -> bool {
        let Self::Map(fields) = self else { return false };
        let ini_name =
            |k: &str| !k.is_empty() && k.trim() == k && !k.contains(['[', ']', '=', ':', '\n', '\r', '\0']) && !k.starts_with([';', '#', '<', '{']);
        let field = |(k, v): &(String, Value)| {
            if k.is_empty() || matches!(v, Self::List(_) | Self::Map(_) | Self::Null) {
                return false;
            }
            match id {
                "ini" => ini_name(k) && !matches!(v,Self::Text(t) if t.contains(['\n','\r','\0','"'])),
                "env" => {
                    !k.starts_with(|c: char| c.is_ascii_digit())
                        && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                        && !matches!(v,Self::Text(t) if t.contains('\0') || (t.contains('\'') && t.contains(['$', '`'])))
                }
                "properties" => true,
                _ => false,
            }
        };
        !fields.is_empty()
            && fields.iter().all(|pair| match pair {
                (k, Self::Map(section)) => id == "ini" && ini_name(k) && section.iter().all(field),
                _ => field(pair),
            })
    }

    pub fn config(&self, id: &str) -> Result<String, String> {
        let Self::Map(fields) = self else { return Err("Expected a map of settings".into()) };
        if !self.fits_config(id) {
            return Err(format!("These settings cannot be written as {id}"));
        }
        let mut out = String::new();
        // Write global keys before the first section, even when they came last in the source.
        let write_fields = |out: &mut String, fields: &[(String, Value)]| {
            for (k, v) in fields {
                if matches!(v, Self::Map(_)) {
                    continue;
                }
                let text = v.plain();
                match id {
                    "properties" => {
                        property(out, k, true);
                        out.push('=');
                        // An escape keeps strings like "007" and "yes" from being read as numbers or booleans.
                        if matches!(v, Self::Text(_))
                            && let Some(&first) = text.as_bytes().first()
                            && (first.is_ascii_digit()
                                || matches!(first, b'+' | b'-' | b'.')
                                || ["yes", "no", "true", "false", "on", "off"].iter().any(|word| text.eq_ignore_ascii_case(word)))
                        {
                            write!(out, "\\u{first:04x}").unwrap();
                            property(out, &text[1..], false);
                        } else {
                            property(out, &text, false);
                        }
                    }
                    "env" => {
                        write!(out, "{k}=").unwrap();
                        if matches!(v, Self::Bool(_)) || matches!(v, Self::Number(_) if is_json_number(&text)) {
                            out.push_str(&text);
                        } else if text.contains(['$', '`']) {
                            write!(out, "'{text}'").unwrap();
                        } else {
                            quote(&text, out);
                        }
                    }
                    _ => {
                        write!(out, "{k} = ").unwrap();
                        if matches!(v, Self::Text(_)) {
                            write!(out, "\"{text}\"").unwrap();
                        } else {
                            out.push_str(&text);
                        }
                    }
                }
                out.push('\n');
            }
        };
        write_fields(&mut out, fields);
        for (k, v) in fields {
            if let Self::Map(section) = v {
                if !out.is_empty() {
                    out.push('\n');
                }
                writeln!(out, "[{k}]").unwrap();
                write_fields(&mut out, section);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(name: &str) -> Value {
        read(&std::fs::read(format!("{}/samples/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap(), name).unwrap()
    }

    #[test]
    fn every_format_reads_back_the_same() {
        let odd = r##"{"a":{"list":[1,-2.5,true,"x: y","007","2024-01-02","yes","","multi\nline\n","# no","é\"q\\","-","tab\t"],"deep":[{"n":1,"m":{"k":[1,2]}},{"n":2}],"empty":{},"none":[]},"b c":"d"}"##;
        for v in [sample("object.json"), sample("deploy.yaml"), sample("settings.toml"), read(odd.as_bytes(), "a.json").unwrap()] {
            let whole = v.json();
            assert_eq!(read(whole.as_bytes(), "a.json").unwrap().json(), whole);
            assert_eq!(read(v.json_line().as_bytes(), "a.json").unwrap().json(), whole);
            let yaml = v.yaml();
            assert_eq!(read(yaml.as_bytes(), "a.yaml").unwrap_or_else(|e| panic!("{e}\n{yaml}")).json(), whole, "{yaml}");
        }
        // Spaces at the end of a text don't come back from an XML file.
        let v = read(odd.replace("line\\n", "line").replace("tab\\t", "tab").as_bytes(), "a.json").unwrap();
        let toml = v.toml();
        let back = read(toml.as_bytes(), "a.toml").unwrap_or_else(|e| panic!("{e}\n{toml}"));
        let Value::Map(m) = &back else { panic!() };
        assert!(m.iter().any(|(k, v)| k == "b c" && *v == Value::Text("d".into())), "{toml}");
        let plist = v.plist();
        assert_eq!(read(plist.as_bytes(), "a.plist").unwrap_or_else(|e| panic!("{e}\n{plist}")).json(), v.json(), "{plist}");
    }

    #[test]
    fn xml_goes_there_and_back() {
        let feed = sample("feed.xml");
        let xml = feed.xml();
        // Pieces of text between tags become one.
        assert!(xml.contains("Some text") && xml.contains("<entry id=\"1\">"), "{xml}");
        assert_eq!(read(xml.as_bytes(), "a.xml").unwrap().xml(), xml);
        let v = read(br#"[{"a b":1,"@id":"x\"y"},[1,2],null]"#, "a.json").unwrap();
        let xml = v.xml();
        assert!(xml.contains("<item id=\"x&quot;y\">\n    <a_b>1</a_b>"), "{xml}");
        read(xml.as_bytes(), "a.xml").unwrap();
    }

    #[test]
    fn names_in_yaml_stand_for_their_parts() {
        let v = read(b"base: &b\n  a: 1\n  c: 2\nuse:\n  <<: *b\n  c: 3\nsame: *b\n", "a.yaml").unwrap();
        assert_eq!(v.json_line(), r#"{"base":{"a":1,"c":2},"use":{"c":3,"a":1},"same":{"a":1,"c":2}}"#);
        let mut bomb = String::from("a0: &a0 [x,x,x,x,x,x,x,x,x,x]\n");
        for i in 1..12 {
            let _ = writeln!(bomb, "a{i}: &a{i} [{}]", vec![format!("*a{}", i - 1); 10].join(","));
        }
        assert!(read(bomb.as_bytes(), "a.yaml").is_err());
    }
}
