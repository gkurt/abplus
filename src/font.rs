//! Fonts: a sample to type over, and a grid of all characters. macOS shows them with CoreText (`font/apple.rs` and `font.m`), and elsewhere
//! they are drawn here (`font/drawn.rs`). Both have a `Read` and a `View` with the same functions.

use std::any::Any;
use std::cell::Cell;
use std::sync::Arc;

use rune::{El, Icon, Key, KeyEvent, NativeView, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, IconButton, IconButtonVariant, Kit, ScrollBar, SegmentedControl, Slider};

use crate::pane::{Pane, PaneId};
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

/// What a view of a font shows.
#[derive(Clone, Default, PartialEq)]
pub struct Now {
    /// How many cells the grid has.
    pub shown: usize,
    pub picked: Option<Picked>,
}

/// The cell that is picked in the grid.
#[derive(Clone, PartialEq)]
pub struct Picked {
    pub at: usize,
    /// `None` for a glyph that no character has.
    pub character: Option<char>,
    pub glyph: u32,
    pub name: String,
}

#[cfg(target_os = "macos")]
mod apple;
// macOS has it only for the tests.
#[cfg(any(test, not(target_os = "macos")))]
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub mod drawn;

#[cfg(target_os = "macos")]
pub use apple::WORKS;
#[cfg(target_os = "macos")]
use apple::{Read, View};
#[cfg(not(target_os = "macos"))]
pub use drawn::WORKS;
#[cfg(not(target_os = "macos"))]
use drawn::{Read, view::View};

#[derive(Clone, Debug, PartialEq)]
pub struct Axis {
    tag: u32,
    name: String,
    least: f32,
    usual: f32,
    most: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Feature {
    tag: String,
    name: String,
    on: bool,
}

#[derive(Default, Debug)]
pub struct Face {
    name: String,
    /// What it says about itself, under names for people.
    facts: Vec<(&'static str, String)>,
    glyphs: usize,
    axes: Vec<Axis>,
    features: Vec<Feature>,
}

pub fn prepare(source: Source) -> Result<Make, String> {
    let (read, faces) = Read::open(&source.doc.text()?)?;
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
            now: Now::default(),
            on_screen: true,
            about: None,
            told: Cell::new(None),
            width: Cell::new(900.0),
        };
        out.use_face(0);
        Box::new(out)
    }))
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
    /// What `View::show` was last told.
    told: Cell<Option<(bool, bool, Paint, f32)>>,
    width: Cell<f32>,
}

/// The font of a panel.
#[cfg(not(target_os = "macos"))]
pub fn view_of(s: &State, id: PaneId) -> Option<&View> {
    s.body::<Font>(id).and_then(|f| f.view.as_ref())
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
        let axes: Vec<(u32, f32)> = f.axes.iter().zip(&self.axes).map(|(a, v)| (a.tag, *v)).collect();
        let set = f.features.iter().zip(&self.features).filter(|(f, on)| f.on != **on);
        let features: Vec<(String, bool)> = set.map(|(f, on)| (f.tag.clone(), *on)).collect();
        v.face(self.face, &axes, &features);
    }

    fn tell(&self, paint: Paint) {
        let size = self.sizes[usize::from(self.grid)];
        let now = (self.on_screen, self.grid, paint, size);
        if self.told.replace(Some(now)) != Some(now)
            && let Some(v) = &self.view
        {
            v.show(now.0, now.1, now.2, size);
        }
    }

    fn resize(&mut self, by: f32) {
        let size = &mut self.sizes[usize::from(self.grid)];
        *size = if by == 0.0 { [SAMPLE_SIZE, GRID_SIZE][usize::from(self.grid)] } else { (*size * by).round().clamp(SIZES.0, SIZES.1) };
    }

    fn about_shown(&self) -> bool {
        self.about.unwrap_or(self.width.get() > 760.0)
    }

    /// The character that is picked in the grid, under it.
    fn strip(&self, k: &Kit) -> Option<El> {
        let Picked { character, glyph, name, .. } = self.now.picked.as_ref().filter(|_| self.grid)?;
        let words = |t: String| text(t).font(k.ty.text_small).color(k.c.text_muted).shrink_by(0.0).selectable(true).selection_color(selection());
        let mut out = row().key("picked").w_full().h(40.0).px(14.0).gap(14.0).center_y().fill(k.c.page);
        out = out.child(
            text(name.as_str())
                .key("name")
                .font(k.ty.text_small_medium)
                .color(k.c.text_base)
                .min_w(0.0)
                .truncate()
                .selectable(true)
                .selection_color(selection()),
        );
        if let Some(c) = *character {
            out = out.child(words(format!("U+{:04X}", c as u32)));
        }
        out = out.child(words(format!("Glyph {glyph}"))).child(el().grow(1.0));
        if let Some(c) = *character {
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
        let page = el().key("font").label(if self.grid { "All characters" } else { "Sample text" }).w_full().grow(1.0).min_h(0.0).fill(k.c.bg_base);
        let page = if let Some(v) = &self.view { v.under(page, &self.slot, id, k) } else { page };
        // A click in it doesn't reach the panel.
        let page = page.on_focus_change(move |s: &mut State, on, tx: &mut Tx| {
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
        let shown = self.now.shown;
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
        if let Some(v) = &self.view {
            v.find(needle.trim());
        }
    }

    fn on_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let way = match ev.key {
            Key::Command('=' | '+') => return self.zoomed(1.18),
            Key::Command('-') => return self.zoomed(0.85),
            Key::Command('0') => return self.zoomed(0.0),
            _ if self.view.as_ref().is_some_and(|v| v.key(ev, tx)) => return true,
            _ if !self.grid => return false,
            Key::Left => 'l',
            Key::Right => 'r',
            Key::Up => 'u',
            Key::Down => 'd',
            _ => return false,
        };
        if let Some(v) = &self.view {
            v.step(way);
        }
        true
    }

    fn poll(&mut self) -> bool {
        let Some(v) = &self.view else { return false };
        let now = v.now();
        now != std::mem::replace(&mut self.now, now.clone())
    }

    fn frame(&mut self, now: f64, tx: &mut Tx) -> bool {
        self.view.as_ref().is_some_and(|v| v.frame(now, tx))
    }

    fn paste(&mut self, text: &str) -> bool {
        self.view.as_ref().is_some_and(|v| v.paste(text))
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
    fn a_font_says_what_it_is() {
        let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/samples/shapes.ttf")).unwrap();
        let (_, faces) = Read::open(&bytes).unwrap();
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
            if let Err(e) = Read::open(&bad) {
                assert!(e.contains("damaged"));
            }
        }
    }

    /// Compares what both readers find in the fonts of a list.
    #[test]
    #[cfg(target_os = "macos")]
    #[ignore = "a tool, not a test"]
    fn try_files() {
        for line in std::fs::read_to_string(std::env::var("ABP_TRY").unwrap()).unwrap().lines() {
            let bytes = std::fs::read(line).unwrap();
            let start = std::time::Instant::now();
            let ours = drawn::Read::open(&bytes);
            let took = start.elapsed();
            let theirs = Read::open(&bytes);
            let say = |f: &Face| format!("{} {} {:?} {:?}", f.name, f.glyphs, f.axes, f.features.iter().map(|f| &*f.name).collect::<Vec<_>>());
            match (ours, theirs) {
                (Ok((read, a)), Ok((_, b))) => {
                    println!("{line}: {took:?}, {} and {} faces, small {}", a.len(), b.len(), drawn::small::picture(&bytes, 64).is_some());
                    for (a, b) in a.iter().zip(&b).filter(|(a, b)| say(a) != say(b)).take(1) {
                        println!("  ours   {}\n  theirs {}", say(a), say(b));
                    }
                    let v = drawn::view::View::new(&NativeView::new(), read, std::sync::Arc::new(|| {})).unwrap();
                    v.face(0, &[], &[]);
                }
                (a, b) => println!("{line}: {:?} {:?}", a.err(), b.err()),
            }
        }
    }
}
