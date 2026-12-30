//! JSON, YAML and other data and config files as a tree of keys and values that folds.
//! The Blood core reads the file (`core/tree.blood`), this keeps what is open and draws it.

pub mod syntax;

use std::any::Any;
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Duration;

use rune::{Color, ColorSpan, El, Icon, Key, KeyEvent, Mods, ScrollSpec, Tx, Waker, col, el, icon, row, text};
use rune_kit::syntax::{Syntax, SyntaxTheme};
use rune_kit::{Button, IconButton, Kit};

use syntax::{Limit, Line, Role, Style};

use crate::State;
use crate::core::{Doc, Node, NodeKind, Tree};
use crate::load::file_name;
use crate::pane::{Pane, PaneId, next_version};
use crate::search::{Place, Seek};
use crate::view::{count, message, notice, thousands};
use crate::viewer::{Body, Make, Source, Viewer, extension};

/// In a list of rows, the end of a node rather than its start.
const CLOSE: u32 = 1 << 31;

const ROW: f32 = 20.0;
const INDENT: f32 = 16.0;
/// Deeper rows aren't indented further.
const MAX_INDENT: usize = 24;
/// Larger trees go back to how they open when the file changes, because comparing them would hold up the window.
const MAX_CARRY: usize = 500_000;
/// More rows than this take the window too long to lay out.
const MAX_ROWS: usize = 1_000_000;
/// How many rows are open at the start, and how many children a part can have to be one of them.
const FIRST_ROWS: usize = 2_000;
const FIRST_CHILDREN: usize = 200;
/// Characters of a value on its row, and in the detail area.
const ON_ROW: usize = 300;
const IN_DETAIL: usize = 20_000;

pub fn reads(ext: &str) -> bool {
    matches!(
        ext,
        "json"
            | "jsonc"
            | "json5"
            | "jsonl"
            | "ndjson"
            | "geojson"
            | "topojson"
            | "ipynb"
            | "har"
            | "webmanifest"
            | "map"
            | "avsc"
            | "tfstate"
            | "code-workspace"
            | "gltf"
            | "babelrc"
            | "eslintrc"
            | "prettierrc"
            | "swcrc"
            | "yaml"
            | "yml"
            | "clang-format"
            | "clang-tidy"
            | "toml"
            | "ini"
            | "cfg"
            | "conf"
            | "cnf"
            | "config"
            | "properties"
            | "env"
            | "editorconfig"
            | "gitconfig"
            | "gitmodules"
            | "npmrc"
            | "desktop"
            | "service"
            | "inf"
            | "xml"
            | "plist"
            | "entitlements"
            | "xsd"
            | "xsl"
            | "xslt"
            | "rss"
            | "atom"
            | "kml"
            | "gpx"
            | "opml"
            | "csproj"
            | "xib"
            | "storyboard"
    )
}

/// As `reads`, for files that go by their whole name.
pub fn reads_file(name: &str) -> bool {
    const LOCKS: [&str; 12] = [
        "Cargo.lock",
        "poetry.lock",
        "uv.lock",
        "pdm.lock",
        "composer.lock",
        "flake.lock",
        "deno.lock",
        "bun.lock",
        "Pipfile.lock",
        "pubspec.lock",
        "Podfile.lock",
        "Chart.lock",
    ];
    LOCKS.contains(&name) || name == "Pipfile" || name.starts_with(".env.") || reads(&extension(name))
}

/// Some files with these endings have a format of their own, so a tree isn't the first choice.
pub fn is_loose(name: &str) -> bool {
    matches!(&*extension(name), "conf" | "cfg" | "config")
}

/// Adds a key, or a place in a list, to the path of what holds it.
pub fn step(out: &mut String, n: &Node, key: &str) {
    if n.in_list() {
        *out += &format!("[{}]", n.key_at);
        return;
    }
    let plain = !key.is_empty() && !key.starts_with(|c: char| c.is_ascii_digit()) && key.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$');
    if n.attribute() {
        *out += &format!("[\"@{key}\"]");
    } else if plain {
        *out += if out.is_empty() { "" } else { "." };
        *out += key;
    } else {
        out.push('[');
        quote(key, out);
        out.push(']');
    }
}

/// What was read, which a search on a worker reads too.
struct Data {
    doc: Arc<Doc>,
    /// The text, when it isn't the document's own bytes.
    own: Option<Vec<u8>>,
    tree: Tree,
    /// The node whose children are the first rows: the only document, or the list of them.
    top: usize,
    style: Style,
}

impl Data {
    fn new(doc: Arc<Doc>, name: &str) -> Result<Data, String> {
        let own = match doc.text()? {
            Cow::Borrowed(_) => None,
            Cow::Owned(v) => Some(v),
        };
        let tree = Tree::read(own.as_deref().unwrap_or(doc.file()), name)?;
        let top = if tree.nodes.first().is_some_and(|n| n.count() == 1) { 1 } else { 0 };
        let style = Style::of(&tree.format);
        Ok(Data { doc, own, tree, top, style })
    }

    fn text(&self) -> &[u8] {
        self.own.as_deref().unwrap_or(self.doc.file())
    }

    fn nodes(&self) -> &[Node] {
        &self.tree.nodes
    }

    fn key(&self, n: &Node) -> &[u8] {
        self.tree.key(self.text(), n)
    }

    fn value(&self, n: &Node) -> &[u8] {
        self.tree.value(self.text(), n)
    }

    /// The nodes that are rows: a single value is one itself.
    fn range(&self) -> (usize, usize) {
        match self.nodes().get(self.top) {
            Some(n) if n.holds() => (self.top + 1, n.end as usize),
            Some(n) => (self.top, n.end as usize),
            None => (0, 0),
        }
    }

    /// The first row, which can be the bracket or tag around the whole file.
    fn first(&self) -> usize {
        if self.shows_top() { self.top } else { self.range().0 }
    }

    fn shows_top(&self) -> bool {
        self.style.wraps() && self.top > 0 && self.nodes()[self.top].holds()
    }

    /// Where a row is among the others: the end of a node comes after all that it holds.
    fn order(&self, row: u32) -> u64 {
        let node = u64::from(row & !CLOSE);
        if row & CLOSE == 0 { node * 2 } else { u64::from(self.nodes()[node as usize].end) * 2 - 1 }
    }

    /// Levels under the outermost row.
    fn depth(&self, node: usize) -> usize {
        self.nodes()[node].depth().saturating_sub(self.nodes()[self.first()].depth())
    }

    /// What tells a node from those beside it: its key, or its place in a list.
    fn name(&self, n: &Node) -> (Option<u32>, &[u8]) {
        if n.in_list() { (Some(n.key_at), &[]) } else { (None, self.key(n)) }
    }

    /// What `node` is in, from the outside, without the top.
    fn above(&self, node: usize) -> Vec<usize> {
        let (mut i, _) = self.range();
        let mut out = Vec::new();
        while i < node {
            let end = self.nodes()[i].end as usize;
            if end > node {
                out.push(i);
                i += 1;
            } else {
                i = end;
            }
        }
        out
    }

    fn children(&self, node: usize) -> impl Iterator<Item = usize> {
        let nodes = self.nodes();
        let end = nodes[node].end as usize;
        let first = Some(node + 1).filter(|&i| i < end && nodes[node].holds());
        std::iter::successors(first, move |&i| Some(nodes[i].end as usize).filter(|&i| i < end))
    }

    /// Where `node` is, such as `servers[2].host`.
    fn path(&self, node: usize) -> String {
        let mut out = String::new();
        if node == self.top {
            return out;
        }
        for i in self.above(node).into_iter().chain([node]) {
            let n = &self.nodes()[i];
            step(&mut out, n, &String::from_utf8_lossy(self.key(n)));
        }
        out
    }

    /// A value as text, and a map or a list as JSON.
    fn copy(&self, node: usize) -> String {
        let nodes = self.nodes();
        if !nodes[node].holds() {
            return String::from_utf8_lossy(self.value(&nodes[node])).into_owned();
        }
        let mut out = String::new();
        // The maps and lists being written.
        let mut open: Vec<usize> = Vec::new();
        let line = |out: &mut String, depth: usize| {
            out.push('\n');
            out.extend(std::iter::repeat_n("  ", depth));
        };
        let close = |i: usize| if nodes[i].kind() == NodeKind::Map { '}' } else { ']' };
        for i in node..nodes[node].end as usize {
            while open.last().is_some_and(|&o| nodes[o].end as usize <= i) {
                let o = open.pop().unwrap_or(node);
                line(&mut out, open.len());
                out.push(close(o));
            }
            let n = &nodes[i];
            if let Some(&parent) = open.last() {
                if i > parent + 1 {
                    out.push(',');
                }
                line(&mut out, open.len());
                if !n.in_list() {
                    let name = String::from_utf8_lossy(self.key(n));
                    quote(&if n.attribute() { format!("@{name}").into() } else { name }, &mut out);
                    out += ": ";
                }
            }
            let value = String::from_utf8_lossy(self.value(n));
            match n.kind() {
                NodeKind::Map | NodeKind::List => {
                    out.push(if n.kind() == NodeKind::Map { '{' } else { '[' });
                    if n.count() == 0 { out.push(close(i)) } else { open.push(i) }
                }
                NodeKind::Null => out += "null",
                NodeKind::Bool if value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("false") => out += &value.to_lowercase(),
                NodeKind::Number if is_json_number(&value) => out += &value,
                _ => quote(&value, &mut out),
            }
        }
        while let Some(o) = open.pop() {
            line(&mut out, open.len());
            out.push(close(o));
        }
        out
    }
}

pub fn is_json_number(v: &str) -> bool {
    let u = v.strip_prefix('-').unwrap_or(v).as_bytes();
    let whole = u.iter().take_while(|b| b.is_ascii_digit()).count();
    // Rust reads more than JSON does, but not the other way round.
    whole > 0 && (whole == 1 || u[0] != b'0') && u.get(whole) != Some(&b'_') && !v.ends_with('.') && !v.contains(".e") && v.parse::<f64>().is_ok()
}

pub fn quote(v: &str, out: &mut String) {
    out.push('"');
    for c in v.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

// What is open, one byte for each node.
const OPEN: u8 = 1;
/// Listed while there is a search: a match, or something that holds one.
const KEEP: u8 = 2;
/// Holds a match.
const HOLDS: u8 = 4;

/// Lists the rows from `from` to `to`. `free` is where a part ends that lists all it has.
fn list(d: &Data, flags: &[u8], searching: bool, from: usize, to: usize, mut free: usize, out: &mut Vec<u32>) {
    let nodes = d.nodes();
    let mut open: Vec<usize> = Vec::new();
    let close = |open: &mut Vec<usize>, at: usize, out: &mut Vec<u32>| {
        while let Some(o) = open.pop_if(|o| nodes[*o].end as usize <= at) {
            out.push(o as u32 | CLOSE);
        }
    };
    let mut i = from;
    while i < to && out.len() < MAX_ROWS {
        close(&mut open, i, out);
        let (n, f) = (&nodes[i], flags[i]);
        let end = n.end as usize;
        // An attribute is in the tag of its element.
        if d.style == Style::Xml && n.attribute() {
            i = end;
            continue;
        }
        let choosy = searching && i >= free;
        if choosy && f & KEEP == 0 {
            i = end;
            continue;
        }
        out.push(i as u32);
        if f & OPEN == 0 || !d.folds(i) {
            i = end;
            continue;
        }
        if d.closes(i) {
            open.push(i);
        }
        // A match that is itself a map shows everything in it.
        if choosy && f & HOLDS == 0 {
            free = end;
        }
        i += 1;
    }
    close(&mut open, to, out);
    out.truncate(MAX_ROWS);
}

/// The first two levels are open, less of large ones.
fn first_flags(d: &Data) -> Vec<u8> {
    let nodes = d.nodes();
    let mut flags = vec![0; nodes.len()];
    let mut top = d.top;
    if let Some(f) = flags.get_mut(top) {
        *f = OPEN;
    }
    // Levels with one part in them, such as the root of an XML file, don't count.
    while nodes.get(top).is_some_and(|n| n.count() == 1) && nodes[top + 1].holds() {
        top += 1;
        flags[top] = OPEN;
    }
    if top >= nodes.len() {
        return flags;
    }
    let mut rows = nodes[top].count();
    let mut open = |i: usize| {
        let more = nodes[i].count();
        let fits = more > 0 && more <= FIRST_CHILDREN && rows + more <= FIRST_ROWS;
        if fits {
            flags[i] = OPEN;
            rows += more;
        }
        fits
    };
    for i in d.children(top).take(FIRST_ROWS) {
        // Neither does the list of documents.
        if open(i) && d.top == 0 {
            for inner in d.children(i) {
                open(inner);
            }
        }
    }
    flags
}

/// Text to look for, in lower case.
struct Needle {
    low: String,
    ascii: bool,
}

impl Needle {
    fn new(text: &str) -> Needle {
        let low = text.trim().to_lowercase();
        Needle { ascii: low.is_ascii(), low }
    }

    /// Where the needle is in `hay`, in bytes.
    fn find(&self, hay: &[u8]) -> Option<(usize, usize)> {
        let low = self.low.as_bytes();
        let first = *low.first()?;
        if !self.ascii {
            // Lower case can have another length, so the place is only right where it doesn't.
            let text = String::from_utf8_lossy(hay).to_lowercase();
            return text.find(&self.low).map(|at| (at, at + low.len()));
        }
        let last = hay.len().checked_sub(low.len())?;
        (0..=last).find(|&i| hay[i].to_ascii_lowercase() == first && hay[i..i + low.len()].eq_ignore_ascii_case(low)).map(|i| (i, i + low.len()))
    }
}

struct Found {
    ticket: u64,
    flags: Vec<u8>,
    rows: Vec<u32>,
    hits: Vec<u32>,
}

/// Looks at every key and value. `None` when `latest` moves on, as a newer search has started.
fn search(d: &Data, needle: &Needle, ticket: u64, latest: &AtomicU64) -> Option<Found> {
    let nodes = d.nodes();
    let mut flags = vec![0; nodes.len()];
    let mut hits = Vec::new();
    let (from, to) = d.range();
    // What the node is in, to mark when it matches.
    let mut open: Vec<usize> = Vec::new();
    for i in from..to {
        if i % 65_536 == 0 && latest.load(Ordering::Relaxed) != ticket {
            return None;
        }
        while open.last().is_some_and(|&o| nodes[o].end as usize <= i) {
            open.pop();
        }
        let n = &nodes[i];
        if needle.find(d.key(n)).is_some() || needle.find(d.value(n)).is_some() {
            // An attribute is found in the row of its element.
            let row = if d.style == Style::Xml && n.attribute() { open.last().copied().unwrap_or(d.top) } else { i };
            if hits.last() != Some(&(row as u32)) {
                hits.push(row as u32);
            }
            flags[row] |= KEEP;
            for &o in open.iter().rev().filter(|&&o| o != row) {
                if flags[o] & HOLDS != 0 {
                    break;
                }
                flags[o] |= OPEN | KEEP | HOLDS;
            }
        }
        if n.holds() {
            open.push(i);
        }
    }
    let mut rows = Vec::new();
    if !hits.is_empty() {
        flags[d.top] |= OPEN | KEEP | HOLDS;
        list(d, &flags, true, d.first(), to, d.first(), &mut rows);
    }
    Some(Found { ticket, flags, rows, hits })
}

/// The file as it reads around an error.
struct Mistake {
    line: usize,
    column: usize,
    why: String,
    around: Vec<(usize, String)>,
}

impl Mistake {
    fn new(text: &[u8], at: usize, why: String) -> Mistake {
        let at = at.min(text.len());
        let start = |at: usize| text[..at].iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        let line = text[..at].iter().filter(|&&b| b == b'\n').count();
        let first = start(at);
        let column = String::from_utf8_lossy(&text[first..at]).trim_start_matches('\u{feff}').chars().count();
        let (mut from, mut before) = (first, 0);
        while from > 0 && before < 3 {
            from = start(from - 1);
            before += 1;
        }
        // One line can be the whole file, so only the part around the mistake is shown.
        let cut = column.saturating_sub(60);
        let around = text[from..]
            .split(|&b| b == b'\n')
            .take(before + 3)
            .enumerate()
            .map(|(i, l)| {
                let skip = String::from_utf8_lossy(&l[..l.len().min(column * 4 + 800)])
                    .trim_start_matches('\u{feff}')
                    .chars()
                    .skip(cut)
                    .take(160)
                    .collect::<String>();
                (line + 1 - before + i, skip.replace(['\t', '\r'], " "))
            })
            .collect();
        Mistake { line: line + 1, column: column + 1, why, around }
    }

    /// Characters before the mistake in what `around` has of its line.
    fn offset(&self) -> usize {
        (self.column - 1).min(60)
    }
}

pub fn prepare(source: Source) -> Result<Make, String> {
    let Source { path, name, doc } = source;
    let mut data = Data::new(doc, &name)?;
    let mistake = data.tree.error.take().map(|(at, why)| Mistake::new(data.text(), at, why));
    let flags = first_flags(&data);
    let mut rows = Vec::new();
    let (from, to) = data.range();
    list(&data, &flags, false, data.first(), to, data.first(), &mut rows);
    let folds = data.nodes()[from..to].iter().any(|n| n.count() > 0);
    Ok(Box::new(move |waker| Box::new(TreeView::new(path, data, mistake, flags, rows, folds, waker))))
}

struct TreeView {
    path: PathBuf,
    data: Arc<Data>,
    mistake: Option<Mistake>,
    flags: Vec<u8>,
    /// The nodes listed, in order, and where they end.
    rows: Rc<Vec<u32>>,
    folds: bool,
    /// Differs for every list of rows.
    version: u64,
    /// The key of what scrolls the rows.
    key: String,
    picked: Option<usize>,
    /// The number of a request to scroll to the picked row.
    reach: Option<u64>,
    /// The path of the picked row.
    place: String,
    copied: Option<&'static str>,
    needle: Needle,
    hits: Vec<u32>,
    /// What was open before the search.
    before: Option<Vec<u8>>,
    /// The search under way, which the worker compares its own with.
    latest: Arc<AtomicU64>,
    waiting: bool,
    send: Sender<Found>,
    receive: Receiver<Found>,
    waker: Waker,
}

impl TreeView {
    fn new(path: PathBuf, data: Data, mistake: Option<Mistake>, flags: Vec<u8>, rows: Vec<u32>, folds: bool, waker: Waker) -> TreeView {
        let (send, receive) = channel();
        let version = next_version();
        TreeView {
            path,
            data: Arc::new(data),
            mistake,
            flags,
            rows: Rc::new(rows),
            folds,
            version,
            key: format!("data-rows-{version}"),
            picked: None,
            reach: None,
            place: String::new(),
            copied: None,
            needle: Needle::new(""),
            hits: Vec::new(),
            before: None,
            latest: Arc::default(),
            waiting: false,
            send,
            receive,
            waker,
        }
    }

    /// Opens and closes rows as they were in `old`, which showed the file before it changed.
    fn carry(&mut self, old: &TreeView) {
        if self.mistake.is_some() || old.mistake.is_some() || self.data.nodes().len().max(old.data.nodes().len()) > MAX_CARRY {
            return;
        }
        let (now, was) = (self.data.clone(), old.data.clone());
        let flags = old.before.as_ref().unwrap_or(&old.flags);
        let mut picked = old.picked.filter(|p| *p == was.top).map(|_| now.top);
        let mut todo = vec![(was.range(), now.range())];
        while let Some(((from, to), (start, end))) = todo.pop() {
            let mut before = HashMap::new();
            let mut i = from;
            while i < to {
                let n = &was.nodes()[i];
                before.entry(was.name(n)).or_insert(i);
                i = n.end as usize;
            }
            let mut i = start;
            while i < end {
                let n = &now.nodes()[i];
                if let Some(&b) = before.get(&now.name(n)) {
                    if old.picked == Some(b) {
                        picked = Some(i);
                    }
                    if n.count() > 0 && was.nodes()[b].count() > 0 {
                        self.flags[i] = self.flags[i] & !OPEN | flags[b] & OPEN;
                        todo.push(((b + 1, was.nodes()[b].end as usize), (i + 1, n.end as usize)));
                    }
                }
                i = n.end as usize;
            }
        }
        if let Some(p) = picked {
            self.pick(p);
        }
        self.relist();
    }

    fn is_open(&self, node: usize) -> bool {
        self.flags[node] & OPEN != 0
    }

    fn searching(&self) -> bool {
        self.before.is_some()
    }

    fn pick(&mut self, node: usize) {
        if self.picked != Some(node) {
            self.picked = Some(node);
            self.place = self.data.path(node);
            self.copied = None;
        }
    }

    fn next_found(&self) -> Option<Found> {
        // Headless frames don't take real time, so there the window waits. `Body::busy` would wait
        // for the window's own workers, which don't do this.
        if cfg!(feature = "tooling") && self.waiting {
            return self.receive.recv_timeout(Duration::from_secs(20)).ok();
        }
        self.receive.try_recv().ok()
    }

    /// Lists all rows again.
    fn relist(&mut self) {
        let (from, to) = (self.data.first(), self.data.range().1);
        let mut rows = Vec::new();
        // The outermost row would stay without a match.
        if !self.searching() || !self.hits.is_empty() {
            list(&self.data, &self.flags, self.searching(), from, to, from, &mut rows);
        }
        self.rows = Rc::new(rows);
        self.version = next_version();
    }

    /// Opens or closes a row, with all it holds if `all`.
    fn fold(&mut self, node: usize, open: bool, all: bool) {
        if !self.data.folds(node) {
            return;
        }
        let end = self.data.nodes()[node].end as usize;
        for i in node..if all { end } else { node + 1 } {
            if self.data.nodes()[i].count() > 0 {
                self.flags[i] = if open { self.flags[i] | OPEN } else { self.flags[i] & !OPEN };
            }
        }
        if self.rows.len() >= MAX_ROWS {
            return self.relist();
        }
        let Some(at) = self.row_of(node) else { return };
        let mut after = at + 1 + self.rows[at + 1..].partition_point(|&r| self.data.order(r) < end as u64 * 2 - 1);
        // Parts that this one is in can end here too, and theirs come last.
        while self.rows.get(after).is_some_and(|&r| r & CLOSE != 0 && (r & !CLOSE) as usize >= node) {
            after += 1;
        }
        let mut inside = Vec::new();
        if open {
            // Below a match, or in one, everything is listed.
            let free = if self.flags[node] & HOLDS == 0 { end } else { node };
            list(&self.data, &self.flags, self.searching(), node + 1, end, free, &mut inside);
            if self.data.closes(node) {
                inside.push(node as u32 | CLOSE);
            }
        }
        let rows = Rc::make_mut(&mut self.rows);
        rows.splice(at + 1..after, inside);
        rows.truncate(MAX_ROWS);
        self.version = next_version();
    }

    /// The row where a node starts.
    fn row_of(&self, node: usize) -> Option<usize> {
        self.rows.binary_search_by_key(&(node as u64 * 2), |&r| self.data.order(r)).ok()
    }

    fn fold_all(&mut self, open: bool) {
        for (n, f) in self.data.nodes().iter().zip(&mut self.flags) {
            if n.count() > 0 {
                *f = if open { *f | OPEN } else { *f & !OPEN };
            }
        }
        self.flags[self.data.top] |= OPEN;
        // The row picked may be gone, but one that it is in is there.
        if let Some(p) = self.picked.filter(|_| !open)
            && let Some(&outer) = self.data.above(p).first()
        {
            self.pick(outer);
        }
        self.relist();
    }

    /// A click on a row.
    fn press(&mut self, node: usize, all: bool) {
        self.pick(node);
        self.fold(node, !self.is_open(node), all);
    }

    /// Moves to row `at`, or past it when only the end of a part is there, and scrolls to it.
    fn go(&mut self, at: usize, back: bool, tx: &mut Tx) {
        let at = at.min(self.rows.len().saturating_sub(1));
        let starts = |i: &usize| self.rows[*i] & CLOSE == 0;
        let (before, after) = ((0..=at).rev().find(starts), (at..self.rows.len()).find(starts));
        let row = if back { before.or(after) } else { after.or(before) };
        if let Some(node) = row.and_then(|i| self.rows.get(i).copied()) {
            self.pick(node as usize);
            tx.scroll_into_view_in(self.key.clone(), node.to_string());
        }
    }

    /// Moves to the next or previous match.
    fn go_to_match(&mut self, back: bool, tx: &mut Tx) {
        let Some(last) = self.hits.len().checked_sub(1) else { return };
        let at = match self.picked {
            None => 0,
            Some(p) if back => self.hits.partition_point(|&h| (h as usize) < p).checked_sub(1).unwrap_or(last),
            Some(p) => self.hits.partition_point(|&h| h as usize <= p),
        };
        let node = self.hits[if at > last { 0 } else { at }] as usize;
        for i in self.data.above(node) {
            if !self.is_open(i) {
                self.fold(i, true, false);
            }
        }
        if let Some(row) = self.row_of(node) {
            self.go(row, false, tx);
        }
    }

    fn copy(&mut self, what: &'static str, tx: &mut Tx) {
        if let Some(p) = self.picked {
            tx.copy(if what == "path" { self.place.clone() } else { self.data.copy(p) });
            self.copied = Some(what);
        }
    }
}

impl Body for TreeView {
    fn resume(&mut self, old: &mut dyn Any) {
        if let Some(old) = old.downcast_ref::<TreeView>() {
            self.carry(old);
        }
    }

    fn view(&self, _: &State, pane: &Pane, k: &Kit) -> El {
        let id = pane.id;
        if let Some(m) = &self.mistake {
            return self.mistake_view(m, pane, k);
        }
        if self.rows.is_empty() {
            return message(if self.searching() { "No keys or values match." } else { "This file is empty." }, k);
        }
        let ink = Ink::new(k);
        let mut out = col().key("data").w_full().grow(1.0).min_h(0.0).fill(k.c.bg_base);
        if self.data.tree.cut {
            out = out.child(notice("This file is too large for a tree, so its end is not shown.", k));
        } else if self.rows.len() >= MAX_ROWS {
            let most = thousands(MAX_ROWS);
            out = out.child(notice(&format!("Only the first {most} rows are listed. Fold some parts, or search, to see the rest."), k));
        }
        out = out.child(
            col().key(self.key.clone()).w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).scroll_margin(ROW).child(
                col()
                    .key("rows")
                    .role("tree")
                    .label("Keys and values")
                    .w_full()
                    .py(6.0)
                    .px(6.0)
                    .selection_group(true)
                    .virtual_rows_key_with(
                        self.rows.len(),
                        ROW,
                        move |s: &State, i, emit| {
                            let node = s.body::<TreeView>(id).and_then(|v| v.rows.get(i));
                            emit(&node.map_or(String::new(), |r| if r & CLOSE == 0 { r.to_string() } else { format!("end-{}", r & !CLOSE) }));
                        },
                        move |s: &State, i| {
                            let v = s.body::<TreeView>(id);
                            v.and_then(|v| Some(v.row(id, i, *v.rows.get(i)?, &ink))).unwrap_or_else(el)
                        },
                    )
                    .virtual_rows_version(self.version)
                    .virtual_document_copy(self.version, self.copier()),
            ),
        );
        if let Some((go, node)) = self.reach.zip(self.picked).filter(|_| !self.waiting) {
            // Only handlers can scroll, and this one runs as soon as it is drawn.
            out = out.child(el().key(format!("go-{go}")).size(0.0, 0.0).on_mount(move |s: &mut State, tx: &mut Tx| {
                let Some(v) = s.body_mut::<TreeView>(id) else { return };
                v.reach = None;
                tx.scroll_into_view_in(v.key.clone(), node.to_string());
            }));
        }
        match self.picked {
            Some(p) => out.child(self.detail(id, p, k)),
            None => out,
        }
    }

    fn summary(&self) -> String {
        if self.mistake.is_some() {
            return "Can't be read".into();
        }
        if self.waiting {
            return "Searching…".into();
        }
        if self.searching() {
            return match self.hits.len() {
                0 => "No matches".into(),
                1 => "1 match".into(),
                n => format!("{} matches", thousands(n)),
            };
        }
        let d = &self.data;
        match d.nodes().get(d.top) {
            Some(n) if d.top == 0 && n.count() > 1 => count(n.count(), "document"),
            Some(n) if n.holds() => holds(n),
            _ => String::new(),
        }
    }

    fn tools(&self, pane: &Pane, width: f32, k: &Kit) -> Vec<El> {
        if !self.folds || self.mistake.is_some() || width < 460.0 {
            return Vec::new();
        }
        let id = pane.id;
        vec![fold_buttons(k, move |s, open| {
            if let Some(v) = s.body_mut::<TreeView>(id) {
                v.fold_all(open);
            }
        })]
    }

    fn search_hint(&self) -> Option<&'static str> {
        self.mistake.is_none().then_some("Find keys and values")
    }

    fn search(&mut self, needle: &str) {
        self.needle = Needle::new(needle);
        let ticket = next_version();
        self.latest.store(ticket, Ordering::Relaxed);
        self.waiting = !self.needle.low.is_empty();
        if self.waiting {
            let (data, needle, latest) = (self.data.clone(), Needle::new(needle), self.latest.clone());
            let (send, waker) = (self.send.clone(), self.waker.clone());
            thread::spawn(move || {
                if let Some(found) = search(&data, &needle, ticket, &latest) {
                    let _ = send.send(found);
                    waker();
                }
            });
        } else if let Some(before) = self.before.take() {
            self.flags = before;
            self.hits.clear();
            for i in self.picked.map_or(Vec::new(), |p| self.data.above(p)) {
                self.flags[i] |= OPEN;
            }
            self.relist();
        }
    }

    fn go_to(&mut self, to: &Seek) {
        if let Place::Value { node, .. } = to.place
            && node < self.data.nodes().len()
        {
            self.pick(node);
            self.reach = Some(next_version());
        }
    }

    fn on_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        if self.mistake.is_some() {
            return false;
        }
        let at = self.picked.and_then(|p| self.row_of(p));
        let page = 20;
        match &ev.key {
            Key::Command('g') => self.go_to_match(ev.mods.shift, tx),
            Key::Enter if self.searching() => self.go_to_match(ev.mods.shift, tx),
            // Text that is selected goes first.
            Key::Command('c') if self.picked.is_some() && tx.text_selection().is_none() => self.copy("value", tx),
            Key::Escape if self.picked.is_some() => self.picked = None,
            Key::Down => self.go(at.map_or(0, |i| i + 1), false, tx),
            Key::Up => self.go(at.map_or(0, |i| i.saturating_sub(1)), true, tx),
            Key::PageDown => self.go(at.unwrap_or(0) + page, false, tx),
            Key::PageUp => self.go(at.unwrap_or(0).saturating_sub(page), true, tx),
            Key::Home => self.go(0, false, tx),
            Key::End => self.go(usize::MAX, true, tx),
            Key::Left | Key::Right | Key::Enter => {
                let (Some(p), Some(at)) = (self.picked, at) else { return false };
                let (holds, open) = (self.data.folds(p), self.is_open(p));
                match ev.key {
                    Key::Right if holds && open => self.go(at + 1, false, tx),
                    Key::Right => self.fold(p, true, ev.mods.alt),
                    Key::Left if holds && open => self.fold(p, false, ev.mods.alt),
                    Key::Left => {
                        if let Some(row) = self.data.above(p).last().and_then(|&o| self.row_of(o)) {
                            self.go(row, true, tx);
                        }
                    }
                    _ => self.fold(p, !open, ev.mods.alt),
                }
            }
            _ => return false,
        }
        true
    }

    fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Some(f) = self.next_found() {
            if f.ticket != self.latest.load(Ordering::Relaxed) {
                continue;
            }
            let flags = std::mem::replace(&mut self.flags, f.flags);
            self.before.get_or_insert(flags);
            (self.rows, self.hits) = (Rc::new(f.rows), f.hits);
            self.version = next_version();
            self.waiting = false;
            changed = true;
        }
        changed
    }
}

/// "Expand all" and "Collapse all" for the toolbar.
pub fn fold_buttons(k: &Kit, fold: impl Fn(&mut State, bool) + Copy + 'static) -> El {
    let button = |glyph, help: &str, open: bool| IconButton::new(glyph).help(help).on_press(move |s: &mut State| fold(s, open)).build(k);
    row()
        .key("folding")
        .gap(2.0)
        .child(button(&UNFOLD, "Expand all", true).key("expand-all"))
        .child(button(&FOLD, "Collapse all", false).key("collapse-all"))
}

/// `12 keys` or `340 items`.
fn holds(n: &Node) -> String {
    count(n.count(), if n.kind() == NodeKind::Map { "key" } else { "item" })
}

/// The colours of a row.
#[derive(Clone, Copy)]
struct Ink {
    key: Color,
    tag: Color,
    muted: Color,
    faint: Color,
    guide: Color,
    hover: Color,
    picked: Color,
    string: Color,
    number: Color,
    word: Color,
    date: Color,
    alias: Color,
    link: Color,
    edge: Color,
    mono: rune::tok::TextStyle,
    small: rune::tok::TextStyle,
    dark: bool,
}

impl Ink {
    fn new(k: &Kit) -> Ink {
        let t = SyntaxTheme::from_kit(k);
        Ink {
            key: t.color(Syntax::Property),
            tag: t.color(Syntax::Keyword),
            muted: k.c.text_muted,
            faint: k.c.text_faint,
            guide: k.c.border_muted,
            hover: k.c.surface_hover,
            picked: k.alpha(k.c.text_accent, 0.16),
            string: t.color(Syntax::String),
            number: t.color(Syntax::Number),
            word: t.color(Syntax::Keyword),
            date: t.color(Syntax::Type),
            alias: t.color(Syntax::Function),
            link: t.color(Syntax::Link),
            edge: k.c.border_base,
            mono: k.ty.mono,
            small: k.ty.text_xsmall,
            dark: k.dark,
        }
    }

    fn of(&self, role: Role) -> Color {
        let kind = match role {
            Role::Mark => return self.muted,
            Role::Key => return self.key,
            Role::Tag => return self.tag,
            Role::Alias => return self.alias,
            Role::Link => return self.link,
            Role::Value(kind) => kind,
        };
        match kind {
            NodeKind::Text => self.string,
            NodeKind::Number => self.number,
            NodeKind::Bool => self.word,
            NodeKind::Date => self.date,
            NodeKind::Alias => self.alias,
            NodeKind::Null => self.word,
            NodeKind::Data => self.muted,
            NodeKind::Map | NodeKind::List => self.muted,
        }
    }
}

/// `#1a2b3c` and the other lengths of it.
fn colour(v: &[u8]) -> Option<Color> {
    let digits = v.strip_prefix(b"#")?;
    let fits = matches!(digits.len(), 3 | 4 | 6 | 8) && digits.iter().all(u8::is_ascii_hexdigit);
    let long: String = digits.iter().flat_map(|&d| std::iter::repeat_n(d as char, if digits.len() < 5 { 2 } else { 1 })).collect();
    if fits { rune::hex(&format!("#{long}")) } else { None }
}

fn link(v: &[u8]) -> Option<&str> {
    let v = std::str::from_utf8(v.get(..v.len().min(2_000))?).ok()?;
    ((v.starts_with("https://") || v.starts_with("http://")) && v.len() > 10 && !v.contains(char::is_whitespace)).then_some(v)
}

fn swatch(c: Color, edge: Color) -> El {
    el().key("swatch").size(11.0, 11.0).radius(3.0).fill(c).border(1.0, edge).label("Colour")
}

/// How many bytes a base64 text stands for.
fn data_size(v: &[u8]) -> usize {
    v.iter().filter(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/')).count() * 3 / 4
}

/// Whether row `i` is a part with its rows under it.
fn is_open(d: &Data, rows: &[u32], i: usize) -> bool {
    let Some(&next) = rows.get(i + 1).filter(|_| rows[i] & CLOSE == 0) else { return false };
    next == rows[i] | CLOSE || (next & CLOSE == 0 && next < d.nodes()[rows[i] as usize].end)
}

impl TreeView {
    fn row(&self, id: PaneId, i: usize, r: u32, ink: &Ink) -> El {
        let d = &self.data;
        let (node, end) = ((r & !CLOSE) as usize, r & CLOSE != 0);
        let depth = d.depth(node).min(MAX_INDENT);
        let picked = self.picked == Some(node);
        let folds = d.folds(node) && !end;
        let open = is_open(d, &self.rows, i);
        let mut out = row().w_full().h(ROW).pl(4.0 + depth as f32 * INDENT).pr(8.0).gap(4.0).center_y().radius(4.0).focusable(false);
        out = if end { out } else { out.role("treeitem").level(depth as u32 + 1) };
        out = if picked && !end { out.fill(ink.picked) } else { out.hover_fill(ink.hover) };
        for level in 0..depth {
            let x = 4.0 + level as f32 * INDENT + 7.0;
            out = out.child(el().key(format!("guide-{level}")).pin(Some(x), Some(0.0), None, Some(0.0)).w(1.0).fill(ink.guide).a11y_hidden());
        }
        let mut chevron = el().key("chevron").size(14.0, 14.0).center().a11y_hidden();
        if folds {
            out = out.expanded(open);
            let turn = if open { 0.0 } else { -std::f32::consts::FRAC_PI_2 };
            chevron = chevron.child(icon(&rune_kit::glyphs::CHEVRON_DOWN, 14.0).key("glyph").color(ink.muted).icon_rotation(turn));
        }
        let line = d.line(r, open, Limit { most: ON_ROW, needle: &self.needle });
        out = out.child(chevron).child(self.code(id, line, picked, ink));
        let n = &d.nodes()[node];
        if !end && let Some(c) = colour(d.value(n)).filter(|_| !n.holds()) {
            out = out.child(swatch(c, ink.edge));
        }
        if folds && !open {
            out = out.child(text(holds(n)).key("count").font(ink.small).color(ink.faint).pl(6.0).unselectable().nowrap().shrink_by(0.0));
        }
        let press = move |all: bool| {
            move |s: &mut State| {
                if let Some(v) = s.body_mut::<TreeView>(id) {
                    v.press(node, all);
                }
            }
        };
        out.on_press(press(false)).on_press_with(Mods { alt: true, ..Mods::default() }, press(true))
    }

    /// The text of a row, with its colours, its links and the match in it.
    fn code(&self, id: PaneId, line: Line, current: bool, ink: &Ink) -> El {
        let spans: Rc<[ColorSpan]> = line.parts.iter().map(|(r, role)| ColorSpan::new(r.start as u32, r.end as u32, ink.of(*role))).collect();
        let found = if self.searching() { self.needle.find(line.text.as_bytes()) } else { None };
        let found = found.filter(|&(a, b)| line.text.is_char_boundary(a) && line.text.is_char_boundary(b));
        let mut out = text(line.text)
            .key("code")
            .font(ink.mono)
            .color(ink.muted)
            .color_spans_shared(spans)
            .selectable(true)
            .selection_color(crate::view::selection())
            .truncate()
            .min_w(0.0);
        out = crate::links::with(out, line.links, id, ink.link);
        match found {
            Some((a, b)) => out.text_highlight(Kit::neutral(ink.dark).find_highlight(a..b, current)),
            None => out,
        }
    }

    /// What copying from one place on screen to another gives: the lines as they show, with their values in full.
    fn copier(&self) -> impl Fn(&rune::VirtualDocumentCopyRange) -> Option<String> + 'static {
        let (data, rows, needle) = (self.data.clone(), self.rows.clone(), Needle::new(&self.needle.low));
        move |range| {
            let (from, to) = (range.start(), range.end());
            let most = |most: usize| Limit { most, needle: &needle };
            let line = |i: usize, limit: Limit| data.line(rows[i], is_open(&data, &rows, i), limit).text;
            let indent = |i: usize| "  ".repeat(data.depth((rows[i] & !CLOSE) as usize));
            let (a, b) = (from.row_index(), to.row_index());
            if b >= rows.len() {
                return None;
            }
            let (first, last) = (line(a, most(ON_ROW)), line(b, most(ON_ROW)));
            if a == b {
                return first.get(from.byte_offset()..to.byte_offset().min(first.len())).map(str::to_owned);
            }
            let whole = from.byte_offset() == 0;
            let mut out = if whole { indent(a) + &line(a, most(usize::MAX)) } else { first.get(from.byte_offset()..)?.to_owned() };
            for i in a + 1..b {
                out += "\n";
                out += &indent(i);
                out += &line(i, most(usize::MAX));
            }
            out += "\n";
            out += &indent(b);
            out += &if to.byte_offset() >= last.len() { line(b, most(usize::MAX)) } else { last.get(..to.byte_offset())?.to_owned() };
            Some(out)
        }
    }

    /// The picked row in full.
    fn detail(&self, id: PaneId, node: usize, k: &Kit) -> El {
        let ink = Ink::new(k);
        let n = &self.data.nodes()[node];
        let bytes = self.data.value(n);
        let copy = |what: &'static str, label: &str| {
            Button::new(if self.copied == Some(what) { "Copied" } else { label })
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    if let Some(v) = s.body_mut::<TreeView>(id) {
                        v.copy(what, tx);
                    }
                })
                .build(k)
                .key(format!("copy-{what}"))
        };
        let place = if self.place.is_empty() { "The whole file" } else { &self.place };
        let head = row()
            .key("detail-head")
            .w_full()
            .gap(6.0)
            .center_y()
            .child(
                text(place)
                    .key("path")
                    .font(k.ty.mono)
                    .color(k.c.text_muted)
                    .selectable(true)
                    .selection_color(crate::view::selection())
                    .truncate_middle()
                    .grow(1.0)
                    .min_w(0.0),
            )
            .children((!self.place.is_empty()).then(|| copy("path", "Copy path")))
            .child(copy("value", if n.holds() { "Copy as JSON" } else { "Copy value" }));
        let mut body = row().key("detail-value").w_full().gap(8.0);
        if let Some(c) = colour(bytes) {
            body = body.child(swatch(c, ink.edge).mt(4.0));
        }
        let shown = match n.kind() {
            NodeKind::Map | NodeKind::List if self.data.attributes(node) > 0 => {
                self.data.line(node as u32, true, Limit { most: usize::MAX, needle: &self.needle }).text
            }
            NodeKind::Map | NodeKind::List => holds(n),
            NodeKind::Null if bytes.is_empty() => "null".into(),
            NodeKind::Text if bytes.is_empty() => "Empty text".into(),
            _ => {
                let part = &bytes[..bytes.len().min(IN_DETAIL)];
                String::from_utf8_lossy(part).trim_end_matches(char::REPLACEMENT_CHARACTER).to_owned()
            }
        };
        let colour = if n.holds() || bytes.is_empty() { k.c.text_muted } else { ink.of(Role::Value(n.kind())) };
        let value = text(shown).key("full").font(k.ty.mono).wrap_anywhere().grow(1.0).min_w(0.0);
        body = body.child(match link(bytes) {
            Some(url) => value.color(ink.link).selectable(true).selection_color(crate::view::selection()).href(url),
            None => value.color(colour).selectable(true).selection_color(crate::view::selection()),
        });
        let mut list = col().w_full().gap(6.0).child(body);
        if bytes.len() > IN_DETAIL {
            let more = format!("The first {} of {} bytes. Copy value takes all of it.", thousands(IN_DETAIL), thousands(bytes.len()));
            list = list.child(text(more).key("more").font(k.ty.text_xsmall).color(k.c.text_muted));
        }
        col()
            .key("detail")
            .w_full()
            .px(12.0)
            .pt(8.0)
            .pb(10.0)
            .gap(8.0)
            .fill(k.c.page)
            .border_sides([1.0, 0.0, 0.0, 0.0], k.c.border_muted)
            .child(head)
            .child(col().key(format!("detail-{node}")).w_full().max_h(180.0).scroll(ScrollSpec::default()).child(list))
    }

    fn mistake_view(&self, m: &Mistake, pane: &Pane, k: &Kit) -> El {
        let id = pane.id;
        let format = &self.data.tree.format;
        let digits = m.around.last().map_or(1, |l| l.0.to_string().len()).max(2) as f32 * 7.4;
        let mut code = col().key("around").w_full().py(8.0).radius(6.0).fill(k.c.page).border(1.0, k.c.border_muted).clip_rounded(6.0);
        for (n, line) in &m.around {
            let here = *n == m.line;
            let mut r = row().key(format!("line-{n}")).w_full().px(12.0).gap(12.0);
            if here {
                r = r.fill(k.alpha(k.c.danger.icon, 0.12));
            }
            code = code.child(
                r.child(text(n.to_string()).font(k.ty.mono).color(k.c.text_faint).align(rune::Align::End).w(digits))
                    .child(text(line.clone()).font(k.ty.mono).color(if here { k.c.text_base } else { k.c.text_muted }).nowrap()),
            );
            if here {
                let caret = format!("{}^", " ".repeat(m.offset()));
                code = code.child(
                    row()
                        .key("caret")
                        .w_full()
                        .px(12.0)
                        .gap(12.0)
                        .child(el().w(digits))
                        .child(text(caret).font(k.ty.mono).color(k.c.danger.icon).nowrap()),
                );
            }
        }
        let mut buttons = row().key("instead").gap(8.0);
        for (viewer, label) in [(Viewer::Code, "Show as code"), (Viewer::Text, "Show as text")] {
            if pane.open.as_ref().is_some_and(|o| o.choices.contains(&viewer)) {
                let path = self.path.clone();
                // For this file only: the viewer for its type stays.
                let show = move |s: &mut State| s.load_as(id, &path, 0, Some(viewer));
                buttons = buttons.child(Button::new(label).on_press(show).build(k).key(format!("as-{}", viewer.name())));
            }
        }
        col().key("mistake").w_full().grow(1.0).min_h(0.0).fill(k.c.bg_base).scroll(ScrollSpec::default()).child(
            col().w_full().items_center().px(24.0).py(32.0).child(
                col()
                    .w_full()
                    .max_w(720.0)
                    .gap(12.0)
                    .child(
                        text(format!("{} can't be read as {format}", file_name(&self.path)))
                            .key("what")
                            .font(k.ty.body_medium)
                            .color(k.c.text_base)
                            .wrap(),
                    )
                    .child(
                        text(format!("Line {}, column {}: {}", thousands(m.line), thousands(m.column), m.why))
                            .key("why")
                            .font(k.ty.text_small)
                            .color(k.c.text_base)
                            .wrap()
                            .selectable(true)
                            .selection_color(crate::view::selection())
                            .role("status"),
                    )
                    .child(code)
                    .child(buttons),
            ),
        )
    }
}

static UNFOLD: Icon =
    Icon { name: "ab-unfold", view: 16.0, body: r#"<path d="M4.5 6L8 2.5L11.5 6M4.5 10L8 13.5L11.5 10" stroke="currentColor" fill="none"/>"# };

static FOLD: Icon =
    Icon { name: "ab-fold", view: 16.0, body: r#"<path d="M4.5 2.5L8 6L11.5 2.5M4.5 13.5L8 10L11.5 13.5" stroke="currentColor" fill="none"/>"# };

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Bytes, Mode};
    use std::path::Path;

    fn data(text: &str, name: &str) -> Data {
        Data::new(Doc::open(Bytes::Owned(text.into()), name, 0, Mode::Text).unwrap(), name).unwrap()
    }

    fn view(text: &str, name: &str) -> TreeView {
        let d = data(text, name);
        let flags = first_flags(&d);
        let mut v = TreeView::new(name.into(), d, None, flags, Vec::new(), true, Arc::new(|| {}));
        v.relist();
        v
    }

    /// The rows without the brackets around the file and the ends of parts.
    fn parts(v: &TreeView) -> Vec<u32> {
        v.rows.iter().copied().filter(|r| r & CLOSE == 0 && *r as usize != v.data.top).collect()
    }

    /// All rows as they are copied.
    fn code(v: &TreeView) -> String {
        let needle = Needle::new("");
        let line = |i: usize| {
            let node = (v.rows[i] & !CLOSE) as usize;
            let limit = Limit { most: usize::MAX, needle: &needle };
            "  ".repeat(v.data.depth(node)) + &v.data.line(v.rows[i], is_open(&v.data, &v.rows, i), limit).text
        };
        (0..v.rows.len()).map(line).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn an_open_tree_reads_like_its_file() {
        let same = |name: &str, text: &str| {
            let mut v = view(text, name);
            v.fold_all(true);
            assert_eq!(code(&v), text, "{name}");
        };
        same("a.json", "{\n  \"a\": [\n    1,\n    \"x\\n\\\"y\\\"\",\n    {}\n  ],\n  \"b\": {\n    \"c\": null,\n    \"d\": true\n  }\n}");
        same("a.yaml", "a: 1\nb:\n  - x\n  - \"true\"\n  - \"two: parts\"\nc: &one\n  d: ~\ne: *one");
        same("a.toml", "title = \"T\"\n[a]\n  n = 1\n  \"b c\" = [\n    1,\n    2\n  ]\n  [a.d]\n    e = 2020-01-01");
        same("a.ini", "[s]\n  a = b c");
        same("a.xml", "<r id=\"1\">\n  <a>x &amp; y</a>\n  <b/>\n  <c d=\"e\"/>\n</r>");
        let plist = "<plist><dict><key>a</key><integer>5</integer><key>b</key><array><true/><string>x</string></array></dict></plist>";
        let mut v = view(plist, "a.plist");
        v.fold_all(true);
        assert_eq!(
            code(&v),
            "<dict>\n  <key>a</key> <integer>5</integer>\n  <key>b</key> <array>\n    <true/>\n    <string>x</string>\n  </array>\n</dict>"
        );
        v.fold_all(false);
        assert_eq!(code(&v), "<dict>\n  <key>a</key> <integer>5</integer>\n  <key>b</key> <array>…</array>\n</dict>");
    }

    #[test]
    fn a_closed_part_shows_what_is_in_it() {
        let mut v = view(r#"{"a": {"n": 1, "s": "x", "m": {}}, "b": [1, 2]}"#, "a.json");
        v.fold_all(false);
        assert_eq!(code(&v), "{\n  \"a\": { \"n\": 1, \"s\": \"x\", … },\n  \"b\": [1, 2]\n}");
        v.fold(v.data.top, false, false);
        assert_eq!(v.rows.len(), 1);
        v.fold(v.data.top, true, false);
        assert_eq!(v.rows.len(), 4);
    }

    #[test]
    fn an_attribute_is_found_in_its_element() {
        let mut v = view("<r><a id=\"7\"><b/></a><a id=\"8\"/></r>", "a.xml");
        find(&mut v, "8");
        assert_eq!((code(&v).as_str(), v.hits.len()), ("<r>\n  <a id=\"8\"/>\n</r>", 1));
    }

    fn paths(v: &TreeView) -> String {
        parts(v).iter().map(|&r| v.data.path(r as usize)).collect::<Vec<_>>().join(" ")
    }

    fn find(v: &mut TreeView, needle: &str) {
        v.search(needle);
        while v.waiting {
            v.poll();
            thread::yield_now();
        }
    }

    #[test]
    fn rows_stay_open_when_the_file_changes() {
        let mut old = view(r#"{"a": {"x": {"y": 1}}, "b": [{"c": 1}, {"d": 2}]}"#, "a.json");
        old.fold_all(false);
        for p in ["b", "b[1]"] {
            let at = (0..old.data.nodes().len()).find(|&i| old.data.path(i) == p).unwrap();
            old.press(at, false);
        }
        let mut new = view(r#"{"new": {"z": 1}, "a": {"x": {"y": 1}}, "b": [{"c": 1}, {"d": 3, "e": 4}]}"#, "a.json");
        new.fold_all(false);
        new.resume(&mut old);
        assert_eq!(paths(&new), "new a b b[0] b[1] b[1].d b[1].e");
        assert_eq!(new.place, "b[1]");
    }

    const SERVERS: &str = r#"{"servers": [{"host": "a", "tags": ["x"]}, {"host": "B1", "dev-ip": null}], "n": 1}"#;

    #[test]
    fn parts_open_and_close_in_place() {
        let mut v = view(SERVERS, "a.json");
        assert_eq!(paths(&v), "servers servers[0] servers[1] n");
        v.fold(parts(&v)[1] as usize, true, true);
        assert_eq!(paths(&v), "servers servers[0] servers[0].host servers[0].tags servers[0].tags[0] servers[1] n");
        v.fold(parts(&v)[0] as usize, false, false);
        assert_eq!(paths(&v), "servers n");
        v.fold(parts(&v)[0] as usize, true, false);
        assert_eq!(parts(&v).len(), 7);
        v.fold_all(true);
        assert_eq!(parts(&v).len(), 9);
        assert!(paths(&v).ends_with(r#"servers[1]["dev-ip"] n"#));
        let spliced = v.rows.clone();
        v.relist();
        assert_eq!(v.rows, spliced);
        v.pick(parts(&v)[4] as usize);
        v.fold_all(false);
        assert_eq!((paths(&v), &*v.place), ("servers n".into(), "servers"));
    }

    #[test]
    fn a_search_lists_matches_and_what_they_are_in() {
        let mut v = view(SERVERS, "a.json");
        find(&mut v, "b1");
        assert_eq!((paths(&v), v.summary()), ("servers servers[1] servers[1].host".into(), "1 match".into()));
        // A match that holds others is closed, and opens with all it has.
        find(&mut v, "SERVERS");
        assert_eq!(paths(&v), "servers");
        v.fold(parts(&v)[0] as usize, true, true);
        assert_eq!(parts(&v).len(), 8);
        find(&mut v, "nothing");
        assert!(v.rows.is_empty());
        v.search("");
        assert_eq!(paths(&v), "servers servers[0] servers[1] n");
    }

    #[test]
    fn matches_are_found_in_any_case_and_far_into_a_text() {
        assert_eq!(Needle::new("ÇAY").find("bir çay".as_bytes()), Some((4, 8)));
        assert_eq!(Needle::new("ab").find(b"xAAB"), Some((2, 4)));
        assert_eq!(Needle::new("long").find(b"lon"), None);
        let mut v = view(&format!("[\"{0}needle{0}\"]", "é".repeat(500)), "a.json");
        find(&mut v, "needle");
        let line = v.data.line(v.rows[1], false, Limit { most: 100, needle: &v.needle }).text;
        assert!(line.starts_with('…') && line.contains("needle") && line.ends_with('…'), "{line}");
    }

    #[test]
    fn parts_are_copied_as_json() {
        let d = data("a: [1, 0x1F, .5, yes]\n\"q\\\"\": {t: 2026-12-29, n: ~, e: {}, b: True}\n", "a.yaml");
        assert_eq!(
            d.copy(1).split_whitespace().collect::<String>(),
            r#"{"a":[1,"0x1F",".5","yes"],"q\"":{"t":"2026-12-29","n":null,"e":{},"b":true}}"#
        );
        assert_eq!(d.copy(3), "1");
        for (v, is) in [("1", true), ("-0.5e3", true), ("01", false), ("+1", false), ("1.", false), ("1_0", false), ("inf", false), ("-", false)] {
            assert_eq!(is_json_number(v), is, "{v}");
        }
    }

    #[test]
    fn a_mistake_has_its_line_and_what_is_around_it() {
        let m = Mistake::new(b"one\ntwo\nthree x\nfour", 14, "why".into());
        assert_eq!((m.line, m.column, m.offset()), (3, 7, 6));
        assert_eq!(m.around[0], (1, "one".into()));
        assert_eq!(m.around[3], (4, "four".into()));
        let long = format!("{}x", "é".repeat(5_000));
        let m = Mistake::new(long.as_bytes(), 10_000, "why".into());
        assert_eq!((m.column, &m.around[0].1[m.offset() * 2..]), (5_001, "x"));
    }

    #[test]
    fn colours_and_links() {
        assert!(colour(b"#fff").is_some() && colour(b"#3b82f6cc").is_some());
        assert!(colour(b"#ffff0").is_none() && colour(b"fff").is_none() && colour(b"#ggg").is_none());
        assert!(link(b"https://a.b/c").is_some() && link(b"see https://a.b").is_none());
    }

    #[test]
    fn every_sample_is_read() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples");
        for (name, rows) in [
            ("deploy.yaml", 2),
            ("settings.toml", 4),
            ("app.ini", 3),
            ("sample.env", 3),
            ("feed.xml", 1),
            ("info.plist", 8),
            ("info-text.plist", 8),
            ("list.json", 2),
            ("log.jsonl", 2),
            ("object.json", 2),
        ] {
            let doc = Doc::open(Bytes::read(&dir.join(name)).unwrap(), name, 0, Mode::Text).unwrap();
            let d = Data::new(doc, name).unwrap();
            assert_eq!((&d.tree.error, d.nodes()[d.top].count()), (&None, rows), "{name}");
        }
        let text = |n: &str| data(&std::fs::read_to_string(dir.join(n)).unwrap(), n);
        assert!(text("broken.json").tree.error.is_some());
    }

    /// Damaged files end in a message. A trap in the core would be an error of `Data::new`.
    #[test]
    fn damaged_samples_do_not_stop_the_core() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples");
        let read = |bytes: Vec<u8>, name: &str| {
            let d = Data::new(Doc::open(Bytes::Owned(bytes), name, 0, Mode::Text).unwrap(), name).unwrap_or_else(|e| panic!("{name}: {e}"));
            if let Some((at, why)) = &d.tree.error {
                Mistake::new(d.text(), *at, why.clone());
            }
            d.copy(0);
        };
        for name in [
            "deploy.yaml",
            "settings.toml",
            "app.ini",
            "sample.env",
            "app.properties",
            "feed.xml",
            "info.plist",
            "info-text.plist",
            "broken.json",
            "list.json",
        ] {
            let whole = std::fs::read(dir.join(name)).unwrap();
            for i in 0..whole.len() {
                read(whole[..i].to_vec(), name);
                for with in [0, b'"', b'{', b'\n', 0x7f, 0xff] {
                    let mut odd = whole.clone();
                    odd[i] = with;
                    read(odd, name);
                }
            }
        }
    }

    /// Run with `BENCH="a.json b.yaml"` and `--nocapture` to see how long each step takes.
    #[test]
    fn times() {
        for path in std::env::var("BENCH").unwrap_or_default().split_whitespace() {
            let at = std::time::Instant::now();
            let step = |what: &str, from: std::time::Instant| println!("{what:>10} {:>7.1} ms", from.elapsed().as_secs_f64() * 1e3);
            let doc = Doc::open(Bytes::read(Path::new(path)).unwrap(), path, 0, Mode::Text).unwrap();
            step("open", at);
            let at = std::time::Instant::now();
            let d = Data::new(doc, path).unwrap();
            step("tree", at);
            println!("{path}: {} nodes, cut {}, {:?}", d.nodes().len(), d.tree.cut, d.tree.error);
            let at = std::time::Instant::now();
            let flags = first_flags(&d);
            step("first", at);
            let mut v = TreeView::new(path.into(), d, None, flags, Vec::new(), true, Arc::new(|| {}));
            v.relist();
            let at = std::time::Instant::now();
            v.fold_all(true);
            step("expand", at);
            let at = std::time::Instant::now();
            find(&mut v, "user 1234");
            step("search", at);
            println!("{}", v.summary());
        }
    }
}
