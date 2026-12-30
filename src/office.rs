//! Presentations and Word documents, as pages in the web view of `web.rs`.
//!
//! The core turns presentations and `.docx` into HTML (`core/office*.blood`, `core/odp.blood`, `core/ppt.blood`), and macOS's `textutil` does it for older types.
//! The page has no scripts and may load only its own pictures. `office/page.js` runs beside it, out of its reach, to
//! follow the slide in view and to search.

use std::any::Any;
use std::cell::Cell;
use std::ffi::CStr;
use std::fmt::Write;
use std::path::Path;

use rune::{El, Icon, Key, KeyEvent, NativeView, ScrollSpec, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, IconButton, IconButtonVariant, Kit};

use crate::State;
use crate::core::{Info, Office};
use crate::pane::{Pane, PaneId};
use crate::search::{Place, Seek};
use crate::system::NAME;
use crate::view::message;
use crate::viewer::{Body, Make, Source, Viewer, extension};
use crate::web::{Broken, NOTHING, Now, Part, Web, ZOOM_IN, ZOOM_OUT};

#[cfg(target_os = "macos")]
#[path = "office/macos.rs"]
pub mod native;
#[cfg(target_os = "linux")]
#[path = "office/linux.rs"]
pub mod native;
#[cfg(windows)]
#[path = "office/windows.rs"]
pub mod native;

pub use native::{WORKS, plain_text};

const CSS: &str = include_str!("office/page.css");
const HELPER: &CStr = match CStr::from_bytes_with_nul(concat!(include_str!("web/find.js"), include_str!("office/page.js"), "\0").as_bytes()) {
    Ok(s) => s,
    Err(_) => panic!("page.js holds a zero"),
};
/// As in `find.js`.
const MOST_MATCHES: i32 = 10_000;
pub const HOME: &str = "abplus-part://page/";
/// `textutil` takes many times the size of a file in memory.
const LARGEST_OLD: usize = 32 << 20;

pub fn viewer(ext: &str) -> Option<Viewer> {
    match ext {
        "pptx" | "ppsx" | "potx" | "pptm" | "ppsm" | "potm" | "ppt" | "pps" | "pot" | "odp" | "otp" => Some(Viewer::Slides),
        "docx" | "docm" | "dotx" | "dotm" | "doc" | "odt" | "rtf" => Some(Viewer::Document),
        _ => None,
    }
}

/// Whether the file can be what its name says. A damaged or locked one is, and gets a message.
pub fn is_whole(info: &Info) -> bool {
    ["PowerPoint", "Word", "OpenDocument", "RTF", "ZIP", "Old Office"].iter().any(|f| info.format.starts_with(f))
}

pub struct Slide {
    pub title: String,
    pub notes: String,
}

/// What the web view is to show.
pub struct Read {
    /// The page and its pictures.
    pub parts: Vec<Part>,
    pub slides: Vec<Slide>,
    /// Shown over the page.
    pub note: String,
    /// What the toolbar says.
    pub about: String,
}

pub fn prepare(source: Source) -> Result<Make, String> {
    Ok(shown(read(&source)))
}

pub fn shown(read: Result<Read, String>) -> Make {
    Box::new(move |waker| {
        let read = match read {
            Ok(r) => r,
            Err(why) => return Box::new(Broken { why }),
        };
        let slot = NativeView::new();
        let web = Web::new(&slot, None, &read.parts, waker);
        if let Some(w) = &web {
            // Shown when it is ready, so that it doesn't flash.
            w.show(false);
            w.load_with(HELPER, !read.slides.is_empty());
        }
        Box::new(Paper {
            web,
            slot,
            slides: read.slides,
            note: read.note,
            now: NOTHING,
            needle: String::new(),
            strip: None,
            start: None,
            skip: 0,
            notes: false,
            on_screen: true,
            dressed: Cell::new(None),
            width: Cell::new(800.0),
            about: read.about,
        })
    })
}

/// Types that the core doesn't read.
pub fn is_old(ext: &str) -> bool {
    matches!(ext, "doc" | "odt" | "rtf")
}

pub fn read(source: &Source) -> Result<Read, String> {
    let ext = extension(&source.name);
    if is_old(&ext) {
        return old(&source.path, &ext);
    }
    let bytes = source.doc.text()?;
    let what = if viewer(&ext) == Some(Viewer::Slides) { "presentation" } else { "document" };
    let read = Office::read(&bytes, &source.name).map_err(|e| format!("This {what} can't be shown: {e}. Use another viewer"))?;
    let mut html = head(&format!(":root{{--w:{};--h:{}}}\n{}", read.width, read.height, read.css));
    if read.slides {
        html.push_str("<body class=slides><nav aria-label=Slides>");
        for (i, p) in read.pages.iter().enumerate() {
            let class = if p.hidden { "hidden" } else { "" };
            let _ = write!(html, "<a href='#s{0}' class='{class}'><i>{0}</i><div class=slide></div></a>", i + 1);
        }
        html.push_str("</nav><main>");
        for (i, p) in read.pages.iter().enumerate() {
            let _ = write!(html, "<section class=slide id=s{0} aria-label='Slide {0}'><div class=in>{1}</div></section>", i + 1, p.html);
        }
    } else {
        html.push_str("<body><main>");
        html.extend(read.pages.iter().map(|p| &*p.html));
    }
    html.push_str("</main></body></html>");
    let slides = if read.slides { read.pages.into_iter().map(|p| Slide { title: p.title, notes: p.notes }).collect() } else { Vec::new() };
    let pictures = read.pictures.into_iter().enumerate().map(|(i, (mime, bytes))| Part { url: format!("{HOME}p{i}"), mime, bytes });
    Ok(Read { parts: std::iter::once(page(html)).chain(pictures).collect(), slides, note: read.note, about: String::new() })
}

fn head(css: &str) -> String {
    format!(
        "<!DOCTYPE html><html><head><meta charset=utf-8><meta http-equiv=Content-Security-Policy \
         content=\"default-src 'none'; img-src abplus-part:; style-src 'unsafe-inline'\"><style>{CSS}\n{css}</style></head>"
    )
}

pub fn page(html: String) -> Part {
    Part { url: HOME.into(), mime: "text/html; charset=utf-8".into(), bytes: html.into_bytes() }
}

/// Types that macOS can turn into HTML, without their pictures, headers and lists.
fn old(path: &Path, ext: &str) -> Result<Read, String> {
    if path.metadata().is_ok_and(|m| m.len() > LARGEST_OLD as u64) {
        return Err("This document is larger than 32 MB, which is over the limit. Use the Hex viewer".into());
    }
    let html = native::html(path, ext)?;
    let part = |from: &str, to: &str| html.split_once(from).and_then(|(_, rest)| rest.split_once(to)).map(|(inside, _)| inside);
    let Some(body) = part("<body>", "</body>") else {
        return Err(format!("{NAME} can't read this document. It may be damaged"));
    };
    let css = part("<style type=\"text/css\">", "</style>").unwrap_or_default();
    // Its lengths are points under another name.
    let css = css.replace("px", "pt");
    let html = format!("{}<body><main><div class='sheet old'>{body}</div></main></body></html>", head(&css));
    Ok(Read {
        parts: vec![page(html)],
        slides: Vec::new(),
        note: "Pictures and page headers are not shown for this format.".into(),
        about: String::new(),
    })
}

struct Paper {
    /// Before `slot`, so that the web view goes before the view it is in.
    web: Option<Web>,
    slot: NativeView,
    /// Empty for a document.
    slides: Vec<Slide>,
    /// What was left out.
    note: String,
    about: String,
    now: Now,
    needle: String,
    /// Shows the strip of small slides. By the panel's width until it is set.
    strip: Option<bool>,
    /// The slide to go to once the page has loaded.
    start: Option<usize>,
    /// Matches to pass over in the next search.
    skip: u32,
    notes: bool,
    on_screen: bool,
    /// The theme that the page was last told. `None` while it loads.
    dressed: Cell<Option<bool>>,
    width: Cell<f32>,
}

impl Paper {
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

    fn find(&mut self, back: bool) {
        let skip = std::mem::take(&mut self.skip);
        // Rust's quotes and escapes are JavaScript's too.
        self.run(&format!("ab.find({:?},{back},{skip})", self.needle));
    }

    fn step(&self, by: isize) {
        self.run(&format!("ab.step({by})"));
    }

    /// The slide in view, from 0.
    fn at(&self) -> usize {
        (self.now.told[0].max(1) as usize - 1).min(self.slides.len().saturating_sub(1))
    }

    fn strip_shown(&self) -> bool {
        self.strip.unwrap_or(self.width.get() > 640.0)
    }

    fn set_strip(&mut self, on: bool) {
        self.strip = Some(on);
        self.run(&format!("ab.strip({on})"));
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

    fn notes_panel(&self, k: &Kit) -> El {
        let notes = self.slides.get(self.at()).map_or("", |s| s.notes.trim());
        let (said, colour) = if notes.is_empty() { ("No notes for this slide", k.c.text_muted) } else { (notes, k.c.text_base) };
        col().key("notes").w_full().h(140.0).fill(k.c.page).scroll(ScrollSpec::default()).child(
            text(said).font(k.ty.body).color(colour).w_full().px(16.0).py(12.0).wrap().selectable(true).selection_color(crate::view::selection()),
        )
    }
}

/// Runs `f` on the document of a panel.
fn with(id: PaneId, f: impl Fn(&mut Paper) + 'static) -> impl Fn(&mut State) + 'static {
    move |s| {
        if let Some(p) = s.body_mut::<Paper>(id) {
            f(p);
        }
    }
}

impl Body for Paper {
    fn view(&self, _: &State, pane: &Pane, k: &Kit) -> El {
        let id = pane.id;
        self.dress(k.dark);
        let error = self.now.error();
        if !error.is_empty() {
            return message(&error, k);
        }
        let mut out = col().key("office").w_full().grow(1.0).min_h(0.0);
        if !self.note.is_empty() {
            let note = text(&self.note).font(k.ty.text_small).color(k.c.text_muted).grow(1.0).min_w(0.0).truncate().role("status");
            out = out.child(row().key("note").w_full().px(12.0).py(5.0).fill(k.c.page).child(note));
        }
        let label = self.slides.get(self.at()).map_or("Document".into(), |s| format!("Slide {} {}", self.at() + 1, s.title).trim_end().to_owned());
        let place = el().key("page").label(label).w_full().grow(1.0).min_h(0.0).fill(k.c.bg_deep);
        let place = match &self.web {
            Some(w) => w.behind(place),
            None => place,
        };
        out = out.child(
            place
                .native_view_under(&self.slot)
                // A click in the page doesn't reach the panel.
                .on_focus_change(move |s: &mut State, on, tx: &mut Tx| {
                    if on {
                        let w = s.window_of(tx.window_key());
                        s.use_pane(w, id);
                    }
                }),
        );
        if self.notes { out.child(el().key("line").w_full().h(1.0).fill(k.c.border_muted)).child(self.notes_panel(k)) } else { out }
    }

    fn summary(&self) -> String {
        let [_, at, count] = self.now.told;
        if !self.needle.is_empty() {
            return if count == 0 { "Not found".into() } else { format!("{at} of {count}{}", if count == MOST_MATCHES { " or more" } else { "" }) };
        }
        if self.slides.is_empty() { self.about.clone() } else { format!("Slide {} of {}", self.at() + 1, self.slides.len()) }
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
                    .on_press(with(id, |p| p.command('0')))
                    .build(k)
                    .key("zoom-reset"),
            );
        }
        if width > 760.0 {
            out.push(button(&ZOOM_OUT, "Smaller").shortcut(crate::keys::ZOOM_OUT).on_press(with(id, |p| p.command('-'))).build(k).key("zoom-out"));
            out.push(button(&ZOOM_IN, "Larger").shortcut(crate::keys::ZOOM_IN).on_press(with(id, |p| p.command('+'))).build(k).key("zoom-in"));
        }
        if self.slides.is_empty() {
            return out;
        }
        if width > 620.0 {
            out.push(button(&UP, "Previous slide").shortcut("←").on_press(with(id, |p| p.step(-1))).build(k).key("slide-back"));
            out.push(button(&DOWN, "Next slide").shortcut("→").on_press(with(id, |p| p.step(1))).build(k).key("slide-next"));
        }
        if self.slides.iter().any(|s| !s.notes.is_empty()) {
            let help = if self.notes { "Hide the speaker notes" } else { "Show the speaker notes" };
            out.push(button(&NOTES, help).pressed(self.notes).on_press(with(id, |p| p.notes = !p.notes)).build(k).key("notes-button"));
        }
        let on = self.strip_shown();
        let help = if on { "Hide the list of slides" } else { "Show the list of slides" };
        out.push(button(&STRIP, help).pressed(on).on_press(with(id, move |p| p.set_strip(!on))).build(k).key("slide-strip"));
        out
    }

    fn search_hint(&self) -> Option<&'static str> {
        Some(if self.slides.is_empty() { "Find in document" } else { "Find in slides" })
    }

    fn search(&mut self, needle: &str) {
        self.needle = needle.to_owned();
        self.find(false);
    }

    fn go_to(&mut self, to: &Seek) {
        let slide = if let Place::Slide(n) = to.place { Some(n as usize - 1) } else { None };
        self.skip = to.before;
        if self.now.loading {
            self.start = slide;
            return;
        }
        // The same text again would go to its next match.
        self.run("ab.find('',false)");
        if let Some(at) = slide {
            self.run(&format!("ab.go({at})"));
        }
        self.find(false);
    }

    fn on_key(&mut self, ev: &KeyEvent, _: &mut Tx) -> bool {
        let name = match ev.key {
            Key::Command('=' | '+') => return self.zoom_key('+'),
            Key::Command('-') => return self.zoom_key('-'),
            Key::Command('0') => return self.zoom_key('0'),
            Key::Command('g') | Key::Enter if !self.needle.is_empty() => {
                self.find(ev.mods.shift);
                return true;
            }
            _ if self.slides.is_empty() => return false,
            Key::Left => "ArrowLeft",
            Key::Right => "ArrowRight",
            Key::Up => "ArrowUp",
            Key::Down => "ArrowDown",
            Key::PageUp => "PageUp",
            Key::PageDown => "PageDown",
            Key::Home => "Home",
            Key::End => "End",
            _ => return false,
        };
        self.run(&format!("ab.key('{name}',false)"));
        true
    }

    fn poll(&mut self) -> bool {
        let Some(now) = self.web.as_ref().map(Web::now) else { return false };
        if self.now.loading && !now.loading {
            // A page that has loaded again knows nothing of what it was told before.
            self.dressed.set(None);
            if let Some(on) = self.strip {
                self.set_strip(on);
            }
            if let Some(at) = self.start.take() {
                self.run(&format!("ab.go({at})"));
            }
            if !self.needle.is_empty() {
                self.find(false);
            }
        }
        let changed = now != self.now;
        self.now = now;
        changed
    }

    fn resume(&mut self, old: &mut dyn Any) {
        let Some(old) = old.downcast_mut::<Paper>() else { return };
        (self.strip, self.notes, self.start) = (old.strip, old.notes, Some(old.at()));
    }

    fn shown(&mut self, on: bool) {
        self.on_screen = on;
        if let Some(w) = &self.web {
            w.show(on && self.dressed.get().is_some());
        }
    }
}

impl Paper {
    fn zoom_key(&self, key: char) -> bool {
        self.command(key);
        true
    }
}

static UP: Icon = Icon {
    name: "ab-slide-back",
    view: 16.0,
    body: r#"<path d="M3.5 10L8 5.500l4.500 4.500" stroke="currentColor" stroke-width="1.3" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
static DOWN: Icon = Icon {
    name: "ab-slide-next",
    view: 16.0,
    body: r#"<path d="M3.5 6L8 10.500L12.500 6" stroke="currentColor" stroke-width="1.3" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
static NOTES: Icon = Icon {
    name: "ab-notes",
    view: 16.0,
    body: r#"<path d="M2.500 3.500h11v7.500h-6L4.500 13.500V11h-2zM5 6h6M5 8.500h4" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
static STRIP: Icon = Icon {
    name: "ab-slide-strip",
    view: 16.0,
    body: r#"<path d="M2.500 3h3.500v2.700H2.500zM2.500 7h3.500v2.700H2.500zM2.500 11h3.500v2.500H2.500zM8.500 3h5v10.500h-5z" stroke="currentColor" stroke-width="1.1" fill="none" stroke-linejoin="round"/>"#,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Bytes, Doc, Mode};
    use std::fs;
    use std::path::PathBuf;

    fn samples() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("samples")
    }

    fn open(path: &Path) -> Result<Read, String> {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let doc = Doc::open(Bytes::read(path).unwrap(), &name, 0, Mode::Text).unwrap();
        read(&Source { path: path.to_owned(), name, doc })
    }

    fn html(r: &Read) -> String {
        String::from_utf8_lossy(&r.parts[0].bytes).into_owned()
    }

    #[test]
    fn slides_have_their_text_notes_and_pictures() {
        let r = open(&samples().join("deck.pptx")).unwrap();
        let titles: Vec<&str> = r.slides.iter().map(|s| &*s.title).collect();
        assert_eq!(titles[..2], ["Quarterly review", "What changed"]);
        assert_eq!(r.slides[0].notes, "Welcome everyone.\nStart on time.");
        assert_eq!(r.parts[1].url, "abplus-part://page/p0");
        assert_eq!(r.parts[1].mime, "image/png");
        let page = html(&r);
        assert_eq!(page.matches("<section").count(), r.slides.len());
        assert!(page.contains("href=p0") && page.contains("href='https://example.com/'"));
    }

    /// `deck.odp` is as LibreOffice writes them. `deck.ppt` was put together from Microsoft's description, not by PowerPoint.
    #[test]
    fn older_and_open_slides_have_their_text_notes_and_pictures() {
        for (name, titles) in
            [("deck.odp", ["Quarterly review", "What changed", "A table"]), ("deck.ppt", ["Quarterly review", "What changed", "Word art"])]
        {
            let r = open(&samples().join(name)).unwrap();
            assert_eq!(r.slides.iter().map(|s| &*s.title).collect::<Vec<_>>(), titles, "{name}");
            assert_eq!(r.slides[0].notes, "Welcome everyone.\nStart on time.");
            assert_eq!((r.parts.len(), &*r.parts[1].mime), (2, "image/png"));
            let page = html(&r);
            for part in [
                "href=p0",
                "&lt;script&gt;alert(1)",
                "font-weight:700",
                "font-style:italic",
                "color:#c81e1e",
                "font-family:'Georgia'",
                "class='hidden'",
            ] {
                assert!(page.contains(part), "{name}: {part}");
            }
            assert!(!page.contains("<script") && !page.contains("javascript:"));
        }
    }

    #[test]
    #[cfg_attr(not(target_os = "macos"), ignore = "later: old documents")]
    fn documents_keep_their_formatting() {
        let r = open(&samples().join("report.docx")).unwrap();
        let page = html(&r);
        for part in ["<h1", "<table", "Header text", "Footer text", ">2.</span>", "colspan=2", "A footnote", "text-decoration:underline"] {
            assert!(page.contains(part), "{part}");
        }
        assert!(r.slides.is_empty() && r.note.is_empty());
        let old = open(&samples().join("letter.rtf")).unwrap();
        assert!(html(&old).contains("class='sheet old'"));
        assert!(!old.note.is_empty());
    }

    /// Nothing in a file may become markup, an address of another kind or a style of its own.
    #[test]
    fn a_hostile_document_stays_text() {
        let page = html(&open(&samples().join("report.docx")).unwrap()).to_lowercase();
        assert!(page.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
        for bad in ["<script", "javascript:", "file:", "@import", "url(http", "onerror="] {
            assert!(!page.contains(bad), "{bad}");
        }
    }

    #[test]
    fn damaged_files_end_in_a_message() {
        let dir = std::env::temp_dir().join(format!("abplus-office-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for name in ["deck.pptx", "deck.odp", "deck.ppt", "report.docx"] {
            let whole = fs::read(samples().join(name)).unwrap();
            for n in 0..40 {
                let mut bytes = whole.clone();
                if n < 8 {
                    bytes.truncate(whole.len() * n / 8);
                } else {
                    // Turns over a byte here and there.
                    let step = 97 + n * 131;
                    bytes.iter_mut().skip(n).step_by(step).for_each(|b| *b ^= 0x55);
                }
                let path = dir.join(name);
                fs::write(&path, bytes).unwrap();
                match open(&path) {
                    Ok(r) => assert!(!r.parts[0].bytes.is_empty()),
                    Err(e) => assert!(e.starts_with("This ") && !e.contains("stopped"), "{e}"),
                }
            }
        }
        fs::remove_dir_all(dir).unwrap();
    }

    /// `ABP_OFFICE=file` writes its page and pictures to `$ABP_OFFICE_OUT`, to look at in a browser.
    #[test]
    #[ignore = "a tool, not a test"]
    fn write_page() {
        let from = PathBuf::from(std::env::var("ABP_OFFICE").unwrap());
        let to = PathBuf::from(std::env::var("ABP_OFFICE_OUT").unwrap());
        for p in open(&from).unwrap().parts {
            let name = p.url.strip_prefix(HOME).filter(|n| !n.is_empty()).unwrap_or("index.html");
            fs::write(to.join(name), p.bytes).unwrap();
        }
    }
}
