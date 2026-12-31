//! Small pictures of files, which macOS draws on two workers for the tiles that were on screen last.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use rune::{Pixels, Waker};

use crate::system::c_path;

const SIDE: usize = 192;
const WORKERS: usize = 2;
/// Each picture takes up to 150 KB.
const MOST: usize = 500;
/// Further ones have left the screen by the time a worker gets to them.
const WAITING: usize = 120;

/// Types where a picture says more than an icon.
const SHOWN: &[&str] = &[
    "3gp", "ai", "avif", "avi", "bmp", "cr2", "cr3", "dae", "dng", "doc", "docx", "epub", "eps", "gif", "heic", "heif", "icns", "ico", "jpeg", "jpg",
    "key", "m4v", "mov", "mp4", "nef", "numbers", "obj", "odp", "odt", "otf", "pages", "pdf", "pgm", "png", "pnm", "ppm", "ppt", "pptx", "psd",
    "rtf", "stl", "svg", "tif", "tiff", "ttf", "usdz", "webp", "xls", "xlsx",
];

/// More of them where AB+ draws them itself. macOS has none of these.
const OURS: &[&str] = if crate::system::IS_MACOS { &[] } else { &["3mf", "glb", "gltf", "otc", "ply", "ttc", "woff", "woff2"] };

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn ab_thumbnail(path: *const std::ffi::c_char, side: usize, rgba: *mut u8, width: *mut usize, height: *mut usize) -> bool;
}

#[cfg(target_os = "linux")]
#[path = "thumbs/linux.rs"]
pub mod native;
#[cfg(windows)]
#[path = "thumbs/windows.rs"]
pub mod native;
#[cfg(not(target_os = "macos"))]
pub use native::*;

/// A file, and when it was changed.
type Key = (PathBuf, i64);

enum Thumb {
    Asked,
    /// macOS has none.
    None,
    Drawn(Pixels),
}

#[derive(Default)]
struct Shared {
    now: Mutex<Now>,
    more: Condvar,
}

#[derive(Default)]
struct Now {
    wanted: Vec<Key>,
    thumbs: HashMap<Key, Thumb>,
    /// How many have been drawn.
    done: u64,
    over: bool,
}

pub struct Thumbs {
    shared: Arc<Shared>,
}

impl Drop for Thumbs {
    fn drop(&mut self) {
        self.shared.now.lock().unwrap().over = true;
        self.shared.more.notify_all();
    }
}

fn draw(path: &Path) -> Option<Pixels> {
    let mut rgba = vec![0; SIDE * SIDE * 4];
    let (mut w, mut h) = (0, 0);
    let path = c_path(path).ok()?;
    // SAFETY: the buffer holds the largest picture that was asked for.
    if !unsafe { ab_thumbnail(path.as_ptr(), SIDE, rgba.as_mut_ptr(), &mut w, &mut h) } {
        return None;
    }
    rgba.truncate(w * h * 4);
    Some(Pixels::from_rgba(w as u32, h as u32, rgba))
}

fn work(shared: &Shared, waker: &Waker) {
    loop {
        let mut now = shared.now.lock().unwrap();
        let key = loop {
            if now.over {
                return;
            }
            match now.wanted.pop() {
                Some(p) => break p,
                None => now = shared.more.wait(now).unwrap(),
            }
        };
        drop(now);
        let thumb = draw(&key.0).map_or(Thumb::None, Thumb::Drawn);
        let mut now = shared.now.lock().unwrap();
        if now.thumbs.len() > MOST {
            now.thumbs.retain(|_, t| matches!(t, Thumb::Asked));
        }
        now.thumbs.insert(key, thumb);
        now.done += 1;
        drop(now);
        waker();
    }
}

impl Thumbs {
    pub fn new(waker: &Waker) -> Thumbs {
        let shared = Arc::<Shared>::default();
        for _ in 0..WORKERS {
            let (shared, waker) = (shared.clone(), waker.clone());
            thread::spawn(move || work(&shared, &waker));
        }
        Thumbs { shared }
    }

    /// The picture of a file, if there is one yet. Otherwise a worker looks for it.
    pub fn get(&self, path: &Path, changed: i64, ending: &str) -> Option<Pixels> {
        if !SHOWN.contains(&ending) && !OURS.contains(&ending) {
            return None;
        }
        let mut now = self.shared.now.lock().unwrap();
        let key = (path.to_owned(), changed);
        match now.thumbs.get(&key) {
            Some(Thumb::Drawn(p)) => return Some(p.clone()),
            Some(_) => return None,
            None => {}
        }
        if now.wanted.len() >= WAITING {
            let late = now.wanted.remove(0);
            now.thumbs.remove(&late);
        }
        now.wanted.push(key.clone());
        now.thumbs.insert(key, Thumb::Asked);
        drop(now);
        self.shared.more.notify_one();
        None
    }

    pub fn done(&self) -> u64 {
        self.shared.now.lock().unwrap().done
    }

    /// No picture is on its way.
    pub fn is_idle(&self) -> bool {
        !self.shared.now.lock().unwrap().thumbs.values().any(|t| matches!(t, Thumb::Asked))
    }
}
