//! 3D models, drawn by SceneKit (`model.m`).
//!
//! The file is read by this same program in a process of its own, which may write one file and reach no network. Apple's
//! importers can crash or hang on a damaged model, and then only that process ends.

use std::any::Any;
use std::cell::Cell;
use std::ffi::{CStr, CString, OsString, c_char, c_void};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use std::{env, fs, process, thread};

use rune::{El, Icon, Key, KeyEvent, NativeView, Tx, Waker, el};
use rune_kit::{Button, ButtonVariant, IconButton, IconButtonVariant, Kit};

use crate::State;
use crate::core::{Bytes, Listing, MemberKind, unpack};
use crate::pane::{Pane, PaneId};
use crate::system::{NAME, c_path, holder};
use crate::theme::{Paint, paint};
use crate::view::{count, thousands};
use crate::viewer::{Body, Make, Source, extension};
use crate::web::Broken;

/// The first word of the command that reads a model.
pub const HELPER: &str = "--read-model";
const LARGEST: u64 = 1 << 30;
/// A reader that takes longer than this is stopped.
const PATIENCE: Duration = Duration::from_secs(90);

pub fn shows(ext: &str) -> bool {
    matches!(ext, "stl" | "obj" | "ply" | "glb" | "gltf" | "3mf" | "usdz" | "usdc" | "usda" | "usd" | "dae" | "abc" | "scn")
}

/// What a file of this kind is called.
pub fn format(ext: &str) -> &'static str {
    match ext {
        "stl" => "STL model",
        "obj" => "Wavefront model",
        "ply" => "PLY model",
        "glb" | "gltf" => "glTF model",
        "3mf" => "3MF model",
        "dae" => "Collada model",
        "abc" => "Alembic model",
        "scn" => "SceneKit scene",
        _ => "USD scene",
    }
}

#[repr(C)]
pub struct File {
    name: *const c_char,
    bytes: *const u8,
    length: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Facts {
    size: [f32; 3],
    triangles: i32,
    polygons: i32,
    vertices: i32,
    materials: i32,
    clips: i32,
}

#[cfg(target_os = "macos")]
pub const WORKS: bool = true;

#[cfg(target_os = "macos")]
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

#[cfg(target_os = "linux")]
#[path = "model/linux.rs"]
pub mod native;
#[cfg(windows)]
#[path = "model/windows.rs"]
pub mod native;
#[cfg(not(target_os = "macos"))]
pub use native::*;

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
fn convert(path: &Path, ext: &str, out: &Path) -> Result<(), String> {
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
fn rewrite(path: &Path, ext: &str, out: &Path) -> Result<(), String> {
    let scene = out.with_extension("scene");
    convert(path, ext, &scene)?;
    let (from, kind, to) = (c_path(&scene)?, c_path(out.extension().unwrap_or_default().as_ref())?, c_path(out)?);
    // SAFETY: all of these outlive the call.
    let done = taken(unsafe { model_write(from.as_ptr(), kind.as_ptr(), to.as_ptr()) }).map_or(Ok(()), Err);
    let _ = fs::remove_file(scene);
    done
}

/// Writes a model as another type, in a folder that holds nothing else.
pub fn write(path: &Path, ext: &str, out: &Path) -> Result<(), String> {
    if fs::metadata(path).is_ok_and(|m| m.len() > LARGEST) {
        return Err("This model is larger than 1 GB, which is over the limit".into());
    }
    if cfg!(test) {
        return rewrite(path, ext, out);
    }
    if out.extension().is_none_or(|e| e != "usdz") {
        return run(path, ext, out, true);
    }
    // macOS names a file for its own use after this one, in a folder that all programs share.
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let name = format!("abplus-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    let own = out.with_file_name(format!("{name}.usdz"));
    let done = run(path, ext, &own, true);
    let _ = fs::remove_file(env::temp_dir().join(format!("{name}.usdc")));
    done.and_then(|()| fs::rename(own, out).map_err(|e| e.to_string()))
}

/// What the process that reads a model does: `--read-model EXTENSION FILE OUT`, with `write` at the end to make another type
/// of model instead of a scene. Says on its output why it can't.
pub fn help(args: &[OsString]) -> i32 {
    let done = match args {
        [ext, path, out] => convert(path.as_ref(), &ext.to_string_lossy(), out.as_ref()),
        [ext, path, out, _] => rewrite(path.as_ref(), &ext.to_string_lossy(), out.as_ref()),
        _ => return 2,
    };
    match done {
        Ok(()) => 0,
        Err(why) => {
            print!("{why}");
            1
        }
    }
}

/// For `viewer::tests::try_files`.
#[cfg(test)]
pub fn check(path: &Path) -> Result<String, String> {
    read(path, &extension(&path.to_string_lossy())).map(|(_, a)| format!("{:?} {} {:?}", a.facts, a.unit, a.clips))
}

/// Runs the reader and waits for it.
fn converted(path: &Path, ext: &str, out: &Path) -> Result<(), String> {
    // The tests are another program, which can't be the reader.
    if cfg!(test) {
        return convert(path, ext, out);
    }
    run(path, ext, out, false)
}

/// This program in a sandbox, where it may write only the file `out`, or with `folder` what is in its folder, and reach no network.
#[cfg(target_os = "macos")]
fn sandboxed(me: &Path, out: &Path, folder: bool) -> std::process::Command {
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

/// The process may write only the file `out`, or with `folder` what is in its folder.
fn run(path: &Path, ext: &str, out: &Path, folder: bool) -> Result<(), String> {
    let me = env::current_exe().map_err(|e| e.to_string())?;
    // macOS knows the folder for temporary files under a longer name.
    let real = out.parent().and_then(|p| p.canonicalize().ok()).zip(out.file_name()).map_or(out.to_owned(), |(p, n)| p.join(n));
    let mut child = sandboxed(&me, &real, folder)
        .args([HELPER, ext])
        .args([path, &real])
        .args(folder.then_some("write"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let start = Instant::now();
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(s) => break s,
            None if start.elapsed() > PATIENCE => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("it took too long to read".into());
            }
            None => thread::sleep(Duration::from_millis(5)),
        }
    };
    if status.success() {
        return Ok(());
    }
    let mut why = String::new();
    let _ = child.stdout.take().map(|o| o.take(2000).read_to_string(&mut why));
    Err(if why.is_empty() { format!("{NAME} stopped while reading it, so it may be damaged") } else { why })
}

/// A scene on its way from the worker that read it to the window.
struct Scene(*mut c_void);

// SAFETY: only one thread has it at a time.
unsafe impl Send for Scene {}

impl Drop for Scene {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { model_drop(self.0) };
        }
    }
}

struct About {
    facts: Facts,
    /// Empty when the file doesn't say.
    unit: String,
    upright: bool,
    clips: Vec<String>,
}

fn read(path: &Path, ext: &str) -> Result<(Scene, About), String> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    if fs::metadata(path).is_ok_and(|m| m.len() > LARGEST) {
        return Err("This model is larger than 1 GB, which is over the limit.".into());
    }
    let out: PathBuf = env::temp_dir().join(format!("abplus-model-{}-{}", process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let done = converted(path, ext, &out);
    let scene = done.and_then(|()| {
        let name = c_path(&out)?;
        // SAFETY: the name outlives the call.
        let scene = Scene(unsafe { model_read(name.as_ptr()) });
        if scene.0.is_null() { Err("it is damaged".into()) } else { Ok(scene) }
    });
    let _ = fs::remove_file(&out);
    let scene = scene.map_err(|why| format!("This model can't be shown: {}", why.trim()))?;
    let mut facts = Facts::default();
    let text = taken(unsafe { model_about(scene.0, &mut facts) }).unwrap_or_default();
    let mut lines = text.lines();
    let unit = lines.next().unwrap_or_default().to_owned();
    let upright = lines.next() != Some("0");
    Ok((scene, About { facts, unit, upright, clips: lines.map(str::to_owned).collect() }))
}

pub fn prepare(source: Source) -> Result<Make, String> {
    let read = read(&source.path, &extension(&source.name));
    Ok(Box::new(move |_: Waker| {
        let (mut scene, about) = match read {
            Ok(r) => r,
            Err(why) => return Box::new(Broken { why }),
        };
        let slot = NativeView::new();
        // SAFETY: the holder is a live view, and model.m takes the scene over.
        let raw = holder(&slot).map_or(null_mut(), |h| unsafe { model_new(h, std::mem::replace(&mut scene.0, null_mut())) });
        let playing = about.facts.clips > 0;
        let model = Model {
            raw,
            slot,
            third: !about.upright,
            about,
            edges: 0,
            ground: true,
            clip: 0,
            playing,
            on_screen: true,
            stood: Cell::new(false),
            told: Cell::new(None),
        };
        model.play();
        Box::new(model)
    }))
}

struct Model {
    /// Null without a window system, as in tests. Goes before the view it is in.
    raw: *mut c_void,
    slot: NativeView,
    about: About,
    /// The file has its third axis up, not its second.
    third: bool,
    /// 0 for faces, 1 for faces with their edges, 2 for edges alone.
    edges: i32,
    ground: bool,
    clip: usize,
    playing: bool,
    on_screen: bool,
    stood: Cell<bool>,
    /// What `model_show` was last told.
    told: Cell<Option<(bool, Paint, bool, i32)>>,
}

impl Drop for Model {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe { model_close(self.raw) };
        }
    }
}

fn on(s: &mut State, id: PaneId, f: impl FnOnce(&mut Model)) {
    if let Some(m) = s.body_mut::<Model>(id) {
        f(m);
    }
}

impl Model {
    // SAFETY, for all below: `raw` is alive until `drop`.
    fn command(&self, key: char) {
        if !self.raw.is_null() {
            unsafe { model_command(self.raw, key as c_char) };
        }
    }

    fn play(&self) {
        if !self.raw.is_null() && self.about.facts.clips > 0 {
            unsafe { model_play(self.raw, self.clip as i32, self.playing && self.on_screen) };
        }
    }

    fn tell(&self, paint: Paint) {
        if self.raw.is_null() {
            return;
        }
        if !self.stood.replace(true) {
            unsafe { model_stand(self.raw, self.third, paint.dark) };
            self.told.set(None);
        }
        let now = (self.on_screen, paint, self.ground, self.edges);
        if self.told.replace(Some(now)) != Some(now) {
            unsafe { model_show(self.raw, now.0, paint.dark, paint.desk, now.2, now.3) };
        }
    }

    /// Its width, depth and height, with the unit when the file has one.
    fn size(&self) -> String {
        let [x, y, z] = self.about.facts.size;
        let all = if self.third { [x, y, z] } else { [x, z, y] };
        let largest = all.iter().copied().fold(0.0, f32::max);
        let digits = if largest >= 100.0 {
            0
        } else if largest >= 10.0 {
            1
        } else if largest >= 0.1 {
            2
        } else {
            4
        };
        let text = all.map(|v| format!("{v:.digits$}")).join(" × ");
        if self.about.unit.is_empty() { text } else { format!("{text} {}", self.about.unit) }
    }
}

impl Body for Model {
    fn view(&self, _: &State, pane: &Pane, k: &Kit) -> El {
        let id = pane.id;
        self.tell(paint(k));
        el().key("model")
            .label("3D model")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .fill(k.c.bg_deep)
            .native_view_under(&self.slot)
            // A click in it doesn't reach the panel.
            .on_focus_change(move |s: &mut State, on, tx: &mut Tx| {
                if on {
                    let w = s.window_of(tx.window_key());
                    s.use_pane(w, id);
                }
            })
    }

    fn summary(&self) -> String {
        let f = &self.about.facts;
        let shapes = match (f.triangles as usize, f.polygons as usize) {
            (0, 0) => count(f.vertices as usize, "point"),
            (n, 0) => count(n, "triangle"),
            (n, more) => count(n + more, "face"),
        };
        let mut out = format!("{}  ·  {shapes}", self.size());
        if f.materials > 1 {
            out += &format!("  ·  {} materials", thousands(f.materials as usize));
        }
        out
    }

    fn tools(&self, pane: &Pane, width: f32, k: &Kit) -> Vec<El> {
        let id = pane.id;
        let button = |i: &'static Icon, help: &str| IconButton::new(i).variant(IconButtonVariant::Ghost).help(help);
        let mut out = Vec::new();
        if self.about.facts.clips > 0 {
            let playing = self.playing;
            if self.about.clips.len() > 1 {
                let name = self.about.clips.get(self.clip).filter(|n| !n.is_empty()).cloned().unwrap_or(format!("Animation {}", self.clip + 1));
                out.push(
                    Button::new(name)
                        .variant(ButtonVariant::Ghost)
                        .help(format!("Animation {} of {}. Go to the next", self.clip + 1, self.about.clips.len()))
                        .on_press(move |s: &mut State| {
                            on(s, id, |m| {
                                m.clip = (m.clip + 1) % m.about.clips.len();
                                m.playing = true;
                                m.play();
                            });
                        })
                        .build(k)
                        .key("clip"),
                );
            }
            out.push(
                button(if playing { &PAUSE } else { &PLAY }, if playing { "Pause" } else { "Play" })
                    .shortcut("space")
                    .on_press(move |s: &mut State| on(s, id, Model::toggle))
                    .build(k)
                    .key("play"),
            );
        }
        if width > 700.0 {
            for (key, name, what) in [('f', "Front", "F"), ('r', "Side", "R"), ('t', "Top", "T")] {
                out.push(
                    Button::new(name)
                        .variant(ButtonVariant::Ghost)
                        .help(format!("View from the {}", name.to_lowercase()))
                        .shortcut(what)
                        .on_press(move |s: &mut State| on(s, id, |m| m.command(key)))
                        .build(k)
                        .key(format!("look-{key}")),
                );
            }
        }
        out.push(button(&HOME, "Reset the view").shortcut("H").on_press(move |s: &mut State| on(s, id, |m| m.command('h'))).build(k).key("home"));
        if width > 480.0 {
            out.push(
                button(&EDGES, ["Show the edges", "Show only the edges", "Hide the edges"][self.edges as usize])
                    .shortcut("W")
                    .pressed(self.edges > 0)
                    .on_press(move |s: &mut State| on(s, id, |m| m.edges = (m.edges + 1) % 3))
                    .build(k)
                    .key("edges"),
            );
            out.push(
                button(&GROUND, if self.ground { "Hide the grid" } else { "Show the grid" })
                    .shortcut("G")
                    .pressed(self.ground)
                    .on_press(move |s: &mut State| on(s, id, |m| m.ground ^= true))
                    .build(k)
                    .key("ground"),
            );
            out.push(
                button(&STAND, "Change which axis points up")
                    .shortcut("U")
                    .on_press(move |s: &mut State| on(s, id, Model::turn))
                    .build(k)
                    .key("stand"),
            );
        }
        out
    }

    fn on_key(&mut self, ev: &KeyEvent, _: &mut Tx) -> bool {
        let key = match &ev.key {
            Key::Command('=' | '+') => '+',
            Key::Command('-') => '-',
            Key::Command('0') => 'h',
            Key::Left => '<',
            Key::Right => '>',
            Key::Up => '^',
            Key::Down => 'v',
            Key::Text(t) => match &*t.to_lowercase() {
                " " if self.about.facts.clips > 0 => {
                    self.toggle();
                    return true;
                }
                "w" => {
                    self.edges = (self.edges + 1) % 3;
                    return true;
                }
                "g" => {
                    self.ground ^= true;
                    return true;
                }
                "u" => {
                    self.turn();
                    return true;
                }
                "=" | "+" => '+',
                "-" => '-',
                "h" => 'h',
                "f" => 'f',
                "b" => 'b',
                "l" => 'l',
                "r" => 'r',
                "t" => 't',
                _ => return false,
            },
            _ => return false,
        };
        self.command(key);
        true
    }

    fn resume(&mut self, old: &mut dyn Any) {
        let Some(old) = old.downcast_mut::<Model>() else { return };
        (self.third, self.edges, self.ground) = (old.third, old.edges, old.ground);
        self.playing &= old.playing;
        self.play();
    }

    fn shown(&mut self, on: bool) {
        self.on_screen = on;
        self.play();
        if let Some((_, paint, ..)) = self.told.get() {
            self.tell(paint);
        }
    }
}

impl Model {
    fn toggle(&mut self) {
        self.playing ^= true;
        self.play();
    }

    fn turn(&mut self) {
        self.third ^= true;
        self.stood.set(false);
    }
}

static PLAY: Icon = Icon { name: "ab-model-play", view: 16.0, body: r#"<path d="M5 3.250L12.500 8L5 12.750Z" fill="currentColor"/>"# };
static PAUSE: Icon = Icon {
    name: "ab-model-pause",
    view: 16.0,
    body: r#"<path d="M5 3.500V12.500M11 3.500V12.500" stroke="currentColor" stroke-width="2" fill="none"/>"#,
};
static HOME: Icon = Icon {
    name: "ab-model-home",
    view: 16.0,
    body: r#"<path d="M2.500 6.500V3.500A1 1 0 0 1 3.500 2.500H6.500M9.500 2.500H12.500A1 1 0 0 1 13.500 3.500V6.500M13.500 9.500V12.500A1 1 0 0 1 12.500 13.500H9.500M6.500 13.500H3.500A1 1 0 0 1 2.500 12.500V9.500" stroke="currentColor" fill="none"/><circle cx="8" cy="8" r="1.750" stroke="currentColor" fill="none"/>"#,
};
static EDGES: Icon = Icon {
    name: "ab-model-edges",
    view: 16.0,
    body: r#"<path d="M8 1.750L13.500 4.875V11.125L8 14.250L2.500 11.125V4.875ZM2.500 4.875L8 8L13.500 4.875M8 8V14.250" stroke="currentColor" stroke-linejoin="round" fill="none"/>"#,
};
static GROUND: Icon = Icon {
    name: "ab-model-ground",
    view: 16.0,
    body: r#"<path d="M5 4.500H11L14.500 12H1.500ZM3.500 7.750H12.500M8 4.500V12M6 4.500L4.750 12M10 4.500L11.250 12" stroke="currentColor" stroke-width="0.9" fill="none"/>"#,
};
static STAND: Icon = Icon {
    name: "ab-model-stand",
    view: 16.0,
    body: r#"<path d="M3 13.500H8.500V5H3ZM10.500 5.500A4.500 4.500 0 0 1 13.250 10M13.250 10L11.600 9M13.250 10L14.300 8.350" stroke="currentColor" stroke-linejoin="round" stroke-linecap="round" fill="none"/>"#,
};

#[cfg(test)]
mod tests {
    use super::*;

    fn samples() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("samples")
    }

    fn of(name: &str) -> About {
        read(&samples().join(name), &extension(name)).unwrap_or_else(|e| panic!("{name}: {e}")).1
    }

    #[test]
    #[cfg_attr(not(target_os = "macos"), ignore = "later: 3D models")]
    fn models_have_their_shapes() {
        for (name, triangles, size, unit, upright) in [
            ("cube.stl", 12, [20.0, 20.0, 20.0], "", false),
            ("cube.obj", 12, [2.0, 2.0, 2.0], "", true),
            ("cube.ply", 12, [2.0, 2.0, 2.0], "", false),
            ("cube.3mf", 24, [50.0, 20.0, 20.0], "mm", false),
            ("robot.glb", 36, [1.0, 2.0, 1.0], "m", true),
        ] {
            let a = of(name);
            assert_eq!((a.facts.triangles, &*a.unit, a.upright), (triangles, unit, upright), "{name}");
            for (is, wants) in a.facts.size.iter().zip(size) {
                assert!((is - wants).abs() < 0.01, "{name}: {:?}", a.facts.size);
            }
        }
        let robot = of("robot.glb");
        assert_eq!((robot.clips, robot.facts.materials), (vec!["Wave".to_owned(), "Turn".to_owned()], 2));
    }

    /// Only our own readers. Apple's may crash, which is why they run elsewhere.
    #[test]
    #[cfg_attr(not(target_os = "macos"), ignore = "later: 3D models")]
    fn damaged_models_end_in_a_message() {
        let dir = env::temp_dir().join(format!("abplus-models-{}", process::id()));
        fs::create_dir_all(&dir).unwrap();
        for name in ["robot.glb", "cube.3mf", "cube.stl"] {
            let whole = fs::read(samples().join(name)).unwrap();
            for n in 0..60 {
                let mut bad = whole.clone();
                if n < 12 {
                    bad.truncate(whole.len() * n / 12)
                } else {
                    bad.iter_mut().skip(n).step_by(61 + n * 13).for_each(|b| *b ^= 0x15)
                }
                let path = dir.join(name);
                fs::write(&path, bad).unwrap();
                if let Err(e) = read(&path, &extension(name)) {
                    assert!(e.starts_with("This model"), "{e}");
                }
            }
        }
        let solid = "solid a\nfacet normal 0 0 0\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1e0 nan\nendloop\nendfacet\nfacet\nvertex 1";
        fs::write(dir.join("a.stl"), solid).unwrap();
        assert_eq!(read(&dir.join("a.stl"), "stl").unwrap().1.facts.triangles, 1);
        let gltf = |text: &str| {
            fs::write(dir.join("a.gltf"), text).unwrap();
            read(&dir.join("a.gltf"), "gltf").map(|r| r.1.facts.triangles)
        };
        let packed = |bytes: &str, mode: &str| {
            format!(
                r#"{{"nodes":[{{"mesh":0}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],"accessors":[{{"bufferView":0,"count":3,"type":"VEC3","componentType":5126}}],"bufferViews":[{{"buffer":0,"byteLength":36,"byteStride":12,"extensions":{{"EXT_meshopt_compression":{{"buffer":0,"byteLength":40,"byteStride":12,"count":3,"mode":"{mode}"}}}}}}],"buffers":[{{"uri":"data:;base64,{bytes}"}}]}}"#
            )
        };
        for (first, mode) in [("oP", "ATTRIBUTES"), ("oA", "ATTRIBUTES"), ("4f", "TRIANGLES"), ("0f", "INDICES"), ("AA", "")] {
            let _ = gltf(&packed(&format!("{first}{}", "//8/".repeat(13)), mode));
        }
        for bad in [
            "{}",
            "[]",
            r#"{"nodes":[{"children":[0]}]}"#,
            r#"{"nodes":[{"mesh":0}],"meshes":[{"primitives":[{"attributes":{"POSITION":9}}]}]}"#,
            r#"{"nodes":[{"mesh":0}],"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],"accessors":[{"count":1e18,"type":"VEC3","componentType":5126}]}"#,
            r#"{"buffers":[{"uri":"../../../../etc/passwd"}],"bufferViews":[{"buffer":0,"byteLength":36}],"nodes":[{"mesh":0}],"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],"accessors":[{"bufferView":0,"count":3,"type":"VEC3","componentType":5126}]}"#,
        ] {
            assert!(gltf(bad).is_err(), "{bad}");
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
