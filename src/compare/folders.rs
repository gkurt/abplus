//! What differs between two folders. Names and sizes are known at once. Files of the same size have to be read, which can take
//! long, so `read` does that while the list is on screen.

use std::ffi::OsString;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read};
use std::os::macos::fs::MetadataExt as _;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::thread;
use std::time::{Duration, Instant};

use super::diff::{Found, How, Row, Table, TableColumn, What};
use crate::view::thousands;

/// In both folders together.
const MOST: usize = 500_000;
/// What Finder and Git keep for themselves.
const OWN: [&str; 2] = [".git", ".DS_Store"];

pub fn find(a: &Path, b: &Path) -> Result<Found, String> {
    let whole = |p: &Path| fs::canonicalize(p).map_err(|e| format!("{} can't be read: {e}", p.display()));
    let mut walk = Walk { left: MOST, git: false, table: Table::default(), pending: Vec::new() };
    let column = |name: &str, i, numeric| TableColumn { name: name.into(), left: Some(i), right: Some(i), numeric };
    walk.table.columns = vec![column("Name", 0, false), column("Size", 1, true), column("Modified", 2, false)];
    let same = whole(a)? == whole(b)?;
    if !same {
        let list = |w: &mut Walk, p: &Path| w.list(p)?.ok_or_else(|| format!("{} can't be read", p.display()));
        let (l, r) = (list(&mut walk, a)?, list(&mut walk, b)?);
        walk.both([a, b], Path::new(""), l, r)?;
    }
    walk.table.count();
    let mut note = "Double-click a file to compare its contents".to_owned();
    if walk.git {
        note += ". .git folders are left out";
    }
    let what = What::Table(walk.table);
    Ok(Found { how: How::Folders, ways: vec![How::Folders], sheets: Vec::new(), sheet: 0, same, note, what, pending: walk.pending })
}

struct Entry {
    name: OsString,
    data: Metadata,
}

struct Walk {
    /// How many more files there can be.
    left: usize,
    git: bool,
    table: Table,
    pending: Vec<u32>,
}

impl Walk {
    /// What is in a folder, or nothing when it can't be read.
    fn list(&mut self, dir: &Path) -> Result<Option<Vec<Entry>>, String> {
        let Ok(entries) = fs::read_dir(dir) else { return Ok(None) };
        let mut out = Vec::new();
        for entry in entries {
            let Ok(entry) = entry else { return Ok(None) };
            let name = entry.file_name();
            if OWN.iter().any(|o| name == *o) {
                self.git |= name == OWN[0];
                continue;
            }
            self.left =
                self.left.checked_sub(1).ok_or_else(|| format!("There are more than {} files, which is too many to compare", thousands(MOST)))?;
            // A file that goes away meanwhile was not there.
            if let Ok(data) = entry.metadata() {
                out.push(Entry { name, data });
            }
        }
        out.sort_by_cached_key(|e| order(&e.name));
        Ok(Some(out))
    }

    /// The size of all files in a folder.
    fn size(&mut self, dir: &Path) -> Result<u64, String> {
        let mut sum = 0u64;
        let mut folders = vec![dir.to_owned()];
        while let Some(dir) = folders.pop() {
            for e in self.list(&dir)?.unwrap_or_default() {
                if e.data.is_dir() { folders.push(dir.join(e.name)) } else { sum = sum.saturating_add(e.data.len()) }
            }
        }
        Ok(sum)
    }

    fn put(&mut self, right: bool, path: &Path, data: &Metadata, size: u64) -> u32 {
        let mut name = path.to_string_lossy().into_owned();
        if data.is_dir() {
            name.push('/');
        }
        let time = data.mtime();
        let time = crate::archive::date(time.saturating_add(crate::archive::to_local(time)));
        let rows = if right { &mut self.table.right } else { &mut self.table.left };
        rows.push(vec![name, thousands(usize::try_from(size).unwrap_or(usize::MAX)), time]);
        rows.len() as u32 - 1
    }

    fn one(&mut self, root: &Path, right: bool, within: &Path, e: &Entry) -> Result<(), String> {
        let path = within.join(&e.name);
        let size = if e.data.is_dir() { self.size(&root.join(&path))? } else { e.data.len() };
        let row = self.put(right, &path, &e.data, size);
        self.table.rows.push(if right { Row::Right(row) } else { Row::Left(row) });
        Ok(())
    }

    fn both(&mut self, roots: [&Path; 2], within: &Path, left: Vec<Entry>, right: Vec<Entry>) -> Result<(), String> {
        let (mut left, mut right) = (left.into_iter().peekable(), right.into_iter().peekable());
        loop {
            let next = match (left.peek(), right.peek()) {
                (Some(l), Some(r)) => order(&l.name).cmp(&order(&r.name)),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => return Ok(()),
            };
            let l = if next.is_le() { left.next() } else { None };
            let r = if next.is_ge() { right.next() } else { None };
            match (l, r) {
                (Some(l), Some(r)) => self.pair(roots, within, &l, &r)?,
                (Some(l), None) => self.one(roots[0], false, within, &l)?,
                (None, Some(r)) => self.one(roots[1], true, within, &r)?,
                (None, None) => {}
            }
        }
    }

    fn pair(&mut self, roots: [&Path; 2], within: &Path, l: &Entry, r: &Entry) -> Result<(), String> {
        let path = within.join(&l.name);
        let (a, b) = (l.data.file_type(), r.data.file_type());
        let full = roots.map(|root| root.join(&path));
        let mut pending = false;
        let make: fn(u32, u32) -> Row = if a.is_dir() && b.is_dir() {
            if let (Some(l), Some(r)) = (self.list(&full[0])?, self.list(&full[1])?) {
                return self.both(roots, &path, l, r);
            }
            Row::Unread
        } else if a.is_symlink() && b.is_symlink() {
            // Where a link leads can be outside the folder, so only the links are compared.
            match (fs::read_link(&full[0]), fs::read_link(&full[1])) {
                (Ok(a), Ok(b)) if a == b => Row::Same,
                (Ok(_), Ok(_)) => Row::Changed,
                _ => Row::Unread,
            }
        } else if a != b {
            self.one(roots[0], false, within, l)?;
            return self.one(roots[1], true, within, r);
        } else if !a.is_file() {
            Row::Unread
        } else if l.data.len() != r.data.len() {
            Row::Changed
        } else if (l.data.dev(), l.data.ino()) == (r.data.dev(), r.data.ino()) {
            Row::Same
        } else if in_cloud(&l.data) || in_cloud(&r.data) {
            Row::Unread
        } else {
            pending = l.data.len() > 0;
            Row::Same
        };
        let (x, y) = (self.put(false, &path, &l.data, l.data.len()), self.put(true, &path, &r.data, r.data.len()));
        if pending {
            self.pending.push(self.table.rows.len() as u32);
        }
        self.table.rows.push(make(x, y));
        Ok(())
    }
}

/// As Finder lists them: capitals beside small letters.
fn order(name: &OsString) -> (String, OsString) {
    (name.to_string_lossy().to_lowercase(), name.clone())
}

/// Reading a file that is only in iCloud would download it.
pub fn in_cloud(data: &Metadata) -> bool {
    const SF_DATALESS: u32 = 0x4000_0000;
    data.st_flags() & SF_DATALESS != 0
}

/// Reads pairs of files, and tells about them in groups: whether each pair is the same, or nothing when it can't be read.
/// `files` has the row and the path within both folders.
pub fn read(roots: &[PathBuf; 2], files: &[(u32, PathBuf)], stop: &AtomicBool, mut tell: impl FnMut(Vec<(u32, Option<bool>)>)) {
    const THREADS: usize = 4;
    const EVERY: Duration = Duration::from_millis(250);
    let (next, (send, receive)) = (AtomicUsize::new(0), channel());
    thread::scope(|s| {
        for _ in 0..THREADS {
            let (send, next) = (send.clone(), &next);
            s.spawn(move || {
                let mut room = (vec![0; 256 << 10], vec![0; 256 << 10]);
                while let Some((row, path)) = files.get(next.fetch_add(1, Ordering::Relaxed)).filter(|_| !stop.load(Ordering::Relaxed)) {
                    let _ = send.send((*row, same(&roots[0].join(path), &roots[1].join(path), &mut room, stop)));
                }
            });
        }
        drop(send);
        let (mut group, mut last) = (Vec::new(), Instant::now());
        loop {
            let got = receive.recv_timeout(EVERY);
            let done = matches!(got, Err(RecvTimeoutError::Disconnected));
            group.extend(got.ok());
            if !group.is_empty() && (done || last.elapsed() >= EVERY) {
                tell(std::mem::take(&mut group));
                last = Instant::now();
            }
            if done {
                return;
            }
        }
    });
}

/// Opens a plain file. It may have become a link or a pipe since it was listed, and a pipe would never end.
pub fn open_plain(path: &Path) -> io::Result<File> {
    const O_NONBLOCK: i32 = 0x4;
    const O_NOFOLLOW: i32 = 0x100;
    let file = OpenOptions::new().read(true).custom_flags(O_NONBLOCK | O_NOFOLLOW).open(path)?;
    if file.metadata()?.is_file() { Ok(file) } else { Err(io::ErrorKind::InvalidInput.into()) }
}

fn same(a: &Path, b: &Path, room: &mut (Vec<u8>, Vec<u8>), stop: &AtomicBool) -> Option<bool> {
    let fill = |file: &mut File, room: &mut [u8]| {
        let mut n = 0;
        while n < room.len() {
            match file.read(&mut room[n..]) {
                Ok(0) => break,
                Ok(more) => n += more,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return None,
            }
        }
        Some(n)
    };
    let (mut a, mut b) = (open_plain(a).ok()?, open_plain(b).ok()?);
    while !stop.load(Ordering::Relaxed) {
        let (x, y) = (fill(&mut a, &mut room.0)?, fill(&mut b, &mut room.1)?);
        if room.0[..x] != room.1[..y] {
            return Some(false);
        }
        if x == 0 {
            return Some(true);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;
    use crate::convert::Folder;

    /// Both folders, read to the end: the mark and name of each row.
    fn rows(a: &Path, b: &Path) -> (Vec<String>, Found) {
        let mut found = find(a, b).unwrap();
        let What::Table(t) = &mut found.what else { panic!() };
        let files: Vec<_> = found.pending.iter().map(|r| (*r, t.cell(t.rows[*r as usize], 0, false).unwrap().into())).collect();
        read(&[a.to_owned(), b.to_owned()], &files, &AtomicBool::new(false), |g| t.told(&g));
        let named = |r: &Row| {
            let (mark, right) = match r {
                Row::Same(..) => ('=', true),
                Row::Changed(..) => ('≠', true),
                Row::Left(_) => ('-', false),
                Row::Right(_) => ('+', true),
                Row::Unread(..) => ('?', true),
            };
            format!("{mark}{}", t.cell(*r, 0, right).unwrap())
        };
        (t.rows.iter().map(named).collect(), found)
    }

    #[test]
    fn folders_are_compared_by_what_is_in_them() {
        let f = Folder::new(&env::temp_dir()).unwrap();
        let (a, b) = (f.path().join("a"), f.path().join("b"));
        let put = |root: &Path, name: &str, text: &str| {
            fs::create_dir_all(root.join(name).parent().unwrap()).unwrap();
            fs::write(root.join(name), text).unwrap();
        };
        for root in [&a, &b] {
            put(root, "same.txt", "one");
            put(root, "empty", "");
            put(root, "sub/deep/same", "x");
            put(root, ".git/config", &root.to_string_lossy());
            put(root, ".DS_Store", &root.to_string_lossy());
            put(root, "locked/x", "x");
        }
        put(&a, "Size", "one");
        put(&b, "Size", "three");
        put(&a, "sub/text", "one");
        put(&b, "sub/text", "two");
        put(&a, "gone/1/2", "12345");
        put(&a, "gone/3", "1");
        put(&b, "new.txt", "new");
        put(&a, "kind", "a file");
        put(&b, "kind/file", "a folder");
        symlink("same.txt", a.join("link")).unwrap();
        symlink("empty", b.join("link")).unwrap();
        // A link in a circle, and a pipe that nobody writes to.
        for root in [&a, &b] {
            symlink(".", root.join("circle")).unwrap();
            assert!(std::process::Command::new("/usr/bin/mkfifo").arg(root.join("pipe")).status().unwrap().success());
        }
        fs::set_permissions(b.join("locked"), fs::Permissions::from_mode(0o0)).unwrap();
        let (got, found) = rows(&a, &b);
        fs::set_permissions(b.join("locked"), fs::Permissions::from_mode(0o755)).unwrap();
        let want = [
            "=circle",
            "=empty",
            "-gone/",
            "-kind",
            "+kind/",
            "≠link",
            "?locked/",
            "+new.txt",
            "?pipe",
            "=same.txt",
            "≠Size",
            "=sub/deep/same",
            "≠sub/text",
        ];
        assert_eq!(got, want);
        let What::Table(t) = &found.what else { panic!() };
        assert_eq!((t.counts, t.unread), ([3, 2, 2], 2));
        assert_eq!(t.cell(t.rows[2], 1, false), Some("6"));
        assert!(found.note.contains(".git"));
        assert!(!found.same && find(&a, &a).unwrap().same);
        assert!(find(&a, &a.join("nothing")).is_err());
    }

    #[test]
    fn reading_stops_when_asked() {
        let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples");
        let files = [(0, PathBuf::from("people.csv")), (1, "notes.md".into())];
        let mut told = 0;
        read(&[samples.clone(), samples], &files, &AtomicBool::new(true), |g| told += g.len());
        assert_eq!(told, 0);
    }
}
