//! What `model.m` does with SceneKit and Apple's importers.

use std::ffi::{CStr, CString, OsString, c_char, c_void};
use std::fs;
use std::path::Path;
use std::ptr::null_mut;

use rune::{El, NativeView, Tx, Waker};
use rune_kit::Kit;

use super::{About, Facts, LARGEST};
use crate::core::{Bytes, Listing, MemberKind, unpack};
use crate::pane::PaneId;
use crate::system::{c_path, holder};
use crate::theme::Paint;

#[repr(C)]
struct File {
    name: *const c_char,
    bytes: *const u8,
    length: usize,
}

pub const WORKS: bool = true;

unsafe extern "C" {
    fn model_convert(path: *const c_char, extension: *const c_char, files: *const File, count: usize, out: *const c_char) -> *mut c_char;
    fn model_write(from: *const c_char, kind: *const c_char, out: *const c_char) -> *mut c_char;
    fn model_read(path: *const c_char) -> *mut c_void;
    fn model_drop(scene: *mut c_void);
    fn model_about(scene: *mut c_void, out: *mut Facts) -> *mut c_char;
    fn model_new(holder: *mut c_void, scene: *mut c_void) -> *mut c_void;
    fn model_stand(model: *mut c_void, third: bool, dark: bool);
    fn model_show(model: *mut c_void, on: bool, dark: bool, back: u32, ground: bool, edges: i32);
    fn model_command(model: *mut c_void, key: c_char);
    fn model_play(model: *mut c_void, clip: i32, play: bool);
    fn model_close(model: *mut c_void);
}

unsafe extern "C" {
    fn free(what: *mut c_void);
}

/// A text of model.m, which it gives away.
fn taken(raw: *mut c_char) -> Option<String> {
    if raw.is_null() {
        return None;
    }
    // SAFETY: it ends with a zero, and is ours to free.
    unsafe {
        let text = CStr::from_ptr(raw).to_string_lossy().into_owned();
        free(raw.cast());
        Some(text)
    }
}

/// Reads the model at `path` into a scene at `out`.
pub fn convert(path: &Path, ext: &str, out: &Path) -> Result<(), String> {
    let mut parts: Vec<(CString, Vec<u8>)> = Vec::new();
    if ext == "3mf" {
        let bytes = Bytes::read(path).map_err(|e| e.to_string())?;
        let list = Listing::read(&bytes)?;
        let mut room = LARGEST;
        let mut models: Vec<_> =
            list.members.iter().filter(|m| m.kind == MemberKind::File && m.path.to_ascii_lowercase().ends_with(".model")).collect();
        // The main one names the unit.
        models.sort_by_key(|m| !m.path.ends_with("3dmodel.model"));
        for m in models {
            room = room.checked_sub(m.size).ok_or("it is too large")?;
            let mut text = Vec::new();
            unpack(&bytes, list.zip, m, &mut text)?;
            parts.push((CString::new(&*m.path).unwrap_or_default(), text));
        }
    }
    let files: Vec<File> = parts.iter().map(|(name, b)| File { name: name.as_ptr(), bytes: b.as_ptr(), length: b.len() }).collect();
    let (path, ext, out) = (c_path(path)?, c_path(ext.as_ref())?, c_path(out)?);
    // SAFETY: all of these outlive the call.
    taken(unsafe { model_convert(path.as_ptr(), ext.as_ptr(), files.as_ptr(), files.len(), out.as_ptr()) }).map_or(Ok(()), Err)
}

/// Writes the model at `path` as `out`, whose ending says the type. The scene between them is beside `out`.
pub fn rewrite(path: &Path, ext: &str, out: &Path) -> Result<(), String> {
    let scene = out.with_extension("scene");
    convert(path, ext, &scene)?;
    let (from, kind, to) = (c_path(&scene)?, c_path(out.extension().unwrap_or_default().as_ref())?, c_path(out)?);
    // SAFETY: all of these outlive the call.
    let done = taken(unsafe { model_write(from.as_ptr(), kind.as_ptr(), to.as_ptr()) }).map_or(Ok(()), Err);
    let _ = fs::remove_file(scene);
    done
}

/// This program in a sandbox, where it may write only the file `out`, or with `folder` what is in its folder, and reach no network.
pub fn sandboxed(me: &Path, out: &Path, folder: bool) -> std::process::Command {
    let rules = "(version 1)(allow default)(deny network*)(deny file-write* (subpath \"/\"))(allow file-write* (literal (param \"OUT\")))\
                 (allow file-write* (subpath (param \"FOLDER\")))(allow file-write* (subpath \"/dev\"))";
    // Where macOS puts a USDZ together, whatever `TMPDIR` says.
    let more = if folder {
        "(allow file-write* (regex #\"^/private/var/folders/[^/]+/[^/]+/T/(TemporaryItems($|/NSIRD_)|abplus-[0-9]+-[0-9]+[.]usd))\"))"
    } else {
        ""
    };
    let mut param = OsString::from("OUT=");
    param.push(out);
    let mut around = OsString::from("FOLDER=");
    around.push(if folder { out.parent().unwrap_or(out) } else { out });
    let mut command = std::process::Command::new("/usr/bin/sandbox-exec");
    command.arg("-D").arg(param).arg("-D").arg(around).args(["-p", &format!("{rules}{more}")]).arg(me);
    command
}

/// A scene on its way from the worker that read it to the window.
pub struct Scene(*mut c_void);

// SAFETY: only one thread has it at a time.
unsafe impl Send for Scene {}

impl Drop for Scene {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { model_drop(self.0) };
        }
    }
}

impl Scene {
    /// The scene that the reader wrote to `path`.
    pub fn open(path: &Path) -> Option<Scene> {
        let name = c_path(path).ok()?;
        // SAFETY: the name outlives the call.
        let scene = Scene(unsafe { model_read(name.as_ptr()) });
        (!scene.0.is_null()).then_some(scene)
    }

    pub fn about(&self) -> About {
        let mut facts = Facts::default();
        let text = taken(unsafe { model_about(self.0, &mut facts) }).unwrap_or_default();
        let mut lines = text.lines();
        let unit = lines.next().unwrap_or_default().to_owned();
        let upright = lines.next() != Some("0");
        About { facts, unit, upright, clips: lines.map(str::to_owned).collect() }
    }
}

pub struct View(*mut c_void);

impl Drop for View {
    fn drop(&mut self) {
        unsafe { model_close(self.0) };
    }
}

// SAFETY, for all below: the view is alive until `drop`.
impl View {
    /// `None` without a window system, as in tests.
    pub fn new(slot: &NativeView, mut scene: Scene, _: Waker) -> Option<View> {
        let holder = holder(slot)?;
        // SAFETY: the holder is a live view, and model.m takes the scene over.
        Some(View(unsafe { model_new(holder, std::mem::replace(&mut scene.0, null_mut())) }))
    }

    /// Stands the model on its feet, which are at the bottom of its second or its third axis.
    pub fn stand(&self, third: bool, dark: bool) {
        unsafe { model_stand(self.0, third, dark) };
    }

    pub fn show(&self, on: bool, paint: Paint, ground: bool, edges: i32) {
        unsafe { model_show(self.0, on, paint.dark, paint.desk, ground, edges) };
    }

    pub fn command(&self, key: char) {
        unsafe { model_command(self.0, key as c_char) };
    }

    pub fn play(&self, clip: i32, play: bool) {
        unsafe { model_play(self.0, clip, play) };
    }

    pub fn under(&self, el: El, slot: &NativeView, _: PaneId, _: &Kit) -> El {
        el.native_view_under(slot)
    }

    /// SceneKit draws by itself, so there is never anything to do.
    pub fn frame(&self, _: f64, _: &mut Tx) -> bool {
        false
    }

    pub fn news(&self) -> u64 {
        0
    }

    pub fn wait(&self) {}
}
