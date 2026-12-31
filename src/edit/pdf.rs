//! Editing PDFs: `file.rs` finds the objects of a file and `object.rs` reads and writes them. `draft.rs` has the changes, which are
//! written after the last byte of the file. `pages.rs`, `marks.rs` and `forms.rs` make them, and `font.rs` has the letters. `canvas.rs` is
//! what is drawn over the pages and what the mouse does, `strip.rs` the list of small pages
//! and `sign.rs` signatures. `work.rs` runs beside the window.

mod canvas;
mod draft;
mod file;
mod font;
mod forms;
mod icons;
#[cfg(any(test, not(target_os = "macos")))]
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub mod make;
pub mod marks;
mod object;
mod pages;
mod sign;
mod strip;
#[cfg(test)]
pub mod tests;
mod work;

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Receiver;
use std::thread;
use std::time::{Duration, Instant};

use rune::{El, Icon, Key, KeyEvent, NativeView, Tx, Waker, col, el, row, text};
use rune_kit::{Button, ButtonVariant, Dialog, IconButton, IconButtonVariant, Kit};

use self::canvas::{Drawn, Gesture, Writing};
use self::draft::Draft;
use self::file::{DAMAGED, Pdf};
use self::forms::{Field, Form};
use self::marks::{Kind, Mark};
use self::pages::Picture;
use self::work::Worker;
use super::file::{Kept, Trouble, read_bytes};
use super::grid::{REDO, UNDO};
use super::tools::{self, BAR, Bar, Ink, LETTERS, Marks, Own, SIZES, Shown};
use super::{Job, Saved};
use crate::pane::{Pane, PaneId, next_version};
use crate::pdf::{Line, Now, Place, Read, Spot, View, is_headless};
use crate::system::{IS_MACOS, NAME};
use crate::theme::{self, Paint};
use crate::view::{Tone, banner, count};
use crate::viewer::{Body, Make, Source};
use crate::web::Broken;
use crate::{State, keys};

const MOST: u64 = 512 << 20;
/// Steps that can be undone, and pages that all of them hold together.
const STEPS: usize = 200;
const HELD: usize = 1_000_000;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tool {
    Select,
    Mark(Kind),
    Image,
    Deleter,
    /// A signature is placed with the next click.
    Sign,
}

/// What a worker has made for the editor.
enum Made {
    /// The draft with pages from elsewhere, and where they are.
    Pages(Box<Draft>, std::ops::Range<usize>),
    Files(Vec<PathBuf>),
    /// A picture, and the page and point where it goes.
    Picture(Box<Picture>, usize, marks::Point),
}

struct Task {
    about: &'static str,
    stop: Arc<AtomicBool>,
    done: Receiver<Result<Made, String>>,
}

/// A page, the place of a mark in its list, and what is changed about it.
type Fold = (usize, usize, &'static str);

/// The marks and fields of a page, by what the page looks like.
type Known = Arc<(Vec<Mark>, Vec<Field>)>;

pub struct Editor {
    /// Before `slot`, so that it goes before the view it is in.
    view: Option<View>,
    slot: NativeView,
    kept: Kept,
    file: Arc<[u8]>,
    draft: Draft,
    /// How many pages the file has.
    first: usize,
    form: Form,
    /// The state of the draft, 0 for the file as it was.
    mark: u64,
    past: Vec<(u64, Draft)>,
    ahead: Vec<(u64, Draft)>,
    on_disk: u64,
    worker: Worker,
    /// The state that is on screen.
    seen: u64,
    now: Now,
    places: Vec<Place>,
    known: RefCell<HashMap<u64, Known>>,
    tool: Tool,
    /// The colour of marks, and the one of highlighters.
    inks: [Ink; 2],
    /// The width of lines, in thousandths of a page's width.
    size: f64,
    bar: Bar,
    /// The lines of the text that is selected.
    lines: Vec<Line>,
    /// The mark in use: its page, and its place in the page's list.
    picked: Option<(usize, usize)>,
    /// It was only just written, so the next click writes again.
    quiet: bool,
    /// The mark and the kind of change that further ones of the same kind belong to, as one step.
    folding: Option<Fold>,
    gesture: Option<Gesture>,
    writing: Option<Writing>,
    /// The field whose options show.
    menu: Option<(usize, Field)>,
    /// What was drawn but is not on screen yet, with the state that has it.
    fresh: Vec<(u64, Drawn)>,
    strip: strip::Strip,
    sign: sign::Sign,
    signature: Option<Picture>,
    /// Something to say, and a file that it is about.
    said: Option<(Tone, String, Option<PathBuf>)>,
    task: Option<Task>,
    /// The question about the signature of the file, and that it was answered.
    asks: bool,
    agreed: bool,
    needle: String,
    on_screen: bool,
    dressed: Cell<Option<Paint>>,
    /// Where the pages are in the window.
    area: [f32; 4],
    /// How far they are scrolled when there is no view, as in tests.
    top: f64,
    waker: Waker,
}

pub fn prepare(source: Source) -> Result<Make, String> {
    let (kept, file) = read_bytes(&source.path, MOST)?;
    let file: Arc<[u8]> = file.into();
    let read = open(&file);
    Ok(Box::new(move |waker| {
        let (draft, read) = match read {
            Ok(r) => r,
            Err(why) => return Box::new(Broken { why }),
        };
        let slot = NativeView::new();
        let worker = Worker::new(&waker);
        worker.show(0, draft.clone());
        // On macOS a run without a window has nothing to put a view in, and shows pictures of the pages.
        let view = if is_headless() && IS_MACOS { None } else { View::new(&slot, read, waker.clone()) };
        if let Some(v) = &view {
            v.follow(f64::from(BAR));
        }
        let form = draft.form();
        let said = notes(&form).map(|s| (Tone::Info, s.to_owned(), None));
        Box::new(Editor {
            view,
            slot,
            kept,
            file,
            first: draft.pages.len(),
            draft,
            form,
            mark: 0,
            past: Vec::new(),
            ahead: Vec::new(),
            on_disk: 0,
            worker,
            seen: 0,
            now: Now::default(),
            places: Vec::new(),
            known: RefCell::default(),
            tool: Tool::Select,
            inks: tools::FIRST,
            size: tools::SIZE,
            bar: Bar::default(),
            lines: Vec::new(),
            picked: None,
            quiet: false,
            folding: None,
            gesture: None,
            writing: None,
            menu: None,
            fresh: Vec::new(),
            strip: strip::Strip::default(),
            sign: sign::Sign::default(),
            signature: None,
            said,
            task: None,
            asks: false,
            agreed: false,
            needle: String::new(),
            on_screen: true,
            dressed: Cell::new(None),
            area: [0.0; 4],
            top: 0.0,
            waker,
        })
    }))
}

/// Reads a file for editing, or says why it can only be viewed.
fn open(file: &Arc<[u8]>) -> Result<(Draft, Read), String> {
    let pdf = Pdf::open(file.clone())?;
    if pdf.trailer.has("Encrypt") {
        return Err("This PDF is protected. It can be viewed, but AB+ can't change it".into());
    }
    let draft = Draft::new(Arc::new(pdf))?;
    if draft.form().made {
        return Err("This is an XFA form, whose pages are made by a program. It can be viewed, but AB+ can't change it".into());
    }
    let (read, pages) = Read::new(file).ok_or(DAMAGED)?;
    if pages != draft.pages.len() {
        return Err(DAMAGED.into());
    }
    Ok((draft, read))
}

fn notes(form: &Form) -> Option<&'static str> {
    if form.xfa {
        return Some("The fields of this form are of the XFA kind, which can't be filled in here. Pages and marks can be changed.");
    }
    form.counts.then_some("This form calculates some of its values with scripts. They don't run here, so those values stay as they are.")
}

/// Where the pages of an editor are, for the viewer that takes its place.
pub fn place_of(old: &dyn Any) -> Option<Spot> {
    old.downcast_ref::<Editor>()?.view.as_ref().map(|v| v.spot())
}

/// The view that an editor shows its pages in.
#[cfg(not(target_os = "macos"))]
pub fn view_of(s: &State, id: PaneId) -> Option<&View> {
    s.body::<Editor>(id)?.view.as_ref()
}

/// Makes a handler for the editor of a panel.
fn with(id: PaneId, f: impl Fn(&mut Editor) + 'static) -> impl Fn(&mut State) + 'static {
    move |s| on(s, id, &f)
}

fn on(s: &mut State, id: PaneId, f: impl FnOnce(&mut Editor)) {
    if let Some(e) = s.body_mut::<Editor>(id) {
        f(e);
    }
}

impl Editor {
    /// Changes the draft in a way that can be undone.
    fn change(&mut self, f: impl FnOnce(&mut Draft)) {
        let before = self.draft.clone();
        f(&mut self.draft);
        self.commit(before);
    }

    fn commit(&mut self, before: Draft) {
        self.past.push((self.mark, before));
        let most = (HELD / self.draft.pages.len().max(1)).clamp(1, STEPS);
        if self.past.len() > most {
            self.past.remove(0);
        }
        self.ahead.clear();
        self.mark = next_version();
        self.show_draft();
    }

    /// Changes a mark. Further changes of the same kind, as from a slider, are one step to undo.
    fn fold(&mut self, key: Fold, f: impl FnOnce(&mut Draft)) {
        if self.folding == Some(key) {
            f(&mut self.draft);
            self.ahead.clear();
            self.mark = next_version();
            self.show_draft();
        } else {
            self.change(f);
        }
        self.folding = Some(key);
        self.picked = Some((key.0, key.1));
    }

    fn show_draft(&mut self) {
        self.picked = None;
        self.folding = None;
        self.menu = None;
        self.unselect();
        self.strip.keep_to(self.draft.pages.len());
        self.worker.show(self.mark, self.draft.clone());
    }

    fn unselect(&mut self) {
        self.lines.clear();
        if let Some(v) = &self.view {
            v.select_none();
        }
    }

    fn undo(&mut self) {
        // What is being written goes first.
        if self.writing.take().is_some() || self.task.is_some() {
            return;
        }
        if let Some((mark, draft)) = self.past.pop() {
            self.ahead.push((std::mem::replace(&mut self.mark, mark), std::mem::replace(&mut self.draft, draft)));
            self.fresh.clear();
            self.show_draft();
        }
    }

    fn redo(&mut self) {
        if self.task.is_some() {
            return;
        }
        if let Some((mark, draft)) = self.ahead.pop() {
            self.past.push((std::mem::replace(&mut self.mark, mark), std::mem::replace(&mut self.draft, draft)));
            self.show_draft();
        }
    }

    fn command(&mut self, key: char) {
        if let Some(v) = &self.view {
            return v.command(key);
        }
        let high = f64::from(self.area[3]);
        match key {
            'u' => self.top -= high * 0.9,
            'd' => self.top += high * 0.9,
            'k' => self.top -= 40.0,
            'j' => self.top += 40.0,
            'h' => self.top = 0.0,
            _ => {}
        }
    }

    fn known(&self, page: usize) -> Known {
        let look = self.draft.pages[page].look;
        let mut known = self.known.borrow_mut();
        if known.len() > 400 {
            known.clear();
        }
        known.entry(look).or_insert_with(|| Arc::new((self.draft.marks(page), self.draft.fields(page)))).clone()
    }

    fn pick_tool(&mut self, tool: Tool) {
        self.finish();
        // Text that is selected already gets the mark at once.
        if let Tool::Mark(kind @ (Kind::Highlight | Kind::Marker | Kind::Underline | Kind::Strike)) = tool
            && !self.lines.is_empty()
        {
            return self.mark_lines(if kind == Kind::Marker { Kind::Highlight } else { kind });
        }
        self.unselect();
        if tool == Tool::Sign {
            self.picked = None;
            return self.start_signing();
        }
        self.tool = tool;
    }

    /// The colour and the opacity of a new mark.
    fn ink_of(&self, kind: Kind) -> (marks::Colour, f64) {
        let ink = self.inks[usize::from(matches!(kind, Kind::Highlight | Kind::Marker))];
        (shares(ink.rgb), ink.alpha)
    }

    /// What the editor has to say, under the tools.
    fn notice(&self, id: PaneId, k: &Kit) -> Option<El> {
        let bar = if let Some(t) = &self.task {
            let stop = Button::new("Stop").variant(ButtonVariant::Ghost).on_press(with(id, |e| {
                if let Some(t) = e.task.take() {
                    t.stop.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }));
            row().gap(8.0).center_y().child(text(t.about).font(k.ty.text_small).color(k.c.text_base)).child(stop.build(k).key("stop"))
        } else {
            let (tone, what, file) = self.said.as_ref()?;
            let banner = banner(*tone, what, k).on_close(with(id, |e| e.said = None)).build(k).key("said").grow(1.0).min_w(0.0);
            let open = file.clone().map(|f| {
                let open = move |s: &mut State, tx: &mut Tx| {
                    let w = s.window_of(tx.window_key());
                    s.open_kept(w, &f);
                };
                Button::new("Open").variant(ButtonVariant::Neutral).on_press(open).build(k).key("open-made").shrink_by(0.0)
            });
            row().gap(8.0).center_y().child(banner).children(open)
        };
        let card = bar.key("pdf-said").max_w(560.0).fill(k.c.surface_raised).border(1.0, k.c.border_muted).radius(8.0).px(8.0).py(4.0);
        Some(row().key("pdf-notice").absolute(0.0, BAR + 8.0).w_full().px(12.0).justify_center().child(card))
    }

    fn ask_signed(&self, id: PaneId, k: &Kit, layer: &mut Vec<El>) {
        let close = |s: &mut State, id: PaneId| {
            // What waited for this file to be saved must not happen now.
            s.cancel_save(id);
            on(s, id, |e| e.asks = false);
        };
        let save = move |s: &mut State| {
            on(s, id, |e| (e.asks, e.agreed) = (false, true));
            s.resume_save(id);
        };
        let button = |name: &str, variant| Button::new(name).variant(variant);
        let foot = row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(el().grow(1.0))
            .child(button("Cancel", ButtonVariant::Neutral).on_press(move |s: &mut State| close(s, id)).build(k).key("cancel"))
            .child(button("Save", ButtonVariant::Submit).on_press(save).build(k).key("save-signed"));
        let why = "This PDF has a digital signature. It confirms the file as it was signed, so programs will report the changed file as altered.";
        Dialog::new("signed", "Save over a signed PDF?")
            .open(true)
            .width(440.0)
            .fit()
            .body_padded(true)
            .on_close(move |s: &mut State| close(s, id))
            .child(text(why).font(k.ty.text_small).color(k.c.text_muted).wrap().w_full())
            .footer(foot)
            .build(k, layer);
    }
}

impl Body for Editor {
    fn view(&self, _: &State, pane: &Pane, k: &Kit) -> El {
        let id = pane.id;
        let paint = theme::paint(k);
        if self.dressed.replace(Some(paint)) != Some(paint)
            && let Some(v) = &self.view
        {
            v.show(self.on_screen, paint);
        }
        let pages =
            col().key("pdf-pages").grow(1.0).h_full().min_w(0.0).min_h(0.0).clip_rounded(0.0).child(self.canvas(id, k)).children(self.notice(id, k));
        row()
            .key("edit-pdf")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .children(self.strip.open.then(|| self.strip_view(id, k).pt(BAR)))
            .child(pages)
            .child(el().key("pdf-bar-place").absolute(0.0, 0.0).w_full().h(BAR).child(tools::view(self, &self.bar, id, k)))
    }

    fn over(&self, pane: &Pane, k: &Kit, layer: &mut Vec<El>) {
        self.options(pane.id, k, layer);
        tools::over(self, &self.bar, pane.id, k, layer);
        self.sign_dialog(pane.id, k, layer);
        if self.asks {
            self.ask_signed(pane.id, k, layer);
        }
    }

    fn summary(&self) -> String {
        if !self.needle.is_empty() {
            return self.now.matches();
        }
        let pages = count(self.draft.pages.len(), "page");
        if self.now.page > 0 && self.draft.pages.len() > 1 { format!("Page {} of {}", self.now.page, self.draft.pages.len()) } else { pages }
    }

    fn tools(&self, pane: &Pane, width: f32, k: &Kit) -> Vec<El> {
        let id = pane.id;
        let tool = |icon: &'static Icon, help: &str, keys: &str, able: bool| {
            IconButton::new(icon).variant(IconButtonVariant::Ghost).help(help).shortcut(keys).disabled(!able)
        };
        let still = self.task.is_none();
        let undo = tool(&UNDO, "Undo", "mod+z", still && (!self.past.is_empty() || self.writing.is_some()));
        let redo = tool(&REDO, "Redo", "mod+shift+z", still && !self.ahead.is_empty());
        let mut out = vec![
            undo.on_press(with(id, Editor::undo)).build(k).key(format!("undo-{id}")),
            redo.on_press(with(id, Editor::redo)).build(k).key(format!("redo-{id}")),
        ];
        if self.now.zoom > 0.0 {
            let level = Button::new(format!("{:.0}%", self.now.zoom * 100.0)).variant(ButtonVariant::Ghost).help("Fit the width");
            out.push(level.shortcut(keys::ACTUAL_SIZE).on_press(with(id, |e| e.command('0'))).build(k).key("zoom-reset"));
        }
        if width > 620.0 {
            let (smaller, larger) =
                (tool(&crate::web::ZOOM_OUT, "Smaller", keys::ZOOM_OUT, true), tool(&crate::web::ZOOM_IN, "Larger", keys::ZOOM_IN, true));
            out.push(smaller.on_press(with(id, |e| e.command('-'))).build(k).key("zoom-out"));
            out.push(larger.on_press(with(id, |e| e.command('+'))).build(k).key("zoom-in"));
        }
        out
    }

    fn search_hint(&self) -> Option<&'static str> {
        Some("Find in PDF")
    }

    fn search(&mut self, needle: &str) {
        self.needle = needle.trim().to_owned();
        if let Some(v) = &self.view {
            v.find(&self.needle);
        }
    }

    fn on_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let shift = ev.mods.shift;
        let key = match &ev.key {
            Key::Command('z') if shift => return self.did(Editor::redo),
            Key::Command('z') => return self.did(Editor::undo),
            Key::Command('c') if !self.lines.is_empty() => return self.view.as_ref().is_some_and(|v| v.copy(tx)),
            Key::Command('d') if self.picked.is_some() => return self.did(Editor::duplicate_picked),
            Key::Command('a') if self.strip.open => return self.did(|e| e.strip.choose_all(e.draft.pages.len())),
            Key::Command('=' | '+') => '+',
            Key::Command('-') => '-',
            Key::Command('0') => '0',
            Key::Command('g') | Key::Enter if !self.needle.is_empty() => {
                if let Some(v) = &self.view {
                    v.step(shift);
                }
                return true;
            }
            Key::Backspace | Key::Delete if self.picked.is_some() => return self.did(Editor::remove_picked),
            Key::Backspace | Key::Delete if self.strip.open => return self.did(Editor::delete_chosen),
            Key::Escape if tools::on_key(self, ev) => return true,
            Key::Escape => {
                let had = self.gesture.take().is_some() || self.picked.take().is_some() || self.tool != Tool::Select || !self.lines.is_empty();
                self.tool = Tool::Select;
                self.unselect();
                return had;
            }
            Key::Text(t) if t == " " => {
                if shift {
                    'u'
                } else {
                    'd'
                }
            }
            Key::Text(_) => return tools::on_key(self, ev),
            Key::Up | Key::Down | Key::Left | Key::Right if self.picked.is_some() => {
                let far = if shift { 10.0 } else { 1.0 };
                let by = match ev.key {
                    Key::Up => [0.0, -far],
                    Key::Down => [0.0, far],
                    Key::Left => [-far, 0.0],
                    _ => [far, 0.0],
                };
                return self.did(|e| e.nudge(by));
            }
            Key::Enter => {
                let Some((page, m)) = self.used().filter(|u| u.1.free && matches!(u.1.kind, Kind::Note | Kind::Text)) else { return false };
                return self.did(|e| e.reword(page, m));
            }
            Key::PageUp | Key::Left => 'u',
            Key::PageDown | Key::Right => 'd',
            Key::Up => 'k',
            Key::Down => 'j',
            Key::Home => 'h',
            Key::End => 'e',
            _ => return false,
        };
        self.command(key);
        true
    }

    fn poll(&mut self) -> bool {
        // Headless frames don't take real time, so there the window waits for its workers.
        let from = Instant::now();
        while is_headless() && self.worker.is_busy() && from.elapsed() < Duration::from_secs(5) {
            thread::sleep(Duration::from_millis(1));
        }
        let mut changed = self.take_made();
        changed |= self.sign.poll();
        changed |= tools::poll(self);
        match self.worker.ready() {
            Some((mark, Ok(read))) => {
                self.seen = mark;
                // The view opens the file itself first.
                let touched = mark != 0 || !self.past.is_empty() || !self.ahead.is_empty();
                if let Some(v) = self.view.as_ref().filter(|_| touched) {
                    v.swap(read);
                    v.find(&self.needle);
                }
                changed = true;
            }
            Some((_, Err(why))) => {
                self.said = Some((Tone::Problem, format!("{why}."), None));
                changed = true;
            }
            None => {}
        }
        if let Some(why) = self.worker.recognition_error() {
            self.said = Some((Tone::Problem, why, None));
            changed = true;
        }
        changed |= self.worker.news();
        if let Some(v) = self.view.as_ref().filter(|_| is_headless()) {
            v.wait();
        }
        // Until the view shows them itself.
        if !self.fresh.is_empty() && self.view.as_ref().is_none_or(View::is_current) {
            let seen = self.seen;
            self.fresh.retain(|(m, _)| *m > seen);
        }
        if let Some(v) = &self.view {
            let (now, places) = (v.now(), v.places());
            changed |= now != self.now || places != self.places;
            (self.now, self.places) = (now, places);
        } else {
            let places = self.plain_places();
            changed |= places != self.places;
            self.places = places;
        }
        changed
    }

    fn frame(&mut self, now: f64, tx: &mut Tx) -> bool {
        let Some(v) = self.view.as_ref().filter(|v| v.frame(now, tx)) else { return false };
        self.places = v.places();
        true
    }

    fn resume(&mut self, old: &mut dyn Any) {
        if let Some(old) = old.downcast_mut::<Editor>() {
            if old.kept.same_bytes(&self.kept) {
                // Nothing is new but the date, so what was done stays.
                std::mem::swap(&mut self.kept, &mut old.kept);
                std::mem::swap(self, old);
            } else if let (Some(a), Some(b)) = (&self.view, &old.view) {
                a.go_back(b.spot());
            }
            return;
        }
        if let (Some(old), Some(v)) = (old.downcast_ref::<crate::pdf::Pages>(), &self.view)
            && let Some(before) = &old.view
        {
            v.go_back(before.spot());
        }
    }

    fn unsaved(&self) -> bool {
        self.mark != self.on_disk || self.writing.as_ref().is_some_and(Writing::changed)
    }

    fn save(&mut self) -> Option<Job> {
        self.finish();
        // Text with letters that can't be written stays open.
        if self.writing.is_some() || self.task.is_some() {
            return None;
        }
        let (kept, file, draft, mark) = (self.kept.clone(), self.file.clone(), self.draft.clone(), self.mark);
        if mark != 0 && self.form.signed && !self.agreed {
            self.asks = true;
            return None;
        }
        Some(Box::new(move |over| {
            if mark == 0 {
                return Ok(Saved { kept: kept.save_bytes(&file, over)?, mark, text: None });
            }
            let failed = |why: String| Trouble::Failed(format!("{} can't be saved: {why}", crate::load::file_name(&kept.path)));
            let bytes = draft.write().map_err(failed)?;
            draft.verify(&bytes).map_err(failed)?;
            // The system has to agree.
            if Read::new(&bytes).map(|r| r.1) != Some(draft.pages.len()) {
                return Err(failed(format!("{NAME} can't read the new file")));
            }
            Ok(Saved { kept: kept.save_bytes(&bytes, over)?, mark, text: None })
        }))
    }

    fn asks(&self) -> bool {
        self.asks
    }

    fn saved(&mut self, saved: Saved) {
        self.kept = saved.kept;
        self.on_disk = saved.mark;
    }

    fn shown(&mut self, on: bool) {
        self.on_screen = on;
        if let Some(v) = &self.view {
            v.show(on, self.dressed.get().unwrap_or_default());
        }
    }
}

impl Marks for Editor {
    fn bar(&mut self) -> &mut Bar {
        &mut self.bar
    }

    fn current(&self) -> Shown {
        let used = self.used().and_then(|(page, m)| Some((self.unit(page), m.look?)));
        let tool = match self.tool {
            Tool::Select => Some(tools::Tool::Select),
            Tool::Mark(Kind::Ink) => Some(tools::Tool::Pen),
            Tool::Mark(Kind::Marker) => Some(tools::Tool::Highlighter),
            Tool::Mark(Kind::Line) => Some(tools::Tool::Line),
            Tool::Mark(Kind::Arrow) => Some(tools::Tool::Arrow),
            Tool::Mark(Kind::Box) => Some(tools::Tool::Box),
            Tool::Mark(Kind::Ellipse) => Some(tools::Tool::Ellipse),
            Tool::Mark(Kind::Text) => Some(tools::Tool::Text),
            Tool::Image => Some(tools::Tool::Image),
            Tool::Deleter => Some(tools::Tool::Deleter),
            Tool::Mark(_) | Tool::Sign => None,
        };
        let kind = used.as_ref().map(|u| u.1.kind).or(if let Tool::Mark(kind) = self.tool { Some(kind) } else { None });
        let (ink, size) = match &used {
            Some((unit, look)) => {
                let by = if look.kind == Kind::Text { LETTERS } else { 1.0 };
                (Ink { rgb: whole(look.colour), alpha: look.alpha }, if sizeless(look.kind) { self.size } else { look.width / unit / by })
            }
            None => (self.inks[self.slot()], self.size),
        };
        let number = if kind == Some(Kind::Text) { size * LETTERS } else { size };
        let marker = matches!(kind, Some(Kind::Highlight | Kind::Marker));
        Shown { tool, ink, marker, size: size.clamp(SIZES[0], SIZES[1]), range: SIZES, number }
    }

    fn own(&self) -> Vec<Own> {
        let own = |id, name, key, tool, apart| Own { id, name, key, on: self.tool == tool, apart };
        let pages = if self.strip.open { "Hide the pages" } else { "Show the pages" };
        vec![
            Own { id: "pages", name: pages, key: "", on: self.strip.open, apart: false },
            own("mark", "Highlight text", "L", Tool::Mark(Kind::Highlight), true),
            own("underline", "Underline text", "U", Tool::Mark(Kind::Underline), false),
            own("strike", "Strike out text", "S", Tool::Mark(Kind::Strike), false),
            own("note", "Note", "N", Tool::Mark(Kind::Note), true),
            own("sign", "Signature", "G", Tool::Sign, false),
        ]
    }

    fn take(&mut self, tool: tools::Tool) {
        self.pick_tool(match tool {
            tools::Tool::Select => Tool::Select,
            tools::Tool::Pen => Tool::Mark(Kind::Ink),
            tools::Tool::Highlighter => Tool::Mark(Kind::Marker),
            tools::Tool::Line => Tool::Mark(Kind::Line),
            tools::Tool::Arrow => Tool::Mark(Kind::Arrow),
            tools::Tool::Box => Tool::Mark(Kind::Box),
            tools::Tool::Ellipse => Tool::Mark(Kind::Ellipse),
            tools::Tool::Text => Tool::Mark(Kind::Text),
            tools::Tool::Image => Tool::Image,
            tools::Tool::Deleter => Tool::Deleter,
        });
    }

    fn ink(&mut self, ink: Ink) {
        if let Some(w) = self.writing.as_mut().filter(|w| w.is_new()) {
            w.colour = shares(ink.rgb);
        } else if self.restyle(|l, _| (l.colour, l.alpha) = (shares(ink.rgb), ink.alpha)) {
            return;
        }
        let slot = self.slot();
        self.inks[slot] = ink;
    }

    fn size(&mut self, size: f64) {
        let done = self.restyle(|l, unit| match l.kind {
            Kind::Text => l.width = size * LETTERS * unit,
            kind if sizeless(kind) => {}
            _ => l.width = size * unit,
        });
        if done {
            return;
        }
        self.size = size;
        let unit = self.writing.as_ref().map(|w| self.unit(w.page));
        if let (Some(w), Some(unit)) = (self.writing.as_mut().filter(|w| w.is_new()), unit) {
            w.size = size * LETTERS * unit;
        }
    }

    fn press(&mut self, id: &str) {
        let tool = match id {
            "pages" => return self.toggle_strip(),
            "mark" => Tool::Mark(Kind::Highlight),
            "underline" => Tool::Mark(Kind::Underline),
            "strike" => Tool::Mark(Kind::Strike),
            "note" => Tool::Mark(Kind::Note),
            "sign" => Tool::Sign,
            _ => return,
        };
        self.pick_tool(tool);
    }
}

/// Marks whose size nobody picks.
fn sizeless(kind: Kind) -> bool {
    matches!(kind, Kind::Note | Kind::Highlight | Kind::Underline | Kind::Strike)
}

/// A colour as PDFs have it, and back.
fn shares(colour: u32) -> marks::Colour {
    [16, 8, 0].map(|by| f64::from(colour >> by & 0xff) / 255.0)
}

fn whole(colour: marks::Colour) -> u32 {
    colour.iter().fold(0, |all, c| all << 8 | (c * 255.0).round() as u32)
}

impl Editor {
    /// The place in `inks` that the tool in use has.
    fn slot(&self) -> usize {
        usize::from(matches!(self.tool, Tool::Mark(Kind::Highlight | Kind::Marker)))
    }

    /// Runs `f`, for a key that is used up by it.
    fn did(&mut self, f: impl FnOnce(&mut Editor)) -> bool {
        f(self);
        true
    }

    /// Pages of the file are not in the draft any more.
    fn lost_pages(&self) -> bool {
        let left: BTreeSet<u32> = self.draft.pages.iter().map(|p| p.num).filter(|n| *n < self.draft.pdf.size).collect();
        left.len() < self.first
    }
}
