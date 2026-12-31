//! Goes through a folder and searches its files, on several threads. Plain text comes first, and what needs a reader waits until
//! nothing else is left, so that the first results show at once.

use std::collections::VecDeque;
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use regex::{RegexSet, RegexSetBuilder};

use super::ignore::{self, Layer};
use super::matcher::{Matcher, Query};
use super::read::{self, Hit, How, Sink, Trouble};
use crate::checkouts::PRIVATE;
use crate::compare::folders::in_cloud;
use crate::finder::{SKIP, is_bundle};
use crate::load::file_name;
use crate::{access, system};

/// Readers can need much memory, so only a few run at once.
const READERS: usize = 3;
/// A thread takes this many small files at a time.
const TAKEN: usize = 16;
/// Results are handed over this often.
const EVERY: Duration = Duration::from_millis(80);
/// The same for what other apps keep. Nobody looks for files there.
const OF_APPS: [&str; 2] = ["Library", ".Trash"];
/// Disks, and what the system makes up.
const SYSTEM: [&str; 6] = ["/Volumes", "/System/Volumes", "/dev", "/proc", "/sys", "/Network"];

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Kinds {
    #[default]
    All,
    Text,
    Documents,
    Tables,
    Archives,
    Pictures,
}

impl Kinds {
    pub const ALL: [(Kinds, &str); 6] = [
        (Kinds::All, "All files"),
        (Kinds::Text, "Text and code"),
        (Kinds::Documents, "Documents"),
        (Kinds::Tables, "Tables"),
        (Kinds::Archives, "Archives"),
        (Kinds::Pictures, "Pictures"),
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Text => "text",
            Self::Documents => "documents",
            Self::Tables => "tables",
            Self::Archives => "archives",
            Self::Pictures => "pictures",
        }
    }

    fn has(self, how: How) -> bool {
        let kind = match how {
            How::Text | How::Wide | How::Packed | How::Values => Kinds::Text,
            How::Pdf | How::Office | How::Book | How::Notebook | How::Web => Kinds::Documents,
            How::Table => Kinds::Tables,
            How::Archive => Kinds::Archives,
            How::Picture => Kinds::Pictures,
            How::Nothing => return self == Kinds::All,
        };
        self == Kinds::All || self == kind
    }
}

/// Which files are searched.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Which {
    pub kinds: Kinds,
    /// Endings and names, such as `rs, *.md, !tests`.
    pub only: String,
    pub hidden: bool,
    /// Also what `.gitignore` names, and what builds make.
    pub ignored: bool,
    pub rules: Option<super::smart::Rules>,
}

/// `Which::only`, read.
struct Names {
    only: Option<RegexSet>,
    but: Option<RegexSet>,
}

impl Names {
    fn new(text: &str) -> Result<Names, String> {
        let (mut only, mut but) = (Vec::new(), Vec::new());
        for part in text.split([',', ' ', ';']).filter(|p| !p.is_empty()) {
            let (part, not) = part.strip_prefix('!').map_or((part, false), |p| (p, true));
            let name = part.trim_start_matches("./").trim_matches('/');
            if name.is_empty() {
                continue;
            }
            let deep = part.contains('/') || not;
            let ending = !name.contains(['*', '?', '/']);
            let bare = if ending { name.trim_start_matches('.') } else { name };
            let start = if ending { r"(?:[^/]*\.)?" } else { "" };
            // A name is also that of a folder, with all that is in it.
            let pattern = format!("(?:^|/){start}{}{}$", ignore::glob(bare), if deep { "(?:/.*)?" } else { "" });
            if not { but.push(pattern) } else { only.push(pattern) }
        }
        let set = |all: Vec<String>| {
            let set = RegexSetBuilder::new(&all).case_insensitive(true).build().map_err(|_| "This list of files can't be read.".to_owned());
            if all.is_empty() { Ok(None) } else { set.map(Some) }
        };
        Ok(Names { only: set(only)?, but: set(but)? })
    }

    fn leaves_out(&self, within: &str) -> bool {
        self.but.as_ref().is_some_and(|b| b.is_match(within))
    }

    fn takes(&self, within: &str) -> bool {
        self.only.as_ref().is_none_or(|o| o.is_match(within)) && !self.leaves_out(within)
    }
}

/// Which names under `folder` `which` lets through.
pub fn takes(folder: &Path, which: &Which) -> Result<impl Fn(&Path) -> bool + use<>, String> {
    let (names, folder) = (Names::new(&which.only)?, folder.to_owned());
    Ok(move |path: &Path| names.takes(&path.strip_prefix(&folder).unwrap_or(path).to_string_lossy()))
}

#[derive(Debug)]
pub struct Results {
    pub path: PathBuf,
    pub hits: Vec<Hit>,
    pub size: Option<u64>,
    /// With those that were not kept.
    pub count: u64,
}

/// How far a search is, and what it left out.
#[derive(Default, Debug)]
pub struct Tally {
    pub searched: AtomicUsize,
    pub no_text: AtomicUsize,
    pub large: AtomicUsize,
    pub locked: AtomicUsize,
    pub unreadable: AtomicUsize,
    pub cloud: AtomicUsize,
    /// Files that were searched in part.
    pub partly: AtomicUsize,
    pub folders: AtomicUsize,
    /// Folders that macOS would ask about, and other disks.
    pub guarded: Mutex<Vec<PathBuf>>,
    pub matches: AtomicU64,
    pub files: AtomicUsize,
    /// Results that were kept.
    pub kept: AtomicUsize,
    /// It ended because there were too many.
    pub cut: AtomicBool,
}

#[derive(Clone, Copy)]
pub struct Limits {
    /// Results in all.
    pub all: usize,
    /// Results kept of one file.
    pub file: usize,
}

#[derive(Default)]
struct Jobs {
    folders: VecDeque<(PathBuf, Layer)>,
    files: VecDeque<PathBuf>,
    /// For readers.
    later: VecDeque<(PathBuf, How)>,
    /// Threads that are at work, and those of them that run a reader.
    busy: usize,
    reading: usize,
}

enum Job {
    Folder(PathBuf, Layer),
    Files(Vec<PathBuf>),
    Read(PathBuf, How),
}

struct Search<'a> {
    root: &'a Path,
    now: std::time::SystemTime,
    disk: Option<u64>,
    full: bool,
    matcher: Matcher,
    query: &'a Query,
    which: &'a Which,
    names: Names,
    limits: Limits,
    tally: &'a Tally,
    stop: &'a AtomicBool,
    jobs: Mutex<Jobs>,
    more: Condvar,
}

/// Whether a search could begin, and if not, why.
pub fn check(query: &Query, which: &Which) -> Result<(), String> {
    Names::new(&which.only)?;
    Matcher::new(query).map(|_| ())
}

/// Searches the files in `root`, and hands over the results of whole files in groups. A group without
/// any says that it goes on. Returns when it is done, or soon after `stop` is set.
pub fn run(
    root: &Path,
    query: &Query,
    which: &Which,
    limits: Limits,
    tally: &Tally,
    stop: &AtomicBool,
    mut tell: impl FnMut(Vec<Results>),
) -> Result<(), String> {
    let (matcher, names) = (Matcher::new(query)?, Names::new(&which.only)?);
    let data = fs::metadata(root).map_err(|e| format!("{} can't be read: {e}", file_name(root)))?;
    if !data.is_dir() {
        return Err(format!("{} is not a folder", file_name(root)));
    }
    let around = if which.ignored { None } else { ignore::around(root) };
    let jobs = Jobs { folders: VecDeque::from([(root.to_owned(), around)]), ..Jobs::default() };
    let search = Search {
        now: std::time::SystemTime::now(),
        root,
        disk: disk(&data),
        full: access::is_full(),
        matcher,
        query,
        which,
        names,
        limits,
        tally,
        stop,
        jobs: Mutex::new(jobs),
        more: Condvar::new(),
    };
    let (send, receive) = channel();
    thread::scope(|s| {
        for _ in 0..thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 12) {
            let (send, search) = (send.clone(), &search);
            s.spawn(move || search.work(&send));
        }
        drop(send);
        let mut group = Vec::new();
        let (start, mut last) = (Instant::now(), None::<Instant>);
        loop {
            let got = receive.recv_timeout(EVERY);
            let done = matches!(got, Err(RecvTimeoutError::Disconnected));
            group.extend(got.ok());
            // The first ones don't wait.
            let quiet = last.map_or(start.elapsed(), |l| l.elapsed()) >= Duration::from_millis(300);
            if (!group.is_empty() && (done || last.is_none_or(|l| l.elapsed() >= EVERY))) || quiet {
                tell(std::mem::take(&mut group));
                last = Some(Instant::now());
            }
            if done {
                return;
            }
        }
    });
    Ok(())
}

impl Search<'_> {
    fn ended(&self) -> bool {
        self.stop.load(Relaxed) || self.tally.cut.load(Relaxed)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Jobs> {
        self.jobs.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn next(&self) -> Option<Job> {
        let mut jobs = self.lock();
        loop {
            if self.ended() {
                return None;
            }
            let job = if !jobs.files.is_empty() {
                let some = jobs.files.len().min(TAKEN);
                Some(Job::Files(jobs.files.drain(..some).collect()))
            } else if let Some((dir, layer)) = jobs.folders.pop_front() {
                Some(Job::Folder(dir, layer))
            } else if jobs.reading < READERS {
                jobs.later.pop_front().map(|(path, how)| Job::Read(path, how))
            } else {
                None
            };
            if let Some(job) = job {
                jobs.busy += 1;
                jobs.reading += usize::from(matches!(job, Job::Read(..)));
                return Some(job);
            }
            if jobs.busy == 0 {
                return None;
            }
            // `stop` is set without a word to this.
            jobs = self.more.wait_timeout(jobs, Duration::from_millis(50)).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    fn work(&self, send: &Sender<Results>) {
        let mut buffer = Vec::new();
        while let Some(job) = self.next() {
            let reading = matches!(job, Job::Read(..));
            // A reader that fails on a damaged file must not take the others with it.
            let done = catch_unwind(AssertUnwindSafe(|| match job {
                Job::Folder(dir, layer) => self.list(&dir, &layer),
                Job::Files(paths) => {
                    for path in paths {
                        if self.ended() {
                            return;
                        }
                        self.file(&path, None, &mut buffer, send);
                    }
                }
                Job::Read(path, how) => self.file(&path, Some(how), &mut buffer, send),
            }));
            if done.is_err() {
                self.tally.unreadable.fetch_add(1, Relaxed);
            }
            // One long line must not keep its room.
            buffer.truncate(1 << 20);
            buffer.shrink_to(1 << 20);
            let mut jobs = self.lock();
            jobs.busy -= 1;
            jobs.reading -= usize::from(reading);
            drop(jobs);
            self.more.notify_all();
        }
        self.more.notify_all();
    }

    fn within(&self, path: &Path) -> String {
        let within = path.strip_prefix(self.root).unwrap_or(path).to_string_lossy();
        if cfg!(windows) { within.replace('\\', "/") } else { within.into_owned() }
    }

    fn list(&self, dir: &Path, outer: &Layer) {
        // Listing a folder that is only in iCloud would download its list.
        let Ok(data) = dir.symlink_metadata() else { return };
        if dir != self.root {
            if in_cloud(&data) {
                self.tally.cloud.fetch_add(1, Relaxed);
                return;
            }
            if disk(&data) != self.disk {
                return self.guard(dir);
            }
        }
        let Ok(entries) = fs::read_dir(dir) else {
            self.tally.unreadable.fetch_add(1, Relaxed);
            return;
        };
        self.tally.folders.fetch_add(1, Relaxed);
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        let ignored = self.which.ignored;
        // Rust's builds put a marker in the folders they make.
        if !ignored && dir != self.root && entries.iter().any(|e| e.file_name() == "CACHEDIR.TAG") {
            return;
        }
        let layer = if ignored { None } else { ignore::enter(dir, outer) };
        let cargo = entries.iter().any(|e| e.file_name() == "Cargo.toml");
        let (mut folders, mut files, mut later) = (Vec::new(), Vec::new(), Vec::new());
        for e in entries {
            let (name, path) = (e.file_name(), e.path());
            let name = name.to_string_lossy();
            // A link can lead out of the folder, or in a circle.
            let Ok(kind) = e.file_type() else { continue };
            if name == ".git" || name == ".DS_Store" || (!self.which.hidden && name.starts_with('.')) {
                continue;
            }
            if kind.is_dir() {
                let made = SKIP.contains(&&*name) || (name == "target" && cargo) || is_bundle(&path);
                if (!ignored && (made || ignore::names(&layer, &path, true))) || self.names.leaves_out(&self.within(&path)) {
                    continue;
                }
                if guarded(&path, self.root, &system::home(), self.full) {
                    self.guard(&path);
                    continue;
                }
                folders.push((path, layer.clone()));
            } else if kind.is_file() {
                let how = read::how(&name);
                if !self.which.kinds.has(how) || !self.names.takes(&self.within(&path)) || (!ignored && ignore::names(&layer, &path, false)) {
                    continue;
                }
                match how {
                    _ if self.which.rules.is_some() && self.query.text.is_empty() => files.push(path),
                    How::Picture if !self.which.rules.is_some_and(|r| r.ocr) => _ = self.tally.no_text.fetch_add(1, Relaxed),
                    How::Text => files.push(path),
                    How::Nothing => _ = self.tally.no_text.fetch_add(1, Relaxed),
                    how => later.push((path, how)),
                }
            }
        }
        let mut jobs = self.lock();
        jobs.folders.extend(folders);
        jobs.files.extend(files);
        jobs.later.extend(later);
        drop(jobs);
        self.more.notify_all();
    }

    fn guard(&self, dir: &Path) {
        self.tally.guarded.lock().unwrap_or_else(|e| e.into_inner()).push(dir.to_owned());
    }

    fn file(&self, path: &Path, how: Option<How>, buffer: &mut Vec<u8>, send: &Sender<Results>) {
        let t = self.tally;
        let kept = || {
            let enough = t.kept.fetch_add(1, Relaxed) + 1 >= self.limits.all;
            t.cut.fetch_or(enough, Relaxed);
            !enough
        };
        let size = if let Some(rules) = self.which.rules {
            let Ok(data) = path.symlink_metadata() else {
                t.unreadable.fetch_add(1, Relaxed);
                return;
            };
            if !data.is_file() || disk(&data) != self.disk || !rules.accepts(&data, self.now) {
                return;
            }
            if self.query.text.is_empty() {
                if t.kept.fetch_add(1, Relaxed) < self.limits.all {
                    t.files.fetch_add(1, Relaxed);
                    t.searched.fetch_add(1, Relaxed);
                    let _ = send.send(Results { path: path.to_owned(), size: Some(data.len()), hits: Vec::new(), count: 0 });
                } else {
                    t.cut.store(true, Relaxed);
                }
                return;
            }
            Some(data.len())
        } else {
            None
        };
        let stop = || self.ended();
        let more = || kept() && size.is_none();
        let mut sink = Sink::new(&self.matcher, self.query, self.limits.file, &more, &stop);
        sink.ocr = self.which.rules.is_some_and(|r| r.ocr) && crate::details::words::AVAILABLE;
        let done = match how {
            None => match read::text(path, buffer, &mut sink) {
                Ok(Some(How::Nothing)) => Err(Trouble::NoText),
                Ok(Some(how)) if !self.which.kinds.has(how) => return,
                Ok(Some(how)) => {
                    self.lock().later.push_back((path.to_owned(), how));
                    return;
                }
                Ok(None) => Ok(()),
                Err(e) => Err(e),
            },
            Some(how) => read::special(path, how, &mut sink),
        };
        let one = |n: &AtomicUsize| _ = n.fetch_add(1, Relaxed);
        match done {
            Ok(()) => one(&t.searched),
            Err(Trouble::NoText) => one(&t.no_text),
            Err(Trouble::TooLarge) => one(&t.large),
            Err(Trouble::Locked) => one(&t.locked),
            Err(Trouble::Unreadable) => one(&t.unreadable),
            Err(Trouble::Cloud) => one(&t.cloud),
            Err(Trouble::Stopped) if size.is_some() && sink.count > 0 => one(&t.searched),
            Err(Trouble::Stopped) => {}
        }
        if sink.partly {
            one(&t.partly);
        }
        if sink.count > 0 {
            one(&t.files);
            t.matches.fetch_add(sink.count, Relaxed);
            let _ = send.send(Results { path: path.to_owned(), hits: sink.hits, count: sink.count, size });
        }
    }
}

/// Whether the person has to choose a folder before it is searched. Being in it already is as good as that.
fn guarded(dir: &Path, root: &Path, home: &Path, full: bool) -> bool {
    if root.starts_with(dir) {
        return false;
    }
    let name = |all: &[&str], d: &Path| d.file_name().is_some_and(|n| all.iter().any(|a| n == *a));
    if SYSTEM.iter().any(|s| dir == Path::new(s)) {
        return true;
    }
    match dir.parent() {
        Some(up) if up == home => name(&OF_APPS, dir) || (!full && name(&PRIVATE, dir)),
        // The folder of the settings has much that is not private, so it can be searched when it is chosen.
        Some(up) if up == home.join("Library") => {
            !full && name(&["Containers", "Group Containers", "Mobile Documents", "Mail", "Messages", "Safari", "Calendars", "CloudStorage"], dir)
        }
        _ => false,
    }
}

#[cfg(unix)]
fn disk(data: &fs::Metadata) -> Option<u64> {
    Some(std::os::unix::fs::MetadataExt::dev(data))
}

#[cfg(not(unix))]
fn disk(_: &fs::Metadata) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_folders_have_to_be_chosen() {
        let home = Path::new("/Users/me");
        let is = |dir: &str, root: &str, full| guarded(&home.join(dir), &home.join(root), home, full);
        assert!(is("Documents", "", false) && is("Library", "", true) && is("Library/Mail", "Library", false));
        assert!(!is("Documents", "", true) && !is("Work", "", false));
        assert!(!is("Documents", "Documents", false) && !is("Documents/Desktop", "Documents", false));
        assert!(!is("Library/Mail", "Library/Mail/V10", false) && !is("Library/Fonts", "Library", false));
        assert!(guarded(Path::new("/Volumes"), Path::new("/"), home, true));
        assert!(!guarded(Path::new("/Volumes"), Path::new("/Volumes/Disk"), home, false));
    }
}
