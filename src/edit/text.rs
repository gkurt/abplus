//! An editor for text and source code.

use std::any::Any;
use std::cell::Cell;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, channel};
use std::thread;

use rune::{El, Icon, Key, KeyEvent, TextEdit, TextHighlight, Tx, Waker, col, el};
use rune_kit::{CodeEditor, CodeLayoutHandle, FoldRange, IconButton, IndentStyle, Kit};

use super::file::{Endings, Kept, plain_endings, read};
use super::rich::Rich;
use super::{Job, Saved};
use crate::State;
use crate::code::{CHAR, Code, FOLD_ALL, UNFOLD_ALL, WRAP, WRAPS, fold::Fold, folds_of, text::find, text::title};
use crate::pane::{Pane, PaneId, next_version};
use crate::view::{count, thousands};
use crate::viewer::{Body, Make, Source};

/// Larger files make typing slow.
const MOST: u64 = 16 << 20;
/// Laying out longer lines takes seconds.
const LONG: usize = 200_000;
/// The folds of a larger file arrive after it shows.
const AT_ONCE: usize = 200_000;
/// Marking more matches than this makes drawing slow.
const MARKED: usize = 500;

pub struct Editor {
    kept: Kept,
    endings: Endings,
    pub edit: TextEdit,
    /// The text on disk, with plain line endings.
    was: Arc<str>,
    /// The state of the text that was compared last, and whether it was the one on disk.
    compared: Cell<(u64, bool)>,
    language: Option<String>,
    /// What the language is called, or that this is text.
    title: String,
    /// What can be folded, for the state of the text in `folded`.
    folds: Vec<Fold>,
    /// Lines whose folds are closed.
    closed: BTreeSet<u32>,
    folded: u64,
    /// How many lines the text had then.
    lined: usize,
    /// A worker looks for the folds.
    folding: Option<(u64, Receiver<Vec<Fold>>)>,
    waker: Waker,
    indent: IndentStyle,
    wrap: bool,
    needle: String,
    /// The matches in the state of the text they were looked for in.
    matches: Vec<(u32, u32)>,
    searched: u64,
    /// The number of a request to scroll to the selection.
    go: Option<u64>,
    layout: CodeLayoutHandle,
    height: f32,
}

pub fn prepare(source: Source) -> Result<Make, String> {
    let (kept, text) = read(&source.path, MOST)?;
    let (text, endings) = plain_endings(text);
    if text.split('\n').any(|l| l.len() > LONG) {
        return Err(format!("This file has lines of over {} characters, which are too long to edit here", thousands(LONG)));
    }
    let language = Some(crate::code::language(&source.name)).filter(|l| !l.is_empty());
    let indent = indent(&text, language.as_deref());
    let title = language.as_ref().map_or_else(|| "Text".into(), |l| title(l, &source.name));
    let folds = language.as_ref().filter(|_| text.len() < AT_ONCE).map_or(Vec::new(), |l| folds_of(&text, l));
    Ok(Box::new(move |waker| {
        let code = language.is_some();
        let text_folds = text.len() < AT_ONCE || !code;
        let mut edit = TextEdit::new(text.clone());
        edit.set_caret(0);
        let edit_lines = line_count(&edit);
        let folded = if text_folds { edit.content_revision() } else { u64::MAX };
        // Typing can start at once.
        edit.focused = true;
        Box::new(Editor {
            kept,
            endings,
            was: text.into(),
            compared: Cell::new((edit.content_revision(), true)),
            edit,
            folded,
            language,
            title,
            folds,
            closed: BTreeSet::new(),
            folding: None,
            lined: edit_lines,
            waker,
            indent,
            wrap: !code || WRAP.load(Ordering::Relaxed),
            needle: String::new(),
            matches: Vec::new(),
            searched: 0,
            go: None,
            layout: CodeLayoutHandle::new(),
            height: 400.0,
        })
    }))
}

/// How the file indents its lines.
fn indent(text: &str, language: Option<&str>) -> IndentStyle {
    let mut steps = [0usize; 9];
    let mut before = 0;
    for line in text.split('\n').take(5000).filter(|l| !l.trim().is_empty()) {
        if line.starts_with('\t') {
            return IndentStyle::Tabs;
        }
        let now = line.len() - line.trim_start_matches(' ').len();
        if let Some(n) = steps.get_mut(now.saturating_sub(before)).filter(|_| now > before + 1) {
            *n += 1;
        }
        before = now;
    }
    match steps.iter().enumerate().max_by_key(|(_, n)| **n) {
        Some((width, n)) if *n > 0 => IndentStyle::Spaces(width),
        _ if matches!(language, Some("makefile" | "make" | "go")) => IndentStyle::Tabs,
        _ if matches!(language, Some("yaml" | "json" | "html" | "xml" | "css" | "javascript" | "typescript")) => IndentStyle::Spaces(2),
        _ => IndentStyle::Spaces(4),
    }
}

fn on(s: &mut State, id: PaneId, f: impl FnOnce(&mut Editor)) {
    if let Some(e) = s.body_mut::<Editor>(id) {
        f(e);
    }
}

/// With the empty one after a line break at the end.
fn line_count(edit: &TextEdit) -> usize {
    edit.line_of_byte(edit.text.len()) + 1
}

/// The arrows of `code.rs`, with less room around them because Rune draws these smaller.
static RIGHT: Icon = Icon {
    name: "ab-edit-fold-right",
    view: 10.7,
    body: r#"<path d="M3.35 1.35L7.35 5.35L3.35 9.35" stroke="currentColor" stroke-width="1.5" fill="none"/>"#,
};
static DOWN: Icon = Icon {
    name: "ab-edit-fold-down",
    view: 10.7,
    body: r#"<path d="M1.35 3.35L5.35 7.35L9.35 3.35" stroke="currentColor" stroke-width="1.5" fill="none"/>"#,
};

impl Editor {
    fn look(&mut self) {
        self.searched = self.edit.content_revision();
        self.matches = find(&self.edit.text, &self.needle);
    }

    /// Selects the next match after the caret, or the one before it.
    fn step(&mut self, by: isize) -> bool {
        if self.searched != self.edit.content_revision() {
            self.look();
        }
        let Some(last) = self.matches.len().checked_sub(1) else { return false };
        let (from, to) = self.edit.range();
        let at = if by > 0 {
            self.matches.iter().position(|m| m.0 as usize >= to).unwrap_or(0)
        } else {
            self.matches.iter().rposition(|m| (m.1 as usize) <= from).unwrap_or(last)
        };
        self.show(at);
        true
    }

    fn lines(&self) -> usize {
        // A line break at the end of a file starts no line that anyone counts.
        let text = &self.edit.text;
        text.bytes().filter(|b| *b == b'\n').count() + usize::from(!text.ends_with('\n') || text.len() == 1)
    }

    /// Moves the folds along with what was typed, until a worker has looked again.
    fn follow_folds(&mut self) {
        let now = self.edit.content_revision();
        if self.language.is_none() || self.folded == now {
            return;
        }
        let lines = line_count(&self.edit);
        let by = lines as i64 - self.lined as i64;
        if by != 0 {
            let caret = self.edit.line_of_byte(self.edit.focus) as i64 - by.max(0);
            let moved = |l: u32| if l as i64 > caret { (l as i64 + by).max(0) as u32 } else { l };
            for f in &mut self.folds {
                (f.line, f.last) = (moved(f.line), moved(f.last).min(lines as u32 - 1));
            }
            self.folds.retain(|f| f.last > f.line);
            self.closed = self.closed.iter().map(|l| moved(*l)).collect();
            self.lined = lines;
        }
        if self.folding.is_some() {
            return;
        }
        self.folded = now;
        let (send, receive) = channel();
        let (text, language, waker) = (self.edit.text.to_string(), self.language.clone().unwrap_or_default(), self.waker.clone());
        self.folding = Some((now, receive));
        thread::spawn(move || {
            let _ = send.send(folds_of(&text, &language));
            waker();
        });
    }

    /// Opens the folds that hide a line.
    fn unfold(&mut self, line: u32) {
        let folds = &self.folds;
        self.closed.retain(|l| !folds.iter().any(|f| f.line == *l && f.line < line && line <= f.last));
    }

    fn show(&mut self, at: usize) {
        let Some((from, to)) = self.matches.get(at).copied() else { return };
        self.unfold(self.edit.line_of_byte(from as usize) as u32);
        self.edit.set_selection(from as usize, to as usize);
        self.go = Some(next_version());
    }
}

impl Editor {
    pub fn closed(&self) -> &BTreeSet<u32> {
        &self.closed
    }

    pub fn kept(&self) -> (&Kept, &Endings) {
        (&self.kept, &self.endings)
    }

    /// Takes the keyboard at the next frame.
    pub fn take_keyboard(&mut self) {
        self.edit.focused = true;
    }

    /// Starts where the viewer was, so that typing doesn't jump to the top.
    pub fn start_at(&mut self, line: usize) {
        if line < line_count(&self.edit) {
            self.edit.set_caret(self.edit.line_range(line).start);
        }
    }
}

impl Body for Editor {
    fn view(&self, _: &State, pane: &Pane, k: &Kit) -> El {
        let id = pane.id;
        let amber = crate::theme::hues(k).mark.alpha(if k.dark { 0.3 } else { 0.35 });
        let folds: Vec<FoldRange> =
            self.folds.iter().map(|f| FoldRange::new(f.line as usize, f.last as usize, self.closed.contains(&f.line))).collect();
        let digits = (thousands(self.lines()).len().max(2) as f32 * CHAR).ceil();
        let (width, pad) = match (&self.language, folds.is_empty()) {
            (None, _) => (digits + 16.0, 8.0),
            // Without folds the numbers go up to the end of the room for them, so that room ends sooner.
            (_, true) => (digits + 24.0, 10.0),
            _ => (digits + 34.0, 0.0),
        };
        let mut look = k.clone();
        (look.c.layer_01, look.c.border_muted) = (k.c.bg_base, k.c.bg_base.alpha(0.0));
        look.c.icon_weaker = k.c.text_faint;
        (look.glyph.triangle_right, look.glyph.triangle_down) = (&RIGHT, &DOWN);
        let mut editor = CodeEditor::new(&self.edit)
            .key(format!("editor-{id}"))
            .label("Text of the file")
            .language_opt(self.language.clone())
            .syntax_theme(crate::theme::syntax(k))
            .indent(self.indent)
            .wrap(self.wrap)
            .plain()
            // As in the viewer, so that nothing moves when the pencil is pressed.
            .highlight_active_line(false)
            .folds(&folds)
            .on_fold_toggle(move |s: &mut State, line, _| {
                on(s, id, |e| {
                    if !e.closed.remove(&(line as u32)) {
                        e.closed.insert(line as u32);
                    }
                });
            })
            .gutter_width(width)
            .padding(pad, 8.0)
            .width(None)
            .height(self.height)
            .selection_color(crate::view::selection())
            .layout_handle(&self.layout)
            .on_edit_opt(move |s: &mut State| s.body_mut::<Editor>(id).map(|e| &mut e.edit));
        if !self.needle.is_empty() && self.searched == self.edit.content_revision() {
            // Only those around the caret are marked when there are very many.
            let near = self.matches.partition_point(|m| (m.0 as usize) < self.edit.focus);
            let from = near.saturating_sub(MARKED / 2);
            let marks = self.matches[from..].iter().take(MARKED);
            editor = editor.text_highlights(marks.map(|m| TextHighlight::new(m.0 as usize..m.1 as usize, amber).pad(0.0).radius(2.0)));
        }
        let mut out = col()
            .key("editor")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .fill(k.c.bg_base)
            .on_layout(move |s: &mut State, r| on(s, id, |e| e.height = r[3]))
            .child(editor.build(&look));
        if let Some(go) = self.go {
            out = out.child(el().key(format!("go-{go}")).size(0.0, 0.0).on_mount(move |s: &mut State, tx: &mut Tx| {
                on(s, id, |e| {
                    e.go = None;
                    if let Some([_, y]) = e.layout.position_for_byte(e.edit.range().0) {
                        let [x, top] = e.layout.scroll_offset();
                        if y < top + 40.0 || y > top + e.height - 60.0 {
                            tx.scroll_to_instant(format!("editor-{id}/scroll"), x, (y - e.height / 2.0).max(0.0));
                        }
                    }
                });
            }));
        }
        out
    }

    fn summary(&self) -> String {
        let mut out = format!("{}  ·  {}", self.title, count(self.lines(), "line"));
        if !self.needle.is_empty() && self.searched == self.edit.content_revision() {
            let at = self.matches.iter().position(|m| self.edit.range() == (m.0 as usize, m.1 as usize));
            let n = thousands(self.matches.len());
            out = match at {
                _ if self.matches.is_empty() => format!("No matches  ·  {out}"),
                Some(i) => format!("{} of {n}  ·  {out}", thousands(i + 1)),
                None => format!("{}  ·  {out}", if self.matches.len() == 1 { "1 match".into() } else { format!("{n} matches") }),
            };
        }
        out
    }

    fn tools(&self, pane: &Pane, _: f32, k: &Kit) -> Vec<El> {
        let id = pane.id;
        let wrap = IconButton::new(&WRAPS).help("Wrap lines").pressed(self.wrap);
        let mut out = Vec::new();
        if !self.folds.is_empty() {
            let tool = |glyph, help: &str, f: fn(&mut Editor)| {
                IconButton::new(glyph).help(help).on_press(move |s: &mut State| on(s, id, f)).build(k).key(format!("{help}-{id}"))
            };
            out.push(tool(&FOLD_ALL, "Fold all", |e| e.closed = e.folds.iter().map(|f| f.line).collect()));
            out.push(tool(&UNFOLD_ALL, "Unfold all", |e| e.closed.clear()));
        }
        let wraps = move |s: &mut State| {
            on(s, id, |e| {
                e.wrap ^= true;
                if e.language.is_some() {
                    WRAP.store(e.wrap, Ordering::Relaxed);
                }
            });
        };
        out.push(wrap.on_press(wraps).build(k).key(format!("wrap-{id}")));
        out
    }

    fn search_hint(&self) -> Option<&'static str> {
        Some("Find")
    }

    fn search(&mut self, needle: &str) {
        self.needle = needle.to_owned();
        self.look();
        let from = self.edit.range().0;
        let at = self.matches.iter().position(|m| m.0 as usize >= from).unwrap_or(0);
        self.show(at);
    }

    fn on_key(&mut self, ev: &KeyEvent, _: &mut Tx) -> bool {
        match ev.key {
            Key::Enter | Key::Command('g') => self.step(if ev.mods.shift { -1 } else { 1 }),
            _ => false,
        }
    }

    fn poll(&mut self) -> bool {
        self.follow_folds();
        let Some((at, folds)) = self.folding.as_ref().and_then(|(at, f)| Some((*at, f.try_recv().ok()?))) else { return false };
        self.folding = None;
        if at != self.edit.content_revision() {
            // More was typed meanwhile.
            self.folded = u64::MAX;
            self.follow_folds();
            return false;
        }
        self.closed.retain(|l| folds.iter().any(|f| f.line == *l));
        self.folds = folds;
        true
    }

    fn scrolled(&self) -> Option<f32> {
        Some(self.layout.scroll_offset()[1])
    }

    /// The file changed on disk and there were no edits, or this takes the place of the viewer.
    fn resume(&mut self, old: &mut dyn Any) {
        if let Some(code) = old.downcast_ref::<Code>() {
            self.closed = code.closed().clone();
            return;
        }
        if let Some((rich, text)) = old.downcast_ref::<Rich>().filter(|r| r.unsaved()).and_then(|r| Some((r, r.text()?))) {
            let (kept, endings) = rich.kept();
            (self.kept, self.endings) = (kept.clone(), endings.clone());
            // As one edit, so that undoing it leads back to the file.
            self.edit.set_selection(0, self.edit.text.len());
            self.edit.insert(&text);
            self.edit.set_caret(0);
            return;
        }
        let Some(old) = old.downcast_mut::<Editor>() else { return };
        self.closed = std::mem::take(&mut old.closed);
        if self.kept.same_bytes(&old.kept) {
            // Nothing is new but the date, so what can be undone stays.
            std::mem::swap(&mut self.edit, &mut old.edit);
            self.compared = Cell::new((u64::MAX, true));
        } else {
            let end = self.edit.text.len();
            let place = |mut i: usize, text: &str| {
                i = i.min(end);
                while !text.is_char_boundary(i) {
                    i -= 1;
                }
                i
            };
            let (a, b) = (place(old.edit.anchor, &self.edit.text), place(old.edit.focus, &self.edit.text));
            self.edit.set_selection(a, b);
            self.edit.focused = old.edit.focused;
        }
        (self.wrap, self.height) = (old.wrap, old.height);
        std::mem::swap(&mut self.layout, &mut old.layout);
    }

    fn unsaved(&self) -> bool {
        let now = self.edit.content_revision();
        let (then, same) = self.compared.get();
        if now == then {
            return !same;
        }
        let same = *self.edit.text == *self.was;
        self.compared.set((now, same));
        !same
    }

    fn save(&mut self) -> Option<Job> {
        let (kept, endings, text) = (self.kept.clone(), self.endings.clone(), self.edit.text.clone());
        let mark = self.edit.content_revision();
        Some(Box::new(move |over| Ok(Saved { kept: kept.save(&endings.restore(&text), over)?, mark, text: Some(text.into()) })))
    }

    fn saved(&mut self, saved: Saved) {
        self.kept = saved.kept;
        if let Some(text) = saved.text {
            if let Endings::Mixed(old) = &mut self.endings {
                *old = Endings::Mixed(std::mem::take(old)).restore(&text);
            }
            self.was = text;
        }
        self.compared.set((u64::MAX, true));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_lines_are_indented_like_the_others() {
        assert_eq!(indent("a:\n  b:\n    c: 1\n  d: 2\n", None), IndentStyle::Spaces(2));
        assert_eq!(indent("fn a() {\n    b();\n}\n", None), IndentStyle::Spaces(4));
        assert_eq!(indent("a:\n\tb\n", None), IndentStyle::Tabs);
        assert_eq!(indent("", Some("yaml")), IndentStyle::Spaces(2));
        assert_eq!(indent("one\ntwo\n", None), IndentStyle::Spaces(4));
    }

    #[test]
    fn folds_move_with_what_is_typed() {
        let f = crate::convert::Folder::new(&std::env::temp_dir()).unwrap();
        let path = f.path().join("a.rs");
        std::fs::write(&path, "fn a() {\n    1;\n    2;\n}\n\nfn b() {\n    3;\n    4;\n}\n").unwrap();
        let doc = crate::core::Doc::open(crate::core::Bytes::read(&path).unwrap(), "a.rs", 0, crate::core::Mode::Hex).unwrap();
        let mut body = prepare(Source { path, name: "a.rs".into(), doc }).unwrap()(Arc::new(|| {}));
        let e = (body.as_mut() as &mut dyn Any).downcast_mut::<Editor>().unwrap();
        assert_eq!((e.folds.iter().map(|f| (f.line, f.last)).collect::<Vec<_>>(), e.lines()), (vec![(0, 2), (5, 7)], 9));
        e.closed.insert(5);
        e.edit.set_caret(e.edit.line_range(1).start);
        e.edit.insert("    0;\n");
        e.poll();
        assert_eq!((e.folds[0].last, e.folds[1].line, e.closed.contains(&6)), (3, 6, true));
        for _ in 0..500 {
            e.poll();
            if e.folding.is_none() {
                break;
            }
            thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!((e.folds.iter().map(|f| (f.line, f.last)).collect::<Vec<_>>(), e.closed.len()), (vec![(0, 3), (6, 8)], 1));
    }
}
