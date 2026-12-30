//! Values in XML, found by their names. Enough for what programs write about a file, and safe on what is damaged.

/// The value of the first element or attribute called `name`. The items of a list are joined with commas.
pub fn value(xml: &str, name: &str) -> Option<String> {
    let mut from = 0;
    while let Some(i) = xml.get(from..)?.find(name) {
        let (at, end) = (from + i, from + i + name.len());
        from = end;
        let rest = &xml[end..];
        let before = xml[..at].chars().next_back();
        if before == Some('<') && rest.starts_with(['>', ' ', '\n', '\r', '\t', '/']) {
            let head = rest.find('>')?;
            if rest[..head].ends_with('/') {
                continue;
            }
            let body = &rest[head + 1..];
            let body = &body[..body.find(&format!("</{name}"))?];
            let items: Vec<String> = if body.contains("<rdf:li") {
                body.split("<rdf:li").skip(1).filter_map(|p| Some(plain(&words(p.split_once('>')?.1)))).collect()
            } else {
                vec![plain(&words(body))]
            };
            let said = items.into_iter().filter(|i| !i.is_empty()).take(500).collect::<Vec<_>>().join(", ");
            if !said.is_empty() {
                return Some(said);
            }
        } else if before.is_some_and(char::is_whitespace)
            && let Some(q) = rest.trim_start().strip_prefix('=').map(str::trim_start)
            && let Some(mark) = q.chars().next().filter(|c| matches!(c, '"' | '\''))
        {
            let said = plain(q[1..].split(mark).next()?);
            if !said.is_empty() {
                return Some(said);
            }
        }
    }
    None
}

/// The text outside of tags.
fn words(xml: &str) -> String {
    let mut out = String::new();
    for (i, part) in xml.split('<').enumerate() {
        out += if i == 0 { part } else { part.split_once('>').map_or("", |p| p.1) };
    }
    out
}

/// Text with its entities as characters.
pub fn plain(text: &str) -> String {
    crate::book::markup::plain(text).trim().to_owned()
}
