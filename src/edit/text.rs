//! An editor for text and source code.

use std::any::Any;
use std::cell::Cell;
use std::sync::Arc;

use rune::{El, Key, KeyEvent, TextEdit, TextHighlight, Tx, col, el};
use rune_kit::{CodeEditor, CodeLayoutHandle, IconButton, IndentStyle, Kit};

use super::file::{Endings, Kept, plain_endings, read};
use super::{Job, Saved};
use crate::State;
use crate::code::{WRAPS, text::find};
use crate::pane::{Pane, PaneId, next_version};
use crate::view::{count, thousands};
use crate::viewer::{Body, Make, Source};

/// Larger files make typing slow.
const MOST: u64 = 16 << 20;
/// Laying out longer lines takes seconds.
const LONG: usize = 200_000;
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
    Ok(Box::new(move |_| {
        let mut edit = TextEdit::new(text.clone());
        edit.set_caret(0);
        // Typing can start at once.
        edit.focused = true;
        Box::new(Editor {
            kept,
            endings,
            was: text.into(),
            compared: Cell::new((edit.content_revision(), true)),
            edit,
            language,
            indent,
            wrap: true,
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

    fn show(&mut self, at: usize) {
        let Some((from, to)) = self.matches.get(at).copied() else { return };
        self.edit.set_selection(from as usize, to as usize);
        self.go = Some(next_version());
    }
}

impl Body for Editor {
    fn view(&self, _: &State, pane: &Pane, k: &Kit) -> El {
        let id = pane.id;
        let amber = rune::Color::srgb(0xf5b83d).alpha(if k.dark { 0.3 } else { 0.35 });
        let mut editor = CodeEditor::new(&self.edit)
            .key(format!("editor-{id}"))
            .label("Text of the file")
            .language_opt(self.language.clone())
            .indent(self.indent)
            .wrap(self.wrap)
            .plain()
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
            .child(editor.build(k));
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
        let lines = self.edit.text.bytes().filter(|b| *b == b'\n').count() + 1;
        let mut out = count(lines, "line");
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
        vec![wrap.on_press(move |s: &mut State| on(s, id, |e| e.wrap ^= true)).build(k).key(format!("wrap-{id}"))]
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

    /// The file changed on disk, and there were no edits.
    fn resume(&mut self, old: &mut dyn Any) {
        let Some(old) = old.downcast_mut::<Editor>() else { return };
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
}
