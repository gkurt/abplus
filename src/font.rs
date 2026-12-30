//! Fonts, drawn by macOS (`font.m`): a sample to type over, and a grid of all characters.

use std::any::Any;
use std::cell::Cell;
use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::Arc;

use rune::{El, Icon, Key, KeyEvent, NativeView, Tx, Waker, col, el, row, text};
use rune_kit::{Button, ButtonVariant, IconButton, IconButtonVariant, Kit, ScrollBar, SegmentedControl, Slider};

use crate::pane::{Pane, PaneId};
use crate::system::{NAME, holder};
use crate::theme::{Paint, paint};
use crate::view::{Fades, count, selection, thousands};
use crate::viewer::{Body, Make, Source};
use crate::{State, keys};

const SIZES: (f32, f32) = (10.0, 300.0);
const SAMPLE_SIZE: f32 = 40.0;
const GRID_SIZE: f32 = 72.0;
const ABOUT: f32 = 260.0;

pub fn shows(ext: &str) -> bool {
    matches!(ext, "ttf" | "otf" | "ttc" | "otc" | "woff" | "woff2")
}

#[repr(C)]
#[derive(Clone, PartialEq)]
pub struct Now {
    shown: i32,
    picked: i32,
    character: u32,
    glyph: i32,
    name: [c_char; 256],
}

const NOTHING: Now = Now { shown: 0, picked: -1, character: 0, glyph: 0, name: [0; 256] };

#[cfg(target_os = "macos")]
pub const WORKS: bool = true;

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn font_read(bytes: *const u8, length: usize, faces: *mut i32) -> *mut c_void;
    fn font_drop(faces: *mut c_void);
    fn font_about(faces: *mut c_void, face: i32) -> *mut c_char;
    fn font_new(holder: *mut c_void, faces: *mut c_void, wake: extern "C" fn(*mut c_void), context: *mut c_void) -> *mut c_void;
    fn font_face(font: *mut c_void, face: i32, axes: *const f64, count: usize, features: *const c_char);
    fn font_show(font: *mut c_void, on: bool, grid: bool, dark: bool, back: u32, ink: u32, size: f64);
    fn font_find(font: *mut c_void, text: *const c_char);
    fn font_move(font: *mut c_void, way: c_char);
    fn font_state(font: *mut c_void, out: *mut Now);
    fn font_close(font: *mut c_void);
}

#[cfg(target_os = "linux")]
#[path = "font/linux.rs"]
pub mod native;
#[cfg(windows)]
#[path = "font/windows.rs"]
pub mod native;
#[cfg(not(target_os = "macos"))]
pub use native::*;

unsafe extern "C" {
    fn free(what: *mut c_void);
}

#[derive(Clone, Debug, PartialEq)]
struct Axis {
    tag: u32,
    name: String,
    least: f32,
    usual: f32,
    most: f32,
}

#[derive(Clone, Debug, PartialEq)]
struct Feature {
    tag: String,
    name: String,
    on: bool,
}

#[derive(Default, Debug)]
struct Face {
    name: String,
    /// What it says about itself, under names for people.
    facts: Vec<(&'static str, String)>,
    glyphs: usize,
    axes: Vec<Axis>,
    features: Vec<Feature>,
}

impl Face {
    fn parse(about: &str) -> Face {
        const FACTS: [(&str, &str); 9] = [
            ("family", "Family"),
            ("style", "Style"),
            ("version", "Version"),
            ("postscript", "PostScript name"),
            ("designer", "Designer"),
            ("maker", "Maker"),
            ("about", "About"),
            ("copyright", "Copyright"),
            ("license", "License"),
        ];
        let mut out = Face::default();
        for line in about.lines() {
            let f: Vec<&str> = line.split('\t').collect();
            let number = |i: usize| f.get(i).and_then(|n| n.parse::<f32>().ok()).filter(|n| n.is_finite());
            match f[..] {
                ["name", name] => out.name = name.into(),
                ["glyphs", n] => out.glyphs = n.parse().unwrap_or(0),
                ["axis", tag, name, ..] => {
                    if let (Ok(tag), Some(least), Some(usual), Some(most)) = (tag.parse(), number(3), number(4), number(5))
                        && least < most
                    {
                        out.axes.push(Axis { tag, name: name.into(), least, usual, most });
                    }
                }
                ["feature", tag, name, on] => out.features.push(Feature { tag: tag.into(), name: name.into(), on: on == "1" }),
                [key, value] if FACTS.iter().any(|x| x.0 == key) => {
                    let at = FACTS.iter().position(|x| x.0 == key).unwrap_or(0);
                    out.facts.push((FACTS[at].1, value.into()));
                }
                _ => {}
            }
        }
        // macOS adds the style of an instance to the name of a font that has axes.
        if let Some((_, family)) = out.facts.iter().find(|f| f.0 == "Family").filter(|_| !out.axes.is_empty()) {
            out.name.clone_from(family);
        }
        out.facts.sort_by_key(|(name, _)| FACTS.iter().position(|x| x.1 == *name));
        out
    }
}

/// Faces on their way from the worker that read them to the window.
struct Read(*mut c_void);

// SAFETY: only one thread has it at a time.
unsafe impl Send for Read {}

impl Drop for Read {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { font_drop(self.0) };
        }
    }
}

fn read(bytes: &[u8]) -> Result<(Read, Vec<Face>), String> {
    let mut faces = 0;
    // SAFETY: font.m copies the bytes.
    let read = Read(unsafe { font_read(bytes.as_ptr(), bytes.len(), &mut faces) });
    if read.0.is_null() {
        return Err(format!("{NAME} can't read this font. It may be damaged"));
    }
    let about = |face| {
        // SAFETY: the text ends with a zero, and is ours to free.
        unsafe {
            let raw = font_about(read.0, face);
            let said = CStr::from_ptr(raw).to_string_lossy().into_owned();
            free(raw.cast());
            Face::parse(&said)
        }
    };
    let mut all: Vec<Face> = (0..faces).map(about).collect();
    // A variable font lists each of its ready-made styles as a face too, and its axes reach all of them.
    if all.len() > 1 && all.iter().all(|f| !f.axes.is_empty() && f.glyphs == all[0].glyphs && f.axes.len() == all[0].axes.len()) {
        all.truncate(1);
    }
    Ok((read, all))
}

pub fn prepare(source: Source) -> Result<Make, String> {
    let (read, faces) = read(&source.doc.text()?)?;
    Ok(Box::new(move |waker| {
        let slot = NativeView::new();
        let mut out = Font {
            view: View::new(&slot, read, waker),
            slot,
            axes: Vec::new(),
            features: Vec::new(),
            faces: faces.into(),
            face: 0,
            grid: false,
            sizes: [SAMPLE_SIZE, GRID_SIZE],
            now: NOTHING,
            on_screen: true,
            about: None,
            told: Cell::new(None),
            width: Cell::new(900.0),
        };
        out.use_face(0);
        Box::new(out)
    }))
}

struct View {
    raw: *mut c_void,
    waker: *mut Waker,
}

impl View {
    /// `None` without a window system, as in tests.
    fn new(slot: &NativeView, mut read: Read, waker: Waker) -> Option<View> {
        extern "C" fn wake(context: *mut c_void) {
            // SAFETY: `context` is the waker below, which outlives the view.
            unsafe { (*context.cast::<Waker>())() }
        }
        let holder = holder(slot)?;
        let waker = Box::into_raw(Box::new(waker));
        let faces = std::mem::replace(&mut read.0, std::ptr::null_mut());
        // SAFETY: the holder is a live view, and font.m takes the faces over.
        Some(View { raw: unsafe { font_new(holder, faces, wake, waker.cast()) }, waker })
    }
}

impl Drop for View {
    fn drop(&mut self) {
        // SAFETY: font.m doesn't use the waker after `font_close`.
        unsafe {
            font_close(self.raw);
            drop(Box::from_raw(self.waker));
        }
    }
}

struct Font {
    /// Before `slot`, so that it goes before the view it is in.
    view: Option<View>,
    slot: NativeView,
    faces: Arc<[Face]>,
    face: usize,
    /// A value for each axis of the face.
    axes: Vec<f32>,
    /// Whether each feature is on.
    features: Vec<bool>,
    /// Shows all characters rather than the sample.
    grid: bool,
    /// Of the sample's text and of the grid's cells.
    sizes: [f32; 2],
    now: Now,
    on_screen: bool,
    /// Shows the panel on the side. By the panel's width until it is set.
    about: Option<bool>,
    /// What `font_show` was last told.
    told: Cell<Option<(bool, bool, Paint, f32)>>,
    width: Cell<f32>,
}

fn on(s: &mut State, id: PaneId, f: impl FnOnce(&mut Font)) {
    if let Some(x) = s.body_mut::<Font>(id) {
        f(x);
    }
}

impl Font {
    fn use_face(&mut self, face: usize) {
        self.face = face;
        self.reset();
    }

    fn reset(&mut self) {
        let f = &self.faces[self.face];
        self.axes = f.axes.iter().map(|a| a.usual).collect();
        self.features = f.features.iter().map(|f| f.on).collect();
        self.apply();
    }

    /// Whether an axis or a feature is not as the font has it.
    fn changed(&self) -> bool {
        let f = &self.faces[self.face];
        f.axes.iter().zip(&self.axes).any(|(a, v)| a.usual != *v) || f.features.iter().zip(&self.features).any(|(f, on)| f.on != *on)
    }

    fn apply(&self) {
        let Some(v) = &self.view else { return };
        let f = &self.faces[self.face];
        let axes: Vec<f64> = f.axes.iter().zip(&self.axes).flat_map(|(a, v)| [f64::from(a.tag), f64::from(*v)]).collect();
        let set = f.features.iter().zip(&self.features).filter(|(f, on)| f.on != **on);
        let features: String = set.map(|(f, on)| format!("{}{}", f.tag, u8::from(*on))).collect();
        let features = CString::new(features).unwrap_or_default();
        // SAFETY, here and below: the view is alive until `drop`.
        unsafe { font_face(v.raw, self.face as i32, axes.as_ptr(), axes.len() / 2, features.as_ptr()) };
    }

    fn tell(&self, paint: Paint) {
        let size = self.sizes[usize::from(self.grid)];
        let now = (self.on_screen, self.grid, paint, size);
        if self.told.replace(Some(now)) != Some(now)
            && let Some(v) = &self.view
        {
            unsafe { font_show(v.raw, now.0, now.1, paint.dark, paint.sheet, paint.ink, f64::from(size)) };
        }
    }

    fn resize(&mut self, by: f32) {
        let size = &mut self.sizes[usize::from(self.grid)];
        *size = if by == 0.0 { [SAMPLE_SIZE, GRID_SIZE][usize::from(self.grid)] } else { (*size * by).round().clamp(SIZES.0, SIZES.1) };
    }

    fn picked(&self) -> Option<(char, String)> {
        (self.now.picked >= 0).then(|| {
            // SAFETY: font.m ends it with a zero.
            let name = unsafe { CStr::from_ptr(self.now.name.as_ptr()) }.to_string_lossy().into_owned();
            (char::from_u32(self.now.character).unwrap_or('\0'), name)
        })
    }

    fn about_shown(&self) -> bool {
        self.about.unwrap_or(self.width.get() > 760.0)
    }

    /// The character that is picked in the grid, under it.
    fn strip(&self, k: &Kit) -> Option<El> {
        let (c, name) = self.picked().filter(|_| self.grid)?;
        let words = |t: String| text(t).font(k.ty.text_small).color(k.c.text_muted).shrink_by(0.0).selectable(true).selection_color(selection());
        let mut out = row().key("picked").w_full().h(40.0).px(14.0).gap(14.0).center_y().fill(k.c.page);
        out = out.child(
            text(name)
                .key("name")
                .font(k.ty.text_small_medium)
                .color(k.c.text_base)
                .min_w(0.0)
                .truncate()
                .selectable(true)
                .selection_color(selection()),
        );
        if c != '\0' {
            out = out.child(words(format!("U+{:04X}", c as u32)));
        }
        out = out.child(words(format!("Glyph {}", self.now.glyph))).child(el().grow(1.0));
        if c != '\0' {
            let copy = |label: &str, what: String| {
                Button::new(label).variant(ButtonVariant::Neutral).on_press(move |_: &mut State, tx: &mut Tx| tx.copy(what.clone()))
            };
            out = out
                .child(copy("Copy Character", c.to_string()).build(k).key("copy-character"))
                .child(copy("Copy HTML", format!("&#x{:X};", c as u32)).help("Copy as HTML").build(k).key("copy-html"));
        }
        Some(out)
    }

    fn about(&self, id: PaneId, k: &Kit) -> El {
        let face = &self.faces[self.face];
        let title = |t: &str| text(t).font(k.ty.text_xsmall_medium).color(k.c.text_muted);
        let mut out = col().key("facts").w_full().px(16.0).py(14.0).gap(16.0);
        if self.faces.len() > 1 {
            let mut list = col().key("faces").w_full().gap(1.0).child(title("Fonts in this file"));
            for (i, f) in self.faces.iter().enumerate() {
                let mut line = row().key(format!("face-{i}")).w_full().h(26.0).px(8.0).radius(5.0).center_y().role("button").focusable(false);
                line = if i == self.face { line.fill(crate::side::chosen(k)) } else { line.hover_fill(k.c.surface_hover) };
                list = list.child(
                    line.child(text(&f.name).font(k.ty.text_small).color(k.c.text_base).truncate())
                        .on_press(move |s: &mut State| on(s, id, |x| x.use_face(i))),
                );
            }
            out = out.child(list);
        }
        if !face.axes.is_empty() {
            let mut list = col().key("axes").w_full().gap(10.0).child(title("Variations"));
            for (i, a) in face.axes.iter().enumerate() {
                let step = if a.most - a.least > 20.0 { 1.0 } else { 0.01 };
                let value = self.axes[i];
                let shown = if step == 1.0 { format!("{value:.0}") } else { format!("{value:.2}") };
                let name = row()
                    .w_full()
                    .child(text(&a.name).font(k.ty.text_small).color(k.c.text_base).grow(1.0).min_w(0.0).truncate())
                    .child(text(shown.as_str()).font(k.ty.text_small).color(k.c.text_muted));
                let slider = Slider::new(format!("axis-{id}-{i}"), value)
                    .range(a.least..=a.most)
                    .step(step)
                    .label(a.name.clone())
                    .hide_label()
                    .value_text(shown.as_str())
                    .width(ABOUT - 32.0)
                    .on_change(move |s: &mut State, v, _| {
                        on(s, id, |x| {
                            x.axes[i] = v;
                            x.apply();
                        });
                    })
                    .build(k);
                list = list.child(col().key(format!("axis-{i}")).w_full().gap(2.0).child(name).child(slider));
            }
            out = out.child(list);
        }
        if !face.features.is_empty() {
            let mut list = row().key("features").w_full().gap(6.0).flex_wrap();
            for (i, f) in face.features.iter().enumerate() {
                let now = self.features[i];
                list = list.child(
                    Button::new(f.tag.clone())
                        .variant(if now { ButtonVariant::Neutral } else { ButtonVariant::Ghost })
                        .pressed(now)
                        .help(f.name.clone())
                        .on_press(move |s: &mut State| {
                            on(s, id, |x| {
                                x.features[i] = !now;
                                x.apply();
                            });
                        })
                        .build(k)
                        .key(format!("feature-{}", f.tag)),
                );
            }
            out = out.child(col().key("all-features").w_full().gap(6.0).child(title("Features")).child(list));
        }
        if self.changed() {
            let reset = Button::new("Reset").variant(ButtonVariant::Neutral).help("Reset the settings of the font");
            out = out.child(row().child(reset.on_press(move |s: &mut State| on(s, id, Font::reset)).build(k).key("reset-font")));
        }
        for (name, value) in &face.facts {
            let value: String = value.chars().take(600).collect();
            let words = text(value).font(k.ty.text_small).color(k.c.text_base).wrap_anywhere().w_full().selectable(true).selection_color(selection());
            out = out.child(col().key(format!("fact-{name}")).w_full().gap(3.0).child(title(name)).child(words));
        }
        col().key("about-font").w(ABOUT).h_full().shrink_by(0.0).fill(k.c.bg_base).scrolls().child(out).scroll_bar(k)
    }
}

impl Body for Font {
    fn view(&self, _: &State, pane: &Pane, k: &Kit) -> El {
        let id = pane.id;
        self.tell(paint(k));
        let page = el()
            .key("font")
            .label(if self.grid { "All characters" } else { "Sample text" })
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .fill(k.c.bg_base)
            .native_view_under(&self.slot)
            // A click in it doesn't reach the panel.
            .on_focus_change(move |s: &mut State, on, tx: &mut Tx| {
                if on {
                    let w = s.window_of(tx.window_key());
                    s.use_pane(w, id);
                }
            });
        let mut out = row()
            .key("font-parts")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(col().key("font-main").grow(1.0).min_w(0.0).h_full().child(page).children(self.strip(k)));
        if self.about_shown() {
            out = out.child(el().key("line").w(1.0).h_full().fill(k.c.border_muted)).child(self.about(id, k));
        }
        out
    }

    fn summary(&self) -> String {
        let face = &self.faces[self.face];
        let mut out = face.name.clone();
        if self.faces.len() > 1 {
            out += &format!("  ·  {} of {}", self.face + 1, self.faces.len());
        }
        let shown = self.now.shown.max(0) as usize;
        if self.grid && shown < face.glyphs.saturating_sub(1) && shown > 0 {
            return format!("{out}  ·  {} shown", thousands(shown));
        }
        out + &format!("  ·  {}", count(face.glyphs, "glyph"))
    }

    fn tools(&self, pane: &Pane, width: f32, k: &Kit) -> Vec<El> {
        let id = pane.id;
        self.width.set(width);
        let button = |i: &'static Icon, help: &str| IconButton::new(i).variant(IconButtonVariant::Ghost).help(help);
        let mut out = vec![
            SegmentedControl::new(&["Sample", "Characters"], Some(usize::from(self.grid)))
                .label("What to show")
                .fit()
                .on_pick(move |s: &mut State, i, _| on(s, id, |x| x.grid = i == 1))
                .build(k),
        ];
        if width > 960.0 {
            let size = format!("{:.0} pt", self.sizes[usize::from(self.grid)]);
            out.push(
                button(&crate::web::ZOOM_OUT, "Smaller")
                    .shortcut(keys::ZOOM_OUT)
                    .on_press(move |s: &mut State| on(s, id, |x| x.resize(0.85)))
                    .build(k)
                    .key("zoom-out"),
            );
            out.push(
                Button::new(size)
                    .variant(ButtonVariant::Ghost)
                    .help("Usual size")
                    .shortcut(keys::ACTUAL_SIZE)
                    .on_press(move |s: &mut State| on(s, id, |x| x.resize(0.0)))
                    .build(k)
                    .key("zoom-level"),
            );
            out.push(
                button(&crate::web::ZOOM_IN, "Larger")
                    .shortcut(keys::ZOOM_IN)
                    .on_press(move |s: &mut State| on(s, id, |x| x.resize(1.18)))
                    .build(k)
                    .key("zoom-in"),
            );
        }
        let shown = self.about_shown();
        out.push(
            button(&rune_kit::glyphs::INFO, if shown { "Hide the details" } else { "Show the details" })
                .pressed(shown)
                .on_press(move |s: &mut State| on(s, id, |x| x.about = Some(!shown)))
                .build(k)
                .key("about-button"),
        );
        out
    }

    fn search_hint(&self) -> Option<&'static str> {
        Some("Find a character")
    }

    fn search(&mut self, needle: &str) {
        self.grid |= !needle.is_empty();
        if let (Some(v), Ok(text)) = (&self.view, CString::new(needle.trim())) {
            unsafe { font_find(v.raw, text.as_ptr()) };
        }
    }

    fn on_key(&mut self, ev: &KeyEvent, _: &mut Tx) -> bool {
        let way = match ev.key {
            Key::Command('=' | '+') => return self.zoomed(1.18),
            Key::Command('-') => return self.zoomed(0.85),
            Key::Command('0') => return self.zoomed(0.0),
            _ if !self.grid => return false,
            Key::Left => b'l',
            Key::Right => b'r',
            Key::Up => b'u',
            Key::Down => b'd',
            _ => return false,
        };
        if let Some(v) = &self.view {
            unsafe { font_move(v.raw, way as c_char) };
        }
        true
    }

    fn poll(&mut self) -> bool {
        let Some(v) = &self.view else { return false };
        let mut now = NOTHING;
        unsafe { font_state(v.raw, &mut now) };
        let changed = now != self.now;
        self.now = now;
        changed
    }

    fn resume(&mut self, old: &mut dyn Any) {
        let Some(old) = old.downcast_mut::<Font>() else { return };
        (self.grid, self.sizes, self.about) = (old.grid, old.sizes, old.about);
        if old.face < self.faces.len() {
            self.use_face(old.face);
        }
    }

    fn shown(&mut self, on: bool) {
        self.on_screen = on;
        if let Some((_, _, paint, _)) = self.told.get() {
            self.tell(paint);
        }
    }
}

impl Font {
    fn zoomed(&mut self, by: f32) -> bool {
        self.resize(by);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg_attr(not(target_os = "macos"), ignore = "later: fonts")]
    fn a_font_says_what_it_is() {
        let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/samples/shapes.ttf")).unwrap();
        let (_, faces) = read(&bytes).unwrap();
        assert_eq!((faces.len(), &*faces[0].name, faces[0].glyphs), (1, "AB Shapes", 6));
        let axes: Vec<_> = faces[0].axes.iter().map(|a| (&*a.name, a.least, a.usual, a.most)).collect();
        assert_eq!(axes, [("Weight", 100.0, 400.0, 900.0)]);
        assert!(faces[0].facts.contains(&("Designer", "AB+".into())));
        for n in 0..60 {
            let mut bad = bytes.clone();
            if n < 10 {
                bad.truncate(bytes.len() * n / 10)
            } else {
                bad.iter_mut().skip(n).step_by(37 + n * 7).for_each(|b| *b ^= 0x5a)
            }
            if let Err(e) = read(&bad) {
                assert!(e.contains("damaged"));
            }
        }
    }

    #[test]
    fn lines_of_another_shape_are_left_out() {
        let f = Face::parse(
            "name\tA\naxis\t1\tWeight\tx\t2\t3\naxis\t1\tFlat\t3\t3\t3\nfeature\tliga\tLigatures\t1\nodd\nlicense\tB\nfamily\tC\nglyphs\t7",
        );
        assert_eq!((f.axes.len(), f.glyphs), (0, 7));
        assert_eq!(f.features, [Feature { tag: "liga".into(), name: "Ligatures".into(), on: true }]);
        assert_eq!(f.facts, [("Family", "C".into()), ("License", "B".into())]);
    }
}
