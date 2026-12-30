//! The panel with the details of a file: what the file system, the file itself and its checksums say. Workers read all of it, and
//! nothing leaves the computer. A place on the map opens in the browser only when its button is pressed.

mod document;
pub mod film;
mod markup;
mod photo;
mod program;
pub mod sums;
mod system;
mod words;

use std::collections::HashMap;
use std::fmt;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use rune::{El, Image, MediaInfo, ScrollSpec, SurfaceFit, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, IconButton, IconButtonVariant, Kit, ScrollBar};

use crate::core::Bytes;
use crate::load::file_name;
use crate::pane::{Open, Pane, PaneId};
use crate::view::{bytes, selection, thousands};
use crate::viewer::{Viewer, extension};
use crate::{Done, State, archive, font, media, pdf, view};
use words::Line;

const WIDTH: f32 = 280.0;

/// Facts of one kind.
#[derive(Clone, Debug, Default)]
pub struct Group {
    pub title: String,
    pub rows: Vec<(String, String)>,
}

impl Group {
    pub fn new(title: impl Into<String>) -> Group {
        Group { title: title.into(), rows: Vec::new() }
    }

    /// Adds a fact, unless there is nothing to say.
    pub fn say(&mut self, name: &str, what: impl AsRef<str>) {
        let what = media::subtitles::tidy(what.as_ref()).trim().chars().take(2000).collect::<String>();
        if !what.is_empty() {
            self.rows.push((name.to_owned(), what));
        }
    }
}

/// The picture on the cover of an album, as a file.
pub struct Cover(pub Arc<[u8]>);

impl fmt::Debug for Cover {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "a cover of {} bytes", self.0.len())
    }
}

#[derive(Debug, Default)]
pub struct Facts {
    groups: Vec<Group>,
    cover: Option<Cover>,
    /// Degrees north and east.
    place: Option<(f64, f64)>,
}

/// What a worker has finished.
pub enum News {
    Facts(Facts),
    Sums(Result<[String; 3], String>),
    Words(Result<Vec<Line>, String>),
}

#[derive(Default)]
enum Sums {
    #[default]
    None,
    Running(Arc<sums::Progress>),
    Done([String; 3]),
    Failed(String),
}

#[derive(Default)]
enum Words {
    #[default]
    None,
    Running,
    /// The lines, and the page that they are on.
    Done(Vec<Line>, usize),
    Failed(String),
}

#[derive(Default)]
struct Panel {
    /// What was read: the file, and which reading of it is on screen.
    of: Option<(std::path::PathBuf, usize)>,
    /// Results with another number are of a file that is gone.
    ticket: u64,
    facts: Option<Facts>,
    cover: Option<Image>,
    sums: Sums,
    words: Words,
    /// The line under the pointer.
    pointed: Option<usize>,
}

impl Drop for Panel {
    fn drop(&mut self) {
        if let Sums::Running(p) = &self.sums {
            p.stop.store(true, Ordering::Relaxed);
        }
    }
}

/// The panels that show, by what they are beside.
#[derive(Default)]
pub struct Details(HashMap<PaneId, Panel>);

impl Details {
    /// A worker is reading.
    pub fn busy(&self) -> bool {
        self.0.values().any(|p| p.of.is_some() && p.facts.is_none() || matches!(p.words, Words::Running) || matches!(p.sums, Sums::Running(_)))
    }
}

/// Whether a panel shows a file, and not a folder or several things.
fn suits(p: &Pane) -> Option<&Open> {
    p.open.as_ref().filter(|o| p.with.is_none() && !matches!(o.viewer, Viewer::Compare | Viewer::Repo | Viewer::Folder))
}

// Reading ----------------------------------------------------------------------------------------

/// `2026-12-29 14:05` on the clock here.
pub fn when(time: i64) -> String {
    archive::date(time.saturating_add(crate::system::to_local(time)))
}

/// Everything that a file says about itself. Runs on a worker.
fn read(path: &Path) -> Facts {
    let mut out = Facts { groups: vec![system::about(path)], ..Facts::default() };
    let Ok(file) = Bytes::read(path) else { return out };
    let ext = extension(&file_name(path));
    if let Some(p) = photo::Photo::read(&file) {
        out.place = p.place;
        out.groups.extend(of_photo(p));
    } else if media::plays(&ext) && !(ext == "ts" && std::str::from_utf8(&file[..file.len().min(1000)]).is_ok()) {
        let seconds = MediaInfo::probe(path).ok().and_then(|i| i.duration);
        let (groups, tags) = film::read(&file, path, seconds);
        if !tags.all.is_empty() {
            out.groups.push(Group { title: "Tags".into(), rows: tags.all });
        }
        out.groups.extend(groups);
        (out.cover, out.place) = (tags.cover, tags.place);
    } else if file.starts_with(b"%PDF-") {
        out.groups.extend(of_pdf(&file));
    } else if ext == "epub" {
        out.groups.extend(document::book(&file));
    } else if file.starts_with(b"PK\x03\x04") {
        out.groups.extend(document::office(&file));
    } else if font::shows(&ext) {
        out.groups.extend(document::font(&file));
    } else {
        out.groups.extend(program::read(&file));
    }
    out.groups.retain(|g| !g.rows.is_empty());
    out
}

fn of_photo(p: photo::Photo) -> [Group; 2] {
    let mut g = Group::new("Picture");
    if let Some((w, h)) = p.size.filter(|(w, h)| *w > 0 && *h > 0) {
        let points = f64::from(w) * f64::from(h) / 1e6;
        let more = if points >= 1.0 { format!(" ({points:.1} megapixels)") } else { String::new() };
        g.say("Size", format!("{} × {} pixels{more}", thousands(w as usize), thousands(h as usize)));
    }
    g.say("Colours", p.colours.unwrap_or_default());
    g.say("Colour space", p.profile.unwrap_or_default());
    if let Some(d) = p.depth.filter(|d| *d > 0) {
        g.say("Depth", format!("{d} bits a colour"));
    }
    if let Some((x, y)) = p.dots {
        let same = (x - y).abs() < 0.5;
        g.say("Resolution", if same { format!("{x:.0} dots an inch") } else { format!("{x:.0} × {y:.0} dots an inch") });
    }
    if let Some(h) = p.height {
        g.say("Height above the sea", format!("{h:.0} m"));
    }
    [g, Group { title: "About the picture".into(), rows: p.facts.into_iter().map(|(n, v)| (n.to_owned(), v)).collect() }]
}

fn of_pdf(file: &[u8]) -> Option<Group> {
    let mut g = Group::new("Document");
    for (name, what) in words::pdf(file) {
        g.say(&name, what);
    }
    // Facts in XML are mostly not packed, so that any program can find them.
    let find = |mark: &[u8], from: usize| file.get(from..)?.windows(mark.len()).position(|w| w == mark).map(|i| from + i);
    let small = file.len() < 64 << 20;
    if g.rows.is_empty()
        && small
        && let Some(from) = find(b"<x:xmpmeta", 0)
        && let Some(end) = find(b"</x:xmpmeta", from)
    {
        let xml = String::from_utf8_lossy(&file[from..end]);
        let names = [
            ("dc:title", "Title"),
            ("dc:creator", "Author"),
            ("xmp:CreatorTool", "Made with"),
            ("pdf:Producer", "Written by"),
            ("xmp:CreateDate", "Made on"),
        ];
        for (name, say) in names {
            g.say(say, markup::value(&xml, name).unwrap_or_default());
        }
    }
    (!g.rows.is_empty()).then_some(g)
}

impl State {
    /// Shows or hides the details of the file in a panel.
    pub fn toggle_details(&mut self, id: PaneId) {
        if self.details.0.remove(&id).is_some() {
            pdf::mark(self, id, 0, &[]);
            return;
        }
        if self.pane(id).and_then(suits).is_some() {
            self.details.0.insert(id, Panel::default());
            self.keep_details();
        }
    }

    /// Reads the details of files that have come on screen, and forgets those that are gone.
    pub fn keep_details(&mut self) -> bool {
        if self.details.0.is_empty() {
            return false;
        }
        let mut changed = false;
        let ids: Vec<PaneId> = self.details.0.keys().copied().collect();
        for id in ids {
            let Some(p) = self.pane(id) else {
                self.details.0.remove(&id);
                continue;
            };
            let Some(now) = suits(p).map(|o| (o.path.clone(), Arc::as_ptr(&o.doc) as usize)) else { continue };
            let Some(panel) = self.details.0.get_mut(&id) else { continue };
            changed |= matches!(panel.sums, Sums::Running(_));
            if panel.of.as_ref() == Some(&now) {
                continue;
            }
            let ticket = crate::pane::next_version();
            let path = now.0.clone();
            *panel = Panel::default();
            (panel.of, panel.ticket) = (Some(now), ticket);
            self.work(move || Done::Details { pane: id, ticket, news: News::Facts(read(&path)) });
            changed = true;
        }
        changed
    }

    pub fn details_arrived(&mut self, id: PaneId, ticket: u64, news: News) {
        let Some(panel) = self.details.0.get_mut(&id).filter(|p| p.ticket == ticket) else { return };
        match news {
            News::Facts(f) => {
                panel.cover = f.cover.as_ref().map(|c| self.images.load(c.0.clone()));
                panel.facts = Some(f);
            }
            News::Sums(r) => panel.sums = r.map_or_else(Sums::Failed, Sums::Done),
            News::Words(r) => {
                let page = page(self, id);
                let Some(panel) = self.details.0.get_mut(&id) else { return };
                panel.words = match r {
                    Ok(lines) => Words::Done(lines, page),
                    Err(why) => Words::Failed(why),
                };
                self.mark_page(id);
            }
        }
    }

    /// Marks the lines on the page of a PDF. A picture draws its own.
    fn mark_page(&mut self, id: PaneId) {
        let Some(Words::Done(lines, page)) = self.details.0.get(&id).map(|p| &p.words) else { return };
        let (places, page): (Vec<[f64; 4]>, _) = (lines.iter().map(|l| l.at.map(f64::from)).collect(), *page);
        pdf::mark(self, id, page, &places);
    }

    fn sum_up(&mut self, id: PaneId) {
        let waker = self.waker.clone();
        let Some(panel) = self.details.0.get_mut(&id) else { return };
        let Some((path, _)) = panel.of.clone() else { return };
        let (progress, ticket) = (Arc::new(sums::Progress::default()), panel.ticket);
        panel.sums = Sums::Running(progress.clone());
        self.work(move || {
            // Often enough to follow, and no more.
            let last = Mutex::new(Instant::now());
            let told = || {
                let Ok(mut last) = last.lock() else { return };
                if last.elapsed().as_millis() > 100 {
                    *last = Instant::now();
                    waker();
                }
            };
            Done::Details { pane: id, ticket, news: News::Sums(sums::of_file(&path, &progress, &told)) }
        });
    }

    fn find_words(&mut self, id: PaneId) {
        let page = page(self, id);
        let Some(doc) = self.pane(id).and_then(suits).map(|o| o.doc.clone()) else { return };
        let Some(panel) = self.details.0.get_mut(&id) else { return };
        let (ticket, path) = (panel.ticket, panel.of.as_ref().map(|o| o.0.clone()).unwrap_or_default());
        panel.words = Words::Running;
        self.work(move || {
            // The preview in a document of Pages is only in the core's bytes, and a picture that was changed to PNG only in the file.
            let found = if page > 0 {
                doc.text().and_then(|b| words::on_page(&b, page))
            } else {
                Bytes::read(&path).map_err(|e| e.to_string()).and_then(|b| words::on_picture(&b))
            };
            Done::Details { pane: id, ticket, news: News::Words(found) }
        });
    }
}

/// The page of a PDF that is in view, counted from 1, or 0 for anything else.
fn page(s: &State, id: PaneId) -> usize {
    let pages = s.pane(id).and_then(Pane::viewer) == Some(Viewer::Pages);
    if pages { pdf::page_of(s, id).max(1) } else { 0 }
}

// Drawing ----------------------------------------------------------------------------------------

/// Marks on a picture where its text is. They are as large as the picture is drawn.
pub fn marks(s: &State, id: PaneId, k: &Kit) -> Vec<El> {
    let Some(panel) = s.details.0.get(&id) else { return Vec::new() };
    let Words::Done(lines, 0) = &panel.words else { return Vec::new() };
    let one = |(i, l): (usize, &Line)| {
        let [x, y, w, h] = l.at;
        let on = panel.pointed == Some(i);
        el().key(format!("words-{i}"))
            .absolute_frac(x, y)
            .w_frac(w)
            .h_frac(h)
            .radius(2.0)
            .border(if on { 2.0 } else { 1.0 }, k.c.text_accent)
            .fill(k.alpha(k.c.text_accent, if on { 0.35 } else { 0.12 }))
            .a11y_hidden()
    };
    lines.iter().enumerate().map(one).collect()
}

/// Puts the panel beside what shows the file.
pub fn beside(s: &State, p: &Pane, body: El, width: f32, k: &Kit) -> El {
    let Some((panel, o)) = s.details.0.get(&p.id).zip(suits(p)) else { return body };
    let main = col().key("detailed").grow(1.0).min_w(0.0).h_full().child(body);
    let side = view_of(p, o, panel, WIDTH.min(width * 0.6), k);
    row()
        .key("with-details")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(main)
        .child(el().key("details-line").w(1.0).h_full().fill(k.c.border_muted))
        .child(side)
}

fn view_of(p: &Pane, o: &Open, panel: &Panel, width: f32, k: &Kit) -> El {
    let id = p.id;
    let close = IconButton::new(k.glyph.close)
        .variant(IconButtonVariant::Ghost)
        .help("Hide the details")
        .shortcut(crate::keys::DETAILS)
        .on_press(move |s: &mut State| s.toggle_details(id))
        .build(k)
        .key("details-close");
    let head = row()
        .key("details-head")
        .w_full()
        .h(38.0)
        .shrink_by(0.0)
        .pl(16.0)
        .pr(6.0)
        .center_y()
        .child(text("Details").font(k.ty.text_small_medium).color(k.c.text_base).role("heading").grow(1.0))
        .child(close);
    let mut out = col().key("details-list").w_full().px(16.0).pb(18.0).gap(18.0);
    if let Some(c) = panel.cover.as_ref().filter(|c| c.error().is_none()) {
        out = out.child(el().key("cover").label("Cover").size(120.0, 120.0).radius(6.0).pixels_fit(c.pixels(), SurfaceFit::Fit));
    }
    let Some(facts) = &panel.facts else {
        out = out.child(text("Reading…").key("reading").font(k.ty.text_small).color(k.c.text_muted).role("status"));
        return whole(head, out, width, k);
    };
    if let Some(place) = facts.place {
        out = out.child(place_of(place, o.viewer == Viewer::Media, k));
    }
    let words = words::AVAILABLE && o.info.format != "SVG" && matches!(o.viewer, Viewer::Picture | Viewer::Pages);
    out = out.children(words.then(|| words_of(id, panel, o.viewer == Viewer::Pages, k)));
    let mut groups = facts.groups.iter();
    if let Some(first) = groups.next() {
        out = out.child(group(&with_kind(first, p, o, facts.groups.len() == 1), k));
    }
    out = out.children(groups.map(|g| group(g, k)));
    out = out.child(sums_of(id, panel, o.size, k));
    whole(head, out, width, k)
}

fn whole(head: El, list: El, width: f32, k: &Kit) -> El {
    let list = col().key("details-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(list).scroll_bar(k);
    col().key("details").label("Details").w(width).h_full().min_h(0.0).shrink_by(0.0).fill(k.c.bg_base).child(head).child(list)
}

/// The facts of the file system, with what the window knows: the kind, and what is in the file when nothing else says so.
fn with_kind(g: &Group, p: &Pane, o: &Open, alone: bool) -> Group {
    let mut out = g.clone();
    let mut more = Group::default();
    more.say("Kind", &o.info.format);
    if let Some([left, _]) = view::facts(p).filter(|_| alone && p.filter.text.is_empty()) {
        more.say("Contents", left.join(", ").replace("  ·  ", ", "));
    }
    if let Some(from) = archive::origin(&o.path) {
        more.say("From the archive", from);
    }
    out.rows.splice(1.min(out.rows.len())..1.min(out.rows.len()), more.rows);
    out
}

fn title(what: &str, k: &Kit) -> El {
    text(what).font(k.ty.text_small_medium).color(k.c.text_base).role("heading")
}

fn group(g: &Group, k: &Kit) -> El {
    let mut out = col().key(format!("group-{}", g.title)).w_full().gap(9.0);
    if !g.title.is_empty() {
        out = out.child(title(&g.title, k));
    }
    out.children(g.rows.iter().enumerate().map(|(i, (name, what))| fact(i, name, what, false, k)))
}

/// A fact under its name. The button that copies it shows under the pointer, or always.
fn fact(i: usize, name: &str, what: &str, always: bool, k: &Kit) -> El {
    let words = text(what).font(if always { k.ty.mono } else { k.ty.text_small }).color(k.c.text_base);
    let words = words.wrap_anywhere().grow(1.0).min_w(0.0).selectable(true).selection_color(selection());
    let copied = what.to_owned();
    let copy = IconButton::new(k.glyph.copy)
        .variant(IconButtonVariant::Ghost)
        .width(22.0)
        .help(format!("Copy: {name}"))
        .on_press(move |_: &mut State, tx: &mut Tx| tx.copy(copied.clone()))
        .build(k)
        .key("copy")
        .h(20.0)
        .shrink_by(0.0);
    let copy = if always { copy } else { copy.group_opacity(0.0, 1.0) };
    col()
        .key(format!("fact-{i}-{name}"))
        .w_full()
        .gap(1.0)
        .hover_group()
        .child(text(name).font(k.ty.text_xsmall).color(k.c.text_muted))
        .child(row().w_full().gap(4.0).items_start().child(words).child(copy))
}

fn place_of((north, east): (f64, f64), film: bool, k: &Kit) -> El {
    let what = if film { "This video" } else { "This picture" };
    let said = format!("{what} has the place where it was taken. Anyone who gets the file can see it.");
    let place = format!("{north:.5}, {east:.5}");
    let map = Button::new("Show on a Map")
        .variant(ButtonVariant::Neutral)
        .help("Opens this place on openstreetmap.org in the browser")
        .on_press(move |s: &mut State, tx: &mut Tx| {
            let url = format!("https://www.openstreetmap.org/?mlat={north:.5}&mlon={east:.5}#map=15/{north:.5}/{east:.5}");
            if let Err(e) = tx.open_url(&url) {
                let w = s.window_of(tx.window_key());
                s.tell(w, format!("The map can't be opened: {e}"));
            }
        })
        .build(k)
        .key("map");
    col()
        .key("place")
        .w_full()
        .gap(8.0)
        .padding(10.0)
        .radius(8.0)
        .border(1.0, k.c.border_base)
        .child(text(said).font(k.ty.text_small).color(k.c.text_base).wrap().w_full())
        .child(fact(0, "Place", &place, false, k))
        .child(row().child(map))
}

fn small(what: impl Into<String>, k: &Kit) -> El {
    text(what.into()).font(k.ty.text_small).color(k.c.text_muted).wrap().w_full().role("status")
}

fn sums_of(id: PaneId, panel: &Panel, size: usize, k: &Kit) -> El {
    let out = col().key("sums").w_full().gap(9.0).child(title("Checksums", k));
    let start = |label: &str| {
        let b = Button::new(label).variant(ButtonVariant::Neutral).help("MD5, SHA-1 and SHA-256, which tell whether two files are the same");
        row().child(b.on_press(move |s: &mut State| s.sum_up(id)).build(k).key("sum-up"))
    };
    match &panel.sums {
        Sums::None => out.child(start("Compute")),
        Sums::Running(p) => {
            let part = p.done.load(Ordering::Relaxed) as f64 / size.max(1) as f64;
            let stop = Button::new("Stop").variant(ButtonVariant::Neutral).on_press(move |s: &mut State| {
                if let Some(Sums::Running(p)) = s.details.0.get(&id).map(|p| &p.sums) {
                    p.stop.store(true, Ordering::Relaxed);
                }
            });
            out.child(small(format!("Reading the file… {:.0}%", (part * 100.0).min(100.0)), k)).child(row().child(stop.build(k).key("sum-stop")))
        }
        Sums::Done(all) => out.children(["MD5", "SHA-1", "SHA-256"].iter().zip(all).enumerate().map(|(i, (name, sum))| fact(i, name, sum, true, k))),
        Sums::Failed(why) => out.child(small(why.as_str(), k)).child(start("Compute")),
    }
}

fn words_of(id: PaneId, panel: &Panel, pages: bool, k: &Kit) -> El {
    let out = col().key("words").w_full().gap(9.0).child(title(if pages { "Text on a page" } else { "Text in the picture" }, k));
    let find = |label: &str| {
        let b = Button::new(label).variant(ButtonVariant::Neutral).help(if pages {
            "Recognizes the text on the page in view, also on scanned ones. Nothing leaves this computer"
        } else {
            "Recognizes the text in the picture. Nothing leaves this computer"
        });
        b.on_press(move |s: &mut State| s.find_words(id)).build(k).key("find-words")
    };
    let first = if pages { "Find Text on This Page" } else { "Find Text" };
    match &panel.words {
        Words::None => out.child(row().child(find(first))),
        Words::Running => out.child(small("Looking for text…", k)),
        Words::Failed(why) => out.child(small(why.as_str(), k)).child(row().child(find(first))),
        Words::Done(lines, page) => {
            let again = pages.then(|| find("Find on This Page"));
            if lines.is_empty() {
                return out.child(small("No text was found.", k)).children(again.map(|a| row().child(a)));
            }
            let all: String = lines.iter().map(|l| format!("{}\n", l.said)).collect();
            let copy = Button::new("Copy All").variant(ButtonVariant::Neutral).on_press(move |_: &mut State, tx: &mut Tx| tx.copy(all.trim_end()));
            let one = |(i, l): (usize, &Line)| {
                let words = text(l.said.as_str()).key(format!("line-{i}")).font(k.ty.text_small).color(k.c.text_base).wrap_anywhere().w_full();
                words.selectable(true).selection_color(selection()).on_hover_change(move |s: &mut State, inside, _| {
                    if let Some(p) = s.details.0.get_mut(&id).filter(|p| inside || p.pointed == Some(i)) {
                        p.pointed = inside.then_some(i);
                    }
                })
            };
            out.children((*page > 0).then(|| small(format!("Page {page}"), k)))
                .child(col().key("lines").w_full().gap(3.0).selection_group(true).children(lines.iter().enumerate().map(one)))
                .child(row().gap(8.0).child(copy.build(k).key("copy-words")).children(again))
        }
    }
}

/// The size in short and to the byte.
fn size_of(n: u64) -> String {
    let n = n as usize;
    if n < 1000 { bytes(n) } else { format!("{} ({} bytes)", bytes(n), thousands(n)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("samples").join(name)
    }

    /// The facts of a sample, as `name=value`.
    fn facts(name: &str) -> (Vec<String>, Facts) {
        let f = read(&sample(name));
        (f.groups.iter().flat_map(|g| &g.rows).map(|(n, v)| format!("{n}={v}")).collect(), f)
    }

    fn has(name: &str, wanted: &[&str]) -> Facts {
        let (all, f) = facts(name);
        for w in wanted {
            assert!(all.iter().any(|a| a == w), "{name} has no {w}: {all:#?}");
        }
        f
    }

    #[test]
    fn photos_say_how_and_where_they_were_taken() {
        let same = [
            "Size=96 × 64 pixels",
            "Colour space=Display P3",
            "Depth=8 bits a colour",
            "Camera=Sample Camera One",
            "Lens=Sample Lens 26 mm",
            "Exposure=1/250 s",
            "Aperture=f/1.8",
            "Sensitivity=ISO 125",
            "Focal length=5.7 mm (26 mm on 35 mm film)",
            "Flash=Off",
            "Taken=2026-12-29 14:05:00 (UTC+03:00)",
            "Made with=AB+ samples",
            "Height above the sea=46 m",
        ];
        for name in ["photo.jpg", "photo.heic"] {
            let (north, east) = has(name, &same).place.unwrap();
            assert!((north - 51.4779).abs() < 1e-4 && (east + 0.0015).abs() < 1e-4, "{name}: {north} {east}");
        }
        has("photo.jpg", &["Resolution=300 dots an inch", "Title=A hill", "Keywords=sky, grass", "City=Greenwich", "Author=AB+"]);
        assert!(has("dot.png", &["Name=dot.png"]).place.is_none());
    }

    #[cfg_attr(not(target_os = "macos"), ignore = "later: videos and sound")]
    #[test]
    fn films_and_sounds_list_their_tracks_and_tags() {
        let same = [
            "Length=0:02",
            "Codec=H.264",
            "Size=320 × 180 pixels",
            "Pictures a second=24",
            "Codec=AAC",
            "Channels=mono",
            "Language=French",
            "Title=A small film",
            "Artist=AB+",
            "Album=Samples",
            "Chapters=3",
        ];
        has("tracks.mkv", &same);
        has("tracks.mp4", &same);
        let song = has(
            "song.mp3",
            &[
                "Title=A small song",
                "Artist=AB+",
                "Album=Samples",
                "Track=1/2",
                "Genre=Ambient",
                "Comment=Made for a test",
                "Codec=MP3",
                "Samples a second=22.05 kHz",
            ],
        );
        assert!(song.cover.is_some());
    }

    #[test]
    fn documents_say_who_made_them() {
        if cfg!(target_os = "macos") {
            has("scan.pdf", &["Title=A scanned page", "Author=AB+", "Made with=AB+ samples", "Pages=1"]);
        }
        let book = facts("garden.epub").0;
        assert!(book.iter().any(|f| f.starts_with("Words=")), "{book:?}");
        has("shapes.ttf", &["Family=AB Shapes", "Designer=AB+", "Glyphs=6"]);
        let letter = facts("report.docx").0;
        assert!(letter.iter().any(|f| f.starts_with("Permissions=Owner: read")), "{letter:?}");
    }

    #[test]
    fn programs_name_their_processors() {
        let get = |g: &Group, n: &str| g.rows.iter().find(|r| r.0 == n).map(|r| r.1.clone()).unwrap_or_default();
        if cfg!(target_os = "macos") {
            let g = program::read(&std::fs::read("/bin/ls").unwrap()).unwrap();
            assert!(get(&g, "Kind").starts_with("Program") && get(&g, "Processors").contains("Apple silicon"), "{g:?}");
            assert!(get(&g, "Signed").contains("certificate"), "{g:?}");
        }
        let mut elf = vec![0u8; 200];
        elf[..8].copy_from_slice(b"\x7fELF\x02\x01\x01\0");
        (elf[16], elf[18]) = (3, 183);
        let g = program::read(&elf).unwrap();
        assert_eq!((get(&g, "Kind"), get(&g, "Processors")), ("Library for Linux or a similar system".into(), "ARM (arm64)".into()));
        let mut pe = vec![0u8; 600];
        (pe[0], pe[1], pe[60]) = (b'M', b'Z', 100);
        pe[100..106].copy_from_slice(b"PE\0\0\x64\x86");
        pe[124..126].copy_from_slice(&0x20bu16.to_le_bytes());
        pe[192] = 3;
        let g = program::read(&pe).unwrap();
        assert_eq!((get(&g, "Kind"), get(&g, "Signed")), ("Program for the command line of Windows".into(), "No".into()));
    }

    #[test]
    fn damaged_files_do_not_crash() {
        let path = std::env::temp_dir().join(format!("abplus-facts-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        for name in
            ["photo.jpg", "photo.heic", "dot.tiff", "dot.png", "song.mp3", "tracks.mp4", "clip.webm", "shapes.ttf", "report.docx", "garden.epub"]
        {
            let whole = std::fs::read(sample(name)).unwrap();
            for i in 0..150usize {
                let mut bad = whole.clone();
                if i < 30 {
                    bad.truncate(whole.len() * i / 30);
                } else {
                    let near = i * 7919 % whole.len().min(6000);
                    bad[near] ^= i as u8 | 0x81;
                    let next = (near + i % 9) % whole.len();
                    bad[next] = 0xff;
                }
                // Without macOS's own readers, which would take long.
                if let Some(p) = photo::Photo::read(&bad) {
                    let _ = of_photo(p);
                }
                let _ = film::read(&Bytes::Owned(bad.clone()), Path::new("/nowhere"), None);
                let _ = (document::office(&bad), document::book(&bad), document::font(&bad), program::read(&bad));
            }
        }
        let ls = std::fs::read("/bin/ls").unwrap_or_else(|_| vec![0; 5000]);
        for i in 0..2000 {
            let mut bad = ls[..ls.len().min(300_000)].to_vec();
            bad[i % 1000] = i as u8;
            bad[(i * 31) % 4000] ^= 0xff;
            let _ = program::read(&bad);
        }
        std::fs::remove_dir_all(path).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn text_in_pictures_is_found_with_its_place() {
        let found = words::on_picture(&std::fs::read(sample("words.png")).unwrap()).unwrap();
        assert_eq!(found.iter().map(|l| &*l.said).collect::<Vec<_>>(), ["The quick brown fox", "jumps over 13 lazy dogs"]);
        let [x, y, w, _] = found[0].at;
        assert!((x - 0.08).abs() < 0.03 && y < 0.35 && (w - 0.55).abs() < 0.05, "{:?}", found[0]);
        let page = words::on_page(&std::fs::read(sample("scan.pdf")).unwrap(), 1).unwrap();
        // The last is typed, and the others are only in a picture.
        assert_eq!(page.iter().map(|l| &*l.said).collect::<Vec<_>>(), ["The quick brown fox", "jumps over 13 lazy dogs", "Page 1"]);
        assert!(words::on_page(b"%PDF-1.4 nothing", 1).is_err() && words::on_picture(b"").is_err());
    }

    #[test]
    fn values_in_xml_are_found_by_name() {
        let xml =
            "<a x:b=\"1 &amp; 2\"><x:c/><x:c>t<b>w</b>o</x:c><x:list><rdf:Bag><rdf:li>a</rdf:li><rdf:li k='1'>b</rdf:li></rdf:Bag></x:list><x:cut>";
        assert_eq!(markup::value(xml, "x:b").as_deref(), Some("1 & 2"));
        assert_eq!(markup::value(xml, "x:c").as_deref(), Some("two"));
        assert_eq!(markup::value(xml, "x:list").as_deref(), Some("a, b"));
        assert_eq!((markup::value(xml, "x:cut"), markup::value(xml, "x:li")), (None, None));
    }

    #[test]
    fn tags_in_ogg_are_read_for_every_codec() {
        let words = b"\x01\0\0\0x\x01\0\0\0\x08\0\0\0TITLE=ab";
        for head in [&b"OpusTags"[..], b"\x03vorbis", b"\x84\0\0\x19"] {
            let mut file = Vec::new();
            for packet in [b"first".to_vec(), [head, words].concat()] {
                file.extend(b"OggS\0\0");
                file.extend(480u64.to_le_bytes());
                file.extend([0; 12]);
                file.extend([1, packet.len() as u8]);
                file.extend(packet);
            }
            let (_, tags) = film::read(&Bytes::Owned(file), Path::new("/nowhere"), None);
            assert_eq!(tags.all, [("Title".to_owned(), "ab".to_owned())], "{head:?}");
        }
    }
}
