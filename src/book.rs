//! E-books in EPUB, a chapter at a time in the web view of `web.rs`.
//!
//! A chapter is a web page with its own styles. Its scripts stay off and nothing loads from outside the book.
//! `book/page.js` runs beside it to give it margins and the window's theme, to search and to tell how far it was read.

use std::any::Any;
use std::cell::Cell;
use std::ffi::CString;
use std::fs;
use std::path::PathBuf;

use rune::{El, Icon, Key, KeyEvent, NativeView, ScrollSpec, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, IconButton, IconButtonVariant, Kit, ScrollBar};

use crate::State;
use crate::pane::{Pane, PaneId};
use crate::search::{Place, Seek};
use crate::settings::side_file;
use crate::view::{count, message};
use crate::viewer::{Body, Make, Source};
use crate::web::{Broken, NOTHING, Now, Web, ZOOM_IN, ZOOM_OUT};

pub mod epub;
pub mod markup;

use epub::{Chapter, Entry, Epub};

const HELPER: &str = concat!(include_str!("web/find.js"), include_str!("book/page.js"));
const SIDE: f32 = 230.0;
/// Books whose place is remembered.
const MOST_PLACES: usize = 300;

/// For `viewer::tests::try_files`.
#[cfg(test)]
pub fn check(path: &std::path::Path) -> Result<String, String> {
    let b = epub::read(&fs::read(path).map_err(|e| e.to_string())?)?;
    let html = b.parts.iter().filter(|p| p.mime.starts_with("text/html")).count();
    Ok(format!("{} by {}: {} chapters, {} lines, {html} pages as HTML", b.title, b.author, b.chapters.len(), b.entries.len()))
}

pub fn prepare(source: Source) -> Result<Make, String> {
    let read = source.doc.text().and_then(|b| epub::read(&b)).map_err(|e| format!("This book can't be shown: {e}"));
    let path = source.path;
    let place = remembered(&path.to_string_lossy());
    Ok(Box::new(move |waker| {
        let Epub { mut parts, chapters, entries, title, author, fixed, backwards } = match read {
            Ok(r) => r,
            Err(why) => return Box::new(Broken { why }),
        };
        let place = place.filter(|p| (p / 1000) < chapters.len()).unwrap_or(0);
        // The view starts at the first part.
        if let Some(i) = parts.iter().position(|p| p.url == chapters[place / 1000].url) {
            parts.swap(0, i);
        }
        let slot = NativeView::new();
        let web = Web::new(&slot, None, &parts, waker);
        if let Some(w) = &web {
            w.show(false);
            let urls: Vec<&str> = chapters.iter().map(|c| &*c.url).collect();
            // Rust's lists and quotes are JavaScript's too.
            let helper = format!("const SPINE = {urls:?}, FIXED = {fixed}, BACKWARDS = {backwards};\n{HELPER}");
            if let Ok(helper) = CString::new(helper) {
                w.load_with(&helper, false);
            }
        }
        Box::new(Book {
            web,
            slot,
            path,
            total: chapters.iter().map(|c| c.words.len() + 1).sum(),
            chapters,
            entries,
            title,
            author,
            now: NOTHING,
            place,
            start: (place % 1000 > 0).then_some(place % 1000),
            picked: None,
            side: None,
            needle: String::new(),
            back: false,
            skip: 0,
            wanted: None,
            on_screen: true,
            dressed: Cell::new(None),
            width: Cell::new(800.0),
        })
    }))
}

/// Where the reader was in a book: its chapter in thousands, and the part of it above.
fn remembered(path: &str) -> Option<usize> {
    let all = fs::read_to_string(side_file("places.txt")?).ok()?;
    all.lines().find_map(|l| l.split_once('\t').filter(|(_, p)| *p == path).and_then(|(n, _)| n.parse().ok()))
}

/// The file of places with one more, the newest first.
fn with_place(all: &str, path: &str, place: usize) -> String {
    let others = all.lines().filter(|l| l.split_once('\t').is_some_and(|(_, p)| p != path)).take(MOST_PLACES - 1);
    std::iter::once(format!("{place}\t{path}\n")).chain(others.map(|l| format!("{l}\n"))).collect()
}

struct Book {
    /// Before `slot`, so that the web view goes before the view it is in.
    web: Option<Web>,
    slot: NativeView,
    path: PathBuf,
    chapters: Vec<Chapter>,
    /// Of all chapters, for how much of the book was read.
    total: usize,
    entries: Vec<Entry>,
    title: String,
    author: String,
    now: Now,
    /// As the page last told it.
    place: usize,
    /// Where to go in the chapter once it has loaded.
    start: Option<usize>,
    /// The line of the contents that was clicked.
    picked: Option<usize>,
    /// Shows the contents. By the panel's width until it is set.
    side: Option<bool>,
    needle: String,
    /// The search goes backwards into the chapter that is loading.
    back: bool,
    /// Matches to pass over in the next search.
    skip: u32,
    /// The chapter that a search in files leads to. A page that still loads can't open another one.
    wanted: Option<usize>,
    on_screen: bool,
    /// The theme that the page was last told. `None` while it loads.
    dressed: Cell<Option<bool>>,
    width: Cell<f32>,
}

impl Drop for Book {
    fn drop(&mut self) {
        self.keep();
    }
}

fn with(id: PaneId, f: impl Fn(&mut Book) + 'static) -> impl Fn(&mut State) + 'static {
    move |s| {
        if let Some(b) = s.body_mut::<Book>(id) {
            f(b);
        }
    }
}

impl Book {
    fn run(&self, script: &str) {
        if let Some(w) = &self.web {
            w.run(script);
        }
    }

    fn command(&self, key: char) {
        if let Some(w) = &self.web {
            w.command(key);
        }
    }

    fn chapter(&self) -> usize {
        (self.place / 1000).min(self.chapters.len() - 1)
    }

    fn open(&self, url: &str) {
        self.run(&format!("ab.open({url:?})"));
    }

    fn step(&self, by: isize) {
        self.run(&format!("ab.step({by})"));
    }

    fn keep(&self) {
        let Some(file) = side_file("places.txt").filter(|_| self.web.is_some()) else { return };
        let all = fs::read_to_string(&file).unwrap_or_default();
        let new = with_place(&all, &self.path.to_string_lossy(), self.place);
        if new != all {
            let _ = file.parent().map(fs::create_dir_all);
            // Losing a place is not worth an error on screen.
            let _ = fs::write(file, new);
        }
    }

    /// The line of the contents that the chapter in view belongs to.
    fn entry(&self) -> Option<usize> {
        let at = self.chapter();
        let clicked = self.picked.filter(|&i| self.entries[i].chapter == at);
        clicked.or_else(|| self.entries.iter().position(|e| e.chapter == at)).or_else(|| self.entries.iter().rposition(|e| e.chapter < at))
    }

    fn part_read(&self) -> usize {
        let at = self.chapter();
        let before: usize = self.chapters[..at].iter().map(|c| c.words.len() + 1).sum();
        let here = (self.chapters[at].words.len() + 1) * (self.place % 1000) / 999;
        (before + here) * 100 / self.total.max(1)
    }

    /// The needle as `words` has text.
    fn wanted(&self) -> String {
        self.needle.to_lowercase()
    }

    /// Goes to the next match, in another chapter after the last one of this.
    fn find(&mut self, back: bool, new: bool) {
        let here = self.chapter();
        let [_, at, all] = self.now.told;
        let want = self.wanted();
        let has = |i: usize| self.chapters[i].words.contains(&want);
        let ends = !new && (if back { at <= 1 } else { at >= all });
        if want.is_empty() || (if new { has(here) } else { !ends }) {
            return self.run(&format!("ab.find({:?},{back})", self.needle));
        }
        let n = self.chapters.len();
        let next = (1..n).map(|d| if back { (here + n - d) % n } else { (here + d) % n }).find(|&i| has(i));
        match next {
            Some(i) => {
                self.back = back;
                self.open(&self.chapters[i].url.clone());
            }
            None => self.run(&format!("ab.find({:?},{back})", self.needle)),
        }
    }

    /// Searches the chapter that has loaded.
    fn mark(&mut self) {
        let (back, skip) = (std::mem::take(&mut self.back), std::mem::take(&mut self.skip));
        self.run(&format!("ab.find({:?},{back},{skip})", self.needle));
    }

    fn side_shown(&self) -> bool {
        !self.entries.is_empty() && self.side.unwrap_or(self.width.get() > 760.0)
    }

    /// Gives the page the window's theme, and shows it once it has one.
    fn dress(&self, dark: bool) {
        let Some(w) = self.web.as_ref().filter(|_| !self.now.loading) else { return };
        if self.dressed.replace(Some(dark)) == Some(dark) {
            return;
        }
        w.run(&format!("ab.dark({dark})"));
        w.show(self.on_screen);
    }

    fn contents(&self, id: PaneId, k: &Kit) -> El {
        let on = self.entry();
        let mut list = col().key("lines").w_full().px(8.0).py(10.0).gap(1.0);
        for (i, e) in self.entries.iter().enumerate() {
            let mut line = row().key(format!("entry-{i}")).w_full().h(26.0).shrink_by(0.0).pr(8.0).pl(8.0 + 14.0 * e.depth.min(6) as f32);
            line = line.radius(5.0).center_y().role("button").focusable(false);
            line = if on == Some(i) { line.fill(crate::side::chosen(k)) } else { line.hover_fill(k.c.surface_hover) };
            list = list.child(line.child(text(&e.name).font(k.ty.text_small).color(k.c.text_base).truncate()).on_press(with(id, move |b| {
                b.picked = Some(i);
                b.open(&b.entries[i].url);
            })));
        }
        col()
            .key("contents")
            .label("Contents")
            .w(SIDE)
            .h_full()
            .shrink_by(0.0)
            .fill(k.c.bg_base)
            .scroll(ScrollSpec::default())
            .child(list)
            .scroll_bar(k)
    }
}

impl Body for Book {
    fn view(&self, _: &State, pane: &Pane, k: &Kit) -> El {
        let id = pane.id;
        self.dress(k.dark);
        let error = self.now.error();
        if !error.is_empty() {
            return message(&error, k);
        }
        let back = if k.dark { rune::Color::srgb(0x1b1b1d) } else { rune::Color::WHITE };
        let page = el()
            .key("page")
            .label(self.entry().map_or(format!("Section {}", self.chapter() + 1), |i| self.entries[i].name.clone()))
            .h_full()
            .grow(1.0)
            .min_w(0.0)
            .fill(back)
            .native_view_under(&self.slot)
            // A click in the page doesn't reach the panel.
            .on_focus_change(move |s: &mut State, on, tx: &mut Tx| {
                if on {
                    let w = s.window_of(tx.window_key());
                    s.use_pane(w, id);
                }
            });
        let mut out = row().key("book").w_full().grow(1.0).min_h(0.0);
        if self.side_shown() {
            out = out.child(self.contents(id, k)).child(el().key("line").w(1.0).h_full().fill(k.c.border_muted));
        }
        out.child(page)
    }

    fn summary(&self) -> String {
        if !self.needle.is_empty() {
            let want = self.wanted();
            let [_, at, all] = self.now.told;
            return match self.chapters.iter().filter(|c| c.words.contains(&want)).count() {
                0 if all == 0 => "Not found".into(),
                n => format!("{at} of {all} here, in {}", count(n.max(1), "chapter")),
            };
        }
        let mut out = vec![format!("{}%", self.part_read())];
        out.extend([&self.title, &self.author].into_iter().filter(|s| !s.is_empty()).cloned());
        out.join("  ·  ")
    }

    fn tools(&self, pane: &Pane, width: f32, k: &Kit) -> Vec<El> {
        let id = pane.id;
        self.width.set(width);
        let button = |i: &'static Icon, help: &str| IconButton::new(i).variant(IconButtonVariant::Ghost).help(help);
        let mut out = Vec::new();
        let zoom = (self.now.zoom * 100.0).round();
        if zoom != 100.0 {
            out.push(
                Button::new(format!("{zoom}%"))
                    .variant(ButtonVariant::Ghost)
                    .help("Actual size")
                    .shortcut(crate::keys::ACTUAL_SIZE)
                    .on_press(with(id, |b| b.command('0')))
                    .build(k)
                    .key("zoom-reset"),
            );
        }
        if width > 760.0 {
            out.push(
                button(&ZOOM_OUT, "Smaller text").shortcut(crate::keys::ZOOM_OUT).on_press(with(id, |b| b.command('-'))).build(k).key("zoom-out"),
            );
            out.push(button(&ZOOM_IN, "Larger text").shortcut(crate::keys::ZOOM_IN).on_press(with(id, |b| b.command('+'))).build(k).key("zoom-in"));
        }
        if self.chapters.len() > 1 && width > 520.0 {
            out.push(button(&BACK, "Previous chapter").shortcut("←").on_press(with(id, |b| b.step(-1))).build(k).key("chapter-back"));
            out.push(button(&NEXT, "Next chapter").shortcut("→").on_press(with(id, |b| b.step(1))).build(k).key("chapter-next"));
        }
        if !self.entries.is_empty() {
            let on = self.side_shown();
            let help = if on { "Hide the contents" } else { "Show the contents" };
            out.push(button(&CONTENTS, help).pressed(on).on_press(with(id, move |b| b.side = Some(!on))).build(k).key("contents-button"));
        }
        out
    }

    fn search_hint(&self) -> Option<&'static str> {
        Some("Find in book")
    }

    fn search(&mut self, needle: &str) {
        self.needle = needle.to_owned();
        self.find(false, true);
    }

    fn go_to(&mut self, to: &Seek) {
        let Place::Chapter { index, .. } = to.place else { return };
        let Some(url) = self.chapters.get(index).map(|c| c.url.clone()) else { return };
        (self.skip, self.start) = (to.before, None);
        if index != self.chapter() || self.now.loading {
            self.wanted = Some(index);
            return self.open(&url);
        }
        // The same text again would go to its next match.
        self.run("ab.find('',false)");
        self.mark();
    }

    fn on_key(&mut self, ev: &KeyEvent, _: &mut Tx) -> bool {
        let name = match &ev.key {
            Key::Command('=' | '+') => {
                self.command('+');
                return true;
            }
            Key::Command(c @ ('-' | '0')) => {
                self.command(*c);
                return true;
            }
            Key::Command('g') | Key::Enter if !self.needle.is_empty() => {
                self.find(ev.mods.shift, false);
                return true;
            }
            Key::Left => "ArrowLeft",
            Key::Right => "ArrowRight",
            Key::Up => "ArrowUp",
            Key::Down => "ArrowDown",
            Key::PageUp => "PageUp",
            Key::PageDown => "PageDown",
            Key::Home => "Home",
            Key::End => "End",
            Key::Text(t) if t == " " => " ",
            _ => return false,
        };
        self.run(&format!("ab.key('{name}',{})", ev.mods.shift));
        true
    }

    fn poll(&mut self) -> bool {
        let Some(now) = self.web.as_ref().map(Web::now) else { return false };
        if !self.now.loading && now.loading {
            // Another chapter, which would show in the wrong colours for a moment.
            if let Some(w) = &self.web {
                w.show(false);
            }
            self.dressed.set(None);
        }
        let loaded = self.now.loading && !now.loading;
        let changed = now != self.now;
        self.now = now;
        if self.now.told != [0; 3] && !self.now.loading && self.start.is_none() {
            let before = self.chapter();
            self.place = self.now.told[0].max(0) as usize;
            if self.chapter() != before {
                self.keep();
            }
        }
        let elsewhere = self.wanted.take_if(|_| loaded).filter(|i| *i != self.chapter());
        if let Some(chapter) = elsewhere {
            self.open(&self.chapters[chapter].url.clone());
        } else if loaded {
            self.dressed.set(None);
            if let Some(at) = self.start.take() {
                self.run(&format!("ab.place({})", at as f32 / 999.0));
            }
            if !self.needle.is_empty() {
                self.mark();
            }
        }
        changed
    }

    fn resume(&mut self, old: &mut dyn Any) {
        // Dropping the old one keeps its place, but only after this one has read it.
        let Some(old) = old.downcast_mut::<Book>() else { return };
        self.side = old.side;
        if old.place / 1000 == self.place / 1000 {
            self.start = Some(old.place % 1000);
        } else if let Some(c) = self.chapters.get(old.place / 1000) {
            self.open(&c.url);
        }
    }

    fn shown(&mut self, on: bool) {
        self.on_screen = on;
        if let Some(w) = &self.web {
            w.show(on && self.dressed.get().is_some());
        }
        if !on {
            self.keep();
        }
    }
}

pub static BACK: Icon = Icon {
    name: "ab-chapter-back",
    view: 16.0,
    body: r#"<path d="M10 3.500L5.500 8L10 12.500" stroke="currentColor" stroke-width="1.3" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
pub static NEXT: Icon = Icon {
    name: "ab-chapter-next",
    view: 16.0,
    body: r#"<path d="M6 3.500L10.500 8L6 12.500" stroke="currentColor" stroke-width="1.3" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
static CONTENTS: Icon = Icon {
    name: "ab-contents",
    view: 16.0,
    body: r#"<path d="M2.500 4H3.500M6 4H13.500M2.500 8H3.500M6 8H13.500M2.500 12H3.500M6 12H13.500" stroke="currentColor" stroke-width="1.2" fill="none" stroke-linecap="round"/>"#,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Bytes;
    use std::path::Path;

    fn sample() -> Bytes {
        Bytes::read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/garden.epub")).unwrap()
    }

    #[test]
    fn a_book_has_its_chapters_and_contents() {
        let b = epub::read(&sample()).unwrap();
        assert_eq!((&*b.title, &*b.author, b.fixed, b.backwards), ("A Small Garden", "AB+ Press", false, false));
        assert_eq!(b.chapters.len(), 4);
        let lines: Vec<(&str, usize, usize)> = b.entries.iter().map(|e| (&*e.name, e.depth, e.chapter)).collect();
        assert_eq!(lines, [("Cover", 0, 0), ("Spring & rain", 0, 1), ("Seeds", 1, 1), ("Summer", 0, 2), ("Autumn", 0, 3)]);
        assert!(b.entries[2].url.ends_with("ch%201.xhtml#seeds"));
        assert!(b.chapters[1].words.contains("the first warm day") && !b.chapters[1].words.contains("spring title"));
        let part = |end: &str| b.parts.iter().find(|p| p.url.ends_with(end)).unwrap();
        assert_eq!(part("ch%201.xhtml").mime, "application/xhtml+xml");
        // It has a mistake, so it is shown as HTML.
        assert_eq!(part("ch3.xhtml").mime, "text/html; charset=utf-8");
        assert_eq!(part("style.css").mime, "text/css");
        // Readable again.
        assert_eq!(part("shapes.ttf").bytes[..4], [0, 1, 0, 0]);
    }

    #[test]
    fn damaged_books_end_in_a_message() {
        let whole = sample();
        assert!(epub::read(b"").is_err());
        for n in 0..80 {
            let mut bad = whole.to_vec();
            if n < 12 {
                bad.truncate(whole.len() * n / 12)
            } else {
                bad.iter_mut().skip(n).step_by(61 + n * 13).for_each(|b| *b ^= 0x15)
            }
            if let Ok(b) = epub::read(&bad) {
                assert!(!b.chapters.is_empty());
            }
        }
    }

    #[test]
    fn markup_is_read_whatever_it_is() {
        use markup::{attribute, plain, words};
        assert_eq!(words("<head><title>x</title></head><p>A&amp;B <b>c</b></p><!-- n --><p>É&#8212;<![CDATA[<d>]]>"), "\na&b c\n\né—<d>");
        assert_eq!(attribute(" a='1' epub:type = \"x &gt; y\"", "type").as_deref(), Some("x > y"));
        assert_eq!(plain("&nope; & &#xZZ; &é;"), "&nope; & &#xZZ; &é;");
        for bad in ["<", "<a", "<!", "<!--", "<![CDATA[", "<?x", "</", "<a b=\"", "<!DOCTYPE x [", "&", "<é ü=ö>"] {
            words(bad);
            attribute(bad, "b");
        }
    }

    #[test]
    fn places_are_kept_once_for_each_book() {
        let all = with_place("5\t/a\n7\t/b\nbroken\n", "/b", 2040);
        assert_eq!(all, "2040\t/b\n5\t/a\n");
    }
}
