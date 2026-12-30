//! What `font.m` does with CoreText.

use std::ffi::{CStr, CString, c_char, c_void};

use rune::{El, KeyEvent, NativeView, Tx, Waker};
use rune_kit::Kit;

use super::{Axis, Face, Feature, Now, Picked};
use crate::pane::PaneId;
use crate::system::{NAME, holder};
use crate::theme::Paint;

#[repr(C)]
struct State {
    shown: i32,
    picked: i32,
    character: u32,
    glyph: i32,
    name: [c_char; 256],
}

const NOTHING: State = State { shown: 0, picked: -1, character: 0, glyph: 0, name: [0; 256] };

pub const WORKS: bool = true;

unsafe extern "C" {
    fn font_read(bytes: *const u8, length: usize, faces: *mut i32) -> *mut c_void;
    fn font_drop(faces: *mut c_void);
    fn font_about(faces: *mut c_void, face: i32) -> *mut c_char;
    fn font_new(holder: *mut c_void, faces: *mut c_void, wake: extern "C" fn(*mut c_void), context: *mut c_void) -> *mut c_void;
    fn font_face(font: *mut c_void, face: i32, axes: *const f64, count: usize, features: *const c_char);
    fn font_show(font: *mut c_void, on: bool, grid: bool, dark: bool, back: u32, ink: u32, size: f64);
    fn font_find(font: *mut c_void, text: *const c_char);
    fn font_move(font: *mut c_void, way: c_char);
    fn font_state(font: *mut c_void, out: *mut State);
    fn font_close(font: *mut c_void);
}

unsafe extern "C" {
    fn free(what: *mut c_void);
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
pub struct Read(*mut c_void);

// SAFETY: only one thread has it at a time.
unsafe impl Send for Read {}

impl Drop for Read {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { font_drop(self.0) };
        }
    }
}

impl Read {
    /// The faces in a file, with what they say about themselves.
    pub fn open(bytes: &[u8]) -> Result<(Read, Vec<Face>), String> {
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
}

pub struct View {
    raw: *mut c_void,
    waker: *mut Waker,
}

impl View {
    /// `None` without a window system, as in tests.
    pub fn new(slot: &NativeView, mut read: Read, waker: Waker) -> Option<View> {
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

// SAFETY, for all below: the view is alive until `drop`.
impl View {
    /// Shows a face with values for its axes, and with features on or off that aren't as the font has them.
    pub fn face(&self, face: usize, axes: &[(u32, f32)], features: &[(String, bool)]) {
        let axes: Vec<f64> = axes.iter().flat_map(|(tag, v)| [f64::from(*tag), f64::from(*v)]).collect();
        let features: String = features.iter().map(|(tag, on)| format!("{tag}{}", u8::from(*on))).collect();
        let features = CString::new(features).unwrap_or_default();
        unsafe { font_face(self.raw, face as i32, axes.as_ptr(), axes.len() / 2, features.as_ptr()) };
    }

    pub fn show(&self, on: bool, grid: bool, paint: Paint, size: f32) {
        unsafe { font_show(self.raw, on, grid, paint.dark, paint.sheet, paint.ink, f64::from(size)) };
    }

    /// Leaves only the characters that `text` names, by itself, as `U+41` or by a part of a name.
    pub fn find(&self, text: &str) {
        if let Ok(text) = CString::new(text) {
            unsafe { font_find(self.raw, text.as_ptr()) };
        }
    }

    /// Moves the pick in the grid: `l`, `r`, `u` and `d`.
    pub fn step(&self, way: char) {
        unsafe { font_move(self.raw, way as c_char) };
    }

    pub fn now(&self) -> Now {
        let mut now = NOTHING;
        unsafe { font_state(self.raw, &mut now) };
        let picked = (now.picked >= 0).then(|| Picked {
            at: now.picked as usize,
            character: char::from_u32(now.character).filter(|c| *c != '\0'),
            glyph: now.glyph as u32,
            // SAFETY: font.m ends it with a zero.
            name: unsafe { CStr::from_ptr(now.name.as_ptr()) }.to_string_lossy().into_owned(),
        });
        Now { shown: now.shown.max(0) as usize, picked }
    }

    pub fn under(&self, el: El, slot: &NativeView, _: PaneId, _: &Kit) -> El {
        el.native_view_under(slot)
    }

    /// AppKit gives keys and the clipboard to the sample itself, and scrolls it.
    pub fn key(&self, _: &KeyEvent, _: &mut Tx) -> bool {
        false
    }

    pub fn paste(&self, _: &str) -> bool {
        false
    }

    pub fn frame(&self, _: f64, _: &mut Tx) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
