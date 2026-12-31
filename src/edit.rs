//! Editing and saving. `file.rs` reads and writes, `text.rs` edits text and `grid.rs` the cells of delimited text, which `sheet.rs`
//! holds. `picture.rs` edits pictures and `pixels.rs` writes them. `rich.rs` edits Markdown as it looks. `pdf.rs` edits PDFs. This file has what they share: saving, and asking before edits are lost.

pub mod file;
pub mod grid;
pub mod hex;
pub mod lines;
pub mod pdf;
pub mod picture;
pub mod pixels;
pub mod rich;
mod sheet;
pub mod text;
pub mod tools;

use std::path::{Path, PathBuf};

use rune::{CloseResponse, El, Icon, Key, KeyEvent, QuitResponse, Tx, el, row, text as words};
use rune_kit::{Button, ButtonVariant, Dialog, Kit};

use crate::core::{Info, Kind};
use crate::load::file_name;
use crate::pane::{Pane, PaneId};
use crate::view::count;
use crate::viewer::{self, Viewer, plain_name};
use crate::window::{TabId, WinId};
use crate::{Done, State, archive, live};
use file::{Kept, Target, Trouble};

/// A private copy of what the editor would save. The comparison and its workers keep it alive.
pub struct Snapshot {
    pub editor: PaneId,
    pub path: PathBuf,
    _folder: crate::convert::Folder,
}

impl Snapshot {
    fn make(editor: PaneId, original: &Path, job: Job) -> Result<Self, String> {
        let folder = crate::convert::Folder::private()?;
        let path = folder.path().join(original.file_name().ok_or("Missing file name")?);
        job(Target::New(path.clone())).map_err(|why| match why {
            Trouble::Failed(why) => why,
            Trouble::Changed => "The file changed while preparing the comparison.".into(),
        })?;
        Ok(Self { editor, path, _folder: folder })
    }
}

/// What was written, and the state of the editor that it was.
pub struct Saved {
    pub kept: Kept,
    pub mark: u64,
    /// What an editor of text had in it.
    pub text: Option<std::sync::Arc<str>>,
}

/// Saves on a worker, also over the changes of another program when it is told to.
pub type Job = Box<dyn FnOnce(Target) -> Result<Saved, Trouble> + Send>;

/// What to do once nobody loses anything by it.
#[derive(Clone, PartialEq, Debug)]
pub enum Then {
    Nothing,
    Load { pane: PaneId, path: PathBuf, sheet: usize, viewer: Option<Viewer> },
    CloseTab(WinId, TabId),
    CloseTabs(WinId, Vec<TabId>),
    ClosePane(PaneId),
    CloseWindow(WinId),
    Quit,
    Update,
}

/// A question about files with edits that are not saved.
pub struct Asking {
    pub win: WinId,
    panes: Vec<PaneId>,
    then: Then,
    /// The file has changed on disk, too.
    changed: bool,
}

/// Files that are being saved before something else happens.
pub struct Waiting {
    panes: Vec<PaneId>,
    then: Then,
}

/// The editors for a file, the best one first.
pub fn editors(path: &Path, info: &Info, choices: &[Viewer]) -> Vec<Viewer> {
    let name = file_name(path);
    // What is in an archive has no place to be saved in.
    if archive::origin(path).is_some() {
        return Vec::new();
    }
    let bytes = hex::takes(path).then_some(Viewer::Bytes);
    // The same goes for the text in a compressed file.
    if info.kind == Kind::ForeignText || !choices.contains(&Viewer::Text) || plain_name(&name) != name {
        let picture = matches!(info.kind, Kind::Image | Kind::ForeignImage) && !viewer::is_preview(info) && picture::takes(path);
        let paper = info.kind == Kind::Pdf && !viewer::is_preview(info);
        return picture.then_some(Viewer::Draw).or(paper.then_some(Viewer::Paper)).into_iter().chain(bytes).collect();
    }
    let cells = grid::delimiter(info).is_some().then_some(Viewer::Cells);
    let small = path.metadata().is_ok_and(|m| m.len() <= rich::MOST);
    let rich = (small && choices.contains(&Viewer::Reader)).then_some(Viewer::Rich);
    cells.into_iter().chain(rich).chain([Viewer::Edit]).chain(bytes).collect()
}

pub fn is_editor(viewer: Viewer) -> bool {
    matches!(viewer, Viewer::Edit | Viewer::Cells | Viewer::Bytes | Viewer::Draw | Viewer::Paper | Viewer::Rich)
}

/// Whether these are editors of the same text, so that one takes over the edits of the other.
pub fn share(a: Viewer, b: Viewer) -> bool {
    matches!((a, b), (Viewer::Edit, Viewer::Rich) | (Viewer::Rich, Viewer::Edit))
}

impl Pane {
    /// It has edits that are not saved.
    pub fn unsaved(&self) -> bool {
        !self.discard && self.open.as_ref().and_then(|o| o.body.as_ref()).is_some_and(|b| b.unsaved())
    }

    /// The viewer that the pencil goes to from here: an editor, or back.
    pub fn other(&self) -> Option<Option<Viewer>> {
        let o = self.open.as_ref()?;
        if is_editor(o.viewer) {
            return Some(self.before);
        }
        if o.viewer == Viewer::Hex {
            return o.choices.contains(&Viewer::Bytes).then_some(Some(Viewer::Bytes));
        }
        let text = matches!(o.viewer, Viewer::Text | Viewer::Code);
        o.choices
            .iter()
            .copied()
            .filter(|v| is_editor(*v) && *v != Viewer::Bytes && !(text && matches!(v, Viewer::Cells | Viewer::Rich)))
            .map(Some)
            .next()
    }
}

impl State {
    /// Goes from looking at a file to editing it, or back.
    pub fn toggle_edit(&mut self, id: PaneId) {
        let Some(p) = self.pane_mut(id) else { return };
        let Some((to, o)) = p.other().zip(p.open.as_ref()) else { return };
        let (path, now) = (o.path.clone(), o.viewer);
        if !is_editor(now) {
            p.before = Some(now);
        }
        self.load_as(id, &path, 0, to);
    }

    /// Whether the edits in a panel go along to the editor that takes the place of its own.
    pub fn hands_over(&self, id: PaneId, path: &Path, viewer: Option<Viewer>) -> bool {
        let Some(o) = self.pane(id).filter(|p| !p.saving).and_then(|p| p.open.as_ref()) else { return false };
        let ready = self.body::<rich::Rich>(id).is_none_or(|r| r.text().is_some());
        ready && o.path == path && viewer.is_some_and(|v| share(o.viewer, v))
    }

    pub fn save(&mut self, id: PaneId) {
        self.write(id, false.into());
    }

    pub fn save_as(&mut self, id: PaneId, tx: &mut Tx) {
        let Some(o) = self.pane(id).filter(|p| !p.saving && p.loading.is_none()).and_then(|p| p.open.as_ref()) else { return };
        if !is_editor(o.viewer) {
            return p_error(self, id, "Open an editor to use Save As.".into());
        }
        let version = o.version;
        let options = rune::FileDialogOptions {
            title: "Save As".into(),
            directory: o.path.parent().map(Path::to_owned),
            file_name: Some(file_name(&o.path)),
            ..Default::default()
        };
        let conflict = self.asking.take_if(|a| a.changed && a.panes == [id]);
        tx.save_file(options, move |s: &mut State, result, _| {
            if !s.pane(id).and_then(|p| p.open.as_ref()).is_some_and(|o| o.version == version) {
                return;
            }
            match result {
                Ok(Some(path)) => s.save_chosen(id, path, conflict),
                Ok(None) => {
                    if s.asking.is_none() {
                        s.asking = conflict;
                    }
                }
                Err(e) => p_error(s, id, crate::system::why_no_dialog(&e)),
            }
        });
    }

    fn save_chosen(&mut self, id: PaneId, path: PathBuf, conflict: Option<Asking>) {
        if let Some(a) = conflict {
            self.waiting = Some(Waiting { panes: a.panes, then: a.then });
        }
        self.write(id, Target::New(path));
    }

    /// Use the editor's usual serializer without marking its contents as saved.
    fn compare_edits(&mut self) {
        let Some(a) = self.asking.take_if(|a| a.changed) else { return };
        let id = a.panes[0];
        let Some(p) = self.pane_mut(id).filter(|p| !p.saving && p.loading.is_none()) else { return };
        let Some(o) = &mut p.open else { return };
        let Some(job) = o.body.as_mut().and_then(|b| b.save()) else {
            return p_error(self, id, "The edits aren't ready to compare yet.".into());
        };
        let (path, version) = (o.path.clone(), o.version);
        p.saving = true;
        p.error = None;
        self.work(move || Done::Snapshot { pane: id, version, result: Snapshot::make(id, &path, job) });
    }

    pub fn compared_edits(&mut self, id: PaneId, version: u64, result: Result<Snapshot, String>) {
        let Some(p) = self.pane_mut(id) else { return };
        p.saving = false;
        let Some(o) = p.open.as_ref().filter(|o| o.version == version && p.loading.is_none()) else { return };
        let path = o.path.clone();
        let snapshot = match result {
            Ok(snapshot) => snapshot,
            Err(why) => return p_error(self, id, why),
        };
        let Some(w) = self.window_with(id) else { return };
        self.win_mut(w).add_tab();
        let other = self.add_pane();
        self.win_mut(w).show_pane(other);
        if let Some(p) = self.pane_mut(other) {
            p.with = Some(snapshot.path.clone());
            p.snapshot = Some(std::sync::Arc::new(snapshot));
        }
        self.load_as(other, &path, 0, Some(Viewer::Compare));
    }

    fn cancel_save(&mut self, id: PaneId) {
        self.waiting = None;
        if let Some(p) = self.pane_mut(id) {
            p.pending_save = None;
        }
    }

    fn resume_save(&mut self, id: PaneId) {
        if let Some(target) = self.pane_mut(id).and_then(|p| p.pending_save.take()) {
            self.write(id, target);
        }
    }

    fn write(&mut self, id: PaneId, target: Target) {
        let Some(p) = self.pane_mut(id).filter(|p| !p.saving && p.loading.is_none()) else { return };
        let Some(o) = p.open.as_mut() else { return };
        let version = o.version;
        let Some(body) = o.body.as_mut() else { return };
        let Some(job) = body.save() else {
            // Whatever waited for this must not happen after a later save.
            if body.asks() {
                p.pending_save = Some(target);
            } else {
                self.waiting = None;
            }
            return;
        };
        p.saving = true;
        p.error = None;
        self.work(move || Done::Saved { pane: id, version, result: job(target) });
    }

    pub fn saved(&mut self, id: PaneId, version: u64, result: Result<Saved, Trouble>) {
        let Some(p) = self.pane_mut(id) else { return };
        p.saving = false;
        if p.loading.is_some() || p.open.as_ref().is_none_or(|o| o.version != version) {
            return;
        }
        match result {
            Ok(saved) => {
                p.stale = None;
                let mut renamed = None;
                if let Some(o) = &mut p.open {
                    live::watch_file(id, &saved.kept.path, saved.kept.stamp(), std::time::Duration::ZERO);
                    if o.path != saved.kept.path {
                        live::forget_file(id, &o.path);
                        o.path.clone_from(&saved.kept.path);
                        o.version = crate::pane::next_version();
                        p.shown_from = None;
                        p.before = None;
                        p.ahead.clear();
                        renamed = Some(o.path.clone());
                    }
                    o.size = std::fs::metadata(&o.path).map_or(o.size, |m| m.len() as usize);
                    if let Some(b) = &mut o.body {
                        b.saved(saved);
                    }
                }
                if let Some(path) = renamed {
                    self.note_recent(&path);
                    if let Some(w) = self.window_with(id).filter(|w| self.focused(*w) == id) {
                        self.follow(w);
                    }
                }
                let Some(w) = &mut self.waiting else { return };
                w.panes.retain(|p| *p != id);
                if w.panes.is_empty() {
                    self.next = self.waiting.take().map(|w| w.then);
                }
            }
            Err(trouble) => {
                // Whatever waited for this must not happen now.
                let then = self.waiting.take().map_or(Then::Nothing, |w| w.then);
                match trouble {
                    Trouble::Changed => {
                        let win = self.window_with(id).unwrap_or(self.front);
                        self.asking = Some(Asking { win, panes: vec![id], then, changed: true });
                    }
                    Trouble::Failed(why) => p_error(self, id, why),
                }
            }
        }
    }

    pub fn window_with(&self, id: PaneId) -> Option<WinId> {
        self.windows.iter().find(|w| w.tabs.iter().any(|t| t.layout.contains(&id))).map(|w| w.id)
    }

    /// Asks first when one of the panels has edits that would be lost. Returns whether it did.
    pub fn ask_first(&mut self, win: WinId, panes: impl IntoIterator<Item = PaneId>, then: Then) -> bool {
        let panes: Vec<PaneId> = panes.into_iter().filter(|p| self.pane(*p).is_some_and(Pane::unsaved)).collect();
        if panes.is_empty() {
            return false;
        }
        self.asking = Some(Asking { win, panes, then, changed: false });
        true
    }

    /// The same for one panel, in whatever window it is.
    pub fn ask_for(&mut self, id: PaneId, then: Then) -> bool {
        let win = self.window_with(id).unwrap_or(self.front);
        self.ask_first(win, [id], then)
    }

    /// Does what has waited for files to be saved.
    pub fn go_on(&mut self, tx: &mut Tx) -> bool {
        let Some(then) = self.next.take() else { return false };
        match then {
            Then::Nothing => {}
            Then::Load { pane, path, sheet, viewer } => self.load_as(pane, &path, sheet, viewer),
            Then::CloseTab(w, tab) => self.close_tab(w, tab),
            Then::CloseTabs(w, tabs) => self.close_tabs(w, tabs),
            Then::ClosePane(id) => self.close_pane(id),
            Then::CloseWindow(w) => {
                if !self.ask_window(w) {
                    self.win_mut(w).closing = true;
                }
            }
            Then::Quit => tx.request_quit(),
            Then::Update => self.restart_for_update(tx),
        }
        true
    }

    fn ask_window(&mut self, w: WinId) -> bool {
        let panes: Vec<PaneId> = self.win(w).tabs.iter().flat_map(|t| t.layout.panes().into_iter().copied()).collect();
        self.ask_first(w, panes, Then::CloseWindow(w))
    }

    fn answer(&mut self, save: bool) {
        let Some(a) = self.asking.take() else { return };
        if save {
            let panes = a.panes.clone();
            self.waiting = Some(Waiting { panes: a.panes, then: a.then });
            return panes.into_iter().for_each(|id| self.write(id, a.changed.into()));
        }
        for id in &a.panes {
            if let Some(p) = self.pane_mut(*id) {
                p.discard = true;
            }
        }
        // What is on disk takes the place of the edits.
        self.next = match (&a.then, &a.panes[..]) {
            (Then::Nothing, [id]) => {
                self.pane(*id).and_then(|p| p.open.as_ref()).map(|o| Then::Load { pane: *id, path: o.path.clone(), sheet: 0, viewer: Some(o.viewer) })
            }
            _ => Some(a.then),
        };
    }
}

fn p_error(s: &mut State, id: PaneId, why: String) {
    if let Some(p) = s.pane_mut(id) {
        p.error = Some(why);
    }
}

pub fn on_close_request(s: &mut State, tx: &mut Tx) -> CloseResponse {
    let w = s.window_of(tx.window_key());
    if s.ask_window(w) { CloseResponse::Defer } else { CloseResponse::Close }
}

pub fn on_quit_request(s: &mut State, _: &mut Tx) -> QuitResponse {
    let update = s.takes_restart();
    let panes: Vec<PaneId> = s.panes.iter().map(|p| p.id).collect();
    let Some(first) = panes.iter().find(|p| s.pane(**p).is_some_and(Pane::unsaved)).copied() else {
        return if update && !s.start_replacing() { QuitResponse::Defer } else { QuitResponse::Quit };
    };
    // The question goes where a file with edits is.
    let win = s.window_with(first).unwrap_or(s.front);
    s.ask_first(win, panes, if update { Then::Update } else { Then::Quit });
    s.raise(win);
    QuitResponse::Defer
}

/// A key while the question is open.
pub fn on_key(s: &mut State, ev: &KeyEvent) -> bool {
    match ev.key {
        Key::Enter => s.answer(true),
        Key::Escape => s.asking = None,
        _ => {}
    }
    true
}

/// The question, over the window it is for.
pub fn view(s: &State, w: WinId, k: &Kit, layer: &mut Vec<El>) {
    let Some(a) = s.asking.as_ref().filter(|a| a.win == w) else { return };
    let names: Vec<String> = a.panes.iter().filter_map(|id| s.pane(*id)?.path().map(|p| file_name(p))).collect();
    let one = names.first().cloned().unwrap_or_default();
    let (title, why, no, yes) = if a.changed {
        (
            format!("{one} has changed on disk"),
            "Compare your edits with the file on disk, or use Save As to keep both versions.".to_owned(),
            "Use the One on Disk",
            "Save Mine",
        )
    } else if names.len() == 1 {
        (format!("Save the changes to {one}?"), "Unsaved changes are lost.".into(), "Don't Save", "Save")
    } else {
        let list = names.iter().take(8).cloned().collect::<Vec<_>>().join(", ");
        let more = if names.len() > 8 { format!(" and {} more", names.len() - 8) } else { String::new() };
        (format!("Save the changes to {}?", count(names.len(), "file")), format!("{list}{more}. Unsaved changes are lost."), "Don't Save", "Save All")
    };
    let close = |s: &mut State| s.asking = None;
    let button = |name: &str, variant: ButtonVariant| Button::new(name).variant(variant);
    let options = a.changed.then(|| {
        let id = a.panes[0];
        row()
            .w_full()
            .gap(8.0)
            .child(button("Compare", ButtonVariant::Neutral).on_press(State::compare_edits).build(k).key("compare-edits"))
            .child(button("Save As…", ButtonVariant::Neutral).on_press(move |s: &mut State, tx: &mut Tx| s.save_as(id, tx)).build(k).key("save-as"))
    });
    let foot = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(button(no, ButtonVariant::Danger).on_press(|s: &mut State| s.answer(false)).build(k).key("dont-save"))
        .child(el().grow(1.0))
        .child(button("Cancel", ButtonVariant::Neutral).on_press(close).build(k).key("cancel"))
        .child(button(yes, ButtonVariant::Submit).on_press(|s: &mut State| s.answer(true)).build(k).key("save").autofocus());
    Dialog::new("unsaved", title)
        .open(true)
        .width(440.0)
        .fit()
        .body_padded(true)
        .on_close(close)
        .child(rune::col().w_full().gap(12.0).child(words(why).font(k.ty.text_small).color(k.c.text_muted).wrap().w_full()).children(options))
        .footer(foot)
        .build(k, layer);
}

pub static PENCIL: Icon = Icon {
    name: "ab-edit",
    view: 16.0,
    body: r#"<path d="M3 13L3.6 10.4L10.8 3.2A1.4 1.4 0 0 1 12.8 5.2L5.6 12.4L3 13ZM9.6 4.4L11.6 6.4" stroke="currentColor" stroke-linejoin="round" fill="none"/>"#,
};

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};
    use std::{env, fs};

    use super::*;
    use crate::convert::Folder;

    /// A window with a file in an editor.
    fn opened(path: &Path, viewer: Viewer) -> (State, PaneId) {
        let mut s = State::new();
        let w = s.windows[0].id;
        s.load(w, path);
        let id = s.focused(w);
        settle(&mut s);
        s.load_as(id, path, 0, Some(viewer));
        settle(&mut s);
        assert_eq!(s.pane(id).unwrap().open.as_ref().map(|o| o.viewer), Some(viewer), "{:?}", s.pane(id).unwrap().error);
        (s, id)
    }

    fn settle(s: &mut State) {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            s.absorb();
            if s.settled() && s.panes.iter().all(|p| !p.busy() && !p.saving) {
                s.absorb();
                return;
            }
            assert!(Instant::now() < end, "it takes too long");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn type_in(s: &mut State, id: PaneId, text: &str) {
        let edit = &mut s.body_mut::<text::Editor>(id).unwrap().edit;
        edit.set_caret(edit.text.len());
        edit.insert(text);
    }

    #[test]
    fn the_find_field_shows_until_it_is_closed() {
        let (mut s, id) = opened(&Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/tasks.py"), Viewer::Code);
        let p = s.pane_mut(id).unwrap();
        assert!(!p.is_finding() && p.find_hint().is_some());
        p.filter = rune::TextEdit::new("a");
        assert!(p.is_finding(), "a filter is never out of sight");
        p.stop_finding();
        assert!(!p.is_finding() && p.filter.text.is_empty());
    }

    #[test]
    fn edits_are_never_lost_without_a_question() {
        let f = Folder::new(&env::temp_dir()).unwrap();
        let (a, b) = (f.path().join("a.txt"), f.path().join("b.txt"));
        fs::write(&a, "one\r\ntwo\r\n").unwrap();
        fs::write(&b, "other").unwrap();
        let (mut s, id) = opened(&a, Viewer::Edit);
        let w = s.windows[0].id;
        assert!(!s.pane(id).unwrap().unsaved());
        type_in(&mut s, id, "three\n");
        // Another file in its place, closing the panel, and closing the tab.
        s.load(w, &b);
        assert_eq!(s.asking.take().unwrap().then, Then::Load { pane: id, path: b.clone(), sheet: 0, viewer: None });
        s.close_pane(id);
        assert_eq!(s.asking.take().unwrap().then, Then::ClosePane(id));
        let tab = s.win(w).active;
        s.new_tab(w);
        s.show_tab(w, tab);
        s.close_tab(w, tab);
        assert_eq!(s.asking.as_ref().unwrap().then, Then::CloseTab(w, tab));
        assert_eq!(s.pane(id).unwrap().path(), Some(&a), "nothing has happened yet");
        s.answer(true);
        settle(&mut s);
        assert_eq!(fs::read(&a).unwrap(), b"one\r\ntwo\r\nthree\r\n");
        assert_eq!(s.next, Some(Then::CloseTab(w, tab)));
        assert!(!s.pane(id).unwrap().unsaved());
        // Without saving, the file stays and the edits go.
        s.next = None;
        type_in(&mut s, id, "four");
        s.load(w, &b);
        s.answer(false);
        assert_eq!(s.next, Some(Then::Load { pane: id, path: b, sheet: 0, viewer: None }));
        assert_eq!(fs::read(&a).unwrap(), b"one\r\ntwo\r\nthree\r\n");
    }

    #[test]
    fn the_two_editors_of_markdown_hand_their_edits_over() {
        let f = Folder::new(&env::temp_dir()).unwrap();
        let a = f.path().join("a.md");
        fs::write(&a, "# One\r\n\r\n* two\r\n").unwrap();
        let (mut s, id) = opened(&a, Viewer::Edit);
        type_in(&mut s, id, "* three\n");
        s.load_as(id, &a, 0, Some(Viewer::Rich));
        assert!(s.asking.is_none(), "nothing is lost, so there is no question");
        settle(&mut s);
        assert!(s.pane(id).unwrap().unsaved());
        s.load_as(id, &a, 0, Some(Viewer::Edit));
        settle(&mut s);
        assert_eq!(s.body::<text::Editor>(id).unwrap().edit.text, "# One\n\n* two\n* three\n");
        s.load_as(id, &a, 0, Some(Viewer::Rich));
        settle(&mut s);
        s.save(id);
        settle(&mut s);
        assert!(!s.pane(id).unwrap().unsaved());
        assert_eq!(fs::read(&a).unwrap(), b"# One\r\n\r\n* two\r\n* three\r\n");
        // A viewer can't take edits, so this asks. What is given up doesn't come back in the next editor.
        s.load_as(id, &a, 0, Some(Viewer::Edit));
        settle(&mut s);
        type_in(&mut s, id, "gone");
        s.load_as(id, &a, 0, Some(Viewer::Reader));
        assert!(s.asking.is_some());
        s.answer(false);
        s.next = None;
        s.load_as(id, &a, 0, Some(Viewer::Rich));
        settle(&mut s);
        assert_eq!(s.pane(id).unwrap().viewer(), Some(Viewer::Rich));
        assert!(!s.pane(id).unwrap().unsaved());
    }

    #[test]
    fn a_file_that_changes_meanwhile_is_not_overwritten() {
        let f = Folder::new(&env::temp_dir()).unwrap();
        let a = f.path().join("a.txt");
        fs::write(&a, "one").unwrap();
        let (mut s, id) = opened(&a, Viewer::Edit);
        type_in(&mut s, id, " mine");
        fs::write(&a, "theirs!").unwrap();
        // The app notices, and what was typed stays.
        s.reload(id);
        settle(&mut s);
        assert!(s.pane(id).unwrap().unsaved() && s.pane(id).unwrap().stale.is_some());
        s.save(id);
        settle(&mut s);
        assert!(s.asking.as_ref().unwrap().changed);
        assert_eq!(fs::read(&a).unwrap(), b"theirs!");
        s.answer(true);
        settle(&mut s);
        assert_eq!(fs::read(&a).unwrap(), b"one mine");
        // Without edits, the editor follows the file.
        fs::write(&a, "newer").unwrap();
        s.reload(id);
        settle(&mut s);
        assert_eq!(s.body::<text::Editor>(id).unwrap().edit.text, "newer");
    }

    fn conflict_window(s: State) -> rune::Runtime<State> {
        let mut rt = rune::Runtime::new(s, crate::view::view, (1000.0, 700.0), rune::Env::new(true, 1.0));
        rt.frame(0.0);
        rt.frame(1.0);
        rt
    }

    #[test]
    fn comparing_edits_keeps_both_versions_and_cleans_up_the_snapshot() {
        let f = Folder::new(&env::temp_dir()).unwrap();
        let path = f.path().join("conflict.txt");
        fs::write(&path, "first\n").unwrap();
        let (mut s, id) = opened(&path, Viewer::Edit);
        let w = s.windows[0].id;
        type_in(&mut s, id, "mine");
        fs::write(&path, "theirs").unwrap();
        s.close_pane(id);
        s.answer(true);
        settle(&mut s);
        assert!(s.asking.as_ref().unwrap().changed);
        let mut rt = conflict_window(s);
        rt.click("compare-edits");
        settle(&mut rt.state);
        rt.invalidate();
        rt.frame(2.0);
        rt.frame(3.0);
        let other = rt.state.focused(w);
        let comparison = rt.state.win(w).active;
        rt.click("back-to-editor");
        let mut s = rt.state;
        assert_eq!(s.focused(w), id);
        let p = s.pane(other).unwrap();
        assert_eq!(p.viewer(), Some(Viewer::Compare), "{:?}", p.error);
        assert_eq!(p.path(), Some(&path));
        let copy = p.with.clone().unwrap();
        assert_eq!(p.snapshot.as_ref().unwrap().editor, id);
        assert_eq!(fs::read(&copy).unwrap(), b"first\nmine");
        assert_eq!(fs::read(&path).unwrap(), b"theirs");
        assert!(!s.recent.contains(&copy));
        assert!(s.pane(id).unwrap().unsaved());
        assert!(s.next.is_none() && s.waiting.is_none() && s.asking.is_none());
        type_in(&mut s, id, " later");
        assert_eq!(fs::read(&copy).unwrap(), b"first\nmine");
        let closed = s.closed.len();
        s.close_tab(w, comparison);
        assert_eq!(s.closed.len(), closed);
        assert!(!copy.parent().unwrap().exists());
        assert_eq!(s.focused(w), id);
        assert_eq!(s.body::<text::Editor>(id).unwrap().edit.text, "first\nmine later");
    }

    #[test]
    fn save_as_from_a_conflict_keeps_both_files_before_closing() {
        let f = Folder::new(&env::temp_dir()).unwrap();
        let path = f.path().join("original.txt");
        let copy = f.path().join("mine.txt");
        fs::write(&path, "first").unwrap();
        let (mut s, id) = opened(&path, Viewer::Edit);
        type_in(&mut s, id, " mine");
        fs::write(&path, "theirs").unwrap();
        s.close_pane(id);
        s.answer(true);
        settle(&mut s);
        let mut rt = conflict_window(s);
        rt.click("save-as");
        let (_, options) = rt.file_dialog().unwrap();
        assert_eq!(options.directory.as_deref(), path.parent());
        assert_eq!(options.file_name.as_deref(), Some("original.txt"));
        rt.resolve_file_dialog(None).unwrap();
        rt.frame(2.0);
        assert!(rt.state.asking.as_ref().unwrap().changed);
        assert!(rt.state.pane(id).unwrap().unsaved());
        rt.frame(3.0);
        rt.click("save-as");
        rt.resolve_file_dialog(Some(copy.clone())).unwrap();
        rt.frame(4.0);
        let mut s = rt.state;
        assert!(s.next.is_none());
        settle(&mut s);
        assert_eq!(s.next, Some(Then::ClosePane(id)));
        assert_eq!(fs::read(path).unwrap(), b"theirs");
        assert_eq!(fs::read(copy).unwrap(), b"first mine");
        assert!(!s.pane(id).unwrap().unsaved());
    }

    #[test]
    fn save_as_moves_the_editor_only_after_success() {
        let f = Folder::new(&env::temp_dir()).unwrap();
        let (a, b, c) = (f.path().join("a.txt"), f.path().join("b.txt"), f.path().join("c.txt"));
        fs::write(&a, b"\xef\xbb\xbfhello\r\n").unwrap();
        fs::write(&b, "existing").unwrap();
        let (mut s, id) = opened(&a, Viewer::Edit);
        type_in(&mut s, id, "mine\n");
        fs::write(&a, "theirs").unwrap();
        s.write(id, Target::New(b.clone()));
        settle(&mut s);
        assert_eq!(fs::read(&b).unwrap(), b"existing");
        let p = s.pane(id).unwrap();
        assert!(p.unsaved() && p.error.is_some() && p.path() == Some(&a));
        s.write(id, Target::New(a.clone()));
        settle(&mut s);
        assert!(s.asking.take().unwrap().changed);
        s.write(id, Target::New(c.clone()));
        type_in(&mut s, id, "later");
        settle(&mut s);
        assert_eq!(fs::read(&c).unwrap(), b"\xef\xbb\xbfhello\r\nmine\r\n");
        assert_eq!(s.pane(id).unwrap().path(), Some(&c));
        assert_eq!(s.recent.first(), Some(&c));
        assert!(s.pane(id).unwrap().unsaved());
        s.save(id);
        settle(&mut s);
        assert!(!s.pane(id).unwrap().unsaved());
        assert_eq!(fs::read(&c).unwrap(), b"\xef\xbb\xbfhello\r\nmine\r\nlater");
        assert_eq!(fs::read(&a).unwrap(), b"theirs");
    }

    #[test]
    fn save_as_preserves_untouched_files_in_every_editor() {
        let f = Folder::new(&env::temp_dir()).unwrap();
        for (viewer, name) in [
            (Viewer::Edit, "tasks.py"),
            (Viewer::Cells, "people.csv"),
            (Viewer::Rich, "notes.md"),
            (Viewer::Bytes, "raw.bin"),
            (Viewer::Paper, "page.pdf"),
            (Viewer::Draw, "dot.png"),
        ] {
            let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples").join(name);
            let copy = f.path().join(name);
            let (mut s, id) = opened(&source, viewer);
            s.write(id, Target::New(copy.clone()));
            settle(&mut s);
            assert_eq!(s.pane(id).unwrap().path(), Some(&copy));
            assert_eq!(fs::read(copy).unwrap(), fs::read(source).unwrap());
        }
    }

    #[test]
    fn a_failed_save_stops_what_waited_for_it() {
        let f = Folder::new(&env::temp_dir()).unwrap();
        let a = f.path().join("a.txt");
        fs::write(&a, "one").unwrap();
        let (mut s, id) = opened(&a, Viewer::Edit);
        type_in(&mut s, id, "!");
        let mut mode = fs::metadata(&a).unwrap().permissions();
        mode.set_readonly(true);
        fs::set_permissions(&a, mode).unwrap();
        s.close_pane(id);
        s.answer(true);
        settle(&mut s);
        let p = s.pane(id).unwrap();
        assert!(p.unsaved() && p.error.as_ref().unwrap().contains("can't be saved"));
        assert!(s.next.is_none() && s.waiting.is_none());
    }

    #[test]
    fn each_file_gets_the_editors_that_suit_it() {
        let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples");
        let editors = |name: &str| {
            let l = crate::load::load(&samples.join(name), 0, None, &Default::default()).unwrap();
            l.choices.into_iter().filter(|v| is_editor(*v)).collect::<Vec<_>>()
        };
        assert_eq!(editors("people.csv"), [Viewer::Cells, Viewer::Edit, Viewer::Bytes]);
        for name in ["tasks.py", "object.json", "page.html", "text.svg", "deploy.yaml", "shop.log", "feed.xml"] {
            assert_eq!(editors(name), [Viewer::Edit, Viewer::Bytes], "{name}");
        }
        assert_eq!(editors("notes.md"), [Viewer::Rich, Viewer::Edit, Viewer::Bytes]);
        for name in ["people.csv.gz", "book.xlsx", "letter.docx", "raw.bin", "files.zip", "letter.pages", "shop.sqlite"] {
            assert_eq!(editors(name), [Viewer::Bytes], "{name}");
        }
        assert_eq!(editors("page.pdf"), [Viewer::Paper, Viewer::Bytes]);
        for name in ["dot.png", "dot.heic", "dot.tiff"] {
            assert_eq!(editors(name), [Viewer::Draw, Viewer::Bytes], "{name}");
        }
    }

    /// Opening a file in an editor and saving it changes nothing.
    #[test]
    fn samples_are_saved_as_they_were() {
        let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples");
        let f = Folder::new(&env::temp_dir()).unwrap();
        for entry in fs::read_dir(samples).unwrap() {
            let path = entry.unwrap().path();
            let copy = f.path().join(file_name(&path));
            fs::copy(&path, &copy).unwrap();
            let Ok(l) = crate::load::load(&copy, 0, None, &Default::default()) else { continue };
            for viewer in l.choices.into_iter().filter(|v| is_editor(*v)) {
                let (mut s, id) = opened(&copy, viewer);
                assert!(!s.pane(id).unwrap().unsaved(), "{copy:?}");
                let Some(job) = s.pane_mut(id).unwrap().open.as_mut().unwrap().body.as_mut().unwrap().save() else {
                    // Pictures of these types are only for looking, and the editor says so.
                    let ending = crate::viewer::extension(&file_name(&path));
                    assert!(viewer == Viewer::Draw && ["avif", "icns", "jp2", "jxl", "psd"].contains(&&*ending), "{copy:?}");
                    continue;
                };
                assert!(job(true.into()).is_ok());
                assert_eq!(fs::read(&copy).unwrap(), fs::read(&path).unwrap(), "{copy:?}");
            }
        }
    }
}
