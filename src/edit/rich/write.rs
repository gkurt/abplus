//! Puts a file together again from its own lines and the blocks that were edited. What was written is read again before it is taken.

use std::collections::HashMap;

use super::line::{self, Ways};
use super::read::{Doc, cells};
use super::tree::{ALERTS, Block, Kind, Node, Place, Run, Side, What, atoms, close, loosen, runs, same, tidy};

/// How far an attempt goes from what the file had.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Fresh {
    /// Only what was edited is written again.
    Edits,
    /// The empty lines between blocks, too.
    Gaps,
    /// The whole block.
    All,
}

/// A line of the new file, without what the lists and quotes around it add.
struct Out {
    text: String,
    /// The line of the old file that it is, inside so many lists and quotes.
    from: Option<(usize, usize)>,
}

impl Out {
    fn new(text: impl Into<String>) -> Out {
        Out { text: text.into(), from: None }
    }
}

fn outs(text: &str) -> Vec<Out> {
    text.split('\n').map(Out::new).collect()
}

struct Writer<'a> {
    doc: &'a Doc,
    old: HashMap<usize, &'a Block>,
    ways: Ways,
}

/// The text of the file `doc` with `blocks` in it. An error names the part that can't be written.
pub fn write(doc: &Doc, blocks: Vec<Block>) -> Result<String, String> {
    let mut old = HashMap::new();
    collect(&doc.blocks, &mut old);
    let mut blocks = tidy(blocks);
    if blocks.is_empty() && doc.blocks.is_empty() {
        return Ok(doc.text.clone());
    }
    // Front matter is only that at the start.
    if let Some(i) = blocks.iter().position(|b| matches!(b.node, Node::Source { kind: Kind::Front, .. })) {
        blocks[..=i].rotate_right(1);
    }
    own(&mut blocks, &old);
    let edited = edited_names(&blocks, &old);
    let w = Writer { doc, ways: ways(doc, &blocks), old };
    w.settle(&mut blocks);
    let mut fresh = vec![Fresh::Edits; blocks.len()];
    let meant = |blocks: &[Block]| -> Vec<(usize, Block)> {
        blocks.iter().enumerate().flat_map(|(i, b)| w.meant(b, i == 0).into_iter().map(move |b| (i, b))).collect()
    };
    let mut want = meant(&blocks);
    let (mut trouble, mut steps) = (0, HashMap::<usize, usize>::new());
    // The trouble is most often between two blocks, then in the one itself, and last in those around it.
    let most = 4 * blocks.len().min(20) + 4;
    for _ in 0..most {
        let text = w.file(&blocks, &fresh);
        let got = Doc::read(text.clone());
        let right = |(i, b): &(usize, Block), got: &Block| same(&b.node, &got.node, !(edited && w.kept(&blocks[*i]).is_some()));
        let bad = want.iter().zip(&got.blocks).position(|(a, b)| !right(a, b));
        let Some(bad) = bad.or((want.len() != got.blocks.len()).then(|| want.len().min(got.blocks.len()))) else { return Ok(text) };
        trouble = want.get(bad).map_or(blocks.len().saturating_sub(1), |w| w.0);
        let step = steps.entry(trouble).or_default();
        *step += 1;
        let (around, to) = match step {
            1 => (0..=1, Fresh::Gaps),
            2 => (0..=0, Fresh::All),
            3 => (0..=1, Fresh::All),
            4 => (0..=2, Fresh::All),
            5 if blocks.get(trouble).is_some_and(|b| !b.node.children().is_empty()) => {
                loosen(&mut blocks[trouble].node);
                blocks = tidy(blocks);
                want = meant(&blocks);
                (0..=0, Fresh::All)
            }
            _ => (0..=0, Fresh::All),
        };
        if *step > 5 {
            break;
        }
        let first = if *step == 4 { trouble.saturating_sub(1) } else { trouble };
        for i in around {
            if let Some(f) = fresh.get_mut(first + i) {
                *f = (*f).max(to);
            }
        }
    }
    Err(name(blocks.get(trouble)))
}

fn name(block: Option<&Block>) -> String {
    let text = block.map(|b| words(&b.node)).unwrap_or_default();
    let start: String = text.trim().chars().take(40).collect();
    format!("the part that starts with “{start}” can't be written as Markdown. Change it, or undo the last edit")
}

fn words(node: &Node) -> String {
    let line = |t: &[Run]| t.iter().filter_map(|r| if let What::Text(t) = &r.what { Some(&**t) } else { None }).collect::<String>();
    match node {
        Node::Text(t) | Node::Heading(_, t) => line(t),
        Node::Code { text, .. } | Node::Source { text, .. } => text.lines().next().unwrap_or_default().to_owned(),
        Node::Table { rows, .. } => rows.iter().flatten().map(|c| line(c)).find(|t| !t.is_empty()).unwrap_or_default(),
        Node::Rule => "---".into(),
        _ => node.children().first().map(|b| words(&b.node)).unwrap_or_default(),
    }
}

fn collect<'a>(blocks: &'a [Block], to: &mut HashMap<usize, &'a Block>) {
    for b in blocks {
        if let Some(id) = b.id {
            to.insert(id, b);
        }
        collect(b.node.children(), to);
    }
}

/// A block that was split leaves two that say they are the old one. The one that has not changed is it, or the first.
fn own(blocks: &mut [Block], old: &HashMap<usize, &Block>) {
    fn claim(blocks: &[Block], old: &HashMap<usize, &Block>, at: &mut usize, claims: &mut HashMap<usize, (bool, usize)>) {
        for b in blocks {
            *at += 1;
            if let Some((id, o)) = b.id.and_then(|id| Some((id, old.get(&id)?)))
                && same_kind(&o.node, &b.node)
            {
                let whole = same(&b.node, &o.node, true);
                let best = claims.entry(id).or_insert((whole, *at));
                if whole && !best.0 {
                    *best = (true, *at);
                }
            }
            claim(b.node.children(), old, at, claims);
        }
    }
    fn settle(blocks: &mut [Block], at: &mut usize, claims: &HashMap<usize, (bool, usize)>) {
        for b in blocks {
            *at += 1;
            b.id = b.id.filter(|id| claims.get(id).is_some_and(|c| c.1 == *at));
            if let Node::Quote(_, all) | Node::List { items: all, .. } | Node::Item { blocks: all, .. } = &mut b.node {
                settle(all, at, claims);
            }
        }
    }
    let mut claims = HashMap::new();
    claim(blocks, old, &mut 0, &mut claims);
    settle(blocks, &mut 0, &claims);
}

fn same_kind(a: &Node, b: &Node) -> bool {
    match (a, b) {
        (Node::List { start: a, .. }, Node::List { start: b, .. }) => a.is_some() == b.is_some(),
        _ => std::mem::discriminant(a) == std::mem::discriminant(b),
    }
}

/// Whether the addresses of links or the footnotes were edited, so that they mean something else where they are used.
fn edited_names(blocks: &[Block], old: &HashMap<usize, &Block>) -> bool {
    blocks.iter().any(|b| {
        let names = matches!(b.node, Node::Source { kind: Kind::Links | Kind::Note, .. });
        let was = b.id.and_then(|id| old.get(&id));
        names && was.is_none_or(|o| !same(&o.node, &b.node, true)) || edited_names(b.node.children(), old)
    })
}

/// The way that the file writes things, as its first ones are.
fn ways(doc: &Doc, now: &[Block]) -> Ways {
    let mut out = Ways { bullet: '-', em: '*', strong: '*', fence: '`', rule: "---".into(), spaces: false, names: String::new() };
    let mut set = [false; 6];
    fn names(blocks: &[Block], to: &mut String) {
        for b in blocks {
            if let Node::Source { kind: Kind::Links | Kind::Note, text } = &b.node {
                *to += text;
                *to += "\n\n";
            }
            names(b.node.children(), to);
        }
    }
    names(now, &mut out.names);
    let mut look = |b: &Block, first: &str, source: &dyn Fn() -> String| match &b.node {
        Node::List { start: None, .. } if !set[0] => {
            if let Some(c) = first.trim_start().chars().next().filter(|c| "-*+".contains(*c)) {
                (out.bullet, set[0]) = (c, true);
            }
        }
        Node::Code { .. } if !set[1] => {
            if let Some(c) = first.trim_start().chars().next().filter(|c| "`~".contains(*c)) {
                (out.fence, set[1]) = (c, true);
            }
        }
        Node::Rule if !set[2] => (out.rule, set[2]) = (first.trim().to_owned(), true),
        Node::Text(t) if !(set[3] && set[4] && set[5]) => {
            let source = source();
            let sign = |on: fn(&Run) -> bool, n: usize| {
                t.iter()
                    .any(on)
                    .then(|| ['*', '_'].into_iter().filter_map(|c| Some((source.find(&c.to_string().repeat(n))?, c))).min().map(|f| f.1))
                    .flatten()
            };
            if let Some(c) = sign(|r| r.marks.strong && !r.marks.em, 2).filter(|_| !set[3]) {
                (out.strong, set[3]) = (c, true);
            }
            if let Some(c) = sign(|r| r.marks.em && !r.marks.strong, 1).filter(|_| !set[4] && !t.iter().any(|r| r.marks.strong)) {
                (out.em, set[4]) = (c, true);
            }
            if t.iter().any(|r| r.what == What::Break) && !set[5] {
                (out.spaces, set[5]) = (source.contains("  \n"), true);
            }
        }
        _ => {}
    };
    type Look<'a> = dyn FnMut(&Block, &str, &dyn Fn() -> String) + 'a;
    fn walk(doc: &Doc, blocks: &[Block], look: &mut Look) {
        for b in blocks {
            if let Some(id) = b.id {
                let l = doc.lines[id];
                look(b, &doc.inside(l.first, l.level), &|| doc.source(id));
            }
            walk(doc, b.node.children(), look);
        }
    }
    walk(doc, &doc.blocks, &mut look);
    out
}

/// What is around a block that is written.
#[derive(Clone, Copy)]
struct Around {
    fresh: Fresh,
    /// The sign of a list right before, which this one may not have.
    not: Option<char>,
    /// It starts an item of a list.
    first: bool,
}

impl Writer<'_> {
    /// The block of the file that `b` still is, unchanged.
    fn kept(&self, b: &Block) -> Option<usize> {
        let id = b.id?;
        let old = self.old.get(&id)?;
        same(&b.node, &old.node, true).then_some(id)
    }

    /// Changes the little that no Markdown can say: bold that starts with a space, or a text that starts with a tag of HTML.
    fn settle(&self, blocks: &mut [Block]) {
        for b in blocks {
            if self.kept(b).is_some() {
                continue;
            }
            match &mut b.node {
                Node::Quote(_, all) | Node::List { items: all, .. } | Node::Item { blocks: all, .. } => self.settle(all),
                Node::Heading(_, t) => self.settle_line(t, Place::Heading),
                Node::Table { rows, .. } => rows.iter_mut().flatten().for_each(|c| self.settle_line(c, Place::Cell)),
                Node::Text(t) => {
                    self.settle_line(t, Place::Text);
                    let html = matches!(t.first(), Some(Run { what: What::Raw(r), .. }) if r.starts_with('<'));
                    if html && line::write(t, Place::Text, &self.ways).is_none() {
                        b.node = Node::Source { kind: Kind::Html, text: line::plain(t, &self.ways) };
                    }
                }
                _ => {}
            }
        }
    }

    fn settle_line(&self, text: &mut Vec<Run>, place: Place) {
        if text.is_empty() || line::write(text, place, &self.ways).is_some() {
            return;
        }
        let mut all = atoms(text);
        let was = all.clone();
        for (i, a) in all.iter_mut().enumerate() {
            let other = |j: Option<usize>| j.and_then(|j| was.get(j)).is_some_and(|b| b.marks != was[i].marks);
            if matches!(a.what, What::Text(c) if c.is_whitespace()) && !a.marks.code && (other(i.checked_sub(1)) || other(Some(i + 1))) {
                (a.marks.strong, a.marks.em, a.marks.strike) = (false, false, false);
            }
        }
        *text = runs(all);
    }

    /// A block as it will be read. Source that was edited can turn out to be something else.
    fn meant(&self, b: &Block, first: bool) -> Vec<Block> {
        let all = |blocks: &[Block]| blocks.iter().flat_map(|b| self.meant(b, false)).collect();
        let node = match &b.node {
            Node::Source { kind, text } if self.kept(b).is_none() || *kind == Kind::Front && !first => {
                return if first && *kind == Kind::Front { Doc::read(text.clone() + "\n") } else { Doc::part(text.clone()) }.blocks;
            }
            Node::Quote(k, a) => Node::Quote(*k, all(a)),
            Node::List { start, tight, items } => Node::List { start: *start, tight: *tight, items: all(items) },
            Node::Item { checked, blocks } => Node::Item { checked: *checked, blocks: all(blocks) },
            _ => return vec![b.clone()],
        };
        tidy(vec![Block { id: b.id, node }])
    }

    fn file(&self, blocks: &[Block], fresh: &[Fresh]) -> String {
        let count = self.doc.line_count();
        let mut out = Vec::new();
        let mut sign = None;
        for (i, b) in blocks.iter().enumerate() {
            let before = i.checked_sub(1).map(|j| &blocks[j]);
            let same_gap = fresh[i] == Fresh::Edits;
            self.gap(&mut out, &self.doc.blocks, before, b, 0, (0, count), same_gap, false);
            let around = Around { fresh: fresh[i], not: sign, first: false };
            let lines = self.block(b, around);
            sign = list_sign(b, &lines);
            out.extend(lines);
        }
        let end = self.doc.blocks.last().and_then(|b| b.id).map_or(0, |id| self.doc.lines[id].end);
        if blocks.is_empty() {
            return String::new();
        }
        if self.doc.blocks.is_empty() {
            out.push(Out::new(""));
        } else {
            out.extend((end..count).map(|l| self.old_line(l, 0)));
        }
        out.into_iter().map(|l| l.text).collect::<Vec<_>>().join("\n")
    }

    fn old_line(&self, line: usize, level: usize) -> Out {
        Out { text: self.doc.inside(line, level), from: Some((line, level)) }
    }

    /// The lines between two blocks. They stay when the same two were beside each other in `old`, whose lines are `area`.
    #[allow(clippy::too_many_arguments)]
    fn gap(&self, out: &mut Vec<Out>, old: &[Block], before: Option<&Block>, b: &Block, level: usize, area: (usize, usize), keep: bool, tight: bool) {
        let at = |b: &Block| old.iter().position(|o| o.id.is_some() && o.id == b.id);
        let lines = |b: &Block| b.id.map(|id| self.doc.lines[id]);
        let here = at(b);
        let was = match before {
            None => here.filter(|i| *i == 0).and(lines(b)).map(|l| (area.0, l.first)),
            Some(a) => at(a).zip(here).filter(|(i, j)| i + 1 == *j).and(lines(a).zip(lines(b))).map(|(a, b)| (a.end, b.first)),
        };
        if let Some((from, to)) = was.filter(|_| keep) {
            return out.extend((from..to).map(|l| self.old_line(l, level)));
        }
        if before.is_some_and(|a| !tight || !close(&a.node, &b.node)) {
            out.push(Out::new(""));
        }
    }

    fn inner(&self, blocks: &[Block], old: Option<&Block>, area: (usize, usize), level: usize, tight: bool, around: Around) -> Vec<Out> {
        let siblings = old.map_or(&[][..], |o| o.node.children());
        let keep = around.fresh == Fresh::Edits && old.is_some();
        let (mut out, mut sign) = (Vec::new(), None);
        for (i, b) in blocks.iter().enumerate() {
            self.gap(&mut out, siblings, i.checked_sub(1).map(|j| &blocks[j]), b, level, area, keep, tight);
            let lines = self.block(b, Around { not: sign, first: around.first && i == 0, ..around });
            sign = list_sign(b, &lines);
            out.extend(lines);
        }
        if let (true, Some(last), Some(was)) = (keep, blocks.last(), siblings.last())
            && last.id.is_some()
            && last.id == was.id
            && let Some(id) = was.id
        {
            out.extend((self.doc.lines[id].end..area.1).map(|l| self.old_line(l, level)));
        }
        out
    }

    fn block(&self, b: &Block, around: Around) -> Vec<Out> {
        let old = b.id.filter(|_| around.fresh < Fresh::All).and_then(|id| Some((id, *self.old.get(&id)?)));
        let lines = old.map(|(id, _)| self.doc.lines[id]);
        if let (Some(l), Some(_)) = (lines, self.kept(b)) {
            let all: Vec<Out> = (l.first..l.end).map(|i| self.old_line(i, l.level)).collect();
            let clashes = matches!(b.node, Node::List { .. }) && around.not.is_some() && list_sign(b, &all) == around.not;
            let gaps = around.fresh == Fresh::Gaps && !b.node.children().is_empty();
            if !clashes && !gaps {
                return all;
            }
        }
        let source = old.map(|(id, o)| (self.doc.source(id), &o.node));
        let source = source.as_ref().map(|(s, n)| (&**s, *n));
        let out = match &b.node {
            Node::Text(t) => outs(&self.line(t, Place::Text, source.map(|s| s.0))),
            Node::Heading(n, t) => outs(&self.heading(*n, t, source)),
            Node::Code { info, text } => outs(&self.code(info, text, source)),
            Node::Table { sides, rows } => outs(&self.table(sides, rows, source)),
            Node::Rule if around.first => outs("___"),
            Node::Rule => outs(&self.ways.rule),
            // White space at its start could put it into a list before it.
            Node::Source { text, .. } if around.fresh == Fresh::All => outs(text.trim_start_matches(' ')),
            Node::Source { text, .. } => outs(text),
            Node::Quote(alert, all) => return self.quote(*alert, all, old, around),
            Node::List { start, tight, items } => return self.list(*start, *tight, items, old, around),
            Node::Item { .. } => return Vec::new(),
        };
        let Some(l) = lines else { return out };
        // Lines that came out as they were keep what was before them.
        let was: Vec<Out> = (l.first..l.end).map(|i| self.old_line(i, l.level)).collect();
        let mut out = out;
        let start = out.iter().zip(&was).take_while(|(a, b)| a.text == b.text).count();
        let most = out.len().min(was.len()) - start;
        let end = out.iter().rev().zip(was.iter().rev()).take(most).take_while(|(a, b)| a.text == b.text).count();
        let (n, m) = (out.len(), was.len());
        out[..start].iter_mut().zip(&was).for_each(|(a, b)| a.from = b.from);
        out[n - end..].iter_mut().zip(&was[m - end..]).for_each(|(a, b)| a.from = b.from);
        out
    }

    fn line(&self, text: &[Run], place: Place, source: Option<&str>) -> String {
        if text.is_empty() {
            return String::new();
        }
        let patched = source.and_then(|s| line::patch(s, text, place, &self.ways));
        // The file is read again when it is whole, and that says what is wrong with this.
        patched.or_else(|| line::write(text, place, &self.ways)).unwrap_or_default()
    }

    fn heading(&self, level: u8, text: &[Run], old: Option<(&str, &Node)>) -> String {
        if let Some((source, Node::Heading(n, was))) = old
            && *n == level
        {
            // One without words has nowhere to put them.
            if !was.is_empty()
                && !text.is_empty()
                && let Some(s) = line::patch(source, text, Place::Heading, &self.ways)
            {
                return s;
            }
        }
        let sign = "#".repeat(level.into());
        if text.is_empty() {
            return sign;
        }
        // Written after its sign, as that decides what the text means.
        let written = |t: &str| t.strip_prefix(&sign).map(|t| t.trim_start_matches(' ').to_owned());
        let probe = line::write_heading(&sign, text, &self.ways);
        probe.as_deref().and_then(written).map_or_else(String::new, |t| format!("{sign} {t}"))
    }

    fn code(&self, info: &str, text: &str, old: Option<(&str, &Node)>) -> String {
        let fits = |s: &str| {
            let doc = Doc::part(s.to_owned());
            let want = Node::Code { info: info.into(), text: text.into() };
            matches!(&doc.blocks[..], [one] if same(&want, &one.node, true))
        };
        let body = if text.is_empty() { String::new() } else { format!("{text}\n") };
        if let Some((source, Node::Code { info: was, .. })) = old {
            let first = source.lines().next().unwrap_or_default();
            if first.trim_start().starts_with(['`', '~']) {
                let indent = &first[..first.len() - first.trim_start().len()];
                let sign = first.trim_start().chars().next().unwrap_or('`');
                let fence: String = first.trim_start().chars().take_while(|c| *c == sign).collect();
                let last =
                    source.lines().last().filter(|l| source.contains('\n') && l.trim().starts_with(&fence) && l.trim().chars().all(|c| c == sign));
                let last = last.map_or(format!("{indent}{fence}"), str::to_owned);
                let head = if was == info { first.to_owned() } else { format!("{indent}{fence}{info}") };
                let inside = body.split_inclusive('\n').map(|l| if l == "\n" { l.to_owned() } else { format!("{indent}{l}") }).collect::<String>();
                let all = format!("{head}\n{inside}{last}");
                if fits(&all) {
                    return all;
                }
            } else if info.is_empty() {
                let all = text.split('\n').map(|l| if l.is_empty() { String::new() } else { format!("    {l}") }).collect::<Vec<_>>().join("\n");
                if fits(&all) {
                    return all;
                }
            }
        }
        let sign = if info.contains('`') { '~' } else { self.ways.fence };
        let most = text.lines().map(|l| l.trim_start().chars().take_while(|c| *c == sign).count()).max().unwrap_or(0);
        let fence = sign.to_string().repeat(3.max(most + 1));
        let escaped: String = info.chars().flat_map(|c| if matches!(c, '\\' | '&') { vec!['\\', c] } else { vec![c] }).collect();
        [info, &escaped]
            .map(|i| format!("{fence}{i}\n{body}{fence}"))
            .into_iter()
            .find(|s| fits(s))
            .unwrap_or(format!("{fence}{info}\n{body}{fence}"))
    }

    fn quote(&self, alert: Option<usize>, all: &[Block], old: Option<(usize, &Block)>, around: Around) -> Vec<Out> {
        let area = old.map(|(id, _)| self.doc.lines[id]);
        let level = area.map_or(0, |l| l.level);
        let mut lines = Vec::new();
        let mut start = area.map_or(0, |l| l.first);
        if let Some(kind) = alert.and_then(|k| ALERTS.get(k)) {
            let was = old.filter(|(_, o)| matches!(o.node, Node::Quote(k, _) if k == alert)).and(area);
            let head = was.and_then(|l| (l.first..l.end).find(|i| self.doc.inside(*i, level + 1).trim_start().starts_with("[!")));
            match head {
                Some(h) => {
                    lines.extend((start..=h).map(|i| self.old_line(i, level + 1)));
                    start = h + 1;
                }
                None => lines.push(Out::new(format!("[!{}]", kind.to_uppercase()))),
            }
            let first = old.and_then(|(_, o)| o.node.children().first()?.id);
            let moved = head.is_none() || around.fresh > Fresh::Edits || all.first().is_some_and(|b| b.id.is_none() || b.id != first);
            if moved && all.first().is_some_and(|b| !close(&Node::Text(Vec::new()), &b.node)) {
                lines.push(Out::new(""));
            }
        }
        let inner = self.inner(all, old.map(|o| o.1), (start, area.map_or(0, |l| l.end)), level + 1, false, Around { first: false, ..around });
        lines.extend(inner);
        if lines.is_empty() {
            lines.push(Out::new(""));
        }
        let own = |l: &Out| l.from.filter(|(i, at)| *at == level + 1 && area.is_some_and(|a| (a.first..a.end).contains(i)));
        lines
            .into_iter()
            .map(|l| match own(&l) {
                Some((i, _)) => self.old_line(i, level),
                None if l.text.is_empty() => Out::new(">"),
                None => Out::new(format!("> {}", l.text)),
            })
            .collect()
    }

    /// What is before the text of an item: white space, the sign, more white space and the box of a task.
    fn marker(&self, id: usize) -> Marker {
        let l = self.doc.lines[id];
        let all = self.doc.before(l.first, l.level);
        let rest = all.trim_start();
        let indent = all[..all.len() - rest.len()].to_owned();
        let sign: String = rest.chars().take_while(|c| !c.is_whitespace()).collect();
        let after = &rest[sign.len()..];
        let gap = after.len() - after.trim_start().len();
        Marker { indent, gap: after[..gap].to_owned(), task: after[gap..].to_owned(), sign }
    }

    fn list(&self, start: Option<u64>, tight: bool, items: &[Block], old: Option<(usize, &Block)>, around: Around) -> Vec<Out> {
        let siblings = old.map_or(&[][..], |o| o.1.node.children());
        let markers: HashMap<usize, Marker> = siblings.iter().filter_map(|i| Some((i.id?, self.marker(i.id?)))).collect();
        let first = siblings.first().and_then(|i| i.id).and_then(|id| markers.get(&id));
        let was_tight = matches!(old, Some((_, Block { node: Node::List { tight: true, .. }, .. })));
        let around = if old.is_some() && was_tight != tight { Around { fresh: around.fresh.max(Fresh::Gaps), ..around } } else { around };
        let mut sign = first.and_then(|m| m.sign.chars().next_back()).filter(|c| ".)".contains(*c) == start.is_some());
        let usual = if start.is_some() { '.' } else { self.ways.bullet };
        let mut end = sign.take().unwrap_or(usual);
        if Some(end) == around.not {
            end = match end {
                '.' => ')',
                ')' => '.',
                '-' => '*',
                _ => '-',
            };
        }
        let numbers: Vec<u64> = siblings.iter().filter_map(|i| markers.get(&i.id?)?.sign.trim_end_matches(['.', ')']).parse().ok()).collect();
        let from = start.unwrap_or(0);
        let all_same = numbers.len() > 1 && numbers.iter().all(|n| *n == numbers[0]);
        let counts = numbers.windows(2).all(|n| n[1] == n[0] + 1);
        let (mut out, mut number) = (Vec::new(), from);
        let area = old.map_or((0, 0), |(id, _)| (self.doc.lines[id].first, self.doc.lines[id].end));
        let level = old.map_or(0, |(id, _)| self.doc.lines[id].level);
        for (i, item) in items.iter().enumerate() {
            let Node::Item { checked, blocks } = &item.node else { continue };
            let keep = around.fresh == Fresh::Edits && old.is_some();
            if i > 0 {
                let mut gap = Vec::new();
                self.gap(&mut gap, siblings, items.get(i - 1), item, level, area, keep, false);
                let kept = gap.iter().any(|g| g.from.is_some());
                if kept || !tight {
                    out.extend(gap);
                }
            }
            let own = item.id.and_then(|id| Some((id, markers.get(&id)?)));
            if i > 0 && !all_same {
                number += 1;
            }
            if let (Some((_, m)), true, false) = (own, i > 0, counts || all_same) {
                number = m.sign.trim_end_matches(['.', ')']).parse().ok().unwrap_or(number);
            }
            let sign = if start.is_some() { format!("{}{end}", number.min(999_999_999)) } else { end.to_string() };
            let like = own.map(|o| o.1).or(first);
            let plain = |s: &String| s.chars().all(|c| c == ' ');
            let task = match checked {
                None => String::new(),
                Some(on) => {
                    let was = own.map(|o| &*o.1.task).filter(|t| t.starts_with('[') && t[1..].starts_with([' ']) != *on);
                    was.map_or_else(|| if *on { "[x] ".into() } else { "[ ] ".into() }, str::to_owned)
                }
            };
            let marker = Marker {
                indent: like.map(|m| m.indent.clone()).filter(plain).unwrap_or_default(),
                gap: like.map(|m| m.gap.clone()).filter(|g| plain(g) && (1..5).contains(&g.len())).unwrap_or(" ".into()),
                task,
                sign,
            };
            let wide = |m: &Marker| m.indent.len() + m.sign.len() + m.gap.len();
            let as_was = own.filter(|(_, m)| m.sign == marker.sign && m.task == marker.task);
            let as_wide = own.filter(|(_, m)| as_was.is_some() || wide(m) == wide(&marker) && plain(&m.indent) && plain(&m.gap));
            let was = own.and_then(|(id, _)| self.old.get(&id).copied());
            let lines = own.map(|(id, _)| self.doc.lines[id]);
            if as_was.is_some()
                && around.fresh == Fresh::Edits
                && let (Some(_), Some(l)) = (self.kept(item), lines)
            {
                out.extend((l.first..l.end).map(|i| self.old_line(i, level)));
                continue;
            }
            let area = lines.map_or((0, 0), |l| (l.first, l.end));
            let mut inner = self.inner(blocks, was, area, level + 1, tight, Around { first: true, ..around });
            // The box of a task needs a line of text, which can be empty.
            let alone = checked.is_some() && blocks.first().is_some_and(|b| !matches!(b.node, Node::Text(_)));
            let has_line = inner.first().is_some_and(|l| l.text.is_empty());
            if inner.is_empty() || alone && !has_line {
                inner.insert(0, Out::new(""));
                if alone && !tight {
                    inner.insert(0, Out::new(""));
                }
            }
            for (i, line) in inner.into_iter().enumerate() {
                let old = line.from.filter(|(l, at)| *at == level + 1 && (area.0..area.1).contains(l)).map(|f| f.0);
                let fits = if i == 0 { as_was.is_some() && old == Some(area.0) } else { as_wide.is_some() && old.is_some_and(|l| l != area.0) };
                out.push(match old.filter(|_| fits) {
                    Some(l) => self.old_line(l, level),
                    None if i == 0 => {
                        let text = format!("{}{}{}{}{}", marker.indent, marker.sign, marker.gap, marker.task, line.text);
                        Out::new(if line.text.is_empty() { text.trim_end().to_owned() } else { text })
                    }
                    None if line.text.is_empty() => Out::new(""),
                    None => Out::new(format!("{}{}", " ".repeat(wide(&marker)), line.text)),
                });
            }
        }
        out
    }

    fn table(&self, sides: &[Side], rows: &[Vec<Vec<Run>>], old: Option<(&str, &Node)>) -> String {
        if let Some((source, Node::Table { sides: s, rows: r })) = old
            && s.len() == sides.len()
            && let Some(text) = self.patch_table(source, s, r, sides, rows)
        {
            return text;
        }
        let cells: Vec<Vec<String>> = rows.iter().map(|r| r.iter().map(|c| self.line(c, Place::Cell, None)).collect()).collect();
        let wide = widths(&cells, sides.len());
        let mut out: Vec<String> = cells.iter().map(|r| row(r, &wide)).collect();
        out.insert(1.min(out.len()), rule(sides, &wide));
        out.join("\n")
    }

    /// The table with only the rows and cells written again that have changed.
    fn patch_table(&self, source: &str, old_sides: &[Side], old: &[Vec<Vec<Run>>], sides: &[Side], rows: &[Vec<Vec<Run>>]) -> Option<String> {
        let lines: Vec<&str> = source.split('\n').collect();
        if lines.len() != old.len() + 1 {
            return None;
        }
        let line_of = |i: usize| if i == 0 { lines[0] } else { lines[i + 1] };
        // Columns that are as wide in every row stay so.
        let even = lines.iter().all(|l| l.chars().count() == lines[0].chars().count());
        let bars = |l: &str| {
            let mut slash = false;
            let is_bar = |c: char| {
                let bar = c == '|' && !slash;
                slash = c == '\\' && !slash;
                bar
            };
            l.char_indices().scan(is_bar, |f, (i, c)| Some(f(c).then_some(i))).flatten().collect::<Vec<_>>()
        };
        let head = bars(lines[0]);
        let framed = lines[0].trim_start().starts_with('|') && lines[0].trim_end().ends_with('|') && head.len() == sides.len() + 1;
        let wide: Vec<usize> = if even && framed {
            head.windows(2).map(|w| lines[0][w[0] + 1..w[1]].chars().count().saturating_sub(2)).collect()
        } else {
            vec![0; sides.len()]
        };
        let equal = |a: &[Vec<Run>], b: &[Vec<Run>]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a == b);
        let (mut out, mut at) = (Vec::new(), 0);
        for (i, r) in rows.iter().enumerate() {
            if let Some(j) = (at..old.len()).find(|j| equal(&old[*j], r) && (i == 0) == (*j == 0)) {
                out.push(line_of(j).to_owned());
                at = j + 1;
                continue;
            }
            let j = if rows.len() == old.len() { Some(i) } else { None };
            let patched = j.and_then(|j| {
                at = at.max(j + 1);
                self.patch_row(line_of(j), j == 0, &old[j], r, &wide)
            });
            out.push(patched.unwrap_or_else(|| {
                let cells: Vec<String> = r.iter().map(|c| self.line(c, Place::Cell, None)).collect();
                row(&cells, &wide)
            }));
        }
        out.insert(1.min(out.len()), if sides == old_sides { lines[1].to_owned() } else { rule(sides, &wide) });
        let text = out.join("\n");
        let doc = Doc::part(format!("{text}\n\n{}", self.ways.names));
        let want = Node::Table { sides: sides.to_vec(), rows: rows.to_vec() };
        doc.blocks.first().is_some_and(|b| same(&want, &b.node, true)).then_some(text)
    }

    fn patch_row(&self, line: &str, head: bool, old: &[Vec<Run>], new: &[Vec<Run>], wide: &[usize]) -> Option<String> {
        // The header needs a line under it to be one, and other rows need a header.
        let marks = "|---".repeat(old.len()) + "|";
        let names = "| a ".repeat(old.len()) + "|";
        let (whole, shift) =
            if head { (format!("{line}\n{marks}"), 0) } else { (format!("{names}\n{marks}\n{line}"), names.len() + marks.len() + 2) };
        let found = cells(&whole, true)?.into_iter().next_back()?;
        let mut out = line.to_owned();
        if found.len() != new.len() {
            return None;
        }
        for (i, ((_, range), cell)) in found.iter().zip(new).enumerate().rev() {
            if &old[i] == cell {
                continue;
            }
            let range = range.start.checked_sub(shift)?..range.end.checked_sub(shift)?;
            let was = line.get(range.clone())?;
            // An empty cell has no place that is known.
            if was.is_empty() {
                return None;
            }
            let text = self.line(cell, Place::Cell, Some(was));
            let now = text.chars().count();
            let room = line[range.end..].len() - line[range.end..].trim_start_matches(' ').len();
            let spare = (was.chars().count() + room).saturating_sub(now);
            let full = wide[i] > 0;
            let room_now = if full { spare.max(1) } else { room };
            out.replace_range(range.start..range.end + room, &format!("{text}{}", " ".repeat(room_now)));
        }
        Some(out)
    }
}

struct Marker {
    indent: String,
    sign: String,
    gap: String,
    task: String,
}

/// The sign of a list, when `b` is one.
fn list_sign(b: &Block, lines: &[Out]) -> Option<char> {
    let Node::List { .. } = b.node else { return None };
    let first = lines.first()?.text.trim_start();
    first.chars().find(|c| !c.is_ascii_digit())
}

/// How wide the columns of a new table are. Very wide ones are left as they come.
fn widths(cells: &[Vec<String>], count: usize) -> Vec<usize> {
    let mut out = vec![3; count];
    for r in cells {
        for (w, c) in out.iter_mut().zip(r) {
            *w = (*w).max(c.chars().count());
        }
    }
    if out.iter().sum::<usize>() > 110 { vec![0; count] } else { out }
}

fn row(cells: &[String], wide: &[usize]) -> String {
    let all = cells.iter().zip(wide).map(|(c, w)| format!(" {c:w$} |")).collect::<String>();
    format!("|{all}")
}

fn rule(sides: &[Side], wide: &[usize]) -> String {
    let all = sides.iter().zip(wide).map(|(s, w)| {
        let w = (*w).max(3);
        match s {
            Side::None => format!(" {} |", "-".repeat(w)),
            Side::Left => format!(" :{} |", "-".repeat(w - 1)),
            Side::Middle => format!(" :{}: |", "-".repeat(w - 2)),
            Side::Right => format!(" {}: |", "-".repeat(w - 1)),
        }
    });
    format!("|{}", all.collect::<String>())
}
