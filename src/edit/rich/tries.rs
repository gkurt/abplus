//! Random edits of Markdown files, which the tests save and read again.

use std::sync::Arc;

use super::read::Doc;
use super::tree::{Atom, Block, Image, Kind, Link, Marks, Node, Run, Side, What, atoms, runs, same, tidy};
use super::write::write;

/// Numbers that look random and are the same in every run.
pub struct Dice(pub u64);

impl Dice {
    pub fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) % n.max(1) as u64) as usize
    }
}

const WORDS: [&str; 46] = [
    "a",
    "word",
    " ",
    "  ",
    "*",
    "**",
    "_",
    "`",
    "``",
    "[",
    "]",
    "(b)",
    "<b>",
    "&amp;",
    "&",
    "\\",
    "~",
    "~~",
    "$x$",
    "#",
    "# ",
    "- ",
    "1. ",
    "> ",
    "|",
    "!",
    "![",
    "ş",
    "—",
    "🎈",
    "https://a.b/c_d",
    "www.x.y",
    "a@b.c",
    ":",
    "---",
    "===",
    "+ ",
    "snake_case",
    "[x] ",
    "[^1]",
    "\\\\",
    "\"q\"",
    "'",
    ".",
    ")",
    "日本",
];

fn blocks_in(blocks: &[Block]) -> usize {
    blocks.iter().map(|b| 1 + blocks_in(b.node.children())).sum()
}

/// Runs `f` on the list of blocks that has number `at`, with the place in it.
fn at_block(blocks: &mut Vec<Block>, at: &mut usize, f: &mut dyn FnMut(&mut Vec<Block>, usize)) -> bool {
    for i in 0..blocks.len() {
        if *at == 0 {
            f(blocks, i);
            return true;
        }
        *at -= 1;
        if let Node::Quote(_, all) | Node::List { items: all, .. } | Node::Item { blocks: all, .. } = &mut blocks[i].node
            && at_block(all, at, f)
        {
            return true;
        }
    }
    false
}

fn change_line(text: &mut Vec<Run>, d: &mut Dice) {
    let mut all = atoms(text);
    let at = d.below(all.len() + 1);
    let to = (at + d.below(6)).min(all.len());
    match d.below(10) {
        0..=3 => {
            let marks = at.checked_sub(1).map_or(Marks::default(), |i| all[i].marks.clone());
            let word = WORDS[d.below(WORDS.len())];
            all.splice(at..at, word.chars().map(|c| Atom { marks: marks.clone(), what: What::Text(c) }));
        }
        4 | 5 => drop(all.drain(at..to)),
        6 => all.insert(at, Atom { marks: Marks::default(), what: What::Break }),
        7 => {
            let image = Image {
                src: ["a b.png", "x(1).png", "https://a.b/c.png?a=1&b=2"][d.below(3)].into(),
                alt: "a [b] *c*".into(),
                title: ["", "a \"t\""][d.below(2)].into(),
            };
            all.insert(at, Atom { marks: Marks::default(), what: What::Image(Arc::new(image)) });
        }
        _ => {
            let way = d.below(5);
            let link = Arc::new(Link {
                href: ["https://x.y/z", "a b.md", "#c", "x)(y", "d\\*e&amp;"][d.below(5)].into(),
                title: String::new(),
                bare: false,
            });
            for a in &mut all[at..to] {
                match way {
                    0 => a.marks.strong ^= true,
                    1 => a.marks.em ^= true,
                    2 => a.marks.strike ^= true,
                    3 => a.marks.code ^= true,
                    _ => a.marks.link = if a.marks.link.is_none() { Some(link.clone()) } else { None },
                }
            }
        }
    }
    *text = runs(all);
}

fn plain(text: &str) -> Vec<Run> {
    vec![Run { marks: Marks::default(), what: What::Text(text.into()) }]
}

fn new_block(d: &mut Dice) -> Block {
    let item = |t: &str, checked| Block { id: None, node: Node::Item { checked, blocks: vec![Block { id: None, node: Node::Text(plain(t)) }] } };
    let node = match d.below(9) {
        0 => Node::Heading(1 + d.below(6) as u8, plain("New # heading #")),
        1 => Node::Rule,
        2 => Node::Code { info: ["", "rust", "a b"][d.below(3)].into(), text: ["", "x\n\ny", "```\nz\n```", "  a\n", "\nb"][d.below(5)].into() },
        3 => Node::List { start: None, tight: true, items: vec![item("one", None), item("two", None)] },
        4 => Node::List { start: Some(d.below(3) as u64), tight: d.below(2) == 0, items: vec![item("one", None), item("- two", None)] },
        5 => Node::List { start: None, tight: true, items: vec![item("one", Some(true)), item("two", Some(false))] },
        6 => Node::Quote([None, Some(d.below(5))][d.below(2)], vec![Block { id: None, node: Node::Text(plain("quoted")) }]),
        7 => Node::Table { sides: vec![Side::None, Side::Right], rows: vec![vec![plain("a|b"), plain("c")], vec![plain("1"), Vec::new()]] },
        _ => Node::Text(plain(WORDS[d.below(WORDS.len())])),
    };
    Block { id: None, node }
}

/// One edit, as a person could make it.
pub fn change(blocks: &mut Vec<Block>, d: &mut Dice) {
    let count = blocks_in(blocks);
    if count == 0 || d.below(12) == 0 {
        let at = d.below(blocks.len() + 1);
        return blocks.insert(at, new_block(d));
    }
    let mut at = d.below(count);
    at_block(blocks, &mut at, &mut |all, i| {
        let is_item = matches!(all[i].node, Node::Item { .. });
        match d.below(10) {
            0 => drop(all.remove(i)),
            // The Return key leaves two blocks that say they are the old one.
            1 => {
                let mut twin = all[i].clone();
                if let Node::Text(t) | Node::Heading(_, t) = &mut twin.node {
                    let mut chars = atoms(t);
                    let half = d.below(chars.len() + 1);
                    let rest = chars.split_off(half);
                    *t = runs(chars);
                    if let Node::Text(t) | Node::Heading(_, t) = &mut all[i].node {
                        *t = runs(rest);
                    }
                }
                all.insert(i, twin);
            }
            2 if !is_item => all.insert(i, new_block(d)),
            3 if all.len() > 1 => {
                let j = d.below(all.len());
                all.swap(i, j);
            }
            4 if !is_item => {
                let inner = all[i].clone();
                all[i] = Block { id: None, node: Node::Quote(None, vec![inner]) };
            }
            _ => match &mut all[i].node {
                Node::Text(t) => {
                    if d.below(8) == 0 {
                        let t = std::mem::take(t);
                        all[i].node = Node::Heading(1 + d.below(6) as u8, t);
                    } else {
                        change_line(t, d);
                    }
                }
                Node::Heading(n, t) => {
                    if d.below(3) == 0 {
                        *n = 1 + d.below(6) as u8;
                    }
                    change_line(t, d);
                }
                Node::Quote(alert, _) => *alert = [None, Some(0), Some(4)][d.below(3)],
                Node::Code { info, text } => match d.below(3) {
                    0 => *info = ["", "js", "a`b"][d.below(3)].into(),
                    1 => *text += ["\nmore", "\n", "\n```", "\n\n  x"][d.below(4)],
                    _ => text.insert_str(0, ["x", "\n", "\t", "~~~\n"][d.below(4)]),
                },
                Node::List { start, tight, items } => match d.below(4) {
                    0 => *tight ^= true,
                    1 => *start = [None, Some(1), Some(7)][d.below(3)],
                    _ => {
                        let new = Node::Item { checked: None, blocks: vec![Block { id: None, node: Node::Text(plain("new item")) }] };
                        let at = d.below(items.len() + 1);
                        items.insert(at, Block { id: None, node: new });
                    }
                },
                Node::Item { checked, blocks } => {
                    if d.below(2) == 0 {
                        *checked = [None, Some(true), Some(false)][d.below(3)];
                    } else {
                        let at = d.below(blocks.len() + 1);
                        blocks.insert(at, new_block(d));
                    }
                }
                Node::Table { sides, rows } => match d.below(6) {
                    0 => {
                        let at = d.below(rows.len()) + 1;
                        rows.insert(at, vec![plain("new"); sides.len()]);
                    }
                    1 => {
                        let at = d.below(sides.len() + 1);
                        sides.insert(at, Side::Middle);
                        rows.iter_mut().for_each(|r| r.insert(at.min(r.len()), plain("|")));
                    }
                    2 if rows.len() > 1 => drop(rows.remove(d.below(rows.len()))),
                    _ => {
                        let (r, c) = (d.below(rows.len()), d.below(sides.len()));
                        if let Some(cell) = rows[r].get_mut(c) {
                            change_line(cell, d);
                        }
                    }
                },
                _ => {}
            },
        }
    });
}

/// Blocks that all say they are new.
fn fresh(blocks: &[Block]) -> Vec<Block> {
    let node = |n: &Node| match n {
        Node::Quote(k, all) => Node::Quote(*k, fresh(all)),
        Node::List { start, tight, items } => Node::List { start: *start, tight: *tight, items: fresh(items) },
        Node::Item { checked, blocks } => Node::Item { checked: *checked, blocks: fresh(blocks) },
        other => other.clone(),
    };
    blocks.iter().map(|b| Block { id: None, node: node(&b.node) }).collect()
}

/// An untouched file is the same file, also when all of it is written again.
pub fn untouched(text: &str) -> Result<(), String> {
    let doc = Doc::read(text.into());
    if write(&doc, doc.blocks.clone())? != text {
        return Err("an untouched file changes".into());
    }
    write(&doc, fresh(&doc.blocks)).map(|_| ()).map_err(|e| format!("written anew: {e}"))
}

/// Edits a file and saves it. What was not edited is as it was, line by line.
pub fn edited(text: &str, seed: u64, edits: usize) -> Result<String, String> {
    let doc = Doc::read(text.into());
    let mut blocks = doc.blocks.clone();
    let mut d = Dice(seed);
    for _ in 0..edits {
        change(&mut blocks, &mut d);
    }
    let out = write(&doc, blocks.clone())?;
    fn names(blocks: &[Block], to: &mut Vec<Option<usize>>) {
        for b in blocks {
            to.extend(matches!(b.node, Node::Source { kind: Kind::Links | Kind::Note, .. }).then_some(b.id));
            names(b.node.children(), to);
        }
    }
    let (mut old, mut new) = (Vec::new(), Vec::new());
    names(&doc.blocks, &mut old);
    names(&blocks, &mut new);
    // Links whose address is gone get one of their own.
    if old.iter().any(|id| !new.contains(id)) {
        return Ok(out);
    }
    // The blocks at the start and the end that are the same.
    let now = tidy(blocks);
    let kept = |a: &Block, b: &Block| a.id == b.id && same(&a.node, &b.node, true);
    let start = doc.blocks.iter().zip(&now).take_while(|(a, b)| kept(a, b)).count();
    let most = doc.blocks.len().min(now.len()) - start;
    let end = doc.blocks.iter().rev().zip(now.iter().rev()).take(most).take_while(|(a, b)| kept(a, b)).count();
    let lines = |id: Option<usize>| id.map(|id| doc.lines[id]);
    // An edit can leave a neighbour that has to be written in another way, such as two lists that would become one.
    let (start, end) = (start.saturating_sub(2), end.saturating_sub(2));
    let old: Vec<&str> = text.split('\n').collect();
    let new: Vec<&str> = out.split('\n').collect();
    if let Some(l) = start.checked_sub(1).and_then(|i| lines(doc.blocks[i].id))
        && old[..l.end] != new[..l.end.min(new.len())]
    {
        return Err(format!("the lines before the edit change:\n{out}"));
    }
    if let Some(l) = lines(doc.blocks.get(doc.blocks.len() - end).and_then(|b| b.id)).filter(|_| end > 0) {
        let count = old.len() - l.first;
        if new.len() < count || old[l.first..] != new[new.len() - count..] {
            return Err(format!("the lines after the edit change:\n{out}"));
        }
    }
    Ok(out)
}
