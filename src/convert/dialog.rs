//! The window that asks what files should become, and shows how it went.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::channel;
use std::thread;
use std::time::Duration;

use rune::{El, FileDialogOptions, Key, KeyEvent, ScrollSpec, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, Checkbox, Dialog, Kit, Progress, SegmentedControl, Spinner};

use super::{About, Format, Group, Made, Options, Work};
use crate::core::Sort;
use crate::load::file_name;
use crate::pane::next_version;
use crate::view::count;
use crate::viewer::Viewer;
use crate::window::WinId;
use crate::{Done, State};

const QUALITY: [(&str, u8); 3] = [("Small file", 60), ("Good", 85), ("Best", 100)];
const SIDES: [(&str, Option<u32>); 5] = [("Original", None), ("3840", Some(3840)), ("1920", Some(1920)), ("1280", Some(1280)), ("640", Some(640))];
/// Larger films take most of a Mac by themselves.
const AT_ONCE: usize = 4;
/// Four types fit in a row of the dialog.
const TYPE: f32 = 126.0;
const TYPE_GAP: f32 = 7.0;

pub enum Step {
    Known(Vec<(PathBuf, Result<About, String>)>),
    Made(Vec<(PathBuf, Result<Made, String>)>),
}

#[derive(Clone)]
struct Shown {
    rows: Option<(String, Sort)>,
    sheet: Option<usize>,
}

/// What is asked, being done, or done.
pub struct Convert {
    ticket: u64,
    files: Vec<PathBuf>,
    known: Option<Vec<(PathBuf, Result<About, String>)>>,
    to: Option<&'static Format>,
    /// The kind of types that shows. The one of `to` until another is picked.
    group: Option<Group>,
    options: Options,
    /// Beside each file when it is not set.
    folder: Option<PathBuf>,
    /// The filter and order of the open table, and its sheet.
    shown: Option<Shown>,
    only_shown: bool,
    running: Option<(Work, Arc<AtomicUsize>)>,
    made: Option<Vec<(PathBuf, Result<Made, String>)>>,
}

impl Convert {
    /// What every file that can be read can become.
    fn formats(&self) -> Vec<&'static Format> {
        let mut all = self.readable().map(|a| &a.formats);
        let Some(first) = all.next() else { return Vec::new() };
        let rest: Vec<_> = all.collect();
        let mut out: Vec<_> = first.iter().copied().filter(|f| rest.iter().all(|r| r.iter().any(|g| g.id == f.id))).collect();
        // The types that are closest to what the files are come first.
        let own = self.readable().next().map(|a| a.group);
        out.sort_by_key(|f| Some(f.group) != own);
        out
    }

    fn readable(&self) -> impl Iterator<Item = &About> {
        self.known.iter().flatten().filter_map(|(_, a)| a.as_ref().ok())
    }

    fn sheets(&self) -> &[String] {
        match self.known.as_deref() {
            Some([(_, Ok(a))]) => &a.sheets,
            _ => &[],
        }
    }

    pub fn busy(&self) -> bool {
        self.running.is_some() || self.known.is_none()
    }

    /// Goes back to asking.
    fn again(&mut self) {
        self.made = None;
    }
}

impl State {
    /// Asks what these files should become.
    pub fn ask_convert(&mut self, w: WinId, files: Vec<PathBuf>) {
        if files.is_empty() || self.win(w).convert.as_ref().is_some_and(|c| c.running.is_some()) {
            return;
        }
        let ticket = next_version();
        let last = self.win(w).convert.as_ref().map(|c| (c.options.clone(), c.folder.clone()));
        let (options, folder) = last.unwrap_or_default();
        self.win_mut(w).convert = Some(Convert {
            ticket,
            files: files.clone(),
            known: None,
            to: None,
            group: None,
            options: Options { sheet: None, rows: None, join: false, ..options },
            folder,
            shown: None,
            only_shown: false,
            running: None,
            made: None,
        });
        self.work(move || {
            let known = files.into_iter().map(|f| (super::about(&f), f)).map(|(a, f)| (f, a)).collect();
            Done::Convert { win: w, ticket, step: Step::Known(known) }
        });
    }

    /// The file in use, with the rows that it shows.
    pub fn convert_open(&mut self, w: WinId, tx: &mut Tx) {
        let focus = self.focused(w);
        let Some(p) = self.pane(focus) else { return };
        let Some(o) = p.open.as_ref().filter(|o| !matches!(o.viewer, Viewer::Repo | Viewer::Folder | Viewer::Search)) else {
            return self.choose_convert(w, false, tx);
        };
        let table = o.viewer == Viewer::Table;
        let rows = (table && (!p.filter.text.is_empty() || p.sort != Sort::None)).then(|| (p.filter.text.clone(), p.sort));
        let sheet = (table && o.info.sheets.len() > 1).then_some(o.info.sheet);
        let path = o.path.clone();
        self.ask_convert(w, vec![path]);
        if let Some(c) = &mut self.win_mut(w).convert {
            c.shown = (rows.is_some() || sheet.is_some()).then_some(Shown { rows, sheet });
        }
    }

    fn choose_convert(&mut self, w: WinId, more: bool, tx: &mut Tx) {
        let options = FileDialogOptions { title: "Convert".into(), ..Default::default() };
        tx.open_files(options, move |s: &mut State, result, _| {
            let Ok(Some(mut files)) = result else { return };
            if more {
                let had = s.win(w).convert.as_ref().map(|c| c.files.clone()).unwrap_or_default();
                files.retain(|f| !had.contains(f));
                files.splice(0..0, had);
            }
            s.ask_convert(w, files);
        });
    }

    fn start_convert(&mut self, w: WinId) {
        let Some(c) = &mut self.win_mut(w).convert else { return };
        let Some(to) = c.to.filter(|_| c.running.is_none()) else { return };
        let work = Work::default();
        let at = Arc::new(AtomicUsize::new(0));
        c.running = Some((work.clone(), at.clone()));
        let mut options = c.options.clone();
        if let Some(Shown { rows, sheet }) = c.shown.clone().filter(|_| c.only_shown) {
            (options.rows, options.sheet) = (rows, sheet);
        }
        let files: Vec<PathBuf> = c.known.iter().flatten().filter(|(_, a)| a.is_ok()).map(|(f, _)| f.clone()).collect();
        let (ticket, folder) = (c.ticket, c.folder.clone());
        let (over, waits) = channel::<()>();
        let waker = self.waker.clone();
        // Shows how far it is.
        thread::spawn(move || {
            while waits.recv_timeout(Duration::from_millis(150)) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                waker();
            }
        });
        self.work(move || {
            let made = all(&files, to, &options, folder.as_deref(), &work, &at);
            drop(over);
            Done::Convert { win: w, ticket, step: Step::Made(made) }
        });
    }

    pub fn convert_step(&mut self, w: WinId, ticket: u64, step: Step) {
        let Some(c) = self.win_mut(w).convert.as_mut().filter(|c| c.ticket == ticket) else { return };
        match step {
            Step::Known(known) => {
                c.known = Some(known);
                let own = c.files.first().map(|f| crate::viewer::extension(&file_name(f))).unwrap_or_default();
                let formats = c.formats();
                let new = |f: &&&'static Format| super::format(&own).is_none_or(|o| o.id != f.id);
                let usual = ["xlsx", "csv", "png", "jpg", "mp4", "m4a", "pdf"];
                let group = formats.first().map(|f| f.group);
                let found = usual.iter().find_map(|u| formats.iter().filter(|f| Some(f.group) == group).filter(new).find(|f| f.id == *u));
                c.to = found.or(formats.iter().find(new)).or(formats.first()).copied();
            }
            Step::Made(made) => {
                let stopped = c.running.take().is_some_and(|(work, _)| work.stop.load(Ordering::Relaxed));
                if stopped && made.iter().all(|(_, m)| m.is_err()) {
                    return;
                }
                c.made = Some(made);
            }
        }
    }
}

/// Converts the files, a few at once.
fn all(
    files: &[PathBuf],
    to: &'static Format,
    o: &Options,
    folder: Option<&Path>,
    work: &Work,
    at: &AtomicUsize,
) -> Vec<(PathBuf, Result<Made, String>)> {
    let place = |f: &Path| folder.or(f.parent()).unwrap_or(Path::new("/")).to_owned();
    if o.join && files.len() > 1 {
        let made = super::join(files, o, &place(&files[0]), work);
        return vec![(files[0].clone(), made)];
    }
    let next = AtomicUsize::new(0);
    let heavy = matches!(to.group, Group::Film | Group::Sound);
    let one = || {
        let mut out = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(f) = files.get(i) else { return out };
            // Of many files, only how many are done is shown.
            let own = if files.len() == 1 { work.clone() } else { Work { stop: work.stop.clone(), ..Work::default() } };
            out.push((i, own.check().and_then(|()| super::convert(f, to, o, &place(f), &own))));
            at.fetch_add(1, Ordering::Relaxed);
        }
    };
    let mut done: Vec<_> = thread::scope(|s| {
        let workers: Vec<_> = (0..if heavy { 1 } else { AT_ONCE.min(files.len()) }).map(|_| s.spawn(one)).collect();
        workers.into_iter().flat_map(|w| w.join().unwrap_or_default()).collect()
    });
    done.sort_by_key(|(i, _)| *i);
    // A worker that broke off leaves its file out.
    files
        .iter()
        .enumerate()
        .map(|(i, f)| (f.clone(), done.iter().position(|(d, _)| *d == i).map_or(Err("It could not be converted".into()), |p| done.swap_remove(p).1)))
        .collect()
}

fn on(w: WinId, f: impl Fn(&mut Convert) + 'static) -> impl Fn(&mut State) + 'static {
    move |s| {
        if let Some(c) = &mut s.win_mut(w).convert {
            f(c);
        }
    }
}

pub fn view(s: &State, w: WinId, k: &Kit, layer: &mut Vec<El>) {
    let Some(c) = &s.win(w).convert else { return };
    let does = if c.made.is_some() { "Converted" } else { "Convert" };
    let title = match &c.files[..] {
        [one] => format!("{does} “{}”", file_name(one)),
        many => format!("{does} {}", count(many.len(), "file")),
    };
    let close = move |s: &mut State| {
        let Some(c) = &s.win(w).convert else { return };
        // A click beside the window must not end hours of work.
        if c.running.is_none() {
            s.win_mut(w).convert = None;
        }
    };
    let (body, foot) = if let Some((work, at)) = &c.running {
        running(c, w, work, at, k)
    } else if let Some(made) = &c.made {
        results(w, made, k)
    } else {
        asking(c, w, k)
    };
    Dialog::new("convert-dialog", title)
        .open(true)
        .width(560.0)
        .fit()
        .body_padded(true)
        .on_close(close)
        .on_key(move |s: &mut State, ev: &KeyEvent, _: &mut Tx| {
            let go = ev.key == Key::Enter && s.win(w).convert.as_ref().is_some_and(|c| c.made.is_none());
            if go {
                s.start_convert(w);
            }
            go
        })
        .child(body)
        .footer(row().w_full().gap(8.0).center_y().children(foot))
        .build(k, layer);
}

fn button(name: &str, variant: ButtonVariant, k: &Kit, f: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    Button::new(name).variant(variant).on_press(f).build(k).key(name.to_lowercase())
}

fn said(t: impl Into<String>, k: &Kit) -> El {
    text(t.into()).font(k.ty.text_small).color(k.c.text_muted).wrap().w_full()
}

fn line(label: &str, what: El, k: &Kit) -> El {
    let name = text(label).font(k.ty.text_small_medium).color(k.c.text_muted).w(92.0).shrink_by(0.0).a11y_hidden();
    row()
        .key(label.to_owned())
        .w_full()
        .gap(12.0)
        .items_start()
        .child(name.pt(5.0))
        .child(row().grow(1.0).min_w(0.0).flex_wrap().gap(6.0).center_y().child(what))
}

fn gap() -> El {
    el().grow(1.0)
}

fn cancel(w: WinId, k: &Kit) -> El {
    button("Cancel", ButtonVariant::Neutral, k, move |s, _| s.win_mut(w).convert = None)
}

fn asking(c: &Convert, w: WinId, k: &Kit) -> (El, Vec<El>) {
    let Some(known) = &c.known else {
        let wait = row()
            .w_full()
            .gap(10.0)
            .center_y()
            .child(Spinner::new().size(16.0).build(k))
            .child(said(format!("Reading {}…", count(c.files.len(), "file")), k));
        return (wait, vec![gap(), cancel(w, k)]);
    };
    let formats = c.formats();
    let mut out = col().key("convert-ask").w_full().gap(14.0);
    let failed: Vec<_> = known.iter().filter_map(|(f, a)| Some((f, a.as_ref().err()?))).collect();
    if failed.len() == known.len() {
        let why = if let [(_, one)] = failed[..] { (*one).clone() } else { "These files can't be converted.".into() };
        return (said(why, k).role("alert"), vec![gap(), button("Close", ButtonVariant::Neutral, k, move |s, _| s.win_mut(w).convert = None)]);
    }
    if !failed.is_empty() {
        let names: Vec<_> = failed.iter().take(3).map(|(f, _)| file_name(f)).collect();
        let rest = if failed.len() > 3 { format!(" and {} more", failed.len() - 3) } else { String::new() };
        out = out.child(said(format!("Left out, because they can't be converted: {}{rest}.", names.join(", ")), k).key("left-out"));
    }
    if formats.is_empty() {
        let foot = vec![gap(), button("Close", ButtonVariant::Neutral, k, move |s, _| s.win_mut(w).convert = None)];
        return (out.child(said("No type fits all of these files. Convert them in smaller groups.", k)), foot);
    }
    let mut groups: Vec<Group> = Vec::new();
    formats.iter().for_each(|f| {
        if !groups.contains(&f.group) {
            groups.push(f.group)
        }
    });
    let shown = c.group.or(c.to.map(|t| t.group)).filter(|g| groups.contains(g)).unwrap_or(groups[0]);
    if groups.len() > 1 {
        let names: Vec<&str> = groups.iter().map(|g| g.name()).collect();
        let all = groups.clone();
        out = out.child(
            SegmentedControl::new(&names, groups.iter().position(|g| *g == shown))
                .label("Kind of file")
                .fit()
                .scrolls(true)
                .key("kinds")
                .on_pick(move |s: &mut State, i, _| {
                    let group = all[i];
                    on(w, move |c| c.group = Some(group))(s);
                })
                .build(k),
        );
    }
    let mut types = row().key("types").w_full().flex_wrap().gap(TYPE_GAP);
    for f in formats.iter().copied().filter(|f| f.group == shown) {
        let on_it = c.to.is_some_and(|t| t.id == f.id);
        let chip = Button::new(f.name).pressed(on_it).on_press(on(w, move |c| c.to = Some(f))).build(k).key(format!("to-{}", f.id)).w(TYPE);
        types = types.child(if on_it { chip.fill(crate::side::chosen(k)).border(1.0, k.c.text_accent) } else { chip });
    }
    out = out.child(types);
    if let Some(to) = c.to {
        out = out.children(choices(c, w, to, k));
    }
    let place = c.folder.as_ref().map_or(if c.files.len() == 1 { "Beside the file".into() } else { "Beside each file".to_owned() }, |f| file_name(f));
    let mut where_ = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(text(place).font(k.ty.text_small).color(k.c.text_base).truncate_middle().min_w(0.0))
        .child(button("Choose…", ButtonVariant::Neutral, k, move |_, tx| {
            let options = FileDialogOptions { title: "Save in".into(), ..Default::default() };
            tx.open_folder(options, move |s: &mut State, result, _| {
                if let (Ok(Some(f)), Some(c)) = (result, &mut s.win_mut(w).convert) {
                    c.folder = Some(f);
                }
            });
        }));
    if c.folder.is_some() {
        where_ = where_.child(button("Beside the file", ButtonVariant::Ghost, k, move |s, _| on(w, |c| c.folder = None)(s)));
    }
    out = out.child(line("Save", where_, k));
    let more = button("Add files…", ButtonVariant::Ghost, k, move |s, tx| s.choose_convert(w, true, tx));
    let mut go = Button::new("Convert").variant(ButtonVariant::Submit).disabled(c.to.is_none());
    go = go.on_press(move |s: &mut State| s.start_convert(w));
    (out, vec![more, gap(), cancel(w, k), go.build(k).key("convert-go")])
}

/// What can be set for a type.
fn choices(c: &Convert, w: WinId, to: &'static Format, k: &Kit) -> Vec<El> {
    let mut out = Vec::new();
    let pick = |label: &str, names: &[&str], at: Option<usize>, f: fn(&mut Convert, usize)| {
        SegmentedControl::new(names, at)
            .label(label)
            .fit()
            .key(format!("pick-{label}"))
            .on_pick(move |s: &mut State, i, _| on(w, move |c| f(c, i))(s))
            .build(k)
    };
    let picture = c.readable().all(|a| a.group == Group::Pictures);
    let film = c.readable().all(|a| a.group == Group::Film);
    if matches!(to.id, "jpg" | "heic" | "avif" | "webp" | "jp2" | "m4a" | "mp3" | "opus" | "webm") {
        let at = QUALITY.iter().position(|q| q.1 == c.options.quality);
        out.push(line("Quality", pick("Quality", &QUALITY.map(|q| q.0), at, |c, i| c.options.quality = QUALITY[i].1), k));
    }
    let sized = matches!(to.group, Group::Pictures) && !matches!(to.id, "ico" | "icns") || (film && to.group == Group::Film);
    if sized {
        let at = SIDES.iter().position(|q| q.1 == c.options.side);
        out.push(line("Longest side", pick("Longest side", &SIDES.map(|q| q.0), at, |c, i| c.options.side = SIDES[i].1), k));
    }
    let tick = |name: &str, about: &str, is: bool, f: fn(&mut Convert)| {
        let b = Checkbox::new(is).label(name).on_toggle(on(w, f));
        line("", if about.is_empty() { b } else { b.description(about) }.build(k).key(name.to_lowercase()), k).key(format!("line-{name}"))
    };
    if (picture && to.group == Group::Pictures) || (film && to.group == Group::Film) {
        out.push(tick("Leave out place, camera and other details", "", c.options.bare, |c| c.options.bare = !c.options.bare));
    }
    if to.id == "pdf" && c.files.len() > 1 {
        out.push(tick("One PDF from all files", "", c.options.join, |c| c.options.join = !c.options.join));
    }
    if let Some(Shown { rows, sheet }) = &c.shown {
        let what = match (rows, sheet.and_then(|i| c.sheets().get(i))) {
            (Some(_), Some(name)) => format!("Only the rows of “{name}” that are shown now"),
            (Some(_), None) => "Only the rows that are shown now".into(),
            (None, Some(name)) => format!("Only the table “{name}”"),
            _ => return out,
        };
        out.push(tick(&what, if rows.is_some() { "With their filter and order" } else { "" }, c.only_shown, |c| c.only_shown = !c.only_shown));
    }
    out
}

fn running(c: &Convert, w: WinId, work: &Work, at: &AtomicUsize, k: &Kit) -> (El, Vec<El>) {
    let all = c.files.len();
    let done = at.load(Ordering::Relaxed);
    let whole = if all == 1 || c.options.join { work.done.load(Ordering::Relaxed) as f32 / 1000.0 } else { done as f32 / all as f32 };
    let what = if all == 1 || c.options.join { "Converting…".to_owned() } else { format!("{done} of {}", count(all, "file")) };
    // Some work doesn't say how far it is.
    let bar = Progress::new((whole > 0.0).then_some(whole)).label("Converting").build(k);
    let stopping = work.stop.load(Ordering::Relaxed);
    let stop = Button::new(if stopping { "Stopping…" } else { "Stop" }).variant(ButtonVariant::Neutral).disabled(stopping);
    let stop = stop
        .on_press(on(w, |c| {
            if let Some((work, _)) = &c.running {
                work.stop.store(true, Ordering::Relaxed)
            }
        }))
        .build(k)
        .key("stop");
    (col().key("convert-run").w_full().gap(10.0).child(said(what, k).role("status")).child(bar.w_full()), vec![gap(), stop])
}

fn results(w: WinId, made: &[(PathBuf, Result<Made, String>)], k: &Kit) -> (El, Vec<El>) {
    let good: Vec<&Made> = made.iter().filter_map(|(_, m)| m.as_ref().ok()).collect();
    let mut list = col().key("convert-results").w_full().max_h(320.0).gap(10.0).scroll(ScrollSpec::default());
    for (i, (from, m)) in made.iter().enumerate() {
        let (name, more, colour) = match m {
            Ok(m) => (file_name(&m.path), m.note.clone(), k.c.text_base),
            Err(why) => (format!("{} was not converted", file_name(from)), why.clone(), k.c.danger.fg),
        };
        let mut one =
            col().key(format!("made-{i}")).w_full().gap(2.0).child(text(name).font(k.ty.text_small_medium).color(colour).w_full().wrap_anywhere());
        if !more.is_empty() {
            one = one.child(said(more, k).selectable(true).selection_color(crate::view::selection()));
        }
        list = list.child(one);
    }
    let back = button("Back", ButtonVariant::Ghost, k, move |s, _| on(w, Convert::again)(s));
    let mut foot = vec![back, gap()];
    if let Some(first) = good.first().map(|m| m.path.clone()) {
        let show = first.clone();
        foot.push(button("Show in Finder", ButtonVariant::Neutral, k, move |_, tx| _ = tx.reveal_path(&show)));
        if good.len() == 1 && first.is_file() {
            foot.push(button("Open", ButtonVariant::Neutral, k, move |s, _| {
                s.win_mut(w).convert = None;
                s.load_in_tab(w, &first);
            }));
        }
    }
    let done = button("Done", ButtonVariant::Submit, k, move |s, _| s.win_mut(w).convert = None).autofocus();
    foot.push(done);
    (list, foot)
}
