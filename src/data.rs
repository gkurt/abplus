//! JSON, YAML and other data and config files as a tree of keys and values that folds.
//! The Blood core reads the file (`core/tree.blood`), this keeps what is open and draws it.

use std::any::Any;
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Duration;

use rune::{Color, El, Icon, Key, KeyEvent, Mods, ScrollSpec, Tx, Waker, col, el, icon, row, text};
use rune_kit::syntax::{Syntax, SyntaxTheme};
use rune_kit::{Button, IconButton, Kit};

use crate::State;
use crate::core::{Doc, Node, NodeKind, Tree};
use crate::load::file_name;
use crate::pane::{Pane, PaneId, next_version};
use crate::view::{count, message, notice, thousands};
use crate::viewer::{Body, Make, Source, Viewer, extension};

const ROW: f32 = 22.0;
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

/// What was read, which a search on a worker reads too.
struct Data {
    doc: Arc<Doc>,
    /// The text, when it isn't the document's own bytes.
    own: Option<Vec<u8>>,
    tree: Tree,
    /// The node whose children are the first rows: the only document, or the list of them.
    top: usize,
}

impl Data {
    fn new(doc: Arc<Doc>, name: &str) -> Result<Data, String> {
        let own = match doc.text()? {
            Cow::Borrowed(_) => None,
            Cow::Owned(v) => Some(v),
        };
        let tree = Tree::read(own.as_deref().unwrap_or(doc.file()), name)?;
        let top = if tree.nodes.first().is_some_and(|n| n.count() == 1) { 1 } else { 0 };
        Ok(Data { doc, own, tree, top })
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
        for i in self.above(node).into_iter().chain([node]) {
            let n = &self.nodes()[i];
            if n.in_list() {
                out += &format!("[{}]", n.key_at);
                continue;
            }
            let key = String::from_utf8_lossy(self.key(n));
            let plain =
                !key.is_empty() && !key.starts_with(|c: char| c.is_ascii_digit()) && key.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$');
            if n.attribute() {
                out += &format!("[\"@{key}\"]");
            } else if plain {
                out += if out.is_empty() { "" } else { "." };
                out += &key;
            } else {
                out.push('[');
                quote(&key, &mut out);
                out.push(']');
            }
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

fn is_json_number(v: &str) -> bool {
    let u = v.strip_prefix('-').unwrap_or(v).as_bytes();
    let whole = u.iter().take_while(|b| b.is_ascii_digit()).count();
    // Rust reads more than JSON does, but not the other way round.
    whole > 0 && (whole == 1 || u[0] != b'0') && u.get(whole) != Some(&b'_') && !v.ends_with('.') && !v.contains(".e") && v.parse::<f64>().is_ok()
}

fn quote(v: &str, out: &mut String) {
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
fn list(nodes: &[Node], flags: &[u8], searching: bool, from: usize, to: usize, mut free: usize, out: &mut Vec<u32>) {
    let mut i = from;
    while i < to && out.len() < MAX_ROWS {
        let (n, f) = (&nodes[i], flags[i]);
        let end = n.end as usize;
        let choosy = searching && i >= free;
        if choosy && f & KEEP == 0 {
            i = end;
            continue;
        }
        out.push(i as u32);
        if f & OPEN == 0 {
            i = end;
            continue;
        }
        // A match that is itself a map shows everything in it.
        if choosy && f & HOLDS == 0 {
            free = end;
        }
        i += 1;
    }
}

/// The first two levels are open, less of large ones.
fn first_flags(d: &Data) -> Vec<u8> {
    let nodes = d.nodes();
    let mut flags = vec![0; nodes.len()];
    let mut top = d.top;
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
            hits.push(i as u32);
            flags[i] |= KEEP;
            for &o in open.iter().rev() {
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
    list(nodes, &flags, true, from, to, from, &mut rows);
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
    list(data.nodes(), &flags, false, from, to, from, &mut rows);
    let folds = data.nodes()[from..to].iter().any(|n| n.count() > 0);
    Ok(Box::new(move |waker| Box::new(TreeView::new(path, data, mistake, flags, rows, folds, waker))))
}

struct TreeView {
    path: PathBuf,
    data: Arc<Data>,
    mistake: Option<Mistake>,
    flags: Vec<u8>,
    /// The nodes listed, in order.
    rows: Vec<u32>,
    folds: bool,
    /// Differs for every list of rows.
    version: u64,
    /// The key of what scrolls the rows.
    key: String,
    picked: Option<usize>,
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
            rows,
            folds,
            version,
            key: format!("data-rows-{version}"),
            picked: None,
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
        let mut picked = None;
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
        let (from, to) = self.data.range();
        self.rows.clear();
        list(self.data.nodes(), &self.flags, self.searching(), from, to, from, &mut self.rows);
        self.version = next_version();
    }

    /// Opens or closes a row, with all it holds if `all`.
    fn fold(&mut self, node: usize, open: bool, all: bool) {
        let n = self.data.nodes()[node];
        if n.count() == 0 {
            return;
        }
        let end = n.end as usize;
        for i in node..if all { end } else { node + 1 } {
            if self.data.nodes()[i].count() > 0 {
                self.flags[i] = if open { self.flags[i] | OPEN } else { self.flags[i] & !OPEN };
            }
        }
        if self.rows.len() >= MAX_ROWS {
            return self.relist();
        }
        let Ok(at) = self.rows.binary_search(&(node as u32)) else { return };
        let after = at + self.rows[at..].partition_point(|&r| (r as usize) < end);
        let mut inside = Vec::new();
        if open {
            // Below a match, or in one, everything is listed.
            let free = if self.flags[node] & HOLDS == 0 { end } else { node };
            list(self.data.nodes(), &self.flags, self.searching(), node + 1, end, free, &mut inside);
        }
        self.rows.splice(at + 1..after, inside);
        self.rows.truncate(MAX_ROWS);
        self.version = next_version();
    }

    fn fold_all(&mut self, open: bool) {
        for (n, f) in self.data.nodes().iter().zip(&mut self.flags) {
            if n.count() > 0 {
                *f = if open { *f | OPEN } else { *f & !OPEN };
            }
        }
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

    /// Moves to row `at` and scrolls to it.
    fn go(&mut self, at: usize, tx: &mut Tx) {
        if let Some(&node) = self.rows.get(at.min(self.rows.len().saturating_sub(1))) {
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
        if let Ok(row) = self.rows.binary_search(&(node as u32)) {
            self.go(row, tx);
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
            return message(if self.searching() { "No keys or values match." } else { "There is nothing in this file." }, k);
        }
        let ink = Ink::new(k);
        let mut out = col().key("data").w_full().grow(1.0).min_h(0.0).fill(k.c.bg_base);
        if self.data.tree.cut {
            out = out.child(notice("This file has more than a tree can hold, so its end is missing here.", k));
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
                    .virtual_rows_key_with(
                        self.rows.len(),
                        ROW,
                        move |s: &State, i, emit| {
                            let node = s.body::<TreeView>(id).and_then(|v| v.rows.get(i));
                            emit(&node.map_or(String::new(), u32::to_string));
                        },
                        move |s: &State, i| {
                            let v = s.body::<TreeView>(id);
                            v.and_then(|v| Some(v.row(id, *v.rows.get(i)? as usize, &ink))).unwrap_or_else(el)
                        },
                    )
                    .virtual_rows_version(self.version),
            ),
        );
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

    fn on_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        if self.mistake.is_some() {
            return false;
        }
        let at = self.picked.and_then(|p| self.rows.binary_search(&(p as u32)).ok());
        let page = 20;
        match &ev.key {
            Key::Command('g') => self.go_to_match(ev.mods.shift, tx),
            Key::Enter if self.searching() => self.go_to_match(ev.mods.shift, tx),
            Key::Command('c') if self.picked.is_some() => self.copy("value", tx),
            Key::Escape if self.picked.is_some() => self.picked = None,
            Key::Down => self.go(at.map_or(0, |i| i + 1), tx),
            Key::Up => self.go(at.map_or(0, |i| i.saturating_sub(1)), tx),
            Key::PageDown => self.go(at.unwrap_or(0) + page, tx),
            Key::PageUp => self.go(at.unwrap_or(0).saturating_sub(page), tx),
            Key::Home => self.go(0, tx),
            Key::End => self.go(usize::MAX, tx),
            Key::Left | Key::Right | Key::Enter => {
                let (Some(p), Some(at)) = (self.picked, at) else { return false };
                let (holds, open) = (self.data.nodes()[p].count() > 0, self.is_open(p));
                match ev.key {
                    Key::Right if holds && open => self.go(at + 1, tx),
                    Key::Right => self.fold(p, true, ev.mods.alt),
                    Key::Left if holds && open => self.fold(p, false, ev.mods.alt),
                    Key::Left => {
                        if let Some(row) = self.data.above(p).last().and_then(|&o| self.rows.binary_search(&(o as u32)).ok()) {
                            self.go(row, tx);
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
            (self.rows, self.hits) = (f.rows, f.hits);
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
            key: k.c.text_base,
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

    fn of(&self, kind: NodeKind) -> Color {
        match kind {
            NodeKind::Text => self.string,
            NodeKind::Number => self.number,
            NodeKind::Bool => self.word,
            NodeKind::Date => self.date,
            NodeKind::Alias => self.alias,
            NodeKind::Null | NodeKind::Data => self.muted,
            NodeKind::Map | NodeKind::List => self.key,
        }
    }
}

/// The start of a text, or the part around a match further on.
fn excerpt(bytes: &[u8], needle: &Needle, most: usize) -> String {
    let from = needle.find(bytes).map_or(0, |(at, _)| if at > most / 3 { at - 30 } else { 0 });
    // A character has up to four bytes, and one may be cut in two.
    let part = &bytes[from..bytes.len().min(from + most * 4)];
    let skip = part.iter().take(3).take_while(|&&b| from > 0 && b & 0xc0 == 0x80).count();
    let text = String::from_utf8_lossy(&part[skip..]);
    let mut out = String::from(if from > 0 { "…" } else { "" });
    let mut chars = text.chars();
    out.extend(chars.by_ref().take(most).map(|c| match c {
        '\n' => '⏎',
        c if c.is_control() => ' ',
        c => c,
    }));
    if chars.next().is_some() || from + part.len() < bytes.len() {
        out.push('…');
    }
    out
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

impl TreeView {
    fn row(&self, id: PaneId, node: usize, ink: &Ink) -> El {
        let n = &self.data.nodes()[node];
        let base = self.data.range().0;
        let depth = (n.depth() - self.data.nodes()[base].depth()).min(MAX_INDENT);
        let picked = self.picked == Some(node);
        let folds = n.count() > 0;
        let open = self.is_open(node);
        let mut out = row()
            .w_full()
            .h(ROW)
            .pl(4.0 + depth as f32 * INDENT)
            .pr(8.0)
            .gap(8.0)
            .center_y()
            .radius(4.0)
            .role("treeitem")
            .level(depth as u32 + 1)
            .focusable(false);
        out = if picked { out.fill(ink.picked) } else { out.hover_fill(ink.hover) };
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
        out = out.child(chevron);

        let key = if n.depth() == 1 && self.data.tree.format == "YAML" {
            format!("document {}", n.key_at + 1)
        } else if n.in_list() {
            n.key_at.to_string()
        } else {
            excerpt(self.data.key(n), &self.needle, 60)
        };
        let key = if n.attribute() {
            format!("@{key}")
        } else if key.is_empty() {
            "\"\"".into()
        } else {
            key
        };
        // A file that is a single value has no key.
        if node != self.data.top {
            let colour = if n.in_list() { ink.faint } else { ink.key };
            out = out.child(self.marked(key, picked, !n.in_list(), ink).key("key").font(ink.mono).color(colour));
        }
        if let Some(mark) = self.data.tree.mark(self.data.text(), node) {
            out = out.child(text(excerpt(mark, &Needle::new(""), 60)).key("mark").font(ink.small).color(ink.alias));
        }
        let bytes = self.data.value(n);
        let kind = n.kind();
        if n.holds() {
            let what = match (n.count(), kind) {
                (0, NodeKind::Map) => "{}".into(),
                (0, _) => "[]".into(),
                _ => holds(n),
            };
            if !open {
                out = out.child(text(what).key("count").font(ink.small).color(ink.muted));
                let hint = self.hint(node);
                if !hint.is_empty() {
                    out = out.child(text(hint).key("hint").font(ink.mono).color(ink.faint).truncate().grow(1.0).min_w(0.0));
                }
            }
        } else {
            if let Some(c) = colour(bytes) {
                out = out.child(swatch(c, ink.edge));
            }
            let shown = match kind {
                NodeKind::Null if bytes.is_empty() => "null".into(),
                NodeKind::Data => count(data_size(bytes), "byte"),
                NodeKind::Text if bytes.is_empty() => "\"\"".into(),
                _ => excerpt(bytes, &self.needle, ON_ROW),
            };
            let value = self.marked(shown, picked, true, ink).key("value").font(ink.mono).truncate().min_w(0.0);
            out = out.child(match link(bytes) {
                Some(url) => value.color(ink.link).href(url),
                None => value.color(ink.of(kind)),
            });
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

    /// Text with the match in it marked.
    fn marked(&self, shown: String, current: bool, look: bool, ink: &Ink) -> El {
        let found = if look && self.searching() { self.needle.find(shown.as_bytes()) } else { None };
        let found = found.filter(|&(a, b)| shown.is_char_boundary(a) && shown.is_char_boundary(b));
        let out = text(shown);
        match found {
            Some((a, b)) => out.text_highlight(Kit::neutral(ink.dark).find_highlight(a..b, current)),
            None => out,
        }
    }

    /// The first few values in a folded map, to tell the items of a list apart.
    fn hint(&self, node: usize) -> String {
        if self.data.nodes()[node].kind() != NodeKind::Map {
            return String::new();
        }
        let nodes = self.data.nodes();
        let parts = self.data.children(node).take(8).filter(|&i| !nodes[i].holds() && nodes[i].kind() != NodeKind::Null).take(3);
        let none = Needle::new("");
        parts
            .map(|i| format!("{}: {}", excerpt(self.data.key(&nodes[i]), &none, 24), excerpt(self.data.value(&nodes[i]), &none, 40)))
            .collect::<Vec<_>>()
            .join("  ")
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
            .child(text(place).key("path").font(k.ty.mono).color(k.c.text_muted).selectable(true).truncate_middle().grow(1.0).min_w(0.0))
            .children((!self.place.is_empty()).then(|| copy("path", "Copy path")))
            .child(copy("value", if n.holds() { "Copy as JSON" } else { "Copy value" }));
        let mut body = row().key("detail-value").w_full().gap(8.0);
        if let Some(c) = colour(bytes) {
            body = body.child(swatch(c, ink.edge).mt(4.0));
        }
        let shown = match n.kind() {
            NodeKind::Map | NodeKind::List => holds(n),
            NodeKind::Null if bytes.is_empty() => "null".into(),
            NodeKind::Text if bytes.is_empty() => "Empty text".into(),
            _ => {
                let part = &bytes[..bytes.len().min(IN_DETAIL)];
                String::from_utf8_lossy(part).trim_end_matches(char::REPLACEMENT_CHARACTER).to_owned()
            }
        };
        let colour = if n.holds() || bytes.is_empty() { k.c.text_muted } else { ink.of(n.kind()) };
        let value = text(shown).key("full").font(k.ty.mono).wrap_anywhere().grow(1.0).min_w(0.0);
        body = body.child(match link(bytes) {
            Some(url) => value.color(ink.link).href(url),
            None => value.color(colour).selectable(true),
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
        let digits = m.around.last().map_or(1, |l| l.0.to_string().len()) as f32 * 7.4;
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

    fn paths(v: &TreeView) -> String {
        v.rows.iter().map(|&r| v.data.path(r as usize)).collect::<Vec<_>>().join(" ")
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
        v.fold(v.rows[1] as usize, true, true);
        assert_eq!(paths(&v), "servers servers[0] servers[0].host servers[0].tags servers[0].tags[0] servers[1] n");
        v.fold(v.rows[0] as usize, false, false);
        assert_eq!(paths(&v), "servers n");
        v.fold(v.rows[0] as usize, true, false);
        assert_eq!(v.rows.len(), 7);
        v.fold_all(true);
        assert_eq!(v.rows.len(), 9);
        assert!(paths(&v).ends_with(r#"servers[1]["dev-ip"] n"#));
        let spliced = v.rows.clone();
        v.relist();
        assert_eq!(v.rows, spliced);
        v.pick(v.rows[4] as usize);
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
        v.fold(v.rows[0] as usize, true, true);
        assert_eq!(v.rows.len(), 8);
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
        let far = format!("{}needle{}", "é".repeat(500), "é".repeat(500));
        let cut = excerpt(far.as_bytes(), &Needle::new("needle"), 100);
        assert!(cut.starts_with('…') && cut.contains("needle") && cut.ends_with('…'), "{cut}");
        assert_eq!(excerpt(b"a\nb", &Needle::new(""), 9), "a⏎b");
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
