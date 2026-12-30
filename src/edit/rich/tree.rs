//! A Markdown document as blocks and runs of text, without the ways to write them.

use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    None,
    Left,
    Middle,
    Right,
}

/// What a block is that shows and stays as its source.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// The facts between lines of dashes at the start of a file.
    Front,
    Html,
    Math,
    Note,
    /// The addresses of links that are named elsewhere.
    Links,
}

pub const KINDS: [(Kind, &str); 5] =
    [(Kind::Front, "front"), (Kind::Html, "html"), (Kind::Math, "math"), (Kind::Note, "note"), (Kind::Links, "links")];

pub const ALERTS: [&str; 5] = ["note", "tip", "important", "warning", "caution"];

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    /// The block of the file that this one was.
    pub id: Option<usize>,
    pub node: Node,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Text(Vec<Run>),
    Heading(u8, Vec<Run>),
    /// With its place in `ALERTS`.
    Quote(Option<usize>, Vec<Block>),
    Code {
        info: String,
        text: String,
    },
    /// Its blocks are items. `start` is for lists with numbers, and a `tight` one has no empty lines between its items.
    List {
        start: Option<u64>,
        tight: bool,
        items: Vec<Block>,
    },
    Item {
        checked: Option<bool>,
        blocks: Vec<Block>,
    },
    /// The first row is the header.
    Table {
        sides: Vec<Side>,
        rows: Vec<Vec<Vec<Run>>>,
    },
    Rule,
    Source {
        kind: Kind,
        text: String,
    },
}

/// Text with one look, or one thing in a line of text.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub marks: Marks,
    pub what: What<String>,
}

/// One character or thing in a line of text.
#[derive(Clone, Debug, PartialEq)]
pub struct Atom {
    pub marks: Marks,
    pub what: What<char>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum What<T> {
    Text(T),
    Break,
    Image(Arc<Image>),
    /// Something that shows as its source: HTML, a formula or the number of a footnote.
    Raw(Arc<str>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub src: String,
    pub alt: String,
    pub title: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marks {
    pub strong: bool,
    pub em: bool,
    pub strike: bool,
    pub code: bool,
    pub link: Option<Arc<Link>>,
}

#[derive(Clone, Debug, Default)]
pub struct Link {
    pub href: String,
    pub title: String,
    /// It is only an address in the text.
    pub bare: bool,
}

impl PartialEq for Link {
    fn eq(&self, other: &Link) -> bool {
        self.href == other.href && self.title == other.title
    }
}

impl Marks {
    pub fn is_empty(&self) -> bool {
        *self == Marks::default()
    }
}

impl Node {
    pub fn children(&self) -> &[Block] {
        match self {
            Node::Quote(_, all) | Node::List { items: all, .. } | Node::Item { blocks: all, .. } => all,
            _ => &[],
        }
    }
}

pub fn atoms(runs: &[Run]) -> Vec<Atom> {
    let mut out = Vec::new();
    for r in runs {
        let one = |what| Atom { marks: r.marks.clone(), what };
        match &r.what {
            What::Text(t) => out.extend(t.chars().map(|c| one(What::Text(c)))),
            What::Break => out.push(one(What::Break)),
            What::Image(i) => out.push(one(What::Image(i.clone()))),
            What::Raw(s) => out.push(one(What::Raw(s.clone()))),
        }
    }
    out
}

pub fn runs(atoms: impl IntoIterator<Item = Atom>) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for a in atoms {
        let what = match a.what {
            What::Text(c) => {
                if let Some(Run { marks, what: What::Text(t) }) = out.last_mut()
                    && *marks == a.marks
                {
                    t.push(c);
                    continue;
                }
                What::Text(c.into())
            }
            What::Break => What::Break,
            What::Image(i) => What::Image(i),
            What::Raw(s) => What::Raw(s),
        };
        out.push(Run { marks: a.marks, what });
    }
    out
}

/// Where a line of text is, as not every place can have everything.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    Text,
    Heading,
    Cell,
}

const fn is_gap(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

fn one_line(text: &str) -> String {
    text.split(is_gap).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// The text without what Markdown can't say, such as spaces at its ends or bold spaces around a bold word.
pub fn tidy_line(line: &[Run], place: Place) -> Vec<Run> {
    let mut all = atoms(line);
    for a in &mut all {
        if let Some(l) = a.marks.link.as_ref().filter(|l| l.href.contains(is_gap) || l.title.contains(is_gap)) {
            let href = l.href.trim_matches(is_gap).replace(['\n', '\r', '\t'], "");
            a.marks.link = Some(Arc::new(Link { href, title: one_line(&l.title), bare: l.bare }));
        }
        match &a.what {
            What::Text('\n' | '\r') => a.what = What::Text(' '),
            What::Raw(r) if place != Place::Text && r.contains('\n') => a.what = What::Raw(one_line(r).into()),
            What::Break if place == Place::Heading => a.what = What::Text(' '),
            What::Break if place == Place::Cell => a.what = What::Raw("<br>".into()),
            What::Image(i) if [&i.src, &i.alt, &i.title].iter().any(|t| t.contains(is_gap)) => {
                let src = i.src.trim_matches(is_gap).replace(['\n', '\r', '\t'], "");
                a.what = What::Image(Arc::new(Image { src, alt: one_line(&i.alt), title: one_line(&i.title) }));
            }
            _ => {}
        }
        if !matches!(a.what, What::Text(_)) {
            a.marks.code = false;
        }
    }
    let loose = |a: &Atom| matches!(a.what, What::Text(c) if is_gap(c)) && !a.marks.code;
    let mut kept: Vec<Atom> = Vec::with_capacity(all.len());
    for a in all {
        let starts = kept.last().is_none_or(|b| b.what == What::Break);
        if a.what == What::Break {
            if kept.is_empty() {
                continue;
            }
            while kept.last().is_some_and(loose) {
                kept.pop();
            }
        } else if starts && loose(&a) {
            continue;
        }
        kept.push(a);
    }
    while kept.last().is_some_and(|a| loose(a) || a.what == What::Break) {
        kept.pop();
    }
    let marks: [fn(&mut Marks) -> &mut bool; 3] = [|m| &mut m.strong, |m| &mut m.em, |m| &mut m.strike];
    for mark in marks {
        let blank = |a: &Atom| !a.marks.code && matches!(a.what, What::Text(c) if c.is_whitespace()) || a.what == What::Break;
        let mut on = false;
        for a in &mut kept {
            if !on && blank(a) {
                *mark(&mut a.marks) = false;
            }
            on = *mark(&mut a.marks);
        }
        on = false;
        for a in kept.iter_mut().rev() {
            if !on && blank(a) {
                *mark(&mut a.marks) = false;
            }
            on = *mark(&mut a.marks);
        }
    }
    runs(kept)
}

/// The blocks without what Markdown can't say.
pub fn tidy(blocks: Vec<Block>) -> Vec<Block> {
    blocks
        .into_iter()
        .filter_map(|Block { id, node }| {
            let node = match node {
                Node::Text(t) => Node::Text(Some(tidy_line(&t, Place::Text)).filter(|t| !t.is_empty())?),
                Node::Heading(n, t) => Node::Heading(n.clamp(1, 6), tidy_line(&t, Place::Heading)),
                Node::Quote(alert, all) => Node::Quote(alert, tidy(all)),
                Node::Code { info, text } => Node::Code { info: one_line(&info), text: text.replace("\r\n", "\n").replace('\r', "\n") },
                Node::Item { checked, blocks } => Node::Item { checked, blocks: tidy(blocks) },
                Node::List { start, tight, items } => {
                    let items = tidy(items);
                    let parts = items.len() + items.iter().map(|i| i.node.children().len().saturating_sub(1)).sum::<usize>();
                    let apart = items.iter().any(|i| i.node.children().windows(2).any(|p| !close(&p[0].node, &p[1].node)) || boxed_alone(&i.node));
                    if items.is_empty() {
                        return None;
                    }
                    Node::List { start, tight: !apart && (tight || parts < 2), items }
                }
                Node::Table { mut sides, rows } => {
                    let wide = rows.iter().map(Vec::len).max().filter(|n| *n > 0)?;
                    sides.resize(wide, Side::None);
                    let row = |mut r: Vec<Vec<Run>>| {
                        r.resize(wide, Vec::new());
                        r.iter().map(|c| tidy_line(c, Place::Cell)).collect()
                    };
                    Node::Table { sides, rows: rows.into_iter().map(row).collect() }
                }
                Node::Source { text, .. } if text.trim().is_empty() => return None,
                other => other,
            };
            Some(Block { id, node })
        })
        .collect()
}

/// Whether an item has the box of a task and something under it that needs an empty line.
fn boxed_alone(item: &Node) -> bool {
    let Node::Item { checked: Some(_), blocks } = item else { return false };
    blocks.first().is_some_and(|b| !matches!(b.node, Node::Text(_)) && !close(&Node::Text(Vec::new()), &b.node))
}

/// Whether `b` can come right under `a`, without an empty line.
pub fn close(a: &Node, b: &Node) -> bool {
    match b {
        _ if matches!(a, Node::Source { .. }) => false,
        Node::Text(_) => matches!(a, Node::Heading(..) | Node::Code { .. } | Node::Rule),
        Node::List { start, items, .. } => {
            matches!(start, None | Some(1)) && items.first().is_some_and(|i| i.node.children().first().is_some_and(|b| !matches!(b.node, Node::Rule)))
        }
        // It could be the line under a heading.
        Node::Rule => !matches!(a, Node::Text(_)),
        Node::Quote(..) => !matches!(a, Node::Quote(..)),
        Node::Code { .. } | Node::Heading(..) => true,
        _ => false,
    }
}

/// Whether a line that was read says what was wanted.
fn same_line(want: &[Run], got: &[Run], targets: bool) -> bool {
    let (want, got) = (atoms(want), atoms(got));
    let mut got = got.iter();
    let marks = |a: &Marks, b: &Marks| {
        // An address in the text is a link whether that was wanted or not.
        let link = match (&a.link, &b.link) {
            (None, Some(b)) => b.bare,
            (Some(_), Some(_)) if !targets => true,
            (a, b) => a == b,
        };
        link && (a.strong, a.em, a.strike, a.code) == (b.strong, b.em, b.strike, b.code)
    };
    for a in &want {
        // The number of a footnote whose text is gone is only text.
        if let What::Raw(raw) = &a.what
            && raw.starts_with("[^")
        {
            match got.next() {
                Some(b) if b.what == a.what => continue,
                Some(Atom { what: What::Text('['), .. }) => {
                    if !raw.chars().skip(1).all(|c| got.next().is_some_and(|b| b.what == What::Text(c))) {
                        return false;
                    }
                    continue;
                }
                _ => return false,
            }
        }
        if !got.next().is_some_and(|b| {
            (a.what == b.what || !targets && matches!((&a.what, &b.what), (What::Image(_), What::Image(_)))) && marks(&a.marks, &b.marks)
        }) {
            return false;
        }
    }
    got.next().is_none()
}

/// White space alone in a line of code can come and go with the list around it.
fn same_code(a: &str, b: &str) -> bool {
    let line = |(a, b): (&str, &str)| a == b || a.trim().is_empty() && b.trim().is_empty();
    a.split('\n').count() == b.split('\n').count() && a.split('\n').zip(b.split('\n')).all(line)
}

/// Empty lines between the items of every list.
pub fn loosen(node: &mut Node) {
    match node {
        Node::List { tight, items, .. } => {
            *tight = false;
            items.iter_mut().for_each(|b| loosen(&mut b.node));
        }
        Node::Quote(_, all) | Node::Item { blocks: all, .. } => all.iter_mut().for_each(|b| loosen(&mut b.node)),
        _ => {}
    }
}

/// Whether `got`, which was read, says what `want` does. Without `targets`, links may lead elsewhere.
pub fn same(want: &Node, got: &Node, targets: bool) -> bool {
    let all = |a: &[Block], b: &[Block]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(&a.node, &b.node, targets));
    match (want, got) {
        (Node::Text(a), Node::Text(b)) => same_line(a, b, targets),
        (Node::Heading(n, a), Node::Heading(m, b)) => n == m && same_line(a, b, targets),
        (Node::Quote(k, a), Node::Quote(l, b)) => k == l && all(a, b),
        (Node::Code { info: i, text: a }, Node::Code { info: j, text: b }) => i == j && same_code(a, b),
        (Node::List { start: s, tight: t, items: a }, Node::List { start: r, tight: u, items: b }) => {
            // Nothing shows the difference in a list without text.
            let shows = a.iter().any(|i| i.node.children().iter().any(|b| matches!(b.node, Node::Text(_))));
            s == r && (t == u || !shows) && all(a, b)
        }
        (Node::Item { checked: c, blocks: a }, Node::Item { checked: d, blocks: b }) => c == d && all(a, b),
        (Node::Table { sides: s, rows: a }, Node::Table { sides: r, rows: b }) => {
            let row = |(a, b): (&Vec<Vec<Run>>, &Vec<Vec<Run>>)| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_line(a, b, targets));
            s == r && a.len() == b.len() && a.iter().zip(b).all(row)
        }
        (Node::Rule, Node::Rule) => true,
        (Node::Source { kind: k, text: a }, Node::Source { kind: l, text: b }) => k == l && a.trim() == b.trim(),
        _ => false,
    }
}
