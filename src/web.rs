//! Web pages, saved pages and mail, in a WebKit view. See `web.m` for what a page may do.
//!
//! Scripts start switched off, and so does everything from other sites. This is a viewer: it should show what is in a
//! file, not run it, and most pages people save read well without scripts. Those that need them say so in a strip over
//! the page, one click away. Content from other sites stays off because a mail or a saved page can use it to report
//! that it was opened.

use std::any::Any;
use std::cell::Cell;
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::{Path, PathBuf};

use rune::{Align, El, Icon, Key, KeyEvent, NativeView, Tx, Waker, col, el, row, text};
use rune_kit::{Button, ButtonVariant, IconButton, IconButtonVariant, Kit};

use crate::State;
use crate::pane::{Pane, PaneId};
use crate::system::{c_path, holder};
use crate::view::message;
use crate::viewer::{Body, Make, Source, extension};

pub mod archive;

use archive::Mail;
pub use archive::Part;

/// WebKit needs many times the size of a page to lay it out.
const LARGEST: usize = 64 << 20;

pub fn shows(ext: &str) -> bool {
    matches!(ext, "html" | "htm" | "xhtml" | "mhtml" | "mht" | "webarchive" | "eml")
}

#[repr(C)]
pub struct RawPart {
    url: *const c_char,
    mime: *const c_char,
    bytes: *const u8,
    length: usize,
}

#[repr(C)]
#[derive(Clone, PartialEq)]
pub struct Now {
    pub zoom: f64,
    pub loading: bool,
    can_go_back: bool,
    found: i32,
    title: [c_char; 512],
    error: [c_char; 512],
    /// What the helper last told: the slide in view, the match in view and how many there are.
    pub told: [i32; 3],
}

#[cfg(target_os = "macos")]
pub const WORKS: bool = true;

#[cfg(target_os = "macos")]
unsafe extern "C" {
    #[allow(clippy::too_many_arguments)]
    fn web_print(
        file: *const c_char,
        parts: *const RawPart,
        count: usize,
        css: *const c_char,
        width: f64,
        height: f64,
        edges: *const f64,
        slides: bool,
        out: *const c_char,
    ) -> *mut c_char;
    fn web_new(
        holder: *mut c_void,
        file: *const c_char,
        parts: *const RawPart,
        count: usize,
        wake: extern "C" fn(*mut c_void),
        context: *mut c_void,
    ) -> *mut c_void;
    fn web_help(web: *mut c_void, script: *const c_char, zooms: bool);
    fn web_run(web: *mut c_void, script: *const c_char);
    fn web_load(web: *mut c_void, scripts: bool, remote: bool);
    fn web_command(web: *mut c_void, key: c_char);
    fn web_back(web: *mut c_void);
    fn web_find(web: *mut c_void, text: *const c_char, backwards: bool);
    fn web_shown(web: *mut c_void, on: bool);
    fn web_state(web: *mut c_void, out: *mut Now);
    fn web_clear(web: *mut c_void);
    fn web_close(web: *mut c_void);
}

#[cfg(target_os = "linux")]
#[path = "web/linux.rs"]
pub mod native;
#[cfg(windows)]
#[path = "web/windows.rs"]
pub mod native;
#[cfg(not(target_os = "macos"))]
pub use native::*;

unsafe extern "C" {
    fn free(what: *mut c_void);
}

/// The web view of web.m. Lives on the window's thread, as `NativeView` can't leave it.
pub struct Web {
    raw: *mut c_void,
    waker: *mut Waker,
}

impl Web {
    /// `None` without a window system, as in tests.
    pub fn new(slot: &NativeView, file: Option<&Path>, parts: &[Part], waker: Waker) -> Option<Web> {
        extern "C" fn wake(context: *mut c_void) {
            // SAFETY: `context` is the waker below, which outlives the web view.
            unsafe { (*context.cast::<Waker>())() }
        }
        let holder = holder(slot)?;
        let file = file.map(c_path).transpose().ok()?;
        let names: Vec<(CString, CString)> =
            parts.iter().map(|p| Some((CString::new(&*p.url).ok()?, CString::new(&*p.mime).ok()?))).collect::<Option<_>>()?;
        let raw: Vec<RawPart> = parts
            .iter()
            .zip(&names)
            .map(|(p, (url, mime))| RawPart { url: url.as_ptr(), mime: mime.as_ptr(), bytes: p.bytes.as_ptr(), length: p.bytes.len() })
            .collect();
        let waker = Box::into_raw(Box::new(waker));
        // SAFETY: the holder is a live view, and web.m copies the names and the parts before it returns.
        let web = unsafe { web_new(holder, file.as_ref().map_or(std::ptr::null(), |f| f.as_ptr()), raw.as_ptr(), raw.len(), wake, waker.cast()) };
        Some(Web { raw: web, waker })
    }

    /// Loads the page with a script of our own beside it, which runs though the page's own stay off. With `zooms` it does
    /// the zooming too.
    pub fn load_with(&self, helper: &CStr, zooms: bool) {
        // SAFETY: the web view is alive until `drop`, here and in every call below.
        unsafe {
            web_help(self.raw, helper.as_ptr(), zooms);
            web_load(self.raw, false, false);
        }
    }

    /// Loads the page as it is.
    pub fn load(&self) {
        unsafe { web_load(self.raw, false, false) };
    }

    /// Shows what is behind the page where it paints nothing.
    pub fn clear(&self) {
        unsafe { web_clear(self.raw) };
    }

    /// Runs `script` where the helper runs.
    pub fn run(&self, script: &str) {
        if let Ok(script) = CString::new(script) {
            unsafe { web_run(self.raw, script.as_ptr()) };
        }
    }

    /// `+`, `-` and `0` zoom, `r` reloads.
    pub fn command(&self, key: char) {
        unsafe { web_command(self.raw, key as c_char) };
    }

    pub fn show(&self, on: bool) {
        unsafe { web_shown(self.raw, on) };
    }

    pub fn now(&self) -> Now {
        let mut now = NOTHING;
        unsafe { web_state(self.raw, &mut now) };
        now
    }
}

/// Writes a page as a PDF. Only for a process that has its main thread for this. See `web.m`.
pub fn print(file: Option<&Path>, parts: &[Part], css: &str, paper: [f64; 2], edges: [f64; 4], slides: bool, out: &Path) -> Result<(), String> {
    let c = |b: &[u8]| CString::new(b).map_err(|e| e.to_string());
    let file = file.map(c_path).transpose()?;
    let names = parts.iter().map(|p| Ok((c(p.url.as_bytes())?, c(p.mime.as_bytes())?))).collect::<Result<Vec<_>, String>>()?;
    let raw: Vec<RawPart> = names
        .iter()
        .zip(parts)
        .map(|((url, mime), p)| RawPart { url: url.as_ptr(), mime: mime.as_ptr(), bytes: p.bytes.as_ptr(), length: p.bytes.len() })
        .collect();
    let (css, out) = (c(css.as_bytes())?, c_path(out)?);
    // SAFETY: everything outlives the call, and its answer is null or a text that is ours to free.
    unsafe {
        let said = web_print(
            file.as_ref().map_or(std::ptr::null(), |f| f.as_ptr()),
            raw.as_ptr(),
            raw.len(),
            css.as_ptr(),
            paper[0],
            paper[1],
            edges.as_ptr(),
            slides,
            out.as_ptr(),
        );
        if said.is_null() {
            return Ok(());
        }
        let why = CStr::from_ptr(said).to_string_lossy().into_owned();
        free(said.cast());
        Err(why)
    }
}

impl Drop for Web {
    fn drop(&mut self) {
        // SAFETY: web.m doesn't use the waker after `web_close`.
        unsafe {
            web_close(self.raw);
            drop(Box::from_raw(self.waker));
        }
    }
}

pub const NOTHING: Now = Now { zoom: 1.0, loading: true, can_go_back: false, found: 0, title: [0; 512], error: [0; 512], told: [0; 3] };

impl Now {
    pub fn error(&self) -> String {
        string(&self.error)
    }
}

fn string(from: &[c_char; 512]) -> String {
    // SAFETY: web.m ends both strings with a zero.
    unsafe { CStr::from_ptr(from.as_ptr()) }.to_string_lossy().trim().to_owned()
}

pub fn prepare(source: Source) -> Result<Make, String> {
    let ext = extension(&source.name);
    let read = || -> Result<Read, String> {
        let bytes = source.doc.text()?;
        if bytes.len() > LARGEST {
            return Err("This page is larger than 64 MB, which is over the limit. Use the Code, Plain text or Hex viewer.".into());
        }
        // The file under its own name, so that the pictures and styles next to it load.
        let in_place = source.path.extension().is_some_and(|e| e.eq_ignore_ascii_case(&ext));
        let (parts, mail) = match &*ext {
            "eml" => archive::mail(&bytes).map(|(p, m)| (p, Some(m)))?,
            "mhtml" | "mht" => (archive::mhtml(&bytes)?, None),
            "webarchive" => (archive::webarchive(&bytes)?, None),
            _ if in_place => (Vec::new(), None),
            _ => (archive::single(&bytes), None),
        };
        let page = parts.first().map_or(&*bytes, |p| &p.bytes);
        let (scripts, remote) = archive::wants(page);
        Ok(Read { film: false, parts, mail, wants: (scripts, remote) })
    };
    let read = read();
    Ok(shown(source.path, read))
}

#[cfg(not(target_os = "linux"))]
/// A video that WebKit plays by itself, with its own buttons.
pub fn film(path: PathBuf) -> Make {
    shown(path, Ok(Read { film: true, parts: Vec::new(), mail: None, wants: (false, false) }))
}

fn shown(path: PathBuf, read: Result<Read, String>) -> Make {
    Box::new(move |waker| {
        let read = match read {
            Ok(r) => r,
            Err(why) => return Box::new(Broken { why }),
        };
        let slot = NativeView::new();
        let in_place = read.parts.is_empty();
        let web = Web::new(&slot, in_place.then_some(&*path), &read.parts, waker);
        let page = Page {
            web,
            slot,
            in_place,
            film: read.film,
            mail: read.mail,
            wants: read.wants,
            scripts: false,
            remote: false,
            quiet: false,
            needle: String::new(),
            searched: true,
            now: NOTHING,
            width: Cell::new(800.0),
        };
        page.load();
        Box::new(page)
    })
}

struct Read {
    film: bool,
    parts: Vec<Part>,
    mail: Option<Mail>,
    /// Whether the page has scripts, and content from other sites.
    wants: (bool, bool),
}

/// Says why a file can't be shown. In the panel rather than as an error, so that another viewer can still be picked.
pub struct Broken {
    pub why: String,
}

impl Body for Broken {
    fn view(&self, _: &State, _: &Pane, k: &Kit) -> El {
        let mut why = self.why.clone();
        if let Some(first) = why.get(..1).map(str::to_uppercase) {
            why.replace_range(..1, &first);
        }
        if !why.ends_with('.') {
            why.push('.');
        }
        col()
            .key("broken")
            .w_full()
            .grow(1.0)
            .center()
            .px(24.0)
            .child(text(why).font(k.ty.body).color(k.c.text_muted).wrap().max_w(440.0).align(Align::Center).role("status"))
    }
}

struct Page {
    /// Before `slot`, so that the web view goes before the view it is in.
    web: Option<Web>,
    slot: NativeView,
    /// Shows a file on disk, rather than parts of one.
    in_place: bool,
    /// It is a video, so there is nothing to search, zoom or allow.
    film: bool,
    mail: Option<Mail>,
    wants: (bool, bool),
    scripts: bool,
    remote: bool,
    /// The strip about scripts and other sites was closed.
    quiet: bool,
    needle: String,
    /// The page has been searched for `needle` since it loaded.
    searched: bool,
    now: Now,
    /// The panel's. `tools` runs before `view`, which isn't told.
    width: Cell<f32>,
}

impl Page {
    fn load(&self) {
        if let Some(w) = &self.web {
            unsafe { web_load(w.raw, self.scripts, self.remote) };
        }
    }

    fn command(&self, key: char) {
        if let Some(w) = &self.web {
            w.command(key);
        }
    }

    fn back(&self) {
        if let Some(w) = &self.web {
            unsafe { web_back(w.raw) };
        }
    }

    fn find(&mut self, backwards: bool) {
        self.searched = true;
        if let (Some(w), Ok(text)) = (&self.web, CString::new(&*self.needle)) {
            unsafe { web_find(w.raw, text.as_ptr(), backwards) };
        }
    }

    fn allow(&mut self, scripts: bool, remote: bool) {
        (self.scripts, self.remote) = (scripts, remote);
        self.load();
    }

    /// Says what was left out of the page, and offers it.
    fn strip(&self, id: PaneId, k: &Kit) -> Option<El> {
        let (scripts, remote) = (self.wants.0 && !self.scripts, self.wants.1 && !self.remote);
        let what = match (scripts, remote) {
            _ if self.quiet => return None,
            (false, false) => return None,
            (true, true) if self.width.get() < 520.0 => "Parts are off.",
            (true, true) => "Scripts and content from other sites are off.",
            (true, false) => "Scripts are off.",
            (false, true) => "Content from other sites is off.",
        };
        let mut out = row()
            .key("strip")
            .w_full()
            .pl(12.0)
            .pr(6.0)
            .py(4.0)
            .gap(6.0)
            .center_y()
            .fill(k.c.page)
            .child(text(what).font(k.ty.text_small).color(k.c.text_base).grow(1.0).min_w(0.0).truncate().role("status"));
        if scripts {
            out = out.child(
                Button::new("Run scripts").variant(ButtonVariant::Ghost).on_press(with(id, |p| p.allow(true, p.remote))).build(k).key("run-scripts"),
            );
        }
        if remote {
            out = out.child(
                Button::new("Load content")
                    .variant(ButtonVariant::Ghost)
                    .on_press(with(id, |p| p.allow(p.scripts, true)))
                    .build(k)
                    .key("load-content"),
            );
        }
        Some(
            out.child(
                IconButton::new(k.glyph.close)
                    .variant(IconButtonVariant::Ghost)
                    .help("Hide this")
                    .on_press(with(id, |p| p.quiet = true))
                    .build(k)
                    .key("hide-strip"),
            ),
        )
    }
}

/// Runs `f` on the page of a panel.
fn with(id: PaneId, f: impl Fn(&mut Page) + 'static) -> impl Fn(&mut State) + 'static {
    move |s| {
        if let Some(p) = s.body_mut::<Page>(id) {
            f(p);
        }
    }
}

impl Body for Page {
    fn view(&self, _: &State, pane: &Pane, k: &Kit) -> El {
        let id = pane.id;
        let mut out = col().key("web").w_full().grow(1.0).min_h(0.0);
        if let Some(m) = &self.mail {
            out = out.child(letterhead(m, k));
        }
        out = out.children(self.strip(id, k));
        let error = self.now.error();
        if !error.is_empty() {
            return out.child(message(&error, k));
        }
        // Under Rune's own drawing, so menus, tooltips, drop marks and drag previews show over it. In front, Rune would have
        // to hide the page whenever a menu is open.
        out.child(
            el().key("page")
                .label("Web page")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .fill(rune::Color::WHITE)
                .native_view_under(&self.slot)
                // A click in the page doesn't reach the panel.
                .on_focus_change(move |s: &mut State, on, tx: &mut Tx| {
                    if on {
                        let w = s.window_of(tx.window_key());
                        s.use_pane(w, id);
                    }
                }),
        )
    }

    fn summary(&self) -> String {
        if !self.needle.is_empty() && self.now.found == 2 {
            return "Not found".into();
        }
        if let Some(m) = &self.mail {
            return if m.attachments.is_empty() { String::new() } else { crate::view::count(m.attachments.len(), "attachment") };
        }
        string(&self.now.title)
    }

    fn tools(&self, pane: &Pane, width: f32, k: &Kit) -> Vec<El> {
        let id = pane.id;
        self.width.set(width);
        if self.film {
            return crate::media::others(pane, k);
        }
        let mut out = Vec::new();
        let button = |i: &'static Icon, help: &str| IconButton::new(i).variant(IconButtonVariant::Ghost).help(help);
        if self.now.can_go_back {
            out.push(button(&BACK, "Previous page").on_press(with(id, |p| p.back())).build(k).key("web-back"));
        }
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
        if width > 560.0 {
            let help = if self.scripts { "Scripts are on. Turn them off" } else { "Scripts are off. Turn them on" };
            out.push(button(&SCRIPTS, help).pressed(self.scripts).on_press(with(id, |p| p.allow(!p.scripts, p.remote))).build(k).key("scripts"));
            let help = if self.remote { "Content from other sites is on. Turn it off" } else { "Content from other sites is off. Turn it on" };
            out.push(button(&GLOBE, help).pressed(self.remote).on_press(with(id, |p| p.allow(p.scripts, !p.remote))).build(k).key("remote"));
        }
        if self.in_place && width > 480.0 {
            out.push(button(&RELOAD, "Reload").shortcut("mod+r").on_press(with(id, |p| p.command('r'))).build(k).key("reload"));
        }
        out
    }

    fn search_hint(&self) -> Option<&'static str> {
        (!self.film).then_some(if self.mail.is_some() { "Find in mail" } else { "Find in page" })
    }

    fn reload(&mut self) -> bool {
        if self.in_place {
            self.command('r');
        }
        self.in_place
    }

    fn resume(&mut self, old: &mut dyn Any) {
        let Some(old) = old.downcast_mut::<Page>() else { return };
        self.quiet = old.quiet;
        if old.scripts || old.remote {
            self.allow(old.scripts, old.remote);
        }
    }

    fn search(&mut self, needle: &str) {
        self.needle = needle.to_owned();
        self.find(false);
    }

    fn on_key(&mut self, ev: &KeyEvent, _: &mut Tx) -> bool {
        match ev.key {
            Key::Command('=' | '+') => self.command('+'),
            Key::Command('-') => self.command('-'),
            Key::Command('0') => self.command('0'),
            Key::Command('r') => self.command('r'),
            Key::Command('g') | Key::Enter if !self.needle.is_empty() => self.find(ev.mods.shift),
            _ => return false,
        }
        true
    }

    fn poll(&mut self) -> bool {
        let Some(now) = self.web.as_ref().map(Web::now) else { return false };
        if now.loading {
            self.searched = self.needle.is_empty();
        } else if !self.searched {
            self.find(false);
        }
        let changed = now != self.now;
        self.now = now;
        changed
    }

    fn shown(&mut self, on: bool) {
        if let Some(w) = &self.web {
            w.show(on);
        }
    }
}

/// Who wrote the mail, to whom and about what.
fn letterhead(m: &Mail, k: &Kit) -> El {
    let subject = if m.subject.is_empty() { "No subject" } else { &m.subject };
    let mut out = col().key("letterhead").w_full().px(12.0).pt(4.0).pb(12.0).gap(3.0).fill(k.c.page).child(
        text(subject)
            .font(k.ty.body_medium)
            .color(k.c.text_base)
            .w_full()
            .wrap()
            .max_lines(3)
            .selectable(true)
            .selection_color(crate::view::selection())
            .mb(4.0),
    );
    let mut lines = m.fields.clone();
    if !m.attachments.is_empty() {
        let names: Vec<String> = m.attachments.iter().take(40).map(|(name, size)| format!("{name} ({})", crate::view::bytes(*size))).collect();
        lines.push(("Attached", names.join(", ")));
    }
    for (name, value) in lines {
        out = out.child(
            row().key(name).w_full().gap(8.0).child(text(name).font(k.ty.text_small).color(k.c.text_muted).w(64.0)).child(
                text(value)
                    .font(k.ty.text_small)
                    .color(k.c.text_base)
                    .grow(1.0)
                    .min_w(0.0)
                    .wrap_anywhere()
                    .max_lines(3)
                    .selectable(true)
                    .selection_color(crate::view::selection()),
            ),
        );
    }
    out
}

static BACK: Icon = Icon {
    name: "ab-web-back",
    view: 16.0,
    body: r#"<path d="M10 3.5L5.5 8l4.5 4.5" stroke="currentColor" stroke-width="1.3" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
static RELOAD: Icon = Icon {
    name: "ab-web-reload",
    view: 16.0,
    body: r#"<path d="M12.8 6.500A5 5 0 1 0 13 9M13 3.300v3.400H9.6" stroke="currentColor" stroke-width="1.2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
pub static ZOOM_IN: Icon = Icon {
    name: "ab-zoom-in",
    view: 16.0,
    body: r#"<circle cx="7" cy="7" r="4.2" stroke="currentColor" stroke-width="1.2" fill="none"/><path d="M10.2 10.200L13.5 13.500M7 5.300v3.400M5.3 7h3.4" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/>"#,
};
pub static ZOOM_OUT: Icon = Icon {
    name: "ab-zoom-out",
    view: 16.0,
    body: r#"<circle cx="7" cy="7" r="4.2" stroke="currentColor" stroke-width="1.2" fill="none"/><path d="M10.2 10.200L13.5 13.500M5.3 7h3.4" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/>"#,
};
static SCRIPTS: Icon = Icon {
    name: "ab-scripts",
    view: 16.0,
    body: r#"<path d="M5 4.500L1.8 8 5 11.500M11 4.500L14.2 8 11 11.500M9.2 3.500L6.8 12.5" stroke="currentColor" stroke-width="1.2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
static GLOBE: Icon = Icon {
    name: "ab-globe",
    view: 16.0,
    body: r#"<circle cx="8" cy="8" r="5.5" stroke="currentColor" stroke-width="1.1" fill="none"/><path d="M2.5 8h11M8 2.500c3.2 3.3 3.2 7.7 0 11M8 2.500c-3.2 3.3-3.2 7.7 0 11" stroke="currentColor" stroke-width="1.1" fill="none"/>"#,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{State, poll, view};
    use rune::{Env, Runtime};

    fn shown(name: &str) -> (Runtime<State>, PaneId) {
        let mut s = State::new();
        let w = s.windows[0].id;
        s.load(w, &Path::new(env!("CARGO_MANIFEST_DIR")).join("samples").join(name));
        let id = s.focused(w);
        let mut rt = Runtime::new(s, view::view, (1000.0, 700.0), Env::new(true, 1.0));
        rt.poll = Some(poll);
        for i in 0..200 {
            rt.frame(f64::from(i) * 0.05);
            if rt.state.pane(id).is_some_and(|p| p.open.is_some()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        rt.frame(20.0);
        (rt, id)
    }

    #[test]
    #[cfg_attr(not(target_os = "macos"), ignore = "later: web pages")]
    fn a_menu_opens_over_the_page_without_hiding_it() {
        let (mut rt, id) = shown("page.html");
        assert_eq!(rt.native_views().len(), 1);
        assert!(!rt.native_views()[0].inert);
        rt.state.picking(id, Some(true));
        rt.invalidate();
        rt.frame(21.0);
        rt.frame(22.0);
        assert_eq!(rt.native_views().len(), 1);
        assert!(rt.native_views()[0].inert, "a click outside the menu closes it, and is not for the page");
    }

    #[test]
    #[cfg_attr(not(target_os = "macos"), ignore = "later: web pages")]
    fn a_closed_panel_has_no_page() {
        let (mut rt, id) = shown("mail.eml");
        assert_eq!(rt.state.body::<Page>(id).unwrap().summary(), "1 attachment");
        rt.state.close_pane(id);
        rt.invalidate();
        rt.frame(21.0);
        assert!(rt.native_views().is_empty());
    }
}
