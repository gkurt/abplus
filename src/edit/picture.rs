//! Drawing on pictures, and cropping, rotating and resizing them. The page in `src/draw` shows the picture and keeps what was
//! done to it. To save, it sends every step and the pixels that were drawn, and `pixels.rs` does the same to the file.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Duration;

use rune::{El, Icon, Key, KeyEvent, NativeView, Tx, Waker, col, el, row, text};
use rune_kit::{Button, ButtonVariant, Checkbox, Dialog, IconButton, IconButtonVariant, Kit, NumberField, NumberFieldState};

use super::file::{Kept, Trouble, read_bytes};
use super::grid::{REDO, UNDO};
use super::pixels::{About, Step, edited};
use super::tools::{self, Bar, FIRST, Ink, Marks, Own, SIZE, SIZES, Shown, TOOLS};
use super::{Job, Saved, lines};
use crate::details::words;
use crate::pane::{Pane, PaneId, next_version};
use crate::system::NAME;
use crate::theme::{self, Theme};
use crate::view::{message, notice};
use crate::viewer::{Body, Make, Source};
use crate::web::Broken;
use crate::{State, keys};

const MOST: u64 = 512 << 20;
/// How long the page may take to hand over what was drawn.
const PATIENCE: Duration = Duration::from_mins(3);

/// The page, which `src/draw/build.mjs` makes.
const PAGE: [(&CStr, &CStr, &[u8]); 5] = [
    (c"/", c"text/html; charset=utf-8", include_bytes!("../draw/page/index.html")),
    (c"/page.js", c"text/javascript; charset=utf-8", include_bytes!("../draw/page/page.js")),
    (c"/page.css", c"text/css; charset=utf-8", include_bytes!("../draw/page/page.css")),
    (c"/ink.wasm", c"application/wasm", include_bytes!("../draw/page/ink.wasm")),
    (c"/hand.woff2", c"font/woff2", include_bytes!("../draw/page/hand.woff2")),
];

/// The shortcuts of the page: turning, duplicating, grouping, redoing and zooming. On macOS and Windows the app gets all others first, such as the one that saves.
const KEYS: &[u8] = b"l r d g y = shift+= - 0 9";

#[repr(C)]
pub struct RawPart {
    pub path: *const c_char,
    pub mime: *const c_char,
    pub bytes: *const u8,
    pub length: usize,
    /// The bytes are there for as long as the app runs.
    pub stays: bool,
}

#[cfg(target_os = "linux")]
#[path = "picture/linux.rs"]
pub mod native;
#[cfg(target_os = "macos")]
#[path = "picture/macos.rs"]
pub mod native;
#[cfg(windows)]
#[path = "picture/windows.rs"]
pub mod native;

pub use native::WORKS;
use native::{attach, behind, draw_close, draw_focus, draw_run, draw_shown, open};

/// Whether the start of a file is that of a picture that ImageIO reads. SVG files are text, and have an editor for that.
pub fn takes(path: &Path) -> bool {
    let mut start = [0; 16];
    let Ok(n) = File::open(path).and_then(|mut f| f.read(&mut start)) else { return false };
    let s = &start[..n];
    let head: [&[u8]; 9] = [b"\x89PNG", b"\xff\xd8\xff", b"GIF8", b"BM", b"II*\0", b"MM\0*", b"8BPS", b"icns", b"II+\0"];
    head.iter().any(|h| s.starts_with(h)) || (s.starts_with(b"RIFF") && s.get(8..12) == Some(b"WEBP")) || s.get(4..8) == Some(b"ftyp")
}

/// The largest picture that can be made by giving it another size.
const MOST_SIDE: u32 = 16384;
const MOST_PIXELS: u64 = 64_000_000;
/// The shapes of a crop, in the order of the page.
const SHAPES: [&str; 6] = ["Any", "Same", "1:1", "4:3", "3:2", "16:9"];

/// The tools that only pictures have: the name that drawz has for each, or one of the calls of the page.
const OWN: [(&str, &str, &str, bool); 14] = [
    ("brush", "Brush", "B", false),
    ("callout", "Callout", "shift+T", false),
    ("counter", "Counter", "C", false),
    ("stamp", "Stamp", "shift+C", false),
    ("mosaic", "Blur", "M", false),
    ("spotlight", "Spotlight", "shift+R", false),
    ("magnifier", "Magnifier", "shift+K", false),
    ("eraser", "Eraser", "E", false),
    ("crop", "Crop", "X", true),
    ("turn-left", "Rotate left", "mod+L", false),
    ("turn-right", "Rotate right", "mod+R", false),
    ("flip-x", "Flip horizontally", "shift+H", false),
    ("flip-y", "Flip vertically", "shift+V", false),
    ("resize", "Resize", "I", false),
];
/// How many of them stay in use until another is picked.
const KEPT: usize = 8;

/// What the page said about its tools.
#[derive(Clone, PartialEq)]
struct Look {
    tool: &'static str,
    ink: Ink,
    /// The ink is that of a highlighter.
    marker: bool,
    size: f64,
    number: f64,
    range: [f64; 2],
}

impl Default for Look {
    fn default() -> Look {
        Look { tool: "select", ink: FIRST[0], marker: false, size: SIZE, number: SIZE, range: SIZES }
    }
}

impl Look {
    /// Reads what follows `bar/`, such as `pen/c8102eff/40/4/1/32/0`.
    fn read(parts: &[&str]) -> Option<Look> {
        let [tool, colour, size, number, low, high, marker] = *parts else { return None };
        let known = TOOLS.iter().map(|t| t.id).chain(OWN[..KEPT].iter().map(|o| o.0));
        let number_of = |n: &str| n.parse::<u16>().ok().map(f64::from);
        let range = [number_of(low)?, number_of(high)?];
        Some(Look {
            tool: known.into_iter().find(|t| *t == tool)?,
            ink: Ink::read(&format!("#{colour}")).filter(|_| colour.len() == 8)?,
            marker: marker == "1",
            size: number_of(size)? / 10.0,
            number: number_of(number)?,
            range: (range[0] < range[1]).then_some(range)?,
        })
    }
}

/// The part that a crop keeps: the place of its shape in `SHAPES`, and its size.
type Crop = (usize, [u32; 2]);

/// What the page last said about itself.
#[derive(Clone, PartialEq, Default)]
pub struct Now {
    /// The state of the picture, 0 for the file as it was.
    mark: u64,
    undo: bool,
    redo: bool,
    /// In thousandths.
    zoom: u32,
    size: [u32; 2],
    look: Look,
    crop: Option<Crop>,
    /// How often the page was told to ask for another size.
    resize: u32,
    ready: bool,
    /// The highlighter wants to know where text is.
    words: bool,
    error: String,
}

type Answer = Result<(u64, Vec<Step>), String>;

/// The saves that wait for the page, with the steps that came so far.
type Saves = HashMap<u64, (Vec<Step>, Sender<Answer>)>;

/// What the page has sent, on the window's thread.
struct Inbox {
    now: RefCell<Now>,
    saves: RefCell<Saves>,
    waker: Waker,
}

impl Inbox {
    /// Takes in a message such as `save/7/crop/0/0/20/10`. The page is ours, but what it says is checked all the same.
    fn hear(&self, what: &str, body: &[u8]) -> Option<()> {
        let mut parts = what.split('/');
        match parts.next()? {
            "ready" => self.now.borrow_mut().ready = true,
            "error" => {
                self.now.borrow_mut().error = String::from_utf8_lossy(body).into_owned();
                // Nothing more comes from a page that has stopped.
                self.saves.borrow_mut().clear();
            }
            "state" => {
                let all = parts.map(|p| p.parse::<u64>().ok()).collect::<Option<Vec<_>>>()?;
                let [mark, undo, redo, zoom, w, h] = all[..] else { return None };
                let mut now = self.now.borrow_mut();
                (now.mark, now.undo, now.redo) = (mark, undo == 1, redo == 1);
                (now.zoom, now.size) = (zoom.try_into().ok()?, [w.try_into().ok()?, h.try_into().ok()?]);
            }
            "bar" => self.now.borrow_mut().look = Look::read(&parts.collect::<Vec<_>>())?,
            "crop" => {
                self.now.borrow_mut().crop = match parts.collect::<Vec<_>>()[..] {
                    ["off"] => None,
                    [shape, w, h] => Some((shape.parse().ok().filter(|s| *s < SHAPES.len())?, [w.parse().ok()?, h.parse().ok()?])),
                    _ => return None,
                }
            }
            "resize" => self.now.borrow_mut().resize += 1,
            "words" => self.now.borrow_mut().words = true,
            "save" => {
                let id: u64 = parts.next()?.parse().ok()?;
                let what = parts.next()?;
                let mut saves = self.saves.borrow_mut();
                if matches!(what, "done" | "failed") {
                    let (steps, send) = saves.remove(&id)?;
                    let answer = match what {
                        "done" => Ok((parts.next()?.parse().ok()?, steps)),
                        _ => Err(String::from_utf8_lossy(body).into_owned()),
                    };
                    return send.send(answer).ok();
                }
                let step = step(what, &parts.collect::<Vec<_>>(), body)?;
                saves.get_mut(&id)?.0.push(step);
                return Some(());
            }
            _ => return None,
        }
        (self.waker)();
        Some(())
    }
}

fn step(what: &str, rest: &[&str], body: &[u8]) -> Option<Step> {
    let numbers = || rest.iter().map(|n| n.parse::<u32>().ok()).collect::<Option<Vec<_>>>();
    let place = || <[u32; 4]>::try_from(numbers()?).ok();
    Some(match what {
        "crop" => Step::Crop(place()?),
        "ink" => Step::Ink(place()?, body.to_vec()),
        "size" => Step::Size(numbers()?.try_into().ok()?),
        "turn" => Step::Turn(match rest {
            ["90"] => 1,
            ["180"] => 2,
            ["270"] => 3,
            _ => return None,
        }),
        "flip" if matches!(rest, ["x" | "y"]) => Step::Flip { across: rest == ["x"] },
        _ => return None,
    })
}

/// The page in a web view. Lives on the window's thread, as `NativeView` can't leave it.
struct Page {
    raw: *mut c_void,
    inbox: *mut Inbox,
}

impl Page {
    /// `None` without a window system, as in tests.
    fn new(slot: &NativeView, file: &[u8], about: &About, waker: Waker) -> Option<Page> {
        extern "C" fn told(context: *mut c_void, what: *const c_char, body: *const u8, length: usize) -> bool {
            // SAFETY: `context` is the inbox below, which outlives the web view, and the rest lasts for this call.
            unsafe {
                let body = if length == 0 { &[] } else { std::slice::from_raw_parts(body, length) };
                CStr::from_ptr(what).to_str().ok().and_then(|what| (*context.cast::<Inbox>()).hear(what, body)).is_some()
            }
        }
        let (w, h) = about.size();
        let setup = format!(r#"{{"w":{w},"h":{h},"clear":{}}}"#, about.clear);
        let part = |path: &CStr, mime: &CStr, bytes: &[u8], stays| RawPart {
            path: path.as_ptr(),
            mime: mime.as_ptr(),
            bytes: bytes.as_ptr(),
            length: bytes.len(),
            stays,
        };
        let mut parts = vec![
            part(c"/app/setup", c"application/json", setup.as_bytes(), false),
            part(c"/app/picture", about.mime(), file, false),
            part(c"/keys", c"text/plain", KEYS, true),
        ];
        parts.extend(PAGE.iter().map(|(path, mime, bytes)| part(path, mime, bytes, true)));
        let inbox = Box::into_raw(Box::new(Inbox { now: RefCell::default(), saves: RefCell::default(), waker }));
        // SAFETY: what doesn't stay is copied before this returns.
        let raw = unsafe { open(slot, parts.as_ptr(), parts.len(), told, inbox.cast()) };
        if raw.is_none() {
            // SAFETY: nothing else has it.
            drop(unsafe { Box::from_raw(inbox) });
        }
        Some(Page { raw: raw?, inbox })
    }

    fn inbox(&self) -> &Inbox {
        // SAFETY: it goes in `drop`, and all its changes are behind a `RefCell`.
        unsafe { &*self.inbox }
    }

    fn run(&self, script: &str) {
        if let Ok(script) = CString::new(script) {
            // SAFETY: the web view is alive until `drop`, as in every call below.
            unsafe { draw_run(self.raw, script.as_ptr()) };
        }
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        // SAFETY: picture.m doesn't use the inbox after `draw_close`.
        unsafe {
            draw_close(self.raw);
            drop(Box::from_raw(self.inbox));
        }
    }
}

struct Picture {
    /// Before `slot`, so that the web view goes before the view it is in.
    page: Option<Page>,
    slot: NativeView,
    kept: Kept,
    /// The file as it was when it was opened. Every save starts from it, so a JPEG doesn't lose more each time.
    file: std::sync::Arc<[u8]>,
    /// The size of the file's picture.
    first: [u32; 2],
    now: Now,
    on_disk: u64,
    loss: Option<&'static str>,
    /// The theme that the page has.
    dressed: Cell<Option<Theme>>,
    bar: Bar,
    resizing: Option<Resizing>,
    /// The text that is looked for, as the page takes it.
    words: Option<Receiver<String>>,
    waker: Waker,
}

/// The window that asks for another size.
struct Resizing {
    sides: [NumberFieldState; 2],
    /// Width for each height, while the shape stays.
    shape: Option<f64>,
}

impl Resizing {
    fn new([w, h]: [u32; 2]) -> Resizing {
        Resizing { sides: [w, h].map(|n| NumberFieldState::new(Some(n.into()))), shape: Some(f64::from(w) / f64::from(h.max(1))) }
    }

    /// Follows one side with the other.
    fn follow(&mut self, from: usize) {
        if let (Some(shape), Some(n)) = (self.shape, self.sides[from].value()) {
            let other = if from == 0 { n / shape } else { n * shape };
            self.sides[1 - from].set_value(Some(other.round().max(1.0)));
        }
    }

    fn size(&self) -> Option<[u32; 2]> {
        let side = |i: usize| self.sides[i].value().filter(|n| n.fract() == 0.0 && *n >= 1.0 && *n < 1e9).map(|n| n as u32);
        Some([side(0)?, side(1)?])
    }
}

fn fits([w, h]: [u32; 2]) -> bool {
    w <= MOST_SIDE && h <= MOST_SIDE && u64::from(w) * u64::from(h) <= MOST_PIXELS
}

pub fn prepare(source: Source) -> Result<Make, String> {
    let (kept, file) = read_bytes(&source.path, MOST)?;
    let about = About::read(&file);
    let why = about.map_or(Some(format!("{NAME} can't read this picture.")), |a| a.refusal());
    Ok(Box::new(move |waker| {
        let (Some(about), None) = (about, &why) else { return Box::new(Broken { why: why.unwrap_or_default() }) };
        let slot = NativeView::new();
        let page = Page::new(&slot, &file, &about, waker.clone());
        let (w, h) = about.size();
        Box::new(Picture {
            page,
            slot,
            kept,
            file: file.into(),
            first: [w, h],
            now: Now { size: [w, h], ..Now::default() },
            on_disk: 0,
            loss: about.loss(),
            dressed: Cell::new(None),
            bar: Bar::default(),
            resizing: None,
            words: None,
            waker,
        })
    }))
}

/// Finds the text in a picture of this size, which takes a second. What comes is the paragraphs, line by line, in pixels.
fn find_words(file: std::sync::Arc<[u8]>, [w, h]: [u32; 2], waker: Waker) -> Receiver<String> {
    let (send, receive) = channel();
    thread::spawn(move || {
        let [w, h] = [f64::from(w), f64::from(h)];
        let found = words::on_picture(&file).unwrap_or_default().into_iter().map(|l| l.at.map(f64::from));
        let all = lines::blocks(found.map(|[x, y, wide, high]| [x * w, y * h, wide * w, high * h]).collect());
        // Nobody waits for it when the editor was closed.
        let _ = send.send(format!("{all:.1?}"));
        waker();
    });
    receive
}

impl Picture {
    fn run(&self, script: &str) {
        if let Some(p) = self.page.as_ref().filter(|_| self.now.ready) {
            p.run(script);
        }
    }

    /// The keys go to the page again after a button was pressed.
    fn focus(&self) {
        if let Some(p) = self.page.as_ref().filter(|_| self.now.ready) {
            // SAFETY: the web view is alive.
            unsafe { draw_focus(p.raw) };
        }
    }

    fn end_crop(&mut self, keep: bool) {
        self.run(&format!("ab.endCrop({keep})"));
        self.focus();
    }

    /// What takes the place of the tools during a crop.
    fn crop_bar(&self, (shape, [w, h]): Crop, id: PaneId, k: &Kit) -> El {
        let on = |f: fn(&mut Picture)| move |s: &mut State| _ = s.body_mut::<Picture>(id).map(f);
        let mut out = tools::strip("crop-tools", k).label("Crop");
        for (i, name) in SHAPES.into_iter().enumerate() {
            let b = Button::new(name).variant(ButtonVariant::Ghost).pressed(i == shape);
            let pick = move |s: &mut State| _ = s.body::<Picture>(id).map(|p| p.run(&format!("ab.shape({i})")));
            out = out.child(b.on_press(pick).build(k).key(format!("shape-{i}")).shrink_by(0.0));
        }
        let size = text(format!("{w} × {h}")).key("crop-size").font(k.ty.text_small).color(k.c.text_muted).px(12.0).shrink_by(0.0);
        let button = |name: &str, variant| Button::new(name).variant(variant);
        let cancel = button("Cancel", ButtonVariant::Ghost).shortcut("escape").on_press(on(|p| p.end_crop(false)));
        let done = button("Crop", ButtonVariant::Submit).shortcut("enter").on_press(on(|p| p.end_crop(true)));
        let ends = [cancel.build(k).key("crop-cancel"), done.build(k).key("crop-done")].map(|b| b.shrink_by(0.0));
        tools::framed(out.child(size).children(ends), k)
    }

    fn resize(&mut self) {
        let Some(size) = self.resizing.as_ref().and_then(Resizing::size).filter(|s| fits(*s)) else { return };
        self.resizing = None;
        if size != self.now.size {
            self.run(&format!("ab.resize({}, {})", size[0], size[1]));
        }
        self.focus();
    }

    fn resize_dialog(&self, id: PaneId, k: &Kit, layer: &mut Vec<El>) {
        let Some(r) = &self.resizing else { return };
        let on = move |f: fn(&mut Picture)| move |s: &mut State| _ = s.body_mut::<Picture>(id).map(f);
        let size = r.size();
        let field = |i: usize, name: &str| {
            let input = NumberField::new(&r.sides[i])
                .label(name)
                .integer()
                .min(1.0)
                .suffix("px")
                .width(None)
                .select_all_on_focus(true)
                .on_edit_opt(move |s: &mut State| s.body_mut::<Picture>(id)?.resizing.as_mut().map(|r| &mut r.sides[i]))
                .on_change(move |s: &mut State, _| {
                    if let Some(r) = s.body_mut::<Picture>(id).and_then(|p| p.resizing.as_mut()) {
                        r.follow(i);
                    }
                });
            let input = if i == 0 { input.autofocus() } else { input };
            let name = text(name.to_owned()).font(k.ty.text_small_medium).color(k.c.text_base).a11y_hidden();
            col().key(format!("side-{i}")).grow(1.0).min_w(0.0).gap(5.0).child(name).child(input.build(k).w_full())
        };
        let part = |percent: u32| {
            let to = move |s: &mut State| {
                if let Some(p) = s.body_mut::<Picture>(id) {
                    let now = p.now.size;
                    let shape = p.resizing.as_ref().and_then(|r| r.shape);
                    p.resizing = Some(Resizing { shape, ..Resizing::new(now.map(|n| (n * percent).div_ceil(100).max(1))) });
                }
            };
            Button::new(format!("{percent}%")).variant(ButtonVariant::Neutral).on_press(to).build(k).key(format!("part-{percent}")).grow(1.0)
        };
        let keep = Checkbox::new(r.shape.is_some()).label("Keep the shape").on_toggle(on(|p| {
            let [w, h] = p.now.size.map(f64::from);
            if let Some(r) = &mut p.resizing {
                r.shape = if r.shape.is_some() { None } else { Some(w / h.max(1.0)) };
                r.follow(0);
            }
        }));
        let large = size.is_some_and(|s| !fits(s));
        let why = format!("The largest size is {} megapixels, with sides of up to {MOST_SIDE} pixels.", MOST_PIXELS / 1_000_000);
        let why = large.then(|| text(why).font(k.ty.text_small).color(k.c.text_base).wrap().w_full().role("alert"));
        let button = |name: &str, variant| Button::new(name).variant(variant);
        let foot = row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(el().grow(1.0))
            .child(button("Cancel", ButtonVariant::Neutral).on_press(on(|p| p.resizing = None)).build(k).key("cancel"))
            .child(button("Resize", ButtonVariant::Submit).disabled(size.is_none() || large).on_press(on(Picture::resize)).build(k).key("resize"));
        let body = col()
            .w_full()
            .gap(12.0)
            .child(row().w_full().gap(12.0).child(field(0, "Width")).child(field(1, "Height")))
            .child(row().w_full().gap(8.0).children([25, 50, 75, 200].map(part)))
            .child(keep.build(k).key("keep-shape"))
            .children(why)
            .on_key_preview(move |s: &mut State, ev: &KeyEvent, _| {
                let go = ev.key == Key::Enter;
                if go && let Some(p) = s.body_mut::<Picture>(id) {
                    p.resize();
                }
                go
            });
        Dialog::new("resize-picture", "Resize")
            .open(true)
            .width(360.0)
            .fit()
            .body_padded(true)
            .on_close(on(|p| p.resizing = None))
            .child(body)
            .footer(foot)
            .build(k, layer);
    }

    /// Gives the page the colours of the app.
    fn dress(&self, k: &Kit) {
        let now = Some(theme::hues(k).theme);
        if !self.now.ready || self.dressed.replace(now) == now {
            return;
        }
        let mut colours = vec![
            ("stage", k.c.bg_base),
            ("background", k.c.page),
            ("foreground", k.c.text_base),
            ("muted", k.c.surface_base),
            ("muted-foreground", k.c.text_muted),
            ("accent", k.c.hover),
            ("primary", k.c.text_accent),
            ("border", k.c.border_base),
            ("popover", k.c.surface_raised),
        ];
        if theme::hues(k).is_own() {
            colours.extend([("primary-foreground", k.c.bg_base), ("destructive", k.c.danger.fg)]);
        }
        let all: Vec<String> = colours.iter().map(|(name, c)| format!("'{name}':'{}'", c.hex())).collect();
        self.run(&format!("ab.look({{{}}}, {})", all.join(","), k.dark));
    }
}

impl Marks for Picture {
    fn bar(&mut self) -> &mut Bar {
        &mut self.bar
    }

    fn current(&self) -> Shown {
        let look = &self.now.look;
        let tool = TOOLS.iter().find(|t| t.id == look.tool).map(|t| t.tool);
        Shown { tool, ink: look.ink, marker: look.marker, size: look.size, range: look.range, number: look.number }
    }

    fn own(&self) -> Vec<Own> {
        OWN.iter().map(|&(id, name, key, apart)| Own { id, name, key, on: self.now.look.tool == id, apart }).collect()
    }

    fn take(&mut self, tool: tools::Tool) {
        if let Some(t) = TOOLS.iter().find(|t| t.tool == tool) {
            self.run(&format!("ab.tool('{}')", t.id));
            self.focus();
        }
    }

    fn ink(&mut self, ink: Ink) {
        self.run(&format!("ab.color('{}')", ink.code()));
    }

    fn size(&mut self, size: f64) {
        self.run(&format!("ab.size({size})"));
    }

    fn press(&mut self, id: &str) {
        let Some(at) = OWN.iter().position(|o| o.0 == id) else { return };
        if id == "resize" {
            self.resizing = Some(Resizing::new(self.now.size));
            return;
        }
        let call = if at < KEPT { "tool" } else { "act" };
        self.run(&format!("ab.{call}('{id}')"));
        self.focus();
    }
}

/// Runs a call of the page of a panel.
fn call(id: PaneId, script: &'static str) -> impl Fn(&mut State) + 'static {
    move |s| {
        if let Some(p) = s.body::<Picture>(id) {
            p.run(script);
        }
    }
}

impl Body for Picture {
    fn view(&self, _: &State, pane: &Pane, k: &Kit) -> El {
        if !self.now.error.is_empty() {
            return message(&format!("{}.", self.now.error.trim_end_matches('.')), k);
        }
        self.dress(k);
        let id = pane.id;
        let page = el().key("page").label("Picture editor").w_full().grow(1.0).min_h(0.0).fill(k.c.bg_base);
        let page = match &self.page {
            // SAFETY: the web view is alive.
            Some(p) => unsafe { behind(page, p.raw) },
            None => page,
        };
        let page = page.native_view_under(&self.slot);
        // A click in the page doesn't reach the panel.
        let page = page.on_focus_change(move |s: &mut State, on, tx: &mut Tx| {
            if on {
                let w = s.window_of(tx.window_key());
                s.use_pane(w, id);
            }
        });
        let bar = self.now.crop.map_or_else(|| tools::view(self, &self.bar, id, k), |c| self.crop_bar(c, id, k));
        col().key("edit-picture").w_full().grow(1.0).min_h(0.0).child(bar).children(self.loss.map(|l| notice(l, k))).child(page)
    }

    fn over(&self, pane: &Pane, k: &Kit, layer: &mut Vec<El>) {
        if self.now.crop.is_none() {
            tools::over(self, &self.bar, pane.id, k, layer);
        }
        self.resize_dialog(pane.id, k, layer);
    }

    fn summary(&self) -> String {
        format!("{} × {}", self.now.size[0], self.now.size[1])
    }

    fn tools(&self, pane: &Pane, width: f32, k: &Kit) -> Vec<El> {
        let id = pane.id;
        let tool = |icon: &'static Icon, help: &str, keys: &str, able: bool, script: &'static str| {
            let b = IconButton::new(icon).variant(IconButtonVariant::Ghost).help(help).shortcut(keys).disabled(!able);
            b.on_press(call(id, script)).build(k).key(format!("{help}-{id}"))
        };
        let mut out = vec![tool(&UNDO, "Undo", "mod+z", self.now.undo, "ab.undo()"), tool(&REDO, "Redo", "mod+shift+z", self.now.redo, "ab.redo()")];
        if width > 560.0 {
            out.push(tool(&crate::web::ZOOM_OUT, "Smaller", keys::ZOOM_OUT, true, "ab.zoom('out')"));
        }
        if self.now.zoom > 0 {
            let (help, key, script) =
                if self.now.zoom == 1000 { ("Fit", "0", "ab.zoom('fit')") } else { ("Actual size", keys::ACTUAL_SIZE, "ab.zoom('actual')") };
            let level = format!("{:.0}%", f64::from(self.now.zoom) / 10.0);
            let b = Button::new(level).variant(ButtonVariant::Ghost).help(help).shortcut(key);
            out.push(b.on_press(call(id, script)).build(k).key("zoom-level"));
        }
        if width > 560.0 {
            out.push(tool(&crate::web::ZOOM_IN, "Larger", keys::ZOOM_IN, true, "ab.zoom('in')"));
        }
        out
    }

    /// Keys that come while the page doesn't have the keyboard.
    fn on_key(&mut self, ev: &KeyEvent, _: &mut Tx) -> bool {
        if ev.key == Key::Escape && tools::on_key(self, ev) {
            return true;
        }
        let (key, code) = match &ev.key {
            Key::Command(c) => (c.to_string(), *c),
            Key::Text(t) if !ev.mods.ctrl && t.chars().count() == 1 => (t.clone(), t.chars().next().unwrap_or(' ')),
            Key::Escape => ("Escape".into(), '\u{1b}'),
            Key::Enter => ("Enter".into(), '\r'),
            Key::Backspace | Key::Delete => ("Backspace".into(), '\u{8}'),
            _ => return false,
        };
        let code = match code.to_ascii_lowercase() {
            c @ 'a'..='z' => format!("Key{}", c.to_ascii_uppercase()),
            c @ '0'..='9' => format!("Digit{c}"),
            '=' | '+' => "Equal".into(),
            '-' => "Minus".into(),
            '[' => "BracketLeft".into(),
            ']' => "BracketRight".into(),
            '\u{1b}' | '\r' | '\u{8}' => key.clone(),
            _ => return false,
        };
        if ev.is_command('z') {
            self.run(if ev.mods.shift { "ab.redo()" } else { "ab.undo()" });
            return true;
        }
        self.run(&format!("ab.key('{key}', '{code}', {}, {})", ev.mods.shift, ev.mods.cmd));
        true
    }

    fn poll(&mut self) -> bool {
        let picked = tools::poll(self);
        let Some(page) = &self.page else { return picked };
        // SAFETY: the web view is alive.
        unsafe { attach(page.raw, &self.slot) };
        let now = page.inbox().now.borrow().clone();
        if now.ready && !self.now.ready {
            // SAFETY: the web view is alive.
            unsafe { draw_focus(page.raw) };
        }
        if now.words && !self.now.words {
            self.words = Some(find_words(self.file.clone(), self.first, self.waker.clone()));
        }
        if let Some(Ok(all)) = self.words.as_ref().map(Receiver::try_recv) {
            page.run(&format!("ab.lines({all})"));
            self.words = None;
        }
        let size = if now.size == [0; 2] { self.now.size } else { now.size };
        let now = Now { size, ..now };
        if now.resize != self.now.resize {
            self.resizing = Some(Resizing::new(now.size));
        }
        let changed = now != self.now;
        self.now = now;
        changed
    }

    fn resume(&mut self, old: &mut dyn Any) {
        // Nothing is new but the date, so what was done stays.
        if let Some(old) = old.downcast_mut::<Picture>()
            && old.kept.same_bytes(&self.kept)
        {
            std::mem::swap(&mut self.kept, &mut old.kept);
            std::mem::swap(self, old);
        }
    }

    fn unsaved(&self) -> bool {
        // A page that has stopped has nothing left to save.
        self.now.error.is_empty() && self.now.mark != self.on_disk
    }

    fn save(&mut self) -> Option<Job> {
        if !self.now.error.is_empty() {
            return None;
        }
        let (kept, file) = (self.kept.clone(), self.file.clone());
        let Some(page) = self.page.as_ref().filter(|_| self.now.ready && self.now.mark != 0) else {
            return Some(Box::new(move |over| Ok(Saved { kept: kept.save_bytes(&file, over)?, mark: 0, text: None })));
        };
        let (send, receive) = channel();
        let id = next_version();
        page.inbox().saves.borrow_mut().insert(id, (Vec::new(), send));
        page.run(&format!("ab.save({id})"));
        Some(Box::new(move |over| {
            let answer = receive.recv_timeout(PATIENCE).unwrap_or_else(|_| Err("the editor has stopped".into()));
            let failed = |why: String| Trouble::Failed(format!("{} can't be saved: {why}", crate::load::file_name(&kept.path)));
            let (mark, steps) = answer.map_err(failed)?;
            let bytes = if steps.is_empty() { file.to_vec() } else { edited(&file, &steps).map_err(failed)? };
            Ok(Saved { kept: kept.save_bytes(&bytes, over)?, mark, text: None })
        }))
    }

    fn saved(&mut self, saved: Saved) {
        self.kept = saved.kept;
        self.on_disk = saved.mark;
    }

    fn shown(&mut self, on: bool) {
        if let Some(p) = &self.page {
            // SAFETY: the web view is alive.
            unsafe { draw_shown(p.raw, on) };
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn inbox() -> Inbox {
        Inbox { now: RefCell::default(), saves: RefCell::default(), waker: Arc::new(|| {}) }
    }

    #[test]
    fn messages_become_steps() {
        let i = inbox();
        let (send, receive) = channel();
        i.saves.borrow_mut().insert(7, (Vec::new(), send));
        assert!(i.hear("state/5/1/0/920/900/600", b"").is_some());
        let now = i.now.borrow().clone();
        assert_eq!((now.mark, now.undo, now.redo, now.zoom, now.size), (5, true, false, 920, [900, 600]));
        for what in ["save/7/crop/1/2/30/40", "save/7/turn/270", "save/7/flip/x", "save/7/size/10/20"] {
            assert!(i.hear(what, b"").is_some(), "{what}");
        }
        assert!(i.hear("save/7/ink/0/0/1/1", &[1, 2, 3, 4]).is_some());
        assert!(i.hear("bar/pen/c8102eff/40/4/1/32/0", b"").is_some() && i.hear("crop/2/30/40", b"").is_some());
        let now = i.now.borrow().clone();
        assert_eq!((now.look.tool, now.look.ink, now.look.size, now.look.number), ("pen", FIRST[0], 4.0, 4.0));
        assert_eq!(now.crop, Some((2, [30, 40])));
        assert!(i.hear("crop/off", b"").is_some() && i.now.borrow().crop.is_none());
        for bad in [
            "bar/laser/c8102eff/40/4/1/32/0",
            "bar/pen/c8102e/40/4/1/32/0",
            "bar/pen/c8102eff/40/4/32/1/0",
            "bar/pen",
            "crop/9/1/1",
            "crop/1",
            "crop",
        ] {
            assert!(i.hear(bad, b"").is_none(), "{bad}");
        }
        for bad in ["", "state/5", "save", "save/8/turn/90", "save/7/turn/45", "save/7/crop/1/2/3", "save/7/flip/z", "save/7/size/-1/5", "open/7"] {
            assert!(i.hear(bad, b"").is_none(), "{bad}");
        }
        assert!(i.hear("save/7/done/5", b"").is_some());
        let steps = vec![
            Step::Crop([1, 2, 30, 40]),
            Step::Turn(3),
            Step::Flip { across: true },
            Step::Size([10, 20]),
            Step::Ink([0, 0, 1, 1], vec![1, 2, 3, 4]),
        ];
        assert_eq!(receive.recv().unwrap(), Ok((5, steps)));
        // A page that stops ends what waits for it.
        let (send, receive) = channel();
        i.saves.borrow_mut().insert(8, (Vec::new(), send));
        i.hear("error", b"it stopped");
        assert!(receive.recv().is_err());
        assert_eq!(i.now.borrow().error, "it stopped");
    }

    #[test]
    fn another_size_keeps_the_shape() {
        let mut r = Resizing::new([900, 600]);
        r.sides[0].set_value(Some(300.0));
        r.follow(0);
        assert_eq!(r.size(), Some([300, 200]));
        r.shape = None;
        r.sides[1].set_value(Some(5.0));
        r.follow(1);
        assert_eq!(r.size(), Some([300, 5]));
        r.sides[1].set_value(None);
        assert_eq!(r.size(), None);
        assert!(fits([8000, 8000]) && !fits([16385, 1]) && !fits([9000, 9000]));
    }

    #[test]
    fn edits_are_known_by_their_state() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/dot.png");
        let doc = crate::core::Doc::open(crate::core::Bytes::read(&path).unwrap(), "dot.png", 0, crate::core::Mode::Hex).unwrap();
        let mut body = prepare(Source { path: path.clone(), name: "dot.png".into(), doc }).unwrap()(Arc::new(|| {}));
        assert!(!body.unsaved());
        let p = (body.as_mut() as &mut dyn Any).downcast_mut::<Picture>().unwrap();
        p.now.mark = 3;
        assert!(p.unsaved());
        let kept = p.kept.clone();
        p.saved(Saved { kept, mark: 3, text: None });
        assert!(!p.unsaved());
        // Undoing what was saved is an edit too.
        p.now.mark = 0;
        assert!(p.unsaved() && p.save().is_some());
        p.now.error = "it stopped".into();
        assert!(!p.unsaved() && p.save().is_none());
    }
}
