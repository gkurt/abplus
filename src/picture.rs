//! Pictures, with zooming, panning and a map of where a zoomed one is.
//!
//! WebKit draws SVG files: it plays their animations and stays sharp at every size. It gets them as a picture in a page of
//! our own, where they can neither run scripts nor load anything.

use std::any::Any;
use std::cell::Cell;

use rune::{Drag, El, Icon, Key, KeyEvent, Live, NativeView, Phase, SurfaceFit, Tx, Waker, col, el};
use rune_kit::{Button, ButtonVariant, IconButton, IconButtonVariant, ImageZoom, Kit, Preview};

use crate::pane::{Pane, PaneId};
use crate::view::message;
use crate::viewer::{Body, Make, extension};
use crate::web::{NOTHING, Now, Part, Web};
use crate::{State, details, keys};

#[cfg(target_os = "macos")]
#[path = "picture/macos.rs"]
pub mod native;
#[cfg(target_os = "linux")]
#[path = "picture/linux.rs"]
pub mod native;
#[cfg(windows)]
#[path = "picture/windows.rs"]
pub mod native;

pub use native::{WORKS, as_png};

/// The most room that the map takes.
const MAP: [f32; 2] = [168.0, 128.0];
/// Around a picture that fits, and between the map and the corner.
const EDGE: f32 = 16.0;
/// How far an arrow key moves a zoomed picture.
const STEP: f32 = 80.0;

const HOME: &str = "abplus-part://picture/";

/// `svg` is the file when it is one.
pub fn make(svg: Option<Vec<u8>>) -> Make {
    Box::new(move |waker| {
        Box::new(Picture {
            drawn: svg.and_then(|svg| Drawn::new(svg, waker)),
            zoom: ImageZoom::new(),
            place: Live::new([0.0; 2]),
            map: Cell::new([0.0; 4]),
        })
    })
}

/// Whether a name is that of a picture, for going from one to the next.
pub fn shows(name: &str) -> bool {
    const ENDINGS: [&str; 21] = [
        "avif", "bmp", "cr2", "dng", "gif", "heic", "heif", "icns", "ico", "jfif", "jp2", "jpeg", "jpg", "jxl", "nef", "png", "psd", "svg", "tif",
        "tiff", "webp",
    ];
    ENDINGS.contains(&&*extension(name))
}

/// An SVG file in WebKit.
struct Drawn {
    /// Before `slot`, so that the web view goes before the view it is in.
    web: Web,
    slot: NativeView,
    now: Now,
    on_screen: bool,
}

impl Drawn {
    fn new(svg: Vec<u8>, waker: Waker) -> Option<Drawn> {
        let page = "<!DOCTYPE html><meta charset=utf-8><meta http-equiv=Content-Security-Policy \
                    content=\"default-src 'none'; img-src abplus-part:; style-src 'unsafe-inline'\">\
                    <style>html,body{margin:0;height:100%;overflow:hidden;background:transparent}\
                    img{display:block;width:100vw;height:100vh;object-fit:contain}</style><img src=file.svg>";
        let parts = [
            Part { url: HOME.into(), mime: "text/html; charset=utf-8".into(), bytes: page.into() },
            Part { url: format!("{HOME}file.svg"), mime: "image/svg+xml".into(), bytes: svg },
        ];
        let slot = NativeView::new();
        let web = Web::new(&slot, None, &parts, waker)?;
        // Without that, Rune draws the file.
        if !web.see_through() {
            return None;
        }
        web.show(false);
        web.load();
        Some(Drawn { web, slot, now: NOTHING, on_screen: true })
    }

    fn ready(&self) -> bool {
        !self.now.loading && self.now.error().is_empty()
    }
}

struct Picture {
    drawn: Option<Drawn>,
    zoom: ImageZoom,
    /// Where the part in view is on the map. Panning moves it without drawing the window again.
    place: Live<[f32; 2]>,
    /// The map's size, and that of the part in view on it.
    map: Cell<[f32; 4]>,
}

/// Its zoom, or one that nobody sees when the panel has something else by now.
fn zoom(s: &mut State, id: PaneId) -> &mut ImageZoom {
    if s.body::<Picture>(id).is_none() {
        return &mut s.no_zoom;
    }
    &mut s.body_mut::<Picture>(id).expect("just seen").zoom
}

impl Picture {
    /// The panel, and the picture as large as it is drawn.
    fn sizes(&self, natural: [f32; 2]) -> ([f32; 2], [f32; 2]) {
        let pane = self.zoom.measured_size().unwrap_or([1.0, 1.0]);
        let (_, fitted) = self.zoom.measure_in(pane, [EDGE; 4], natural);
        (pane, fitted.map(|v| v * self.zoom.scale()))
    }

    /// Puts the frame on the map where the panel is on the picture.
    fn follow(&self) {
        let [w, h, view_w, view_h] = self.map.get();
        if w <= 0.0 {
            return;
        }
        let Some(pane) = self.zoom.measured_size() else { return };
        let [x, y] = self.zoom.offset();
        // As many points of the panel as one of the map.
        let scale = [pane[0] / view_w, pane[1] / view_h];
        let at = |full: f32, view: f32, offset: f32, scale: f32| ((full - view) / 2.0 - offset / scale).clamp(0.0, (full - view).max(0.0));
        self.place.snap([at(w, view_w, x, scale[0]), at(h, view_h, y, scale[1])]);
    }

    fn map(&self, id: PaneId, natural: [f32; 2], small: El, k: &Kit) -> El {
        let (pane, shown) = self.sizes(natural);
        let scale = (MAP[0] / natural[0]).min(MAP[1] / natural[1]);
        let [w, h] = natural.map(|v| (v * scale).max(8.0));
        let part = |i: usize, full: f32| (full * (pane[i] / shown[i]).min(1.0)).max(4.0);
        let (view_w, view_h) = (part(0, w), part(1, h));
        self.map.set([w, h, view_w, view_h]);
        self.follow();
        let frame = el()
            .key("in-view")
            .absolute(0.0, 0.0)
            .size(view_w, view_h)
            .radius(2.0)
            .fill(k.alpha(k.c.text_accent, 0.14))
            .border(1.5, k.c.text_accent)
            .live_offset(&self.place)
            .instant_changes();
        el().key("map")
            .label("Map of the picture")
            .pin(None, None, Some(EDGE), Some(EDGE))
            .size(w + 8.0, h + 8.0)
            .padding(4.0)
            .radius(8.0)
            .fill(k.c.surface_raised)
            .border(1.0, k.c.border_base)
            .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
                if d.phase == Phase::Up {
                    return;
                }
                let Some(p) = s.body_mut::<Picture>(id) else { return };
                let [w, h, view_w, view_h] = p.map.get();
                let Some(pane) = p.zoom.measured_size().filter(|_| w > 0.0) else { return };
                let [x, y] = p.zoom.offset();
                let to = [(w / 2.0 - (d.x - 4.0)) * pane[0] / view_w, (h / 2.0 - (d.y - 4.0)) * pane[1] / view_h];
                p.zoom.pan_by([to[0] - x, to[1] - y], tx);
                p.follow();
            })
            .child(el().size(w, h).clip_rounded(3.0).child(small).child(frame))
    }
}

impl Body for Picture {
    fn view(&self, s: &State, pane: &Pane, k: &Kit) -> El {
        let id = pane.id;
        let Some(image) = pane.open.as_ref().and_then(|o| o.image.as_ref()) else { return message("This picture can't be shown.", k) };
        let drawn = self.drawn.as_ref().filter(|d| d.ready());
        if let Some(e) = image.error().filter(|_| drawn.is_none()) {
            return message(&format!("This picture can't be shown: {e}"), k);
        }
        // Small pictures keep their size, large ones shrink to fit.
        let natural = natural_of(pane);
        let still = || el().pixels_fit(image.pixels(), SurfaceFit::Fit);
        let face = match drawn {
            // The panel under it takes the pointer.
            Some(d) => el().key("drawing").inert().native_view_under(&d.slot),
            None => still().key("pixels").children(details::marks(s, id, k)),
        };
        let shown = Preview::pane(move |s: &mut State| zoom(s, id), natural, face)
            // The next picture in the same panel has to be measured anew.
            .key(format!("picture-{id}-{}", pane.open.as_ref().map_or(0, |o| o.version)))
            .padding(EDGE)
            .label("Picture")
            .on_key(move |s: &mut State, ev, tx| zoom_key(zoom(s, id), ev, tx))
            .build_auto(&self.zoom, k, s.still.get());
        let mut out = el().key("picture").w_full().grow(1.0).min_h(0.0).child(col().w_full().h_full().child(shown));
        let (room, size) = self.sizes(natural);
        if size[0] > room[0] + 1.0 || size[1] > room[1] + 1.0 {
            out = out.child(self.map(id, natural, still().absolute(0.0, 0.0).w_full().h_full(), k));
        } else {
            self.map.set([0.0; 4]);
        }
        out
    }

    fn tools(&self, pane: &Pane, width: f32, k: &Kit) -> Vec<El> {
        let id = pane.id;
        let mut out = Vec::new();
        let button = |i: &'static Icon, help: &str| IconButton::new(i).variant(IconButtonVariant::Ghost).help(help);
        if width > 520.0 {
            let beside = pane.open.as_ref().map_or([false; 2], |o| o.beside);
            let step = |i: &'static Icon, help: &str, key: &str, by: isize| {
                button(i, help)
                    .shortcut(key)
                    .disabled(!beside[usize::from(by > 0)])
                    .on_press(move |s: &mut State| _ = s.step_among(id, by, shows))
                    .build(k)
                    .key(format!("step{by}"))
            };
            out.push(step(&crate::book::BACK, "Previous picture", "←", -1));
            out.push(step(&crate::book::NEXT, "Next picture", "→", 1));
        }
        if width > 420.0 {
            out.push(
                button(&crate::web::ZOOM_OUT, "Smaller")
                    .shortcut(keys::ZOOM_OUT)
                    .disabled(!self.zoom.can_zoom_out())
                    .on_press(move |s: &mut State, tx: &mut Tx| zoom(s, id).zoom_out(tx))
                    .build(k)
                    .key("zoom-out"),
            );
        }
        let natural = natural_of(pane);
        let level = self.sizes(natural).1[0] / natural[0];
        let zoomed = self.zoom.zoomed();
        out.push(
            Button::new(format!("{:.0}%", level * 100.0))
                .variant(ButtonVariant::Ghost)
                .help(if zoomed { "Fit" } else { "Actual size" })
                .shortcut(if zoomed { keys::ACTUAL_SIZE } else { keys::WHOLE_SIZE })
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    let z = zoom(s, id);
                    if z.zoomed() { z.fit(tx) } else { z.actual_size(tx) }
                })
                .build(k)
                .key("zoom-level"),
        );
        if width > 420.0 {
            out.push(
                button(&crate::web::ZOOM_IN, "Larger")
                    .shortcut(keys::ZOOM_IN)
                    .disabled(!self.zoom.can_zoom_in())
                    .on_press(move |s: &mut State, tx: &mut Tx| zoom(s, id).zoom_in(tx))
                    .build(k)
                    .key("zoom-in"),
            );
        }
        out
    }

    fn on_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        zoom_key(&mut self.zoom, ev, tx) || self.zoom.pane_key(ev, tx)
    }

    fn poll(&mut self) -> bool {
        let Some(d) = &mut self.drawn else { return false };
        let now = d.web.now();
        let changed = now != d.now;
        d.now = now;
        d.web.show(d.on_screen && d.ready());
        changed
    }

    fn frame(&mut self, now: f64, tx: &mut Tx) -> bool {
        let moved = self.zoom.gliding() && self.zoom.poll(now, tx);
        self.follow();
        moved
    }

    fn resume(&mut self, old: &mut dyn Any) {
        if let Some(old) = old.downcast_mut::<Picture>() {
            self.zoom = std::mem::take(&mut old.zoom);
        }
    }

    fn shown(&mut self, on: bool) {
        if let Some(d) = &mut self.drawn {
            d.on_screen = on;
            d.web.show(on && d.ready());
        }
    }
}

/// The size of the picture itself, in points. An SVG file has the one that Rune draws it at.
fn natural_of(pane: &Pane) -> [f32; 2] {
    let image = pane.open.as_ref().and_then(|o| o.image.as_ref());
    image.and_then(|i| i.size()).unwrap_or([1024, 1024]).map(|v| v.max(1) as f32)
}

/// The keys that Rune's own zoom has no use for: arrows move a zoomed picture, and plus and minus work alone too.
pub fn zoom_key(z: &mut ImageZoom, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let by = match &ev.key {
        Key::Text(t) if t == "+" || t == "=" => {
            z.zoom_in(tx);
            return true;
        }
        Key::Text(t) if t == "-" => {
            z.zoom_out(tx);
            return true;
        }
        Key::Text(t) if t == "1" => {
            z.actual_size(tx);
            return true;
        }
        _ if !z.zoomed() || ev.mods.cmd => return false,
        Key::Left => [STEP, 0.0],
        Key::Right => [-STEP, 0.0],
        Key::Up => [0.0, STEP],
        Key::Down => [0.0, -STEP],
        _ => return false,
    };
    z.pan_by(by, tx);
    true
}
