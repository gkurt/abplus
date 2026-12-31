//! Notices when an open file, or a folder in the side panel, has changed on disk.
//!
//! A thread looks at them twice a second. That works the same on network volumes, and for programs that replace a file
//! rather than write into it.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, Once};
use std::thread;
use std::time::{Duration, Instant};

use crate::pane::PaneId;
use crate::viewer::Viewer;
use crate::window::WinId;
use crate::{APP, State, git, system};

const EVERY: Duration = Duration::from_millis(500);

/// What tells one state of a file from another. `None` when there is no such file.
pub type Stamp = Option<(u64, u64, i64, i64)>;

pub fn stamp(path: &Path) -> Stamp {
    fs::metadata(path).ok().map(|m| system::stamp(&m))
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Who {
    Pane(PaneId),
    Folder(WinId),
}

struct Watched {
    path: PathBuf,
    stamp: Stamp,
    /// A file that takes long to read is read again less often, or a busy log would keep a worker going all the time.
    pause: Duration,
    next: Instant,
}

static WATCHED: Mutex<Option<HashMap<(Who, PathBuf), Watched>>> = Mutex::new(None);

/// What has changed since the last look.
fn changes(all: &mut HashMap<(Who, PathBuf), Watched>, now: Instant) -> Vec<(Who, PathBuf)> {
    let mut out = Vec::new();
    for ((who, _), w) in all.iter_mut().filter(|(_, w)| now >= w.next) {
        let is = stamp(&w.path);
        if is != w.stamp {
            w.stamp = is;
            w.next = now + w.pause;
            out.push((*who, w.path.clone()));
        }
    }
    out
}

// A folder stamp misses changes below the first level. Wake the app for
// periodic searches only while a saved Smart Folder is on screen.
static SMART_VISIBLE: AtomicBool = AtomicBool::new(false);
pub fn smart_visible(on: bool) {
    SMART_VISIBLE.store(on, Relaxed);
}

fn look() {
    let mut refresh = Instant::now();
    loop {
        thread::sleep(EVERY);
        // The files are looked at without the lock, because a lost network volume can take long to answer.
        let Some(mut all) = WATCHED.lock().unwrap().take() else { continue };
        let found = changes(&mut all, Instant::now());
        let mut now = WATCHED.lock().unwrap();
        // What was put in meanwhile is newer.
        all.extend(now.take().into_iter().flatten());
        *now = Some(all);
        drop(now);
        if SMART_VISIBLE.load(Relaxed)
            && refresh.elapsed() >= Duration::from_secs(5)
            && let Some(app) = APP.get()
        {
            app.update(|s, _| s.refresh_smart_folders());
            refresh = Instant::now();
        }
        let (false, Some(app)) = (found.is_empty(), APP.get()) else { continue };
        app.update(move |s, _| found.into_iter().for_each(|(who, path)| s.changed_on_disk(who, path)));
    }
}

fn watch(who: Who, path: PathBuf, stamp: Stamp, pause: Duration) {
    static THREAD: Once = Once::new();
    // Headless runs have no app to tell.
    if APP.get().is_none() || cfg!(feature = "tooling") {
        return;
    }
    THREAD.call_once(|| {
        thread::spawn(look);
    });
    let next = Instant::now() + pause;
    WATCHED.lock().unwrap().get_or_insert_default().insert((who, path.clone()), Watched { path, stamp, pause, next });
}

fn forget(who: Who, path: &Path) {
    if let Some(all) = WATCHED.lock().unwrap().as_mut() {
        all.remove(&(who, path.to_owned()));
    }
}

/// `took` is how long the file took to read.
pub fn watch_file(pane: PaneId, path: &Path, stamp: Stamp, took: Duration) {
    watch(Who::Pane(pane), path.to_owned(), stamp, took * 4);
}

pub fn forget_file(id: PaneId, path: &Path) {
    forget(Who::Pane(id), path);
}

pub fn watch_folder(w: WinId, path: &Path) {
    watch(Who::Folder(w), path.to_owned(), stamp(path), Duration::ZERO);
}

impl State {
    fn changed_on_disk(&mut self, who: Who, path: PathBuf) {
        git::look_soon(&path);
        match who {
            Who::Folder(w) if self.win(w).files.open_folders().contains(&path) => self.list(w, path),
            Who::Pane(id) if self.pane(id).is_some_and(|p| p.path() == Some(&path) || p.with.as_ref() == Some(&path)) => self.reload(id),
            _ => forget(who, &path),
        }
    }

    /// Reads a file again and keeps the view of it: the viewer, the search, the order and the place.
    pub fn reload(&mut self, id: PaneId) {
        let Some(p) = self.pane_mut(id).filter(|p| !p.saving) else { return };
        let unsaved = p.unsaved();
        let Some(o) = &mut p.open else { return };
        if !o.path.exists() || p.with.as_ref().is_some_and(|w| !w.exists()) {
            p.stale = Some("This file no longer exists. Its last contents are still shown.".into());
            return;
        }
        if unsaved {
            p.stale = Some("This file has changed on disk. The unsaved edits are kept, and saving asks which version to use.".into());
            return;
        }
        // A player reads from the file as it goes, and starting over would interrupt it.
        if o.viewer == Viewer::Media || o.body.as_mut().is_some_and(|b| b.reload()) {
            return;
        }
        let (path, sheet, viewer) = (o.path.clone(), o.info.sheet, o.viewer);
        self.load_with(id, &path, sheet, Some(viewer), true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_are_noticed_once() {
        let file = std::env::temp_dir().join(format!("abplus-live-{}", std::process::id()));
        fs::write(&file, "a").unwrap();
        let who = Who::Pane(1);
        let start = Instant::now();
        let mut all = HashMap::new();
        let pause = Duration::from_secs(5);
        all.insert((who, file.clone()), Watched { path: file.clone(), stamp: stamp(&file), pause, next: start });
        assert!(changes(&mut all, start).is_empty());
        fs::write(&file, "ab").unwrap();
        assert_eq!(changes(&mut all, start).len(), 1);
        fs::write(&file, "abc").unwrap();
        assert!(changes(&mut all, start).is_empty(), "too soon after the last time");
        assert_eq!(changes(&mut all, start + pause).len(), 1);
        fs::remove_file(&file).unwrap();
        assert_eq!(changes(&mut all, start + pause * 2).len(), 1, "a file that goes away has changed");
        assert!(changes(&mut all, start + pause * 3).is_empty());
    }

    /// A state with `text` open as `name`, in a folder of its own.
    fn opened(name: &str, text: &str) -> (State, PaneId, PathBuf) {
        let dir = std::env::temp_dir().join(format!("abplus-reload-{}-{name}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join(name);
        fs::write(&file, text).unwrap();
        let mut s = State::new();
        let w = s.windows[0].id;
        s.load(w, &file);
        let id = s.focused(w);
        settle(&mut s, id);
        (s, id, file)
    }

    fn settle(s: &mut State, id: PaneId) {
        // A reload shows nothing on the panel, so its answer is waited for by number.
        for _ in 0..500 {
            s.absorb();
            if !s.pane(id).unwrap().busy() && s.settled() {
                return;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("the file was not read");
    }

    #[test]
    fn a_table_that_grows_keeps_its_filter_and_order() {
        let (mut s, id, file) = opened("a.csv", "name,n\nann,1\nbob,2\nanna,3\n");
        let p = s.pane_mut(id).unwrap();
        p.filter = rune::TextEdit::new("ann");
        s.sort_by(id, 1, rune_kit::SortDir::Descending);
        settle(&mut s, id);
        fs::write(&file, "name,n\nann,1\nbob,2\nanna,3\nhannah,9\n").unwrap();
        s.reload(id);
        settle(&mut s, id);
        let p = s.pane(id).unwrap();
        let o = p.open.as_ref().unwrap();
        assert_eq!((o.info.total, o.shown, p.filter.text.to_string()), (4, 3, "ann".into()));
        assert_eq!(o.cell(0, 0).as_deref(), Some("hannah"));

        fs::remove_file(&file).unwrap();
        s.reload(id);
        let p = s.pane(id).unwrap();
        assert!(p.stale.as_ref().is_some_and(|e| e.contains("no longer exists")) && p.open.is_some());
        fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_mapped_file_can_be_cut_short() {
        let file = std::env::temp_dir().join(format!("abplus-cut-{}.log", std::process::id()));
        fs::write(&file, vec![b'x'; 65 << 20]).unwrap();
        let bytes = crate::core::Bytes::read(&file).unwrap();
        fs::write(&file, "").unwrap();
        assert!(bytes.iter().all(|b| *b == b'x'), "reading it would end the app");
        fs::remove_file(&file).unwrap();
    }
}
