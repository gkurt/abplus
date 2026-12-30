//! The list of small pages: moving, turning, copying and deleting them, pages from other files, and new files from pages.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{TryRecvError, channel};
use std::thread;

use rune::{Align, Drag, El, FileDialogOptions, Icon, Phase, SurfaceFit, Tx, col, el, row, text};
use rune_kit::{IconButton, IconButtonVariant, Kit, ScrollBar as _};

use super::draft::Draft;
use super::file::Pdf;
use super::marks::Point;
use super::pages::Picture;
use super::{Editor, Made, Task, icons, on, with};
use crate::State;
use crate::convert::{Folder, free, native, settle};
use crate::edit::tools::{BAR, icons as shared};
use crate::load::file_name;
use crate::pane::PaneId;
use crate::system::NAME;
use crate::view::{Fades, Tone, count};

const WIDTH: f32 = 190.0;
const ROW: f32 = 172.0;
/// The room for the picture of a page.
const PICTURE: [f32; 2] = [130.0, 140.0];
/// Files that one split can make.
const MOST_FILES: usize = 1000;
/// The largest file that pages or a picture come from.
const MOST: u64 = 512 << 20;

#[derive(Default)]
pub struct Strip {
    pub open: bool,
    chosen: BTreeSet<usize>,
    /// The page that Shift extends from.
    from: usize,
    /// Where the pages that are dragged would go.
    drop: Option<usize>,
    /// A press on a page that is chosen already picks it alone when it isn't dragged.
    alone: bool,
    /// The top of the list in the window, and how far it is scrolled.
    top: f32,
    scrolled: f32,
}

impl Strip {
    pub fn keep_to(&mut self, count: usize) {
        self.chosen.retain(|i| *i < count);
        self.drop = None;
    }

    pub fn choose_all(&mut self, count: usize) {
        self.chosen = (0..count).collect();
    }

    fn list(&self) -> Vec<usize> {
        self.chosen.iter().copied().collect()
    }
}

impl Editor {
    pub fn toggle_strip(&mut self) {
        self.strip.open = !self.strip.open;
        if self.strip.open && self.strip.chosen.is_empty() {
            let at = (self.now.page.max(1) as usize - 1).min(self.draft.pages.len() - 1);
            self.strip.chosen.insert(at);
            self.strip.from = at;
        }
    }

    /// Changes the pages, after what is being written on one.
    fn arrange(&mut self, f: impl FnOnce(&mut Draft)) {
        self.finish();
        if self.writing.is_none() && self.task.is_none() {
            self.change(f);
        }
    }

    pub fn delete_chosen(&mut self) {
        let list = self.strip.list();
        if list.len() == self.draft.pages.len() {
            self.said = Some((Tone::Info, "A PDF needs at least one page.".into(), None));
            return;
        }
        if list.is_empty() {
            return;
        }
        self.arrange(|d| d.delete_pages(&list));
        let next = list[0].min(self.draft.pages.len() - 1);
        self.strip.chosen = BTreeSet::from([next]);
        self.strip.from = next;
    }

    fn turn_chosen(&mut self, by: u8) {
        let list = self.strip.list();
        self.arrange(|d| d.turn_pages(&list, by));
    }

    fn duplicate_chosen(&mut self) {
        let list = self.strip.list();
        let mut why = None;
        self.arrange(|d| why = d.duplicate_pages(&list).err());
        if let Some(why) = why {
            self.said = Some((Tone::Problem, format!("{why}."), None));
            return;
        }
        self.strip.chosen = list.iter().enumerate().map(|(n, i)| i + n + 1).collect();
    }

    fn drag_page(&mut self, i: usize, d: &Drag, id: PaneId, tx: &mut Tx) {
        let count = self.draft.pages.len();
        match d.phase {
            Phase::Down => {
                let mods = d.press_mods();
                let strip = &mut self.strip;
                strip.alone = strip.chosen.contains(&i) && !mods.cmd && !mods.shift;
                if mods.shift {
                    strip.chosen = (strip.from.min(i)..=strip.from.max(i)).collect();
                } else if mods.cmd {
                    if !strip.chosen.remove(&i) {
                        strip.chosen.insert(i);
                    }
                    strip.from = i;
                } else if !strip.alone {
                    strip.chosen = BTreeSet::from([i]);
                    strip.from = i;
                }
            }
            Phase::Move if d.dx.hypot(d.dy) > 4.0 && self.strip.chosen.contains(&i) => {
                let y = d.window_point()[1] - self.strip.top;
                let at = ((y + self.strip.scrolled) / ROW).round().max(0.0) as usize;
                self.strip.drop = Some(at.min(count));
                // Near an end the list moves along.
                let high = self.area[3];
                let by = if y < 40.0 { y - 40.0 } else { (y - high + 90.0).max(0.0) };
                if by != 0.0 {
                    tx.scroll_to_y(format!("strip-{id}"), (self.strip.scrolled + by / 2.0).max(0.0));
                }
            }
            Phase::Move => {}
            Phase::Up => {
                let to = self.strip.drop.take().filter(|_| !d.cancelled());
                if let Some(to) = to {
                    let list = self.strip.list();
                    let same = list.windows(2).all(|w| w[0] + 1 == w[1]) && list.first().is_some_and(|f| (*f..=*f + list.len()).contains(&to));
                    if !same {
                        let mut range = 0..0;
                        self.arrange(|d| range = d.move_pages(&list, to));
                        self.strip.from = range.start;
                        self.strip.chosen = range.collect();
                    }
                } else if !d.cancelled() && d.dx.hypot(d.dy) <= 4.0 {
                    if self.strip.alone {
                        self.strip.chosen = BTreeSet::from([i]);
                        self.strip.from = i;
                    }
                    self.go(i);
                }
            }
        }
    }

    /// Shows a page.
    fn go(&mut self, page: usize) {
        match &self.view {
            Some(v) => v.go(page as i32 + 1, self.now.zoom),
            None => {
                self.top = (0..page)
                    .map(|i| {
                        let [w, h] = self.draft.size(i);
                        (f64::from(self.area[2]) - 16.0) * h / w + 8.0
                    })
                    .sum();
            }
        }
    }

    /// Runs `job` beside the window, with a flag that says when to stop.
    fn start(&mut self, about: &'static str, job: impl FnOnce(&AtomicBool) -> Result<Made, String> + Send + 'static) {
        self.finish();
        if self.task.is_some() || self.writing.is_some() {
            return;
        }
        let (send, done) = channel();
        let stop = Arc::<AtomicBool>::default();
        self.said = None;
        self.task = Some(Task { about, stop: stop.clone(), done });
        let waker = self.waker.clone();
        thread::spawn(move || {
            let _ = send.send(job(&stop));
            waker();
        });
    }

    /// Takes in what a task has made.
    pub fn take_made(&mut self) -> bool {
        let made = match self.task.as_ref().map(|t| t.done.try_recv()) {
            None | Some(Err(TryRecvError::Empty)) => return false,
            Some(Ok(made)) => made,
            Some(Err(TryRecvError::Disconnected)) => Err("The work has stopped because of an error in AB+".into()),
        };
        self.task = None;
        match made {
            Ok(Made::Pages(draft, range)) => {
                let before = std::mem::replace(&mut self.draft, *draft);
                self.commit(before);
                self.go(range.start);
                self.strip.from = range.start;
                self.strip.chosen = range.collect();
            }
            Ok(Made::Picture(picture, page, at)) if page < self.draft.pages.len() => {
                self.change(|d| Editor::put_picture(d, page, at, &picture));
                self.pick_last(page);
            }
            Ok(Made::Picture(..)) => {}
            Ok(Made::Files(files)) => {
                let what = match &files[..] {
                    [one] => format!("The pages are in {}.", file_name(one)),
                    more => format!("The pages are in {}, from {}.", count(more.len(), "file"), file_name(&more[0])),
                };
                self.said = Some((Tone::Info, what, files.into_iter().next()));
            }
            Err(why) => self.said = Some((Tone::Problem, format!("{}.", why.trim_end_matches('.')), None)),
        }
        true
    }

    /// Reads a picture, and puts it on a page.
    pub fn place_picture(&mut self, file: PathBuf, page: usize, at: Point) {
        self.start("Reading the picture…", move |_| {
            let name = file_name(&file);
            let picture = read(&file).map(|bytes| picture_of(&bytes, crate::viewer::extension(&name) == "svg"));
            match picture {
                Ok(Some(p)) => Ok(Made::Picture(Box::new(p), page, at)),
                Ok(None) => Err(format!("{NAME} can't read {name} as a picture")),
                Err(why) => Err(format!("{name} can't be placed: {why}")),
            }
        });
    }

    fn insert_files(&mut self, files: Vec<PathBuf>, at: usize) {
        let mut draft = self.draft.clone();
        self.start("Inserting pages…", move |stop| {
            let mut to = at;
            for file in files {
                if stop.load(Ordering::Relaxed) {
                    return Err("Nothing was inserted".into());
                }
                let before = draft.pages.len();
                insert(&mut draft, &file, to).map_err(|why| format!("{} can't be inserted: {why}", file_name(&file)))?;
                to += draft.pages.len() - before;
            }
            Ok(Made::Pages(Box::new(draft), at..to))
        });
    }

    /// Writes each of `parts` as a file beside this one.
    fn write_parts(&mut self, about: &'static str, parts: Vec<Vec<usize>>) {
        if parts.len() > MOST_FILES {
            self.said = Some((Tone::Info, format!("This would make {} files. The limit is {MOST_FILES}.", parts.len()), None));
            return;
        }
        let (draft, path) = (self.draft.clone(), self.kept.path.clone());
        self.start(about, move |stop| write_parts(&draft, &path, &parts, stop).map(Made::Files));
    }

    fn extract_chosen(&mut self) {
        let list = self.strip.list();
        if !list.is_empty() {
            self.write_parts("Writing the pages…", vec![list]);
        }
    }

    /// Each chosen page starts a new file.
    fn split_at_chosen(&mut self) {
        let mut starts = self.strip.list();
        starts.retain(|i| *i > 0);
        if starts.is_empty() {
            self.said = Some((Tone::Info, "Choose the pages that start a new file. All pages make a file of each.".into(), None));
            return;
        }
        let ends = starts.iter().copied().chain([self.draft.pages.len()]);
        let parts = std::iter::once(0).chain(starts.iter().copied()).zip(ends).map(|(a, b)| (a..b).collect()).collect();
        self.write_parts("Splitting…", parts);
    }

    pub fn strip_view(&self, id: PaneId, k: &Kit) -> El {
        let button =
            |icon: &'static Icon, help: &str| IconButton::new(icon).variant(IconButtonVariant::Ghost).help(help).disabled(self.task.is_some());
        let some = !self.strip.chosen.is_empty();
        let act = |icon: &'static Icon, help: &str, f: fn(&mut Editor)| {
            button(icon, help).disabled(!some || self.task.is_some()).on_press(with(id, f)).build(k).key(format!("pages-{help}"))
        };
        let insert = button(&icons::PLUS, "Insert pages of a PDF, or pictures").on_press(move |s: &mut State, tx: &mut Tx| {
            let Some(at) = s.body::<Editor>(id).map(|e| e.strip.chosen.last().map_or(e.draft.pages.len(), |i| i + 1)) else { return };
            let options = FileDialogOptions { title: "Insert pages".into(), ..Default::default() };
            tx.open_files(options, move |s: &mut State, result, _| {
                if let Ok(Some(files)) = result {
                    on(s, id, |e| e.insert_files(files, at));
                }
            });
        });
        let line = |key: &'static str| row().key(key).w_full().h(BAR - 1.0).justify_center().center_y().gap(2.0);
        let head = line("strip-a")
            .child(insert.build(k).key("pages-insert"))
            .child(act(&icons::COPY, "Duplicate", Editor::duplicate_chosen))
            .child(act(shared::of("turn-left"), "Rotate left", |e| e.turn_chosen(3)))
            .child(act(shared::of("turn-right"), "Rotate right", |e| e.turn_chosen(1)))
            .child(act(&icons::OUT, "Extract to a new PDF", Editor::extract_chosen))
            .child(act(&icons::SPLIT, "Split before the chosen pages", Editor::split_at_chosen))
            .child(act(&icons::BIN, "Delete", Editor::delete_chosen));
        let kit = k.clone();
        let rows = col().key("strip-rows").w_full().virtual_rows(
            self.draft.pages.len(),
            ROW,
            |_: &State, i| Cow::Owned(format!("page-{i}")),
            move |s: &State, i| s.body::<Editor>(id).map_or_else(el, |e| e.small_page(id, i, &kit)),
        );
        let version = (self.mark, self.strip.list(), self.now.page, self.worker.done(), crate::theme::hues(k).theme);
        let list = col()
            .key(format!("strip-{id}"))
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scrolls()
            .on_layout(move |s: &mut State, r| on(s, id, |e| e.strip.top = r[1]))
            .on_scroll_offset_state(move |s: &mut State, at, _| on(s, id, |e| e.strip.scrolled = at.offset[1]))
            .child(rows.virtual_rows_version(version));
        let mut held = el().key("strip-held").w_full().grow(1.0).min_h(0.0).clip_rounded(0.0).child(list.h_full().scroll_bar(k));
        if let Some(at) = self.strip.drop {
            let y = at as f32 * ROW - self.strip.scrolled;
            held = held.child(el().key("drop-line").absolute(14.0, y.max(1.0) - 1.0).size(WIDTH - 28.0, 3.0).radius(1.5).fill(k.c.text_accent));
        }
        let held = held.on_drop_files(move |s: &mut State, files, tx| {
            let y = tx.drop_point().map_or(f32::MAX, |p| p.y);
            let files = files.to_vec();
            on(s, id, |e| {
                let at = ((y + e.strip.scrolled) / ROW).round() as usize;
                e.insert_files(files, at.min(e.draft.pages.len()));
            });
        });
        let note = self.lost_pages().then(|| {
            let why = "Deleted pages no longer show, but their data stays in the file. A file made with “Extract” doesn't have it.";
            text(why).key("strip-note").font(k.ty.text_xsmall).color(k.c.text_muted).wrap().w_full().px(10.0).py(8.0).role("status")
        });
        let inside = col().w(WIDTH).h_full().min_h(0.0).fill(k.c.page).child(head).child(el().w_full().h(1.0).fill(k.c.border_muted)).child(held);
        row().key("pdf-strip").h_full().min_h(0.0).shrink_by(0.0).child(inside.children(note)).child(el().w(1.0).h_full().fill(k.c.border_muted))
    }

    fn small_page(&self, id: PaneId, i: usize, k: &Kit) -> El {
        let Some(page) = self.draft.pages.get(i) else { return el().h(ROW) };
        let [w, h] = self.draft.size(i).map(|v| v as f32);
        let fit = (PICTURE[0] / w).min(PICTURE[1] / h);
        let (w, h) = ((w * fit).max(4.0).round(), (h * fit).max(4.0).round());
        // Twice as large, for a sharp screen.
        let picture = self.worker.picture((page.look, w as u32 * 2, h as u32 * 2));
        let sheet = el().size(w, h).fill(rune::Color::WHITE).border(1.0, k.c.border_base);
        let sheet = picture.iter().fold(sheet, |s, p| s.pixels_fit(p, SurfaceFit::Fit));
        let chosen = self.strip.chosen.contains(&i);
        let here = self.now.page == i as i32 + 1;
        let number = text((i + 1).to_string()).font(k.ty.text_xsmall).color(if here { k.c.text_base } else { k.c.text_muted }).align(Align::Center);
        let tile = col().w(PICTURE[0] + 24.0).h(ROW - 4.0).center().gap(5.0).radius(8.0).child(sheet).child(number).fill(if chosen {
            crate::side::chosen(k)
        } else {
            k.c.page.alpha(0.0)
        });
        el().key(format!("page-{i}"))
            .role("option")
            .label(format!("Page {}", i + 1))
            .w_full()
            .h(ROW)
            .center()
            .child(tile)
            .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| on(s, id, |e| e.drag_page(i, d, id, tx)))
    }
}

/// Puts the pages of a PDF or a picture into a draft.
fn insert(draft: &mut Draft, path: &Path, at: usize) -> Result<(), String> {
    let bytes = read(path)?;
    if bytes[..bytes.len().min(1024)].windows(5).any(|w| w == b"%PDF-") {
        let pdf = Pdf::open(bytes.into()).map_err(|_| "it is damaged")?;
        if pdf.trailer.has("Encrypt") {
            return Err("it is protected".into());
        }
        let from = Draft::new(Arc::new(pdf)).map_err(|_| "it is damaged")?;
        let all: Vec<usize> = (0..from.pages.len()).collect();
        return draft.insert_pages(&from, &all, at).map_err(|_| "it is damaged".into());
    }
    let picture = picture_of(&bytes, crate::viewer::extension(&file_name(path)) == "svg")
        .ok_or_else(|| format!("it is not a PDF or a picture that {NAME} can read"))?;
    draft.insert_picture(&picture, at);
    Ok(())
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    if path.metadata().map_err(|e| e.to_string())?.len() > MOST {
        return Err(format!("it is larger than {} MB", MOST >> 20));
    }
    std::fs::read(path).map_err(|e| e.to_string())
}

/// A picture file as a PDF can hold it.
pub fn picture_of(bytes: &[u8], svg: bool) -> Option<Picture> {
    if let Some(p) = Picture::jpeg(bytes) {
        return Some(p);
    }
    let (w, h, rgba) = native::pixels(bytes, svg, None)?;
    Some(Picture::rgba([w, h], &rgba))
}

/// `pages 2-4, 7` of a list of places.
fn named(pages: &[usize]) -> String {
    let mut runs: Vec<Range<usize>> = Vec::new();
    for i in pages {
        match runs.last_mut() {
            Some(r) if r.end == *i => r.end += 1,
            _ => runs.push(*i..i + 1),
        }
    }
    let one = |r: &Range<usize>| if r.len() == 1 { r.end.to_string() } else { format!("{}-{}", r.start + 1, r.end) };
    let more = if runs.len() > 4 { " and more" } else { "" };
    format!("{} {}{more}", if pages.len() == 1 { "page" } else { "pages" }, runs.iter().take(4).map(one).collect::<Vec<_>>().join(", "))
}

fn write_parts(draft: &Draft, path: &Path, parts: &[Vec<usize>], stop: &AtomicBool) -> Result<Vec<PathBuf>, String> {
    let folder = path.parent().ok_or("There is no folder for the new file")?;
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let work = Folder::new(folder)?;
    let mut ready = Vec::new();
    for (i, pages) in parts.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            return Err("No files were made".into());
        }
        let bytes = draft.extract(pages)?;
        if crate::pdf::Read::new(&bytes).map(|r| r.1) != Some(pages.len()) {
            return Err(format!("{NAME} can't read the new file"));
        }
        let part = work.path().join(i.to_string());
        std::fs::write(&part, bytes).map_err(|e| format!("The new file can't be written: {e}"))?;
        ready.push((part, format!("{stem} {}", named(pages))));
    }
    // The files show up only when all of them are whole.
    let mut out = Vec::new();
    for (part, name) in ready {
        let to = folder.join(format!("{}.pdf", free(folder, &name, "pdf")));
        settle(&part, &to)?;
        out.push(to);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_files_are_named_after_their_pages() {
        assert_eq!(named(&[2]), "page 3");
        assert_eq!(named(&[0, 1, 2, 5, 7, 8]), "pages 1-3, 6, 8-9");
        assert_eq!(named(&[0, 2, 4, 6, 8]), "pages 1, 3, 5, 7 and more");
    }

    #[test]
    fn a_file_is_split_and_put_together() {
        let f = Folder::new(&std::env::temp_dir()).unwrap();
        let path = f.path().join("four.pdf");
        std::fs::write(&path, super::super::tests::four(true)).unwrap();
        let mut draft = super::super::tests::draft(&std::fs::read(&path).unwrap());
        let stop = AtomicBool::new(false);
        let parts = [vec![0], vec![1, 2, 3]];
        let made = write_parts(&draft, &path, &parts, &stop).unwrap();
        assert_eq!(made.iter().map(|p| file_name(p)).collect::<Vec<_>>(), ["four page 1.pdf", "four pages 2-4.pdf"]);
        assert_eq!(file_name(&write_parts(&draft, &path, &parts[..1], &stop).unwrap()[0]), "four page 1 2.pdf");
        insert(&mut draft, &made[1], 1).unwrap();
        let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples");
        for name in ["dot.png", "dot.heic", "page.pdf"] {
            insert(&mut draft, &samples.join(name), 0).unwrap();
        }
        assert!(draft.pages.len() >= 8);
        draft.verify(&draft.write().unwrap()).unwrap();
        assert!(insert(&mut draft, &samples.join("people.csv"), 0).is_err());
        stop.store(true, Ordering::Relaxed);
        assert!(write_parts(&draft, &path, &parts, &stop).is_err());
    }
}
