//! Delimited text as rows of cells that can change. What is not edited stays as it is written in the file, to the byte:
//! quotes, spaces, short rows and line endings.

use std::borrow::Cow;
use std::ops::Range;

/// A row and what ends it.
#[derive(Clone, Debug, PartialEq)]
enum Line {
    /// Places in the text of the file.
    File {
        start: u32,
        end: u32,
        next: u32,
    },
    Own {
        row: Box<str>,
        end: Box<str>,
    },
}

/// A change, which can be taken back by the one that `Sheet::apply` returns for it.
#[derive(Clone, Debug)]
enum Step {
    Set(Vec<(usize, Line)>),
    Insert(usize, Vec<Line>),
    Remove(Range<usize>),
    Width(usize),
}

struct Past {
    steps: Vec<Step>,
    /// The state that this leads back to.
    state: u64,
    /// The cell it was about.
    at: [usize; 2],
}

pub struct Sheet {
    text: String,
    delimiter: u8,
    lines: Vec<Line>,
    width: usize,
    undo: Vec<Past>,
    redo: Vec<Past>,
    /// Differs for every state that the sheet was in, and comes back with it.
    state: u64,
    next: u64,
}

/// The cells of a row, quotes and all.
fn cells(row: &str, delimiter: u8) -> Vec<Range<usize>> {
    let b = row.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    loop {
        let start = at;
        if b.get(at) == Some(&b'"') {
            at += 1;
            while at < b.len() {
                if b[at] != b'"' {
                    at += 1;
                } else if b.get(at + 1) == Some(&b'"') {
                    at += 2;
                } else {
                    break;
                }
            }
        }
        while at < b.len() && b[at] != delimiter {
            at += 1;
        }
        out.push(start..at);
        if at >= b.len() {
            return out;
        }
        at += 1;
    }
}

fn value(cell: &str) -> Cow<'_, str> {
    match cell.strip_prefix('"').and_then(|c| c.strip_suffix('"')) {
        Some(inner) if inner.contains("\"\"") => inner.replace("\"\"", "\"").into(),
        Some(inner) => inner.into(),
        None => cell.into(),
    }
}

impl Sheet {
    pub fn new(text: String, delimiter: u8) -> Sheet {
        let b = text.as_bytes();
        let mut lines = Vec::new();
        let (mut start, mut at, mut width) = (0, 0, 1);
        // A quote opens only at the start of a cell.
        let (mut fresh, mut quoted, mut count) = (true, false, 1);
        while at < b.len() {
            let c = b[at];
            at += 1;
            if quoted {
                if c == b'"' {
                    if b.get(at) == Some(&b'"') { at += 1 } else { quoted = false }
                }
                continue;
            }
            match c {
                b'"' if fresh => quoted = true,
                b'\n' | b'\r' => {
                    if c == b'\r' && b.get(at) == Some(&b'\n') {
                        at += 1;
                    }
                    let end = if b[at - 1] == b'\n' && at >= start + 2 && b[at - 2] == b'\r' { at - 2 } else { at - 1 };
                    lines.push(Line::File { start: start as u32, end: end as u32, next: at as u32 });
                    width = width.max(count);
                    (start, fresh, count) = (at, true, 1);
                    continue;
                }
                _ => {}
            }
            fresh = c == delimiter;
            count += usize::from(fresh);
        }
        if start < b.len() {
            lines.push(Line::File { start: start as u32, end: b.len() as u32, next: b.len() as u32 });
            width = width.max(count);
        }
        Sheet { text, delimiter, lines, width, undo: Vec::new(), redo: Vec::new(), state: 0, next: 1 }
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// Cells in the widest row.
    pub fn width(&self) -> usize {
        self.width
    }

    pub fn state(&self) -> u64 {
        self.state
    }

    fn parts<'a>(&'a self, line: &'a Line) -> (&'a str, &'a str) {
        match line {
            Line::File { start, end, next } => (&self.text[*start as usize..*end as usize], &self.text[*end as usize..*next as usize]),
            Line::Own { row, end } => (row, end),
        }
    }

    fn row(&self, i: usize) -> &str {
        self.lines.get(i).map_or("", |l| self.parts(l).0)
    }

    /// All cells of a row, as many as it has.
    pub fn values(&self, i: usize) -> Vec<Cow<'_, str>> {
        let row = self.row(i);
        cells(row, self.delimiter).into_iter().map(|r| value(&row[r])).collect()
    }

    pub fn cell(&self, i: usize, column: usize) -> Cow<'_, str> {
        let row = self.row(i);
        cells(row, self.delimiter).get(column).map_or("".into(), |r| value(&row[r.clone()]))
    }

    pub fn text(&self) -> String {
        let mut out = String::with_capacity(self.text.len() + 64);
        for l in &self.lines {
            let (row, end) = self.parts(l);
            out += row;
            out += end;
        }
        out
    }

    /// A value as it goes in the file. A cell that had quotes keeps them.
    fn write(&self, value: &str, quoted: bool) -> String {
        let special = |b: u8| b == self.delimiter || matches!(b, b'"' | b'\n' | b'\r');
        if quoted || value.bytes().any(special) { format!("\"{}\"", value.replace('"', "\"\"")) } else { value.to_owned() }
    }

    /// The row with some of its cells changed.
    fn changed(&self, i: usize, new: &[(usize, &str)]) -> Line {
        let (row, end) = self.parts(&self.lines[i]);
        let had = cells(row, self.delimiter);
        let count = new.iter().map(|(c, _)| c + 1).max().unwrap_or(0).max(had.len());
        let d = char::from(self.delimiter);
        let mut out = String::with_capacity(row.len() + 16);
        for c in 0..count {
            if c > 0 {
                out.push(d);
            }
            let old = had.get(c).map_or("", |r| &row[r.clone()]);
            match new.iter().rev().find(|(at, _)| *at == c) {
                // Typing the same again changes nothing, however it was written.
                Some((_, v)) if value(old) != *v => out += &self.write(v, old.starts_with('"') && row != "\"\""),
                _ => out += old,
            }
        }
        self.own(out, end)
    }

    fn own(&self, mut row: String, end: &str) -> Line {
        // Many programs skip a line with nothing on it.
        if row.is_empty() {
            row = "\"\"".into();
        }
        Line::Own { row: row.into(), end: end.into() }
    }

    fn apply(&mut self, step: Step) -> Step {
        match step {
            Step::Set(all) => Step::Set(all.into_iter().map(|(i, l)| (i, std::mem::replace(&mut self.lines[i], l))).collect()),
            Step::Insert(at, new) => {
                let range = at..at + new.len();
                self.lines.splice(at..at, new);
                Step::Remove(range)
            }
            Step::Remove(range) => Step::Insert(range.start, self.lines.drain(range).collect()),
            Step::Width(w) => Step::Width(std::mem::replace(&mut self.width, w)),
        }
    }

    fn change(&mut self, steps: Vec<Step>, at: [usize; 2]) {
        const MOST: usize = 1000;
        let mut back: Vec<Step> = steps.into_iter().map(|s| self.apply(s)).collect();
        back.reverse();
        self.undo.push(Past { steps: back, state: self.state, at });
        if self.undo.len() > MOST {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.state = self.next;
        self.next += 1;
    }

    /// Changes cells: row, column and value. New rows are made for those below the last. Returns whether anything changed.
    pub fn set(&mut self, new: &[(usize, usize, &str)]) -> bool {
        let Some(at) = new.first().map(|(r, c, _)| [*r, *c]) else { return false };
        let mut by_row: Vec<(usize, Vec<(usize, &str)>)> = Vec::new();
        let mut sorted: Vec<_> = new.iter().collect();
        sorted.sort_by_key(|(r, ..)| *r);
        for (r, c, v) in sorted {
            // An empty value past the end of a short row leaves the row short.
            if v.is_empty() && self.cell(*r, *c).is_empty() {
                continue;
            }
            match by_row.last_mut() {
                Some((last, cells)) if last == r => cells.push((*c, v)),
                _ => by_row.push((*r, vec![(*c, v)])),
            }
        }
        by_row.retain(|(r, cells)| *r >= self.len() || cells.iter().any(|(c, v)| self.cell(*r, *c) != *v));
        let Some((last, _)) = by_row.last() else { return false };
        let mut steps = Vec::new();
        if *last >= self.len() {
            let more = self.fresh(self.len(), last + 1 - self.len());
            steps.push(self.apply(more.0));
            steps.extend(more.1.map(|s| self.apply(s)));
        }
        let lines = by_row.iter().map(|(r, cells)| (*r, self.changed(*r, cells))).collect();
        steps.push(self.apply(Step::Set(lines)));
        let wide = by_row.iter().flat_map(|(_, c)| c).map(|(c, _)| c + 1).max().unwrap_or(0);
        if wide > self.width {
            steps.push(self.apply(Step::Width(wide)));
        }
        // The steps are taken already, so they go in as what takes them back.
        self.change(Vec::new(), at);
        steps.reverse();
        self.undo.last_mut().expect("just pushed").steps = steps;
        true
    }

    /// The line ending that the file uses.
    fn ending(&self) -> &str {
        self.lines.iter().map(|l| self.parts(l).1).find(|e| !e.is_empty()).unwrap_or("\n")
    }

    /// Steps that put empty rows in. A last row without an ending gets one.
    fn fresh(&self, at: usize, count: usize) -> (Step, Option<Step>) {
        let end = self.ending();
        let row = char::from(self.delimiter).to_string().repeat(self.width - 1);
        let mut new = vec![self.own(row.clone(), end); count];
        let open = |l: &Line| self.parts(l).1.is_empty();
        let before = at.checked_sub(1).filter(|_| at == self.len()).filter(|i| open(&self.lines[*i]));
        if let (Some(_), Some(last)) = (before, new.last_mut()) {
            *last = self.own(row, "");
        }
        (Step::Insert(at, new), before.map(|i| Step::Set(vec![(i, Line::Own { row: self.row(i).into(), end: end.into() })])))
    }

    pub fn insert_rows(&mut self, at: usize, count: usize) {
        let at = at.min(self.len());
        let (insert, close) = self.fresh(at, count);
        self.change([Some(insert), close].into_iter().flatten().collect(), [at, 0]);
    }

    pub fn remove_rows(&mut self, rows: Range<usize>) {
        let rows = rows.start..rows.end.min(self.len());
        if rows.is_empty() {
            return;
        }
        let mut steps = Vec::new();
        // The new last row ends the file as the old one did.
        if rows.end == self.len() && rows.start > 0 && self.parts(&self.lines[rows.end - 1]).1.is_empty() {
            steps.push(Step::Set(vec![(rows.start - 1, Line::Own { row: self.row(rows.start - 1).into(), end: "".into() })]));
        }
        let at = [rows.start, 0];
        steps.push(Step::Remove(rows));
        self.change(steps, at);
    }

    /// Removes rows that need not be beside each other, in one change.
    pub fn remove_listed(&mut self, rows: &[usize]) {
        let before = self.undo.len();
        let mut end = rows.len();
        while end > 0 {
            let mut start = end - 1;
            while start > 0 && rows[start - 1] + 1 == rows[start] {
                start -= 1;
            }
            self.remove_rows(rows[start]..rows[end - 1] + 1);
            end = start;
        }
        let parts: Vec<Past> = self.undo.drain(before.min(self.undo.len())..).collect();
        if let Some((state, at)) = parts.first().map(|p| p.state).zip(parts.last().map(|p| p.at)) {
            self.undo.push(Past { steps: parts.into_iter().rev().flat_map(|p| p.steps).collect(), state, at });
        }
    }

    /// Puts empty columns in before column `at`. Rows that end before it stay as they are.
    pub fn insert_columns(&mut self, at: usize, count: usize) {
        let d = char::from(self.delimiter).to_string();
        let lines = (0..self.len()).filter_map(|i| {
            let (row, end) = self.parts(&self.lines[i]);
            let had = cells(row, self.delimiter);
            let new = match had.get(at) {
                Some(c) => format!("{}{}{}", &row[..c.start], d.repeat(count), &row[c.start..]),
                None if at == had.len() => format!("{row}{}", d.repeat(count)),
                None => return None,
            };
            Some((i, self.own(new, end)))
        });
        let steps = vec![Step::Set(lines.collect()), Step::Width(self.width + count)];
        self.change(steps, [0, at]);
    }

    pub fn remove_columns(&mut self, columns: Range<usize>) {
        let columns = columns.start..columns.end.min(self.width);
        if columns.is_empty() || columns.len() == self.width {
            return;
        }
        let d = char::from(self.delimiter).to_string();
        let lines = (0..self.len()).filter_map(|i| {
            let (row, end) = self.parts(&self.lines[i]);
            let had = cells(row, self.delimiter);
            if columns.start >= had.len() {
                return None;
            }
            let left: Vec<&str> = had.iter().enumerate().filter(|(c, _)| !columns.contains(c)).map(|(_, r)| &row[r.clone()]).collect();
            Some((i, self.own(left.join(&d), end)))
        });
        let steps = vec![Step::Set(lines.collect()), Step::Width(self.width - columns.len())];
        self.change(steps, [0, columns.start]);
    }

    /// Takes the last change back, or does it again. Returns the cell it was about.
    pub fn back(&mut self, redo: bool) -> Option<[usize; 2]> {
        let past = if redo { self.redo.pop() } else { self.undo.pop() }?;
        let mut steps: Vec<Step> = past.steps.into_iter().map(|s| self.apply(s)).collect();
        steps.reverse();
        let other = Past { steps, state: self.state, at: past.at };
        if redo {
            self.undo.push(other)
        } else {
            self.redo.push(other)
        }
        self.state = past.state;
        Some(past.at)
    }

    pub fn can(&self, redo: bool) -> bool {
        !if redo { &self.redo } else { &self.undo }.is_empty()
    }
}

/// Cells that were copied from a spreadsheet, or from here.
pub fn copied(text: &str) -> Vec<Vec<String>> {
    let sheet = Sheet::new(text.to_owned(), b'\t');
    (0..sheet.len()).map(|i| sheet.values(i).into_iter().map(Cow::into_owned).collect()).collect()
}

/// Cells for the clipboard, as spreadsheets take them.
pub fn copy(rows: &[Vec<Cow<'_, str>>]) -> String {
    let cell = |v: &Cow<str>| if v.contains(['\t', '\n', '\r', '"']) { format!("\"{}\"", v.replace('"', "\"\"")) } else { v.to_string() };
    rows.iter().map(|r| r.iter().map(cell).collect::<Vec<_>>().join("\t")).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Bytes, Doc, Mode};

    fn sheet(text: &str) -> Sheet {
        Sheet::new(text.into(), b',')
    }

    #[test]
    fn only_the_edited_cell_changes() {
        let text = "id, name ,\"no\"\"te\"\r\n1,\"Ann\",\"a\r\nb\"\r\n\r\n2,x\n\"3\",'y',z";
        let mut s = sheet(text);
        assert_eq!((s.len(), s.width(), s.text()), (5, 3, text.to_owned()));
        assert_eq!(s.values(0), ["id", " name ", "no\"te"]);
        assert_eq!((s.cell(1, 2), s.cell(2, 0), s.cell(3, 2), s.cell(9, 9)), ("a\r\nb".into(), "".into(), "".into(), "".into()));
        assert!(s.set(&[(1, 1, "Bob"), (4, 1, "a,b")]));
        let edited = text.replace("\"Ann\"", "\"Bob\"").replace("'y'", "\"a,b\"");
        assert_eq!(s.text(), edited);
        // A short row grows only as far as it has to.
        assert!(!s.set(&[(3, 2, ""), (1, 1, "Bob")]));
        assert!(s.set(&[(2, 1, "q")]));
        assert_eq!(s.text(), edited.replace("\r\n\r\n", "\r\n,q\r\n"));
        assert_eq!((s.back(false), s.back(false), s.back(false)), (Some([2, 1]), Some([1, 1]), None));
        assert_eq!((s.text(), s.state()), (text.to_owned(), 0));
        s.back(true);
        assert_eq!(s.text(), edited);
    }

    #[test]
    fn rows_and_columns_come_and_go() {
        let mut s = sheet("a,b\n1,2\n3,4");
        s.insert_rows(3, 1);
        assert_eq!(s.text(), "a,b\n1,2\n3,4\n,");
        s.insert_rows(1, 2);
        assert_eq!(s.text(), "a,b\n,\n,\n1,2\n3,4\n,");
        s.remove_rows(1..3);
        s.remove_rows(3..4);
        assert_eq!(s.text(), "a,b\n1,2\n3,4");
        s.insert_columns(2, 1);
        assert_eq!((s.text(), s.width()), ("a,b,\n1,2,\n3,4,".to_owned(), 3));
        s.insert_columns(0, 1);
        assert_eq!(s.text(), ",a,b,\n,1,2,\n,3,4,");
        s.remove_columns(1..3);
        assert_eq!((s.text(), s.width()), (",\n,\n,".to_owned(), 2));
        while s.back(false).is_some() {}
        assert_eq!((s.text(), s.width()), ("a,b\n1,2\n3,4".to_owned(), 2));
        while s.back(true).is_some() {}
        assert_eq!((s.text(), s.width()), (",\n,\n,".to_owned(), 2));
        s.remove_columns(0..9);
        assert_eq!(s.width(), 2, "one column always stays");
        // A cell below and beside the table makes room for itself.
        let mut s = sheet("a\n");
        s.set(&[(2, 2, "x")]);
        assert_eq!((s.text(), s.len(), s.width()), ("a\n\"\"\n\"\",,x\n".to_owned(), 3, 3));
        s.back(false);
        assert_eq!((s.text(), s.width()), ("a\n".to_owned(), 1));
        let mut s = sheet("");
        assert_eq!((s.len(), s.width()), (0, 1));
        s.set(&[(0, 0, "first")]);
        assert_eq!(s.text(), "first\n");
        s.set(&[(0, 0, "")]);
        assert_eq!(s.text(), "\"\"\n");
    }

    /// Random edits against a plain table, read back by the core.
    #[test]
    fn what_is_saved_is_what_was_typed() {
        let mut seed = 7u64;
        let mut pick = |n: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % n
        };
        let words = ["", "a", "x y", "q\"q", "1,5", "l1\nl2", "\"", " pad ", "ü", "a\r\nb", "'", ",", "7"];
        for round in 0..60 {
            let end = ["\n", "\r\n"][round % 2];
            let mut plain: Vec<Vec<String>> = (0..4).map(|_| (0..3).map(|_| words[pick(words.len())].to_owned()).collect()).collect();
            let quoted =
                |v: &String| if v.contains(['"', ',', '\n', '\r']) || round % 3 == 0 { format!("\"{}\"", v.replace('"', "\"\"")) } else { v.clone() };
            let text: String = plain.iter().map(|r| r.iter().map(quoted).collect::<Vec<_>>().join(",") + end).collect();
            let mut s = sheet(&text);
            assert_eq!(s.text(), text);
            for _ in 0..12 {
                match pick(6) {
                    0 => {
                        let at = pick(plain.len() + 1);
                        s.insert_rows(at, 1);
                        plain.insert(at, vec![String::new(); s.width()]);
                    }
                    1 if plain.len() > 2 => {
                        let at = pick(plain.len());
                        s.remove_rows(at..at + 1);
                        plain.remove(at);
                    }
                    2 => {
                        let at = pick(s.width() + 1);
                        s.insert_columns(at, 1);
                        plain.iter_mut().for_each(|r| r.insert(at, String::new()));
                    }
                    3 if s.width() > 2 => {
                        let at = pick(s.width());
                        s.remove_columns(at..at + 1);
                        plain.iter_mut().for_each(|r| _ = r.remove(at));
                    }
                    _ => {
                        let (r, c, v) = (pick(plain.len()), pick(s.width()), words[pick(words.len())]);
                        s.set(&[(r, c, v)]);
                        plain[r][c] = v.into();
                    }
                }
            }
            let saved = s.text();
            let doc = Doc::open(Bytes::Owned(saved.clone().into_bytes()), "a.csv", 0, Mode::Auto).unwrap();
            doc.set_header(false).unwrap();
            let read: Vec<Vec<String>> = doc.whole_rows(0, 99).unwrap().into_iter().map(|r| r.cells).collect();
            assert_eq!(read, plain, "{saved:?}");
            while s.back(false).is_some() {}
            assert_eq!(s.text(), text, "all of it can be taken back");
        }
    }

    #[test]
    fn cells_travel_by_the_clipboard() {
        let rows = copied("a\t\"x\ny\"\r\n\"q\"\"\"\tlast\n");
        assert_eq!(rows, [["a", "x\ny"], ["q\"", "last"]]);
        let cells: Vec<Vec<Cow<str>>> = rows.iter().map(|r| r.iter().map(|v| v.as_str().into()).collect()).collect();
        assert_eq!(copied(&copy(&cells)), rows);
    }
}
