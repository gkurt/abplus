//! Writes a line of text as Markdown. Every way of writing is read again, and the first one that says the same is taken.

use super::read::{Spot, spots};
use super::tree::{Atom, Link, Marks, Node, Place, Run, What, atoms, runs, same, tidy_line};

/// How the file writes what can be written in several ways.
#[derive(Clone, Debug)]
pub struct Ways {
    pub bullet: char,
    pub em: char,
    pub strong: char,
    pub fence: char,
    pub rule: String,
    /// Two spaces at the end of a line break it.
    pub spaces: bool,
    /// The addresses of links and the footnotes, which decide what a text in brackets is.
    pub names: String,
}

/// How much is escaped, and the signs for italic and bold text.
#[derive(Clone, Copy)]
struct Try {
    care: u8,
    /// Letters beside a sign may be written as numbers.
    numbers: bool,
    em: char,
    strong: char,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Link,
    Strong,
    Em,
    Strike,
}

const MARKS: [Mark; 4] = [Mark::Link, Mark::Strong, Mark::Em, Mark::Strike];

impl Mark {
    fn on(self, m: &Marks) -> bool {
        match self {
            Mark::Link => m.link.is_some(),
            Mark::Strong => m.strong,
            Mark::Em => m.em,
            Mark::Strike => m.strike,
        }
    }

    /// The same mark is on both, which for links means the same link.
    fn goes_on(self, a: &Marks, b: &Marks) -> bool {
        self.on(a) && self.on(b) && (self != Mark::Link || a.link == b.link)
    }
}

/// A piece of the line that is being written.
enum Piece {
    /// Characters, each with how it is written.
    Text(Vec<(char, String)>),
    /// Something that starts and ends with a sign.
    Thing(String),
    /// The sign of a mark: whether it opens, and whether letters may not touch it.
    Sign { open: bool, text: String, strict: bool },
    /// A part of a link, which is only signs.
    Part(String),
}

/// `text` as the source of a text, a heading or a cell.
pub fn write(text: &[Run], place: Place, ways: &Ways) -> Option<String> {
    let all = tries(ways);
    all.map(|t| line(text, place, ways, t)).find(|s| says(s, text, place, ways))
}

/// `text` with as few signs escaped as can be, whatever it is read as.
pub fn plain(text: &[Run], ways: &Ways) -> String {
    line(text, Place::Text, ways, Try { care: 0, numbers: false, em: ways.em, strong: ways.strong })
}

/// The same as `write` for a heading, with its sign.
pub fn write_heading(sign: &str, text: &[Run], ways: &Ways) -> Option<String> {
    tries(ways).map(|t| format!("{sign} {}", line(text, Place::Heading, ways, t))).find(|s| says(s, text, Place::Heading, ways))
}

fn tries(ways: &Ways) -> impl Iterator<Item = Try> + use<> {
    let (em, strong) = (ways.em, ways.strong);
    let signs = [(em, strong), ('_', '*'), ('*', '_'), ('*', '*'), ('_', '_')];
    let ways = [(0, false), (0, true), (1, true), (2, true), (3, true)];
    ways.into_iter().flat_map(move |(care, numbers)| signs.map(|(em, strong)| Try { care, numbers, em, strong }))
}

/// `old` is the source of a text that has become `text`. What didn't change is kept as it is written.
pub fn patch(old: &str, text: &[Run], place: Place, ways: &Ways) -> Option<String> {
    let (whole, shift) = in_context(old, place, ways);
    let (spots, range) = match place {
        Place::Cell => super::read::cells(&whole, true)?.into_iter().next()?.into_iter().next()?,
        _ => spots(&whole)?,
    };
    let new = atoms(text);
    let all = tries(ways);
    all.filter_map(|t| {
        let part = splice(&whole, &spots, range.clone(), &new, place, ways, t)?;
        Some(part.get(shift..)?.get(..old.len() + part.len() - whole.len())?.to_owned())
    })
    .find(|s| says(s, text, place, ways))
}

/// The source with what it needs around it to be read by itself, and where it starts there.
fn in_context(source: &str, place: Place, ways: &Ways) -> (String, usize) {
    let names = if source.contains('[') { &*ways.names } else { "" };
    match place {
        Place::Cell => (format!("| {source} |\n|---|\n\n{names}"), 2),
        _ => (format!("{source}\n\n{names}"), 0),
    }
}

/// Whether `source` is read as `text`, and as nothing more.
fn says(source: &str, text: &[Run], place: Place, ways: &Ways) -> bool {
    let (whole, _) = in_context(source, place, ways);
    if place == Place::Cell {
        let Some(rows) = super::read::cells(&whole, true) else { return false };
        let [row] = &rows[..] else { return false };
        let [(got, _)] = &row[..] else { return false };
        let got = tidy_line(&runs(got.iter().map(|s| s.atom.clone())), place);
        return same(&Node::Text(text.to_vec()), &Node::Text(got), true);
    }
    let lines = source.split('\n').count();
    let doc = super::read::Doc::part(whole);
    let Some(first) = doc.blocks.first() else { return false };
    if first.id.is_none_or(|id| doc.lines[id].first != 0 || doc.lines[id].end != lines) {
        return false;
    }
    let want = if let Node::Heading(n, _) = &first.node { Node::Heading(*n, text.to_vec()) } else { Node::Text(text.to_vec()) };
    (place == Place::Heading) == matches!(first.node, Node::Heading(..)) && same(&want, &first.node, true)
}

fn splice(source: &str, old: &[Spot], range: std::ops::Range<usize>, new: &[Atom], place: Place, ways: &Ways, how: Try) -> Option<String> {
    let equal = |a: &Spot, b: &Atom| a.atom == *b;
    let glued = |i: usize| i > 0 && i < old.len() && old[i - 1].from == old[i].from && old[i - 1].to == old[i].to;
    let mut start = old.iter().zip(new).take_while(|(a, b)| equal(a, b)).count();
    while glued(start) {
        start -= 1;
    }
    let most = old.len().min(new.len()) - start;
    let mut end = old.iter().rev().zip(new.iter().rev()).take(most).take_while(|(a, b)| equal(a, b)).count();
    while glued(old.len() - end) {
        end -= 1;
    }
    let none = Marks::default();
    let before = |start: usize| start.checked_sub(1).map_or(&none, |i| &old[i].atom.marks);
    let after = |end: usize| if end == 0 { &none } else { &old[old.len() - end].atom.marks };
    let marks = before(start).clone();
    let plain = after(end) == &marks
        && old[start..old.len() - end].iter().all(|s| s.atom.marks == marks)
        && new[start..new.len() - end].iter().all(|a| a.marks == marks);
    let (from, to);
    if plain {
        from = start.checked_sub(1).map_or(range.start, |i| old[i].to);
        to = if start + end < old.len() { old[old.len() - end - 1].to } else { from };
    } else {
        while !before(start).is_empty() {
            start -= 1;
        }
        while !after(end).is_empty() {
            end -= 1;
        }
        from = start.checked_sub(1).map_or(range.start, |i| old[i].to);
        to = if end == 0 { range.end } else { old[old.len() - end].from };
        // The sign that keeps a character from being one belongs to it.
        if end > 0 && matches!(old[old.len() - end].atom.what, What::Text(c) if c.is_ascii_punctuation()) && source[from..to].ends_with('\\') {
            return None;
        }
    }
    let middle: Vec<Atom> =
        new[start..new.len() - end].iter().map(|a| if plain { Atom { marks: Marks::default(), ..a.clone() } } else { a.clone() }).collect();
    let char_of = |a: Option<&Atom>| match a.map(|a| &a.what) {
        Some(What::Text(c)) => Some(*c),
        Some(What::Break) | None => None,
        Some(_) => Some('.'),
    };
    let around = [char_of(start.checked_sub(1).map(|i| &new[i])), char_of(new.get(new.len() - end))];
    let middle = if plain && marks.code {
        middle.iter().map(|a| if let What::Text(c) = a.what { c } else { ' ' }).collect()
    } else {
        pieces(&runs(middle), place, ways, how, around, marks.link.is_some())
    };
    Some(format!("{}{middle}{}", &source[..from], &source[to.max(from)..]))
}

fn line(text: &[Run], place: Place, ways: &Ways, how: Try) -> String {
    pieces(text, place, ways, how, [None, None], false)
}

/// The number of runs from the start of `rest` that the mark goes over.
fn reach(mark: Mark, rest: &[Run]) -> usize {
    rest.iter().take_while(|r| mark.goes_on(&rest[0].marks, &r.marks)).count()
}

fn pieces(text: &[Run], place: Place, ways: &Ways, how: Try, around: [Option<char>; 2], in_link: bool) -> String {
    let mut out: Vec<Piece> = Vec::new();
    let mut open: Vec<(Mark, String)> = Vec::new();
    let mut i = 0;
    let first_of = |r: &Run| match &r.what {
        What::Text(_) if r.marks.code => Some('`'),
        What::Text(t) => t.chars().next(),
        What::Break => None,
        _ => Some('.'),
    };
    let last_of = |r: &Run| match &r.what {
        What::Text(_) if r.marks.code => Some('`'),
        What::Text(t) => t.chars().next_back(),
        What::Break => None,
        _ => Some('.'),
    };
    let close = |out: &mut Vec<Piece>, open: &mut Vec<(Mark, String)>, before: &Marks| {
        let Some((mark, sign)) = open.pop() else { return };
        out.push(match mark {
            Mark::Link => Piece::Part(format!("]({})", target(before.link.as_deref(), place))),
            _ => Piece::Sign { open: false, strict: sign.starts_with('_'), text: sign },
        });
    };
    while i < text.len() {
        let run = &text[i];
        let before = i.checked_sub(1).map(|i| &text[i].marks);
        if let Some(before) = before {
            let ends = open.iter().position(|(m, _)| !m.goes_on(before, &run.marks)).unwrap_or(open.len());
            while open.len() > ends {
                close(&mut out, &mut open, before);
            }
        }
        let mut new: Vec<Mark> = MARKS.into_iter().filter(|m| m.on(&run.marks) && !open.iter().any(|o| o.0 == *m)).collect();
        new.sort_by_key(|m| std::cmp::Reverse(reach(*m, &text[i..])));
        // A link whose text is its address needs no brackets.
        let address = run.marks.link.as_ref().filter(|_| new.contains(&Mark::Link) && reach(Mark::Link, &text[i..]) == 1);
        let address = address.and_then(|l| if let What::Text(t) = &run.what { short(l, t, how.care) } else { None });
        if address.is_some() {
            new.retain(|m| *m != Mark::Link);
        }
        for m in new {
            let sign = |usual: char, count: usize| {
                let other = if usual == '*' { '_' } else { '*' };
                // Two signs of one kind in a row would be read as one.
                let touches = matches!(out.last(), Some(Piece::Sign { open: false, text, .. }) if text.starts_with(usual));
                String::from(if touches { other } else { usual }).repeat(count)
            };
            let sign = match m {
                Mark::Link => String::new(),
                Mark::Strong => sign(how.strong, 2),
                Mark::Em => sign(how.em, 1),
                Mark::Strike => "~~".into(),
            };
            out.push(match m {
                Mark::Link => Piece::Part("[".into()),
                _ => Piece::Sign { open: true, strict: sign.starts_with('_'), text: sign.clone() },
            });
            open.push((m, sign));
        }
        let near = [i.checked_sub(1).map_or(around[0], |i| last_of(&text[i])), text.get(i + 1).map_or(around[1], first_of)];
        match &run.what {
            _ if address.is_some() => out.push(Piece::Thing(address.unwrap_or_default())),
            What::Text(t) if run.marks.code => out.push(Piece::Thing(code(t, place))),
            What::Text(t) => {
                let starts = place == Place::Text && matches!(out.last(), None | Some(Piece::Thing(_))) && near[0].is_none();
                let ends = i + 1 == text.len() && around[1].is_none();
                out.push(Piece::Text(escaped(t, near, starts, ends, place, in_link || run.marks.link.is_some(), how.care)));
            }
            What::Break => {
                let doubled = matches!(i.checked_sub(1).map(|i| &text[i].what), None | Some(What::Break));
                out.push(Piece::Thing(if ways.spaces && !doubled { "  \n" } else { "\\\n" }.into()));
            }
            What::Image(p) => {
                let link = Link { href: p.src.clone(), title: p.title.clone(), bare: false };
                let alt: String = escaped(&p.alt, [None, None], false, true, place, true, how.care.max(1)).into_iter().map(|c| c.1).collect();
                out.push(Piece::Thing(format!("![{alt}]({})", target(Some(&link), place))));
            }
            What::Raw(s) => out.push(Piece::Thing(s.to_string())),
        }
        i += 1;
    }
    while let Some(last) = text.last().filter(|_| !open.is_empty()) {
        close(&mut out, &mut open, &last.marks);
    }
    if how.numbers {
        settle(&mut out);
    }
    let mut all = String::new();
    for p in out {
        match p {
            Piece::Text(t) => t.iter().for_each(|c| all += &c.1),
            Piece::Thing(s) | Piece::Part(s) | Piece::Sign { text: s, .. } => all += &s,
        }
    }
    all
}

/// Writes letters as numbers where a sign would not be one because of them: in `**a.**b`, the `b`.
fn settle(all: &mut [Piece]) {
    let mut i = 0;
    while i < all.len() {
        if !matches!(all[i], Piece::Sign { .. }) {
            i += 1;
            continue;
        }
        let from = i;
        while i < all.len() && matches!(all[i], Piece::Sign { .. }) {
            i += 1;
        }
        let signs = &all[from..i];
        let has = |opens: bool| signs.iter().any(|s| matches!(s, Piece::Sign { open, .. } if *open == opens));
        let strict = |opens: bool| signs.iter().any(|s| matches!(s, Piece::Sign { open, strict: true, .. } if *open == opens));
        let edge = |p: Option<&Piece>, last: bool| match p {
            Some(Piece::Text(t)) => if last { t.last() } else { t.first() }.map(|c| c.0),
            Some(_) => Some('.'),
            None => None,
        };
        let (a, b) = (edge(from.checked_sub(1).map(|i| &all[i]), true), edge(all.get(i), false));
        let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        let sign = |c: Option<char>| c.is_some_and(|c| !c.is_alphanumeric() && !c.is_whitespace());
        let left = word(a) && (has(true) && sign(b) || strict(true));
        let right = word(b) && (has(false) && sign(a) || strict(false));
        let number = |c: char| format!("&#{};", u32::from(c));
        if left
            && let Some(Piece::Text(t)) = from.checked_sub(1).and_then(|i| all.get_mut(i))
            && let Some(c) = t.last_mut()
        {
            c.1 = number(c.0);
        }
        if right
            && let Some(Piece::Text(t)) = all.get_mut(i)
            && let Some(c) = t.first_mut()
        {
            c.1 = number(c.0);
        }
    }
}

/// The address of a link by itself, when that is all its text.
fn short(link: &Link, text: &str, care: u8) -> Option<String> {
    if !link.title.is_empty() {
        return None;
    }
    if link.bare && care == 0 {
        return Some(text.to_owned());
    }
    let clean = text.chars().all(|c| c.is_ascii_graphic() && !matches!(c, '<' | '>' | '|' | '\\' | '`'));
    let scheme = text.split_once(':').is_some_and(|(s, _)| (2..=32).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric()));
    let mail = link.href.strip_prefix("mailto:") == Some(text) && text.contains('@');
    (clean && care < 2 && (scheme && link.href == text || mail)).then(|| format!("<{text}>"))
}

fn target(link: Option<&Link>, place: Place) -> String {
    let Some(link) = link else { return String::new() };
    let protect = |text: &str, also: &[char]| {
        let mut out = String::new();
        let mut rest = text.chars().peekable();
        while let Some(c) = rest.next() {
            let next = rest.peek();
            let slash = c == '\\' && next.is_none_or(char::is_ascii_punctuation);
            let entity = c == '&' && next.is_some_and(|n| n.is_ascii_alphabetic() || *n == '#') && text.contains(';');
            if slash || entity || also.contains(&c) || c == '|' && place == Place::Cell {
                out.push('\\');
            }
            out.push(c);
        }
        out
    };
    let mut depth = 0i32;
    let odd = link.href.chars().any(|c| {
        depth += i32::from(c == '(') - i32::from(c == ')');
        depth < 0 || c.is_whitespace() || c.is_control()
    });
    let href = if link.href.is_empty() && link.title.is_empty() {
        String::new()
    } else if odd || depth != 0 || link.href.is_empty() || link.href.starts_with('<') {
        format!("<{}>", protect(&link.href, &['<', '>']))
    } else {
        protect(&link.href, &[])
    };
    if link.title.is_empty() { href } else { format!("{href} \"{}\"", protect(&link.title, &['"'])) }
}

fn code(text: &str, place: Place) -> String {
    let (mut most, mut now) = (0, 0);
    for c in text.chars() {
        now = if c == '`' { now + 1 } else { 0 };
        most = most.max(now);
    }
    let ticks = "`".repeat(if most == 0 { 1 } else { most + 1 });
    let spaced = text.starts_with(' ') && text.ends_with(' ') && !text.trim_matches(' ').is_empty();
    let pad = if spaced || text.starts_with('`') || text.ends_with('`') { " " } else { "" };
    let text = if place == Place::Cell { text.replace('|', "\\|") } else { text.to_owned() };
    format!("{ticks}{pad}{text}{pad}{ticks}")
}

/// Whether the start of a line would make something else of it.
fn opens(text: &str) -> Option<usize> {
    let end = |n: usize| text[n..].chars().next().is_none_or(char::is_whitespace);
    let hashes = text.bytes().take_while(|b| *b == b'#').count();
    if (1..=6).contains(&hashes) && end(hashes) || text.starts_with('>') || text.starts_with("~~~") {
        return Some(0);
    }
    if text.starts_with(['-', '+', '*']) && end(1) {
        return Some(0);
    }
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    if (1..=9).contains(&digits) && text[digits..].starts_with(['.', ')']) && end(digits + 1) {
        return Some(digits);
    }
    let bare: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if bare.starts_with(['-', '=', '_', '*']) && bare.chars().all(|c| bare.starts_with(c)) {
        return Some(0);
    }
    let named = text.starts_with('[') && (text.contains("]:") || text.starts_with("[!"));
    let boxed = ["[ ]", "[x]", "[X]"].iter().any(|b| text.starts_with(b)) && end(3);
    (named || boxed).then_some(0)
}

/// `care` 0 escapes what looks like Markdown, 1 every sign that can be, 2 all signs, and 3 also writes spaces and signs as numbers.
fn escaped(text: &str, near: [Option<char>; 2], starts: bool, ends: bool, place: Place, in_link: bool, care: u8) -> Vec<(char, String)> {
    let all: Vec<char> = text.chars().collect();
    let first = if starts { opens(text) } else { None };
    let tail = all.iter().rposition(|c| *c != '#').map_or(0, |i| i + 1);
    let mut out = Vec::with_capacity(all.len());
    let mut byte = 0;
    for (i, c) in all.iter().copied().enumerate() {
        let before = if i == 0 { near[0] } else { Some(all[i - 1]) };
        let after = all.get(i + 1).copied().or(near[1]);
        let gap = |c: Option<char>| c.is_none_or(char::is_whitespace);
        let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        let mut escape = match c {
            '\\' => after.is_none_or(|c| c.is_ascii_punctuation() || c == '\n'),
            '`' => true,
            '*' | '~' if gap(before) && gap(after) => false,
            '_' if gap(before) && gap(after) || word(before) && word(after) => false,
            '*' | '_' => true,
            '~' => care > 0 || after == Some('~') || before == Some('~'),
            '[' => care > 0 || in_link || after == Some('^'),
            ']' => care > 0 || in_link || matches!(after, Some('(' | '[' | ':')),
            '!' => care > 0 && after == Some('['),
            '<' => care > 0 || after.is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?')),
            '&' => care > 0 || after.is_some_and(|c| c.is_ascii_alphabetic() || c == '#') && all[i..].iter().take(34).any(|c| *c == ';'),
            '>' | '$' => care > 0,
            '|' => care > 0 || place == Place::Cell,
            _ => false,
        };
        escape |= first == Some(byte) || care > 1 && c.is_ascii_punctuation();
        escape |= place == Place::Heading && c == '#' && i >= tail && ends && i + 1 == all.len();
        escape |= care > 0 && starts && i == 0 && matches!(c, '#' | '+' | '-' | '=' | ':');
        let number = care > 2 && !c.is_alphanumeric() && (c != ' ' || gap(before) || gap(after));
        out.push((
            c,
            if number || escape && !c.is_ascii_punctuation() {
                format!("&#{};", u32::from(c))
            } else if escape {
                format!("\\{c}")
            } else {
                c.into()
            },
        ));
        byte += c.len_utf8();
    }
    out
}
