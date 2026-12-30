//! Jupyter notebooks as a page: text, code with colours, and what the code gave.
//!
//! A notebook is JSON, which the core reads. Nothing in it runs: outputs that are programs, such as some charts, say so.

use std::collections::HashMap;
use std::fmt::Write;
use std::fs;
use std::path::{Component, Path};

use crate::core::{NodeKind, Tree};
use crate::html::{alone, code, colours, escape, has_html, markdown, terminal};
use crate::office::{HOME, Read, page, shown};
use crate::viewer::{Make, Source, extension};
use crate::web::Part;

const CSS: &str = include_str!("notebook.css");
/// For HTML of its own in an output, which `CSS` doesn't reach. As Jupyter dresses it, but with room.
const RAW: &str = ":host{font:13px/1.5 -apple-system,sans-serif}table{border-collapse:collapse;font-size:12.5px}th,td{padding:4px 10px;text-align:right}\
th{font-weight:600}thead th{border-bottom:1px solid #8886}tbody tr:nth-child(even){background:#8881}img{max-width:100%}\
::highlight(found){background:#ffe066;color:#000}::highlight(now){background:#ff9f2e;color:#000}";
const LARGEST: usize = 256 << 20;
/// Of text that one output writes.
const MOST_TEXT: usize = 200_000;
/// A picture beside the notebook that is larger stays out.
const MOST_PICTURE: u64 = 64 << 20;

/// A place in a JSON file.
#[derive(Clone, Copy)]
struct Json<'a> {
    tree: &'a Tree,
    text: &'a [u8],
    at: usize,
}

impl<'a> Json<'a> {
    fn items(self) -> impl Iterator<Item = Json<'a>> {
        let nodes = &self.tree.nodes;
        let end = nodes[self.at].end as usize;
        let mut next = if nodes[self.at].holds() { self.at + 1 } else { end };
        std::iter::from_fn(move || {
            let at = next;
            let n = nodes.get(at).filter(|_| at < end)?;
            next = (n.end as usize).max(at + 1);
            Some(Json { at, ..self })
        })
    }

    fn key(self) -> &'a [u8] {
        self.tree.key(self.text, &self.tree.nodes[self.at])
    }

    fn get(self, key: &str) -> Option<Json<'a>> {
        if self.kind() != NodeKind::Map {
            return None;
        }
        self.items().find(|j| j.key() == key.as_bytes())
    }

    fn kind(self) -> NodeKind {
        self.tree.nodes[self.at].kind()
    }

    /// A text, or a list of texts, which notebooks use for long ones.
    fn text(self) -> String {
        match self.kind() {
            NodeKind::List => self.items().map(Json::text).collect(),
            NodeKind::Map => String::new(),
            _ => String::from_utf8_lossy(self.tree.value(self.text, &self.tree.nodes[self.at])).into_owned(),
        }
    }

    fn string(self, key: &str) -> String {
        self.get(key).map(Json::text).unwrap_or_default()
    }

    /// As it would be in a file, for outputs that are data.
    fn print(self, deep: usize, out: &mut String) {
        if out.len() > MOST_TEXT {
            return;
        }
        let gap = "  ".repeat(deep + 1);
        match self.kind() {
            kind @ (NodeKind::Map | NodeKind::List) => {
                let map = kind == NodeKind::Map;
                out.push(if map { '{' } else { '[' });
                for (i, j) in self.items().enumerate() {
                    out.push_str(if i > 0 { ",\n" } else { "\n" });
                    out.push_str(&gap);
                    if map {
                        let _ = write!(out, "{:?}: ", String::from_utf8_lossy(j.key()));
                    }
                    j.print(deep + 1, out);
                }
                if self.items().next().is_some() {
                    out.push('\n');
                    out.push_str(&gap[2..]);
                }
                out.push(if map { '}' } else { ']' });
            }
            NodeKind::Text => _ = write!(out, "{:?}", self.text()),
            _ => out.push_str(&self.text()),
        }
    }
}

/// Pictures that the page can load, and where they came from.
struct Pictures<'a> {
    parts: Vec<Part>,
    folder: Option<&'a Path>,
    had: HashMap<String, Option<String>>,
}

impl Pictures<'_> {
    fn add(&mut self, mime: &str, bytes: Vec<u8>) -> String {
        let name = format!("p{}", self.parts.len());
        self.parts.push(Part { url: format!("{HOME}{name}"), mime: mime.into(), bytes });
        name
    }

    /// Where the page finds a picture that a cell names: in the address itself, or beside the notebook.
    fn find(&mut self, url: &str) -> Option<String> {
        if url.starts_with("data:image/") {
            return Some(url.to_owned());
        }
        if let Some(had) = self.had.get(url) {
            return had.clone();
        }
        let found = self.beside(url);
        self.had.insert(url.to_owned(), found.clone());
        found
    }

    fn beside(&mut self, url: &str) -> Option<String> {
        if url.contains("://") || url.starts_with("attachment:") {
            return None;
        }
        let path = crate::links::decoded(url.split(['?', '#']).next()?);
        let path = Path::new(&path);
        if !path.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir)) {
            return None;
        }
        let mime = mime(&extension(&path.to_string_lossy()))?;
        let whole = self.folder?.join(path);
        // A link could lead anywhere.
        if !whole.canonicalize().ok()?.starts_with(self.folder?.canonicalize().ok()?) || fs::metadata(&whole).ok()?.len() > MOST_PICTURE {
            return None;
        }
        let bytes = fs::read(whole).ok()?;
        Some(self.add(mime, bytes))
    }
}

fn mime(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        _ => return None,
    })
}

/// Base64, as JSON has pictures. Line breaks in it mean nothing.
pub fn base64(text: &str) -> Option<Vec<u8>> {
    let (mut out, mut bits, mut have) = (Vec::with_capacity(text.len() / 4 * 3), 0u32, 0);
    for b in text.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            b if b.is_ascii_whitespace() => continue,
            _ => return None,
        };
        bits = bits << 6 | u32::from(v);
        have += 6;
        if have >= 8 {
            have -= 8;
            out.push((bits >> have) as u8);
        }
    }
    (!out.is_empty()).then_some(out)
}

fn cut(text: &str) -> (&str, bool) {
    if text.len() <= MOST_TEXT {
        return (text, false);
    }
    let mut end = MOST_TEXT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (&text[..end], true)
}

fn printed(text: &str, class: &str) -> String {
    let (text, less) = cut(text);
    let more = if less { "<p class=quiet>The rest of this output is not shown.</p>" } else { "" };
    format!("<pre class='{class}'>{}</pre>{more}", terminal(text.trim_end_matches('\n')))
}

/// The best of the forms that an output comes in.
fn output(data: Json, pictures: &mut Pictures) -> String {
    // Notebooks before version 4 have short names.
    let get = |long: &str, short: &str| data.get(long).or_else(|| data.get(short)).map(Json::text).filter(|t| !t.trim().is_empty());
    let html = get("text/html", "html");
    let program = html.as_ref().is_some_and(|h| {
        let low = h.to_ascii_lowercase();
        low.contains("<script") && !["<table", "<img", "<svg"].iter().any(|t| low.contains(t))
    });
    if let Some(h) = html.as_ref().filter(|_| !program) {
        return alone(cut(h).0, RAW);
    }
    if let Some(svg) = get("image/svg+xml", "svg") {
        return format!("<img src={}>", pictures.add("image/svg+xml", svg.into_bytes()));
    }
    for (long, short) in [("image/png", "png"), ("image/jpeg", "jpeg"), ("image/gif", "gif"), ("image/webp", "webp")] {
        if let Some(bytes) = get(long, short).and_then(|t| base64(&t)) {
            return format!("<img src={}>", pictures.add(long, bytes));
        }
    }
    if let Some(t) = get("text/markdown", "markdown") {
        return format!("<div class=md>{}</div>", formatted(&t, pictures));
    }
    if let Some(t) = get("text/latex", "latex") {
        let bare = t.trim().trim_matches('$').trim_start_matches("\\displaystyle");
        return crate::math::mathml(bare, true);
    }
    if program {
        return "<p class=quiet>This output is a script, which AB+ does not run.</p>".into();
    }
    if let Some(j) = data.get("application/json") {
        let mut out = String::new();
        j.print(0, &mut out);
        return format!("<pre>{}</pre>", code(cut(&out).0, "json"));
    }
    get("text/plain", "text").map_or(String::new(), |t| printed(&t, ""))
}

fn formatted(text: &str, pictures: &mut Pictures) -> String {
    let out = markdown(text, &mut |url| pictures.find(url));
    // HTML that isn't closed would take in the cells after it.
    if has_html(text) {
        alone(&format!("<div class=md>{out}</div>"), &format!("{CSS}{}:host{{background:none!important;color:inherit!important}}", colours()))
    } else {
        out
    }
}

/// A notebook's page and what the toolbar says of it.
pub fn build(text: &[u8], folder: Option<&Path>) -> Result<Read, String> {
    let tree = Tree::read(text, "a.json")?;
    let whole = Json { tree: &tree, text, at: 0 };
    let root = if whole.kind() == NodeKind::List { whole.items().next().unwrap_or(whole) } else { whole };
    if let Some((_, why)) = &tree.error {
        return Err(format!("This notebook is damaged: {why}. Use the Code or Plain text viewer"));
    }
    let sheets = root.get("worksheets");
    let cells: Vec<Json> = match (root.get("cells"), sheets) {
        (Some(c), _) => c.items().collect(),
        (None, Some(s)) => s.items().filter_map(|w| w.get("cells")).flat_map(Json::items).collect(),
        _ => return Err("This is not a notebook: it has no cells. Use another viewer".into()),
    };
    let meta = root.get("metadata");
    let inside = |group: &str, key: &str| meta.and_then(|m| m.get(group)).map(|g| g.string(key)).filter(|s| !s.is_empty());
    let lang = inside("language_info", "name").or_else(|| inside("kernelspec", "language")).unwrap_or("python".into()).to_lowercase();
    let mut pictures = Pictures { parts: Vec::new(), folder, had: HashMap::new() };
    let mut html = format!(
        "<!DOCTYPE html><html><head><meta charset=utf-8><meta http-equiv=Content-Security-Policy content=\"default-src 'none'; img-src abplus-part: data:; \
         style-src 'unsafe-inline'; form-action 'none'; base-uri 'none'\"><style>{CSS}{}</style></head><body><main>",
        colours()
    );
    for cell in &cells {
        let source = cell.get("source").or_else(|| cell.get("input")).map(|s| s.text()).unwrap_or_default();
        // Pictures that were pasted into the cell.
        for file in cell.get("attachments").into_iter().flat_map(Json::items) {
            let Some(data) = file.items().find(|d| d.key().starts_with(b"image/")) else { continue };
            let Some(bytes) = base64(&data.text()) else { continue };
            let name = pictures.add(&String::from_utf8_lossy(data.key()), bytes);
            pictures.had.insert(format!("attachment:{}", String::from_utf8_lossy(file.key())), Some(name));
        }
        html += "<section class=cell>";
        match &*cell.string("cell_type") {
            "markdown" => _ = write!(html, "<div class=md>{}</div>", formatted(&source, &mut pictures)),
            "heading" => _ = write!(html, "<div class=md><h2>{}</h2></div>", escape(&source)),
            "code" => {
                let number = cell.string("execution_count") + &cell.string("prompt_number");
                let number = if number.is_empty() || number == "null" { " ".into() } else { number };
                let lang = if source.starts_with("%%html") {
                    "html"
                } else if source.starts_with("%%bash") || source.starts_with("%%sh") {
                    "bash"
                } else {
                    &lang
                };
                let _ = write!(html, "<div class=n>[{}]</div><pre class=code>{}</pre>", escape(&number), code(source.trim_end(), lang));
                for out in cell.get("outputs").into_iter().flat_map(Json::items) {
                    let shown = match &*out.string("output_type") {
                        "stream" => {
                            printed(&out.string("text"), if out.string("name") == "stderr" || out.string("stream") == "stderr" { "err" } else { "" })
                        }
                        "error" | "pyerr" => {
                            let lines: Vec<String> = out.get("traceback").into_iter().flat_map(Json::items).map(Json::text).collect();
                            let lines =
                                if lines.is_empty() { format!("{}: {}", out.string("ename"), out.string("evalue")) } else { lines.join("\n") };
                            printed(&lines, "bad")
                        }
                        _ => output(out.get("data").unwrap_or(out), &mut pictures),
                    };
                    if !shown.is_empty() {
                        let _ = write!(html, "<div class='out tall'>{shown}</div>");
                    }
                }
            }
            _ => _ = write!(html, "<div><pre class=code>{}</pre></div>", escape(&source)),
        }
        html += "</section>";
    }
    html += "</main></body></html>";
    let about = {
        let mut letters = lang.chars();
        let name: String = letters.next().into_iter().flat_map(char::to_uppercase).chain(letters).collect();
        format!("{name}  ·  {}", crate::view::count(cells.len(), "cell"))
    };
    let mut parts = vec![page(html)];
    parts.append(&mut pictures.parts);
    Ok(Read { parts, slides: Vec::new(), note: String::new(), about })
}

/// What the address of a picture in `export`'s Markdown starts with, before its number.
pub const PICTURE: &str = "abplus-picture-";

pub struct Export {
    pub text: String,
    /// The ending and the bytes of each picture in the outputs.
    pub pictures: Vec<(&'static str, Vec<u8>)>,
    /// What a script in the notebook's language ends in.
    pub ending: &'static str,
}

/// What each cell says: its own text, and that of its outputs.
pub fn cells(text: &[u8]) -> Result<Vec<String>, String> {
    let tree = Tree::read(text, "a.json")?;
    let whole = Json { tree: &tree, text, at: 0 };
    let whole = if whole.kind() == NodeKind::List { whole.items().next().unwrap_or(whole) } else { whole };
    if tree.error.is_some() {
        return Err("This notebook is damaged".into());
    }
    let sheets = whole.get("worksheets").into_iter().flat_map(Json::items).filter_map(|w| w.get("cells"));
    let said = |cell: Json| {
        let mut out = cell.get("source").or_else(|| cell.get("input")).map(Json::text).unwrap_or_default();
        for one in cell.get("outputs").into_iter().flat_map(Json::items) {
            let data = one.get("data").unwrap_or(one);
            let shown = match &*one.string("output_type") {
                "error" | "pyerr" => match one.get("traceback") {
                    Some(lines) => lines.items().map(|l| l.text() + "\n").collect(),
                    None => format!("{}: {}", one.string("ename"), one.string("evalue")),
                },
                _ => data.get("text/plain").or_else(|| data.get("text")).map(Json::text).unwrap_or_default(),
            };
            out += "\n";
            out += &crate::logs::plain(&shown).0;
        }
        out
    };
    Ok(whole.get("cells").into_iter().chain(sheets).flat_map(Json::items).map(said).collect())
}

/// A notebook as Markdown, or as a script with the text in comments.
pub fn export(text: &[u8], script: bool) -> Result<Export, String> {
    let tree = Tree::read(text, "a.json")?;
    let whole = Json { tree: &tree, text, at: 0 };
    let whole = if whole.kind() == NodeKind::List { whole.items().next().unwrap_or(whole) } else { whole };
    if tree.error.is_some() {
        return Err("This notebook is damaged".into());
    }
    let sheets = whole.get("worksheets").into_iter().flat_map(Json::items).filter_map(|w| w.get("cells"));
    let cells: Vec<Json> = whole.get("cells").into_iter().chain(sheets).flat_map(Json::items).collect();
    let inside = |group: &str, key: &str| whole.get("metadata").and_then(|m| m.get(group)).map(|g| g.string(key)).filter(|s| !s.is_empty());
    let lang = inside("language_info", "name").or_else(|| inside("kernelspec", "language")).unwrap_or("python".into()).to_lowercase();
    if cells.is_empty() {
        return Err("This notebook has no cells".into());
    }
    let mark = if matches!(&*lang, "javascript" | "typescript" | "rust" | "go" | "scala" | "java" | "kotlin" | "c++") { "//" } else { "#" };
    let (mut out, mut pictures) = (String::new(), Vec::new());
    for cell in cells {
        let source = cell.get("source").or_else(|| cell.get("input")).map(|s| s.text()).unwrap_or_default();
        let source = source.trim_end();
        let code = cell.string("cell_type") == "code";
        if script {
            let _ = writeln!(out, "{mark} %%{}", if code { "" } else { " [markdown]" });
            for l in source.lines() {
                // Commands for Jupyter itself are no code.
                if code && !l.trim_start().starts_with(['%', '!']) {
                    _ = writeln!(out, "{l}")
                } else {
                    _ = writeln!(out, "{}", format!("{mark} {l}").trim_end())
                }
            }
            out.push('\n');
            continue;
        }
        if !code {
            let head = if cell.string("cell_type") == "heading" { "## " } else { "" };
            let _ = write!(out, "{head}{source}\n\n");
            continue;
        }
        let fence = |out: &mut String, lang: &str, body: &str| _ = write!(out, "````{lang}\n{}\n````\n\n", body.trim_end());
        fence(&mut out, &lang, source);
        for one in cell.get("outputs").into_iter().flat_map(Json::items) {
            let data = one.get("data").unwrap_or(one);
            let picture = [("image/png", "png", "png"), ("image/jpeg", "jpeg", "jpg"), ("image/gif", "gif", "gif")]
                .into_iter()
                .find_map(|(long, short, ending)| Some((ending, base64(&data.get(long).or_else(|| data.get(short))?.text())?)));
            if let Some(p) = picture {
                pictures.push(p);
                let _ = write!(out, "![]({PICTURE}{})\n\n", pictures.len() - 1);
                continue;
            }
            let said = match &*one.string("output_type") {
                "error" | "pyerr" => format!("{}: {}", one.string("ename"), one.string("evalue")),
                _ => data.get("text/plain").or_else(|| data.get("text")).map(|t| t.text()).unwrap_or_default(),
            };
            if !said.trim().is_empty() {
                fence(&mut out, "", &crate::logs::plain(&said).0);
            }
        }
    }
    let ending = match &*lang {
        "python" => "py",
        "r" => "r",
        "julia" => "jl",
        "javascript" => "js",
        "typescript" => "ts",
        "rust" => "rs",
        "scala" => "scala",
        "bash" => "sh",
        _ => "txt",
    };
    Ok(Export { text: out.trim_end().to_owned() + "\n", pictures, ending })
}

/// For `viewer::tests::try_files`.
#[cfg(test)]
pub fn check(path: &Path) -> Result<String, String> {
    build(&fs::read(path).map_err(|e| e.to_string())?, path.parent())
        .map(|r| format!("{}, {} parts, {} bytes", r.about, r.parts.len(), r.parts[0].bytes.len()))
}

pub fn prepare(source: Source) -> Result<Make, String> {
    let read = || {
        let text = source.doc.text()?;
        if text.len() > LARGEST {
            return Err("This notebook is larger than 256 MB, which is over the limit. Use the Plain text viewer".into());
        }
        build(&text, source.path.parent())
    };
    Ok(shown(read()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn html(text: &str) -> String {
        String::from_utf8(build(text.as_bytes(), None).unwrap().parts.remove(0).bytes).unwrap()
    }

    #[test]
    fn a_notebook_has_its_text_code_and_results() {
        let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples");
        let r = build(&fs::read(samples.join("sales.ipynb")).unwrap(), Some(&samples)).unwrap();
        let page = String::from_utf8_lossy(&r.parts[0].bytes).into_owned();
        assert_eq!(r.about, "Python  ·  6 cells");
        for part in [
            "<h1>Sales by month</h1>",
            "<munderover>",
            "<div class=n>[1]</div>",
            "class=\"dataframe\"",
            "<span class=c2>done</span>",
            "ZeroDivisionError",
            "<img src=p0>",
        ] {
            assert!(page.contains(part), "{part}");
        }
        assert_eq!(r.parts[1].mime, "image/png");
        assert!(r.parts[1].bytes.starts_with(b"\x89PNG"));
    }

    #[test]
    fn other_notebooks_and_outputs() {
        let old = r#"{"nbformat":3,"worksheets":[{"cells":[{"cell_type":"code","input":["a = 1\n","a"],"prompt_number":3,"outputs":[{"output_type":"pyout","text":["1"]},{"output_type":"display_data","png":"iVBORw0="}]}]}]}"#;
        let page = html(old);
        assert!(page.contains("[3]") && page.contains("<pre class=''>1</pre>") && page.contains("<img src=p0>"));
        let one = |data: &str| {
            html(&format!(r#"{{"cells":[{{"cell_type":"code","source":"x","outputs":[{{"output_type":"display_data","data":{data}}}]}}]}}"#))
        };
        assert!(one(r#"{"text/html":"<div id=a></div><script>x()</script>","text/plain":"Figure"}"#).contains("is a script"));
        assert!(one(r#"{"application/json":{"a":[1,"b"]}}"#).contains("&quot;b&quot;"));
        assert!(one(r#"{"image/png":"!!"}"#).contains("<section"));
        let md = |s: &str| {
            html(&format!(r#"{{"cells":[{{"cell_type":"markdown","source":{s:?},"attachments":{{"a.png":{{"image/png":"iVBORw0="}}}}}}]}}"#))
        };
        assert!(md("![x](attachment:a.png)").contains("<img src=\"p0\""));
        assert!(md("![x](../../etc/passwd.png)").contains("class=missing"));
        assert!(md("<div>open").contains("shadowrootmode"));
    }

    #[test]
    fn what_is_not_a_notebook_says_so() {
        for bad in ["{}", "[]", "", "{\"cells\":", "3", "{\"cells\":3}", "{\"cells\":[3,null,{\"cell_type\":[]}]}"] {
            if let Err(e) = build(bad.as_bytes(), None) {
                assert!(e.starts_with("This "), "{bad}: {e}");
            }
        }
        assert_eq!(base64("aGk="), Some(b"hi".to_vec()));
        assert_eq!(base64("a!"), None);
    }
}
