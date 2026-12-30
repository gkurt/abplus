//! Signatures: drawn or from a picture, and placed on a page as a picture. That proves nothing to a program, and the window says so.

use std::fs;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::mpsc::{Receiver, channel};
use std::thread;

use rune::{Drag, El, FileDialogOptions, Phase, Pixels, Shape, SurfaceFit, Tx, el, row, text};
use rune_kit::{Button, ButtonVariant, Checkbox, Dialog, Kit};

use super::marks::Point;
use super::pages::Picture;
use super::{Editor, Tool, on, with};
use crate::State;
use crate::convert::native;
use crate::pane::PaneId;
use crate::settings::side_file;
use crate::view::Tone;

const PAD: [f32; 2] = [456.0, 170.0];
/// Pixels for each point of what is drawn.
const FINE: f32 = 4.0;
/// Half the width of the line.
const LINE: f32 = 1.3;
/// The longer side of a picture that is used.
const MOST: u32 = 1600;
const INK: u32 = 0x111111;

/// A signature: its size, and red, green, blue and alpha of each pixel.
#[derive(Clone)]
struct Drawn {
    size: [u32; 2],
    rgba: Vec<u8>,
    shown: Pixels,
}

impl Drawn {
    fn new(w: u32, h: u32, rgba: Vec<u8>) -> Drawn {
        Drawn { size: [w, h], shown: Pixels::from_rgba(w, h, rgba.clone()), rgba }
    }
}

#[derive(Default)]
pub struct Sign {
    open: bool,
    lines: Vec<Vec<[f32; 2]>>,
    /// A picture, which is shown in place of the lines.
    picture: Option<Drawn>,
    keep: bool,
    why: String,
    coming: Option<Receiver<Option<Drawn>>>,
}

impl Sign {
    fn start(&mut self) {
        let kept = side_file("signature.png").and_then(|f| fs::read(f).ok()).and_then(|b| rune::image::png_rgba_bytes(&b));
        let picture = kept.map(|(w, h, rgba)| Drawn::new(w, h, rgba));
        *self = Sign { open: true, keep: picture.is_some(), picture, ..Sign::default() };
    }

    pub fn poll(&mut self) -> bool {
        let Some(came) = self.coming.as_ref().and_then(|c| c.try_recv().ok()) else { return false };
        self.coming = None;
        match came {
            Some(p) => (self.picture, self.lines) = (Some(p), Vec::new()),
            None => self.why = "macOS can't read this picture.".into(),
        }
        true
    }

    fn made(&self) -> Option<Drawn> {
        self.picture.clone().or_else(|| raster(&self.lines))
    }
}

/// Draws lines in pixels, as large as they are.
fn raster(lines: &[Vec<[f32; 2]>]) -> Option<Drawn> {
    let all = || lines.iter().flatten();
    let low = |i: usize| all().map(|p| p[i]).fold(f32::INFINITY, f32::min) - LINE - 1.0;
    let high = |i: usize| all().map(|p| p[i]).fold(f32::NEG_INFINITY, f32::max) + LINE + 1.0;
    let (left, top) = (low(0), low(1));
    let (w, h) = (((high(0) - left) * FINE).ceil(), ((high(1) - top) * FINE).ceil());
    if !w.is_finite() || !h.is_finite() || w > 8000.0 || h > 8000.0 {
        return None;
    }
    let (w, h, r) = (w as usize, h as usize, LINE * FINE);
    let mut alpha = vec![0u8; w * h];
    for line in lines {
        let points: Vec<[f32; 2]> = smooth(line).iter().map(|p| [(p[0] - left) * FINE, (p[1] - top) * FINE]).collect();
        for pair in points.windows(2) {
            let ([ax, ay], [bx, by]) = (pair[0], pair[1]);
            let (dx, dy) = (bx - ax, by - ay);
            let long = (dx * dx + dy * dy).max(1e-6);
            let span = |a: f32, b: f32, most: usize| ((a.min(b) - r - 1.0).max(0.0) as usize)..((a.max(b) + r + 2.0).max(0.0) as usize).min(most);
            for y in span(ay, by, h) {
                for x in span(ax, bx, w) {
                    let (px, py) = (x as f32 + 0.5 - ax, y as f32 + 0.5 - ay);
                    let t = ((px * dx + py * dy) / long).clamp(0.0, 1.0);
                    let far = (px - t * dx).hypot(py - t * dy);
                    let a = ((r + 0.5 - far).clamp(0.0, 1.0) * 255.0) as u8;
                    let at = &mut alpha[y * w + x];
                    *at = a.max(*at);
                }
            }
        }
    }
    let ink = [16, 8, 0].map(|by| (INK >> by) as u8);
    Some(Drawn::new(w as u32, h as u32, alpha.iter().flat_map(|a| [ink[0], ink[1], ink[2], *a]).collect()))
}

/// A line without the corners between the places where the mouse was seen.
fn smooth(line: &[[f32; 2]]) -> Vec<[f32; 2]> {
    let mid = |a: [f32; 2], b: [f32; 2]| [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
    let (Some(first), Some(last)) = (line.first(), line.last()) else { return Vec::new() };
    let mut out = vec![*first];
    for w in line.windows(3) {
        let (a, b, c) = (mid(w[0], w[1]), w[1], mid(w[1], w[2]));
        out.extend((0..=6).map(|i| {
            let t = i as f32 / 6.0;
            [0, 1].map(|k| (1.0 - t).powi(2) * a[k] + 2.0 * t * (1.0 - t) * b[k] + t * t * c[k])
        }));
    }
    out.push(*last);
    out
}

/// Keeps a signature for the next time, or removes the one that is kept. Only the person can read it.
fn keep(png: Option<&[u8]>) -> Result<(), String> {
    let file = side_file("signature.png").ok_or("There is no folder for settings")?;
    let gone = match fs::remove_file(&file) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    };
    let Some(png) = png else { return gone.map_err(|e| e.to_string()) };
    let write = || {
        fs::create_dir_all(file.parent().unwrap_or(&file))?;
        fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&file)?.write_all(png)
    };
    write().map_err(|e: std::io::Error| e.to_string())
}

impl Editor {
    pub fn start_signing(&mut self) {
        self.sign.start();
    }

    /// Takes what is in the window. The next click places it.
    fn sign(&mut self) {
        let Some(made) = self.sign.made() else { return };
        let had = side_file("signature.png").is_some_and(|f| f.exists());
        if self.sign.keep || had {
            let png = self.sign.keep.then(|| rune::image::encode_png_rgba8(made.size[0], made.size[1], &made.rgba).ok()).flatten();
            if let Err(why) = keep(png.as_deref()) {
                self.said = Some((Tone::Warning, format!("The signature can't be kept for next time: {why}."), None));
            }
        }
        self.signature = Some(Picture::rgba(made.size, &made.rgba));
        self.sign = Sign::default();
        self.tool = Tool::Sign;
        if self.said.is_none() {
            self.said = Some((Tone::Info, "Click where the signature goes.".into(), None));
        }
    }

    pub fn put_signature(&mut self, page: usize, at: Point) {
        self.tool = Tool::Select;
        self.said = None;
        let Some(picture) = self.signature.take() else { return };
        let area = self.draft.signature_area(page, at, picture.size);
        self.change(|d| d.add_picture(page, area, &picture, "Signature"));
        self.picked = self.draft.marks(page).last().map(|m| (page, m.index));
    }

    pub fn sign_dialog(&self, id: PaneId, k: &Kit, layer: &mut Vec<El>) {
        let s = &self.sign;
        if !s.open {
            return;
        }
        let close = with(id, |e| e.sign = Sign::default());
        let empty = s.picture.is_none() && s.lines.is_empty();
        let ink = rune::Color::srgb(INK);
        let shape = s.lines.iter().fold(Shape::new(), |out, line| out.stroke(smooth(line), LINE * 2.0, ink));
        let mut pad = el().key("sign-pad").label("Signature").size(PAD[0], PAD[1]).fill(rune::Color::WHITE).border(1.0, k.c.border_base).radius(8.0);
        pad = match &s.picture {
            Some(p) => pad.child(el().absolute(12.0, 12.0).size(PAD[0] - 24.0, PAD[1] - 24.0).pixels_fit(&p.shown, SurfaceFit::Fit)),
            None => pad.shape(shape).cursor(rune::Cursor::Crosshair).on_drag(move |s: &mut State, d: &mut Drag, _| {
                let at = [d.x.clamp(2.0, PAD[0] - 2.0), d.y.clamp(2.0, PAD[1] - 2.0)];
                on(s, id, |e| match d.phase {
                    Phase::Down => e.sign.lines.push(vec![at, [at[0] + 0.1, at[1]]]),
                    _ => _ = e.sign.lines.last_mut().map(|l| l.push(at)),
                });
            }),
        };
        if empty {
            pad = pad.center().child(text("Draw your signature here").font(k.ty.text_small).color(rune::Color::srgb(0x8a8a90)).inert());
        }
        let button = |name: &str, variant| Button::new(name).variant(variant);
        let choose = move |_: &mut State, tx: &mut Tx| {
            let options = FileDialogOptions { title: "Choose a picture of a signature".into(), ..Default::default() };
            tx.open_file(options, move |s: &mut State, result, _| {
                let Ok(Some(path)) = result else { return };
                on(s, id, |e| {
                    let (send, coming) = channel();
                    e.sign.coming = Some(coming);
                    let waker = e.waker.clone();
                    thread::spawn(move || {
                        let svg = path.extension().is_some_and(|x| x.eq_ignore_ascii_case("svg"));
                        let read = fs::read(path).ok().and_then(|b| native::pixels(&b, svg, Some(MOST)));
                        let _ = send.send(read.map(|(w, h, rgba)| Drawn::new(w, h, rgba)));
                        waker();
                    });
                });
            });
        };
        let clear = with(id, |e| (e.sign.picture, e.sign.lines) = (None, Vec::new()));
        let line = row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(button("Choose a Picture…", ButtonVariant::Neutral).on_press(choose).build(k).key("sign-choose"))
            .child(button("Clear", ButtonVariant::Ghost).disabled(empty).on_press(clear).build(k).key("sign-clear"))
            .child(el().grow(1.0))
            .child(Checkbox::new(s.keep).label("Keep for next time").on_toggle(with(id, |e| e.sign.keep = !e.sign.keep)).build(k).key("sign-keep"));
        let why = "This puts a picture of a signature on the page. It is not a digital signature with a certificate.";
        let foot = row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(el().grow(1.0))
            .child(button("Cancel", ButtonVariant::Neutral).on_press(with(id, |e| e.sign = Sign::default())).build(k).key("cancel"))
            .child(button("Place on Page", ButtonVariant::Submit).disabled(empty).on_press(with(id, Editor::sign)).build(k).key("sign-place"));
        let problem = (!s.why.is_empty()).then(|| text(s.why.clone()).font(k.ty.text_small).color(k.c.text_base).role("alert"));
        let body = rune::col()
            .w_full()
            .gap(12.0)
            .child(pad)
            .child(line)
            .children(problem)
            .child(text(why).font(k.ty.text_small).color(k.c.text_muted).wrap().w_full());
        Dialog::new("signature", "Signature")
            .open(true)
            .width(PAD[0] + 32.0)
            .fit()
            .body_padded(true)
            .on_close(close)
            .child(body)
            .footer(foot)
            .build(k, layer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_become_a_picture() {
        let d = raster(&[vec![[10.0, 10.0], [60.0, 10.0]], vec![[10.0, 30.0], [30.0, 40.0], [60.0, 30.0]]]).unwrap();
        assert!(d.size[0] > 200 && d.size[1] > 100, "{:?}", d.size);
        let at = |x: f32, y: f32| d.rgba[((y * FINE) as usize * d.size[0] as usize + (x * FINE) as usize) * 4 + 3];
        let edge = LINE + 1.0;
        assert_eq!((at(25.0 + edge, edge), at(25.0 + edge, edge + 10.0)), (255, 0));
        assert!(raster(&[]).is_none());
    }
}
