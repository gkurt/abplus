//! A Smart Folder stores the search, never its results.
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use super::{Kinds, PAUSE, PaneId, Part, Query, Results, Search, State, Which, WinId, on, run};
use crate::viewer::Viewer;
use rune::{El, TextEdit, col, row, text};
use rune_kit::{Button, Kit, TextInput};

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Rules {
    /// Bytes. Zero means no bound.
    pub min: u64,
    pub max: u64,
    /// A rolling interval ending now, or all dates when zero.
    pub days: u32,
    pub created: bool,
    pub ocr: bool,
}

impl Rules {
    pub fn accepts(self, data: &Metadata, now: SystemTime) -> bool {
        if data.len() < self.min || (self.max != 0 && data.len() > self.max) {
            return false;
        }
        if self.days == 0 {
            return true;
        }
        let date = if self.created { data.created() } else { data.modified() };
        date.is_ok_and(|date| now.duration_since(date).is_ok_and(|age| age <= Duration::from_secs(u64::from(self.days) * 86_400)))
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct SmartFolder {
    pub name: String,
    pub root: PathBuf,
    pub(super) query: Query,
    pub(super) which: Which,
}

impl SmartFolder {
    pub fn print(&self) -> String {
        let (q, w) = (&self.query, &self.which);
        let r = w.rules.unwrap_or_default();
        rune_json::json!({
            "name": self.name.as_str(), "root": self.root.to_string_lossy().as_ref(),
            "text": q.text.as_str(), "case": q.case, "words": q.words, "regex": q.regex,
            "kind": w.kinds.key(), "only": w.only.as_str(), "hidden": w.hidden, "ignored": w.ignored,
            "min": r.min, "max": r.max, "days": r.days, "created": r.created, "ocr": r.ocr
        })
        .to_string()
    }

    pub fn parse(line: &str) -> Option<Self> {
        let v = rune_json::parse_owned(line).ok()?;
        let text = |key| v.get(key)?.as_str().map(str::to_owned);
        let flag = |key| v.get(key)?.as_bool();
        let number = |key| v.get(key)?.as_u64();
        let name = text("name")?;
        let root = PathBuf::from(text("root")?);
        let rules =
            Rules { min: number("min")?, max: number("max")?, days: number("days")?.try_into().ok()?, created: flag("created")?, ocr: flag("ocr")? };
        if name.trim().is_empty() || name.chars().any(char::is_control) || !root.is_absolute() || rules.max != 0 && rules.min > rules.max {
            return None;
        }
        let kind = text("kind")?;
        let kinds = Kinds::ALL.into_iter().find(|(k, _)| k.key() == kind)?.0;
        let which = Which { kinds, only: text("only")?, hidden: flag("hidden")?, ignored: flag("ignored")?, rules: Some(rules) };
        let query = Query { text: text("text")?, case: flag("case")?, words: flag("words")?, regex: flag("regex")? };
        Some(Self { name, root, query, which })
    }
}

impl SmartFolder {
    pub fn blank(root: &Path) -> Self {
        Self {
            name: String::new(),
            root: root.to_owned(),
            query: Query::default(),
            which: Which { rules: Some(Rules::default()), ..Which::default() },
        }
    }
}

pub(super) struct Editor {
    saved: SmartFolder,
    name: TextEdit,
    min: TextEdit,
    max: TextEdit,
    days: TextEdit,
    created: bool,
    ocr: bool,
    pub visible: bool,
    pub finished: Instant,
    // Keep the current list usable while a refresh runs.
    pub pending: Option<Vec<Results>>,
}

const MB: u64 = 1_000_000;
fn size(s: &str) -> Result<u64, &'static str> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(0);
    }
    let (whole, fraction) = s.split_once('.').unwrap_or((s, ""));
    let bad = "Enter a positive size in MB with up to six decimal places.";
    if fraction.len() > 6 || !fraction.bytes().all(|c| c.is_ascii_digit()) {
        return Err(bad);
    }
    let bytes = format!("{whole}{fraction:0<6}").parse::<u64>().map_err(|_| bad)?;
    if bytes == 0 { Err(bad) } else { Ok(bytes) }
}
fn mb(n: u64) -> String {
    if n == 0 {
        return String::new();
    }
    format!("{}.{:06}", n / MB, n % MB).trim_end_matches('0').trim_end_matches('.').to_owned()
}
impl Editor {
    pub fn new(saved: SmartFolder) -> Self {
        let r = saved.which.rules.unwrap_or_default();
        Self {
            name: TextEdit::new(&*saved.name),
            min: TextEdit::new(mb(r.min)),
            max: TextEdit::new(mb(r.max)),
            days: TextEdit::new(if r.days == 0 { String::new() } else { r.days.to_string() }),
            created: r.created,
            ocr: r.ocr,
            saved,
            visible: false,
            finished: Instant::now(),
            pending: None,
        }
    }

    pub fn rules(&self, q: &Query, w: &Which) -> Result<Rules, &'static str> {
        let min = size(self.min.text.trim())?;
        let max = size(self.max.text.trim())?;
        if max != 0 && min > max {
            return Err("Minimum size exceeds maximum size.");
        }
        let days = self.days.text.trim();
        let days = if days.is_empty() { 0 } else { days.parse::<u32>().ok().filter(|d| *d > 0).ok_or("Enter a positive whole number of days.")? };
        if min == 0 && max == 0 && days == 0 && q.text.is_empty() && w.only.trim().is_empty() && w.kinds == Kinds::All {
            return Err("Choose a file type or enter text, a name pattern, a size or a number of days.");
        }
        Ok(Rules { min, max, days, created: self.created, ocr: self.ocr })
    }

    fn conflict(&self, s: &State) -> bool {
        let name = self.name.text.trim();
        name != self.saved.name && s.settings.smart_folders.iter().any(|f| f.name == name)
    }

    pub fn fields(&self, s: &State, p: &Search, id: PaneId, k: &Kit) -> El {
        let input = |label: &'static str, width: f32, field: fn(&mut Editor) -> &mut TextEdit, value: &TextEdit, search: bool| {
            TextInput::new(value)
                .placeholder(label)
                .width(Some(width))
                .on_edit_opt(move |s: &mut State| s.body_mut::<Search>(id)?.smart.as_mut().map(field))
                .on_change(move |s: &mut State, _| {
                    if search {
                        on(s, id, |p| p.begin(PAUSE))
                    }
                })
                .build(k)
                .key(format!("smart-{label}-{id}"))
        };
        let toggle = |label: &'static str, pressed: bool, flip: fn(&mut Editor)| {
            Button::new(label)
                .pressed(pressed)
                .on_press(move |s: &mut State| {
                    on(s, id, |p| {
                        if let Some(e) = &mut p.smart {
                            flip(e);
                            p.begin(PAUSE)
                        }
                    })
                })
                .build(k)
                .key(format!("smart-{label}-{id}"))
        };
        let line = || row().w_full().center_y().gap(6.0).flex_wrap();
        let hint = |t: &str| text(t.to_owned()).font(k.ty.text_small).color(k.c.text_muted);
        let filters = line()
            .child(
                row()
                    .center_y()
                    .gap(5.)
                    .child(input("Min", 76., |e| &mut e.min, &self.min, true))
                    .child(hint("–"))
                    .child(input("Max", 76., |e| &mut e.max, &self.max, true))
                    .child(hint("MB")),
            )
            .child(toggle("Modified", !self.created, |e| e.created = false))
            .child(toggle("Created", self.created, |e| e.created = true))
            .child(
                row().center_y().gap(5.).child(hint("in the last")).child(input("Any", 60., |e| &mut e.days, &self.days, true)).child(hint("days")),
            )
            .children(crate::details::words::AVAILABLE.then(|| toggle("Recognize text", self.ocr, |e| e.ocr ^= true)));
        let saved = !self.saved.name.is_empty();
        let conflict = self.conflict(s);
        let name = self.name.text.trim();
        let save = Button::new(if saved { "Update Smart Folder" } else { "Save Smart Folder" })
            .disabled(name.is_empty() || name.chars().any(char::is_control) || conflict || p.error.is_some())
            .on_press(move |s: &mut State| s.store_smart(id, false))
            .build(k)
            .key(format!("smart-save-{id}"));
        let remove = || {
            Button::new("Remove")
                .help("Remove the saved search and keep every file")
                .on_press(move |s: &mut State| s.store_smart(id, true))
                .build(k)
                .key(format!("smart-remove-{id}"))
        };
        let actions = line()
            .child(input("Smart Folder name", 190., |e| &mut e.name, &self.name, false))
            .child(save)
            .children(saved.then(remove))
            .children(conflict.then(|| hint("Name already in use.")));
        col().w_full().gap(8.).child(filters).child(actions)
    }
}

impl Search {
    pub(super) fn refresh_smart(&mut self, changed: bool) {
        let Some(e) = &self.smart else { return };
        let seconds = if e.ocr && !self.asked.text.is_empty() { 300 } else { 30 };
        if !e.visible
            || e.saved.name.is_empty()
            || self.stop.is_some()
            || self.stopped
            || self.error.is_some()
            || self.asked != e.saved.query
            || self.which != e.saved.which
            || (!changed && e.finished.elapsed() < Duration::from_secs(seconds))
        {
            return;
        }
        self.begin(Duration::ZERO);
        if let Some(e) = &mut self.smart {
            e.pending = Some(Vec::new());
        }
    }
}

impl State {
    pub fn open_smart(&mut self, w: WinId, name: &str, root: &Path) {
        if !name.is_empty() && self.show_pane_with(w, |p| p.smart.as_deref() == Some(name) && p.path().is_some_and(|path| path == root)) {
            return;
        }
        let id = self.pane_in(w, None, false);
        if let Some(p) = self.pane_mut(id) {
            p.smart = Some(name.into());
        }
        self.load_as(id, root, 0, Some(Viewer::Search));
    }

    pub(super) fn make_smart(&mut self, id: PaneId) {
        let Some(p) = self.body_mut::<Search>(id) else { return };
        p.part = Part::Text;
        p.groups.clear();
        p.at = None;
        p.which.rules = Some(Rules::default());
        let mut editor = Editor::new(SmartFolder::blank(&p.folder));
        editor.visible = true;
        p.smart = Some(editor);
        p.begin(Duration::ZERO);
        if let Some(p) = self.pane_mut(id) {
            p.smart = Some(String::new());
        }
    }

    fn store_smart(&mut self, id: PaneId, remove: bool) {
        let Some(p) = self.body::<Search>(id) else { return };
        let Some(e) = &p.smart else { return };
        let name = e.name.text.trim();
        if !remove
            && (name.is_empty()
                || name.chars().any(char::is_control)
                || e.conflict(self)
                || p.error.is_some()
                || run::check(&p.asked, &p.which).is_err())
        {
            return;
        }
        let saved = SmartFolder {
            name: if remove { String::new() } else { name.into() },
            root: p.folder.clone(),
            query: p.asked.clone(),
            which: p.which.clone(),
        };
        let previous = e.saved.clone();
        let list = &mut self.settings.smart_folders;
        if previous.name.is_empty() {
            if remove {
                return;
            }
            list.push(saved.clone());
        } else {
            let Some(i) = list.iter().position(|f| f == &previous) else { return };
            if remove {
                list.remove(i);
            } else {
                list[i] = saved.clone();
            }
        }
        if let Some(p) = self.pane_mut(id) {
            p.smart = Some(saved.name.clone())
        }
        if let Some(e) = self.body_mut::<Search>(id).and_then(|p| p.smart.as_mut()) {
            e.saved = saved
        }
        self.save_settings();
    }

    pub fn refresh_smart_folders(&mut self) {
        for pane in self.panes.iter().filter(|p| p.smart.is_some()).map(|p| p.id).collect::<Vec<_>>() {
            on(self, pane, |p| p.refresh_smart(false));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_rules_fit_on_one_line_and_round_trip() {
        let saved = SmartFolder {
            root: std::env::temp_dir(),
            name: "Receipts = \"2026\"".into(),
            query: Query { text: "one\ntwo".into(), regex: true, ..Default::default() },
            which: Which {
                kinds: Kinds::Documents,
                only: "pdf, !drafts".into(),
                hidden: true,
                ignored: false,
                rules: Some(Rules { min: 17, max: 1 << 32, days: 7, created: true, ocr: true }),
            },
        };
        let line = saved.print();
        assert_eq!(line.lines().count(), 1);
        assert_eq!(SmartFolder::parse(&line), Some(saved));
        assert!(SmartFolder::parse("{}").is_none());
    }

    #[test]
    fn bounds_are_exact_in_decimal_megabytes() {
        for n in [1, 10, 100_000, MB, 500 * MB, u64::MAX] {
            assert_eq!(size(&mb(n)), Ok(n));
        }
        for bad in ["0", "-1", "0.0000001", "1..2", "NaN", "999999999999999"] {
            assert!(size(bad).is_err());
        }
        let folder = SmartFolder::blank(&std::env::temp_dir());
        let mut e = Editor::new(folder.clone());
        assert!(e.rules(&folder.query, &folder.which).is_err());
        e.days = TextEdit::new("7");
        assert_eq!(e.rules(&folder.query, &folder.which).unwrap().days, 7);
        e.min = TextEdit::new("2");
        e.max = TextEdit::new("1");
        assert!(e.rules(&folder.query, &folder.which).is_err());
    }

    #[test]
    fn save_refresh_rename_and_remove_leave_the_files_in_place() {
        use super::super::tests::{Files, wait};
        use crate::viewer::Body;
        let files = Files::new();
        files.put("b.txt", "word word");
        files.put("c.txt", "other");
        let root = files.root();
        let mut s = State::new();
        let w = s.windows[0].id;
        s.open_smart(w, "", root);
        let id = s.focused(w);
        let ready = |s: &State| s.body::<Search>(id).is_some_and(|p| p.stop.is_none());
        wait(&mut s, ready);
        on(&mut s, id, |p| {
            assert!(p.error.is_some());
            p.smart.as_mut().unwrap().name = TextEdit::new("Words");
            p.query = TextEdit::new("word");
            p.begin(Duration::ZERO);
        });
        wait(&mut s, ready);
        let mut rt = rune::Runtime::new(s, crate::view::view, (1000., 700.), rune::Env::new(true, 1.));
        rt.frame(0.);
        rt.frame(1.);
        rt.click(&format!("smart-save-{id}"));
        let mut s = rt.state;
        assert_eq!(s.settings.smart_folders.len(), 1);
        assert_eq!(s.pane(id).unwrap().name().as_deref(), Some("Words"));
        files.put("a.txt", "word");
        on(&mut s, id, |p| {
            assert_eq!(p.rows.len(), 1);
            p.at = Some(super::super::Row::File(0));
            p.shown(false);
            p.reload();
            assert!(p.stop.is_none());
            p.shown(true);
            p.reload();
            assert!(p.stop.is_some());
        });
        wait(&mut s, ready);
        on(&mut s, id, |p| {
            assert_eq!(p.rows.len(), 2);
            assert_eq!(p.index(), Some(1));
            p.smart.as_mut().unwrap().name = TextEdit::new("Reports");
        });
        s.store_smart(id, false);
        s.open_smart(w, "Reports", root);
        assert_eq!(s.focused(w), id);
        let mut reopened = State::new();
        reopened.settings.smart_folders = s.settings.smart_folders.clone();
        let w = reopened.windows[0].id;
        reopened.open_smart(w, "Reports", root);
        let other = reopened.focused(w);
        wait(&mut reopened, |s| s.body::<Search>(other).is_some_and(|p| p.stop.is_none()));
        assert_eq!(reopened.body::<Search>(other).unwrap().rows.len(), 2);
        files.put("a.txt", "changed");
        on(&mut reopened, other, |p| {
            p.shown(true);
            p.smart.as_mut().unwrap().finished -= Duration::from_secs(31);
        });
        reopened.refresh_smart_folders();
        wait(&mut reopened, |s| s.body::<Search>(other).unwrap().stop.is_none());
        assert_eq!(reopened.body::<Search>(other).unwrap().rows.len(), 1);
        reopened.press_found(w, other, super::super::Row::File(0), false);
        wait(&mut reopened, |s| s.focused(w) != other && s.settled());
        assert_eq!(reopened.pane(reopened.focused(w)).unwrap().path(), Some(&root.join("b.txt")));
        reopened.store_smart(other, true);
        assert!(reopened.settings.smart_folders.is_empty());
        assert_eq!(std::fs::read_to_string(root.join("b.txt")).unwrap(), "word word");
    }
}
