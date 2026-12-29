//! Reads a file so that it can be written back with nothing changed but the edits, and writes it.

use std::ffi::{CString, c_char, c_int, c_void};
use std::fs::{self, File, OpenOptions};
use std::hash::{DefaultHasher, Hasher};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use rune_kit::diff::{DiffOptions, FileDiff, LineKind};

use crate::live::{Stamp, stamp};
use crate::load::file_name;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Encoding {
    Utf8,
    /// UTF-8 with a mark at the start, which Excel writes.
    Utf8Marked,
    Utf16Little,
    Utf16Big,
}

/// What is known of the file on disk, to write it the same way and to notice that someone else has.
#[derive(Clone, Debug, PartialEq)]
pub struct Kept {
    pub path: PathBuf,
    encoding: Encoding,
    stamp: Stamp,
    hash: u64,
}

#[derive(Debug, PartialEq)]
pub enum Trouble {
    /// Another program has changed the file since it was read.
    Changed,
    Failed(String),
}

fn hash(bytes: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    h.write(bytes);
    h.finish()
}

/// The text of a file, without the mark at its start.
pub fn read(path: &Path, most: u64) -> Result<(Kept, String), String> {
    let (kept, bytes) = read_bytes(path, most)?;
    let (encoding, text) = decode(&bytes)?;
    Ok((Kept { encoding, ..kept }, text))
}

/// The bytes of a file as they are.
pub fn read_bytes(path: &Path, most: u64) -> Result<(Kept, Vec<u8>), String> {
    let stamp = stamp(path);
    let size = fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > most {
        return Err(format!("AB+ edits files of up to {} MB here", most >> 20));
    }
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    Ok((Kept { path: path.to_owned(), encoding: Encoding::Utf8, stamp, hash: hash(&bytes) }, bytes))
}

fn decode(bytes: &[u8]) -> Result<(Encoding, String), String> {
    const OTHER: &str = "This file is not in UTF-8 or UTF-16. Saving would change its characters, so it can't be edited";
    let wide = |unit: fn([u8; 2]) -> u16| {
        let (units, rest) = bytes[2..].as_chunks::<2>();
        if !rest.is_empty() {
            return Err(OTHER.to_owned());
        }
        String::from_utf16(&units.iter().map(|u| unit(*u)).collect::<Vec<_>>()).map_err(|_| OTHER.into())
    };
    let (encoding, text) = match bytes {
        [0xff, 0xfe, ..] => (Encoding::Utf16Little, wide(u16::from_le_bytes)?),
        [0xfe, 0xff, ..] => (Encoding::Utf16Big, wide(u16::from_be_bytes)?),
        [0xef, 0xbb, 0xbf, rest @ ..] => (Encoding::Utf8Marked, String::from_utf8(rest.to_vec()).map_err(|_| OTHER)?),
        _ => (Encoding::Utf8, String::from_utf8(bytes.to_vec()).map_err(|_| OTHER)?),
    };
    if text.contains('\0') {
        return Err("This file has data that is not text, so it can't be edited as text".into());
    }
    Ok((encoding, text))
}

fn encode(encoding: Encoding, text: &str) -> Vec<u8> {
    let wide = |mark: [u8; 2], bytes: fn(u16) -> [u8; 2]| mark.into_iter().chain(text.encode_utf16().flat_map(bytes)).collect();
    match encoding {
        Encoding::Utf8 => text.as_bytes().to_vec(),
        Encoding::Utf8Marked => [&[0xef, 0xbb, 0xbf], text.as_bytes()].concat(),
        Encoding::Utf16Little => wide([0xff, 0xfe], u16::to_le_bytes),
        Encoding::Utf16Big => wide([0xfe, 0xff], u16::to_be_bytes),
    }
}

impl Kept {
    pub fn stamp(&self) -> Stamp {
        self.stamp
    }

    /// Both were read from the same bytes.
    pub fn same_bytes(&self, other: &Kept) -> bool {
        (self.hash, self.encoding) == (other.hash, other.encoding)
    }

    /// Writes `text` in place of the file. `over` also when another program has changed it.
    pub fn save(&self, text: &str, over: bool) -> Result<Kept, Trouble> {
        self.save_bytes(&encode(self.encoding, text), over)
    }

    pub fn save_bytes(&self, bytes: &[u8], over: bool) -> Result<Kept, Trouble> {
        let failed = |e: io::Error| Trouble::Failed(format!("{} can't be saved: {e}", file_name(&self.path)));
        // A link stays, and the file it leads to changes.
        let path = fs::canonicalize(&self.path).unwrap_or_else(|_| self.path.clone());
        if !over && stamp(&self.path) != self.stamp {
            match fs::read(&path) {
                Ok(now) if hash(&now) == self.hash => {}
                // It is gone, so there is nothing to lose.
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                _ => return Err(Trouble::Changed),
            }
        }
        write(&path, bytes).map_err(failed)?;
        Ok(Kept { path: self.path.clone(), encoding: self.encoding, stamp: stamp(&self.path), hash: hash(bytes) })
    }
}

unsafe extern "C" {
    fn copyfile(from: *const c_char, to: *const c_char, state: *mut c_void, flags: u32) -> c_int;
    fn access(path: *const c_char, mode: c_int) -> c_int;
}

/// A file that goes when this does, unless it has been moved.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// The new file is written whole beside the old one and then takes its place, so that nothing is lost when the power goes or
/// the disk is full. Tags, permissions and the like are copied.
fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    const W_OK: c_int = 2;
    const COPYFILE_METADATA: u32 = 0b111;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let c = |p: &Path| CString::new(p.as_os_str().as_bytes()).map_err(io::Error::other);
    let there = fs::metadata(path).ok();
    if there.is_some() && unsafe { access(c(path)?.as_ptr(), W_OK) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let folder = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let name = format!(".abplus-save-{}-{}", process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    let new = Scratch(folder.join(name));
    let mine = there.as_ref().map_or(0o644, |m| m.mode() & 0o777);
    let made = OpenOptions::new().write(true).create_new(true).mode(mine & 0o600 | 0o600).open(&new.0);
    // A file with a second name in another folder has to stay the same file. A folder can also refuse new files.
    let file = match made {
        Ok(f) if there.as_ref().is_none_or(|m| m.nlink() == 1) => f,
        Ok(_) => return write_into(path, bytes),
        Err(e) if there.is_some() && matches!(e.kind(), io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem) => {
            return write_into(path, bytes);
        }
        Err(e) => return Err(e),
    };
    fill(file, bytes)?;
    if there.is_some() {
        if unsafe { copyfile(c(path)?.as_ptr(), c(&new.0)?.as_ptr(), std::ptr::null_mut(), COPYFILE_METADATA) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // That copied the old file's date too.
        File::open(&new.0)?.set_modified(SystemTime::now())?;
    } else {
        fs::set_permissions(&new.0, std::os::unix::fs::PermissionsExt::from_mode(mine))?;
    }
    fs::rename(&new.0, path)
}

fn fill(mut file: File, bytes: &[u8]) -> io::Result<()> {
    file.write_all(bytes)?;
    file.sync_all()
}

/// Writes into the file that is there. What was in it is put back when that fails.
fn write_into(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let old = fs::read(path)?;
    let put = |bytes: &[u8]| fill(OpenOptions::new().write(true).truncate(true).open(path)?, bytes);
    put(bytes).inspect_err(|_| _ = put(&old))
}

/// How the lines of a text end. An editor only knows `\n`.
#[derive(Clone, Debug, PartialEq)]
pub enum Endings {
    All(&'static str),
    /// Some one way and some another: the text as it was.
    Mixed(String),
}

/// `text` with every line ending as `\n`, and what they were.
pub fn plain_endings(text: String) -> (String, Endings) {
    let windows = text.matches("\r\n").count();
    let (feeds, returns) = (text.matches('\n').count() - windows, text.matches('\r').count() - windows);
    let endings = match (windows, feeds, returns) {
        (_, 0, 0) if windows > 0 => Endings::All("\r\n"),
        (0, 0, n) if n > 0 => Endings::All("\r"),
        (0, _, 0) => return (text, Endings::All("\n")),
        _ => Endings::Mixed(text.clone()),
    };
    (unify(&text), endings)
}

fn unify(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Each line with its ending.
fn lines(text: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find(['\r', '\n']) {
        let n = if rest[i..].starts_with("\r\n") { 2 } else { 1 };
        out.push((&rest[..i], &rest[i..i + n]));
        rest = &rest[i + n..];
    }
    out.push((rest, ""));
    out
}

impl Endings {
    /// Gives the lines of `text` the endings they had. New lines get the most common one.
    pub fn restore(&self, text: &str) -> String {
        let text = if text.contains('\r') { unify(text).into() } else { std::borrow::Cow::Borrowed(text) };
        let old = match self {
            Endings::All("\n") => return text.into_owned(),
            Endings::All(end) => return text.replace('\n', end),
            Endings::Mixed(old) => old,
        };
        let before = lines(old);
        let count = |e: &str| before.iter().filter(|l| l.1 == e).count();
        let common = ["\n", "\r\n", "\r"].into_iter().max_by_key(|e| count(e)).unwrap_or("\n");
        let after = lines(&text);
        // Which old line each new one is.
        let mut from: Vec<Option<usize>> = Vec::with_capacity(after.len());
        let diff = FileDiff::from_texts_with("a", &unify(old), &text, DiffOptions::new().context(0));
        let mut next = 0;
        for h in &diff.hunks {
            let (mut gone, mut new) = (Vec::new(), Vec::new());
            for l in &h.lines {
                match (l.kind, l.old, l.new) {
                    (LineKind::Removed, Some(n), _) => gone.push(n as usize - 1),
                    (LineKind::Added, _, Some(n)) => new.push(n as usize - 1),
                    _ => {}
                }
            }
            let start = new.first().copied().unwrap_or_else(|| from.len() + (gone[0] - next));
            while from.len() < start {
                from.push(Some(next));
                next += 1;
            }
            from.extend((0..new.len()).map(|i| gone.get(i).copied()));
            next += gone.len();
        }
        while from.len() < after.len() {
            from.push(Some(next));
            next += 1;
        }
        let mut out = String::with_capacity(text.len() + after.len());
        for (i, (line, end)) in after.iter().enumerate() {
            out += line;
            if !end.is_empty() {
                out += from[i].and_then(|l| before.get(l)).map(|l| l.1).filter(|e| !e.is_empty()).unwrap_or(common);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::process::Command;

    use super::*;
    use crate::convert::Folder;

    const MOST: u64 = 1 << 20;

    #[test]
    fn every_encoding_comes_back_as_it_was() {
        let f = Folder::new(&env::temp_dir()).unwrap();
        let path = f.path().join("a.txt");
        for bytes in [
            b"plain \xc3\xbc\n".to_vec(),
            b"\xef\xbb\xbfmarked\r\n".to_vec(),
            encode(Encoding::Utf16Little, "küçük 🎈\r\n"),
            encode(Encoding::Utf16Big, "küçük 🎈\n"),
            Vec::new(),
        ] {
            fs::write(&path, &bytes).unwrap();
            let (kept, text) = read(&path, MOST).unwrap();
            let after = kept.save(&text, false).unwrap();
            assert_eq!(fs::read(&path).unwrap(), bytes);
            assert!(after.same_bytes(&kept));
            kept.save(&(text.clone() + "ş"), true).unwrap();
            assert_eq!(read(&path, MOST).unwrap().1, text + "ş");
        }
        for bad in [&b"caf\xe9"[..], b"a\0b", b"\xff\xfea", b"\xff\xfe\x00\xd8"] {
            fs::write(&path, bad).unwrap();
            assert!(read(&path, MOST).is_err(), "{bad:?}");
        }
        assert!(read(&path, 1).unwrap_err().contains("up to"));
    }

    #[test]
    fn a_change_by_another_program_is_not_lost() {
        let f = Folder::new(&env::temp_dir()).unwrap();
        let path = f.path().join("a.txt");
        fs::write(&path, "one").unwrap();
        let (kept, _) = read(&path, MOST).unwrap();
        // The same words, written again, are no change.
        fs::write(&path, "one").unwrap();
        let kept = kept.save("two", false).unwrap();
        fs::write(&path, "theirs").unwrap();
        assert_eq!(kept.save("mine", false), Err(Trouble::Changed));
        assert_eq!(fs::read(&path).unwrap(), b"theirs");
        let kept = kept.save("mine", true).unwrap();
        fs::remove_file(&path).unwrap();
        kept.save("back", false).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"back");
    }

    #[test]
    fn a_saved_file_keeps_all_else() {
        let f = Folder::new(&env::temp_dir()).unwrap();
        let path = f.path().join("run.sh");
        let run = |program: &str, args: &[&str]| Command::new(program).args(args).arg(&path).output().unwrap();
        fs::write(&path, "one").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o751)).unwrap();
        assert!(run("/usr/bin/xattr", &["-w", "com.example.tag", "red"]).status.success());
        let old = SystemTime::now() - std::time::Duration::from_hours(9);
        File::open(&path).unwrap().set_modified(old).unwrap();
        let link = f.path().join("link");
        symlink("run.sh", &link).unwrap();
        let (kept, _) = read(&link, MOST).unwrap();
        kept.save("two", false).unwrap();
        let now = fs::metadata(&path).unwrap();
        assert_eq!((fs::read(&path).unwrap(), now.mode() & 0o777), (b"two".to_vec(), 0o751));
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(run("/usr/bin/xattr", &["-p", "com.example.tag"]).stdout, b"red\n");
        assert!(now.modified().unwrap() > old + std::time::Duration::from_hours(8));
        // A second name goes on being the same file.
        let twin = f.path().join("twin");
        fs::hard_link(&path, &twin).unwrap();
        read(&path, MOST).unwrap().0.save("three", false).unwrap();
        assert_eq!(fs::read(&twin).unwrap(), b"three");
        assert_eq!(fs::read_dir(f.path()).unwrap().count(), 3, "nothing is left over");
    }

    #[test]
    fn a_file_that_may_not_change_does_not() {
        let f = Folder::new(&env::temp_dir()).unwrap();
        let path = f.path().join("a.txt");
        fs::write(&path, "one").unwrap();
        let (kept, _) = read(&path, MOST).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
        assert!(matches!(kept.save("two", false), Err(Trouble::Failed(_))));
        assert_eq!(fs::read(&path).unwrap(), b"one");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        // A folder that takes no new files can still have one that may change.
        fs::set_permissions(f.path(), fs::Permissions::from_mode(0o555)).unwrap();
        let saved = kept.save("two", false);
        fs::set_permissions(f.path(), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(saved.is_ok(), "{saved:?}");
        assert_eq!(fs::read(&path).unwrap(), b"two");
    }

    #[test]
    fn lines_end_as_they_did() {
        let same = |text: &str| {
            let (plain, endings) = plain_endings(text.into());
            assert!(!plain.contains('\r'));
            assert_eq!(endings.restore(&plain), text, "{text:?}");
            endings
        };
        assert_eq!(same("a\r\nb\r\n"), Endings::All("\r\n"));
        assert_eq!(same("a\rb"), Endings::All("\r"));
        assert_eq!(same("a\nb\n"), Endings::All("\n"));
        assert_eq!(same(""), Endings::All("\n"));
        for mixed in ["a\nb\r\nc\rd", "\r\n\n\r", "a\r\n\nb\r\n", "x\r\nx\nx\r\nx\n"] {
            assert!(matches!(same(mixed), Endings::Mixed(_)));
        }
        assert_eq!(plain_endings("a\r\nb".into()).1.restore("a\nnew\nb"), "a\r\nnew\r\nb");
        let (_, e) = plain_endings("1\r\n2\n3\r\n4\n5\r\n6".into());
        assert_eq!(e.restore("1\n2\nnew\n3\n4!\n5\n6\n7"), "1\r\n2\nnew\r\n3\r\n4!\n5\r\n6\r\n7");
        assert_eq!(e.restore("1\n4\n5\n6"), "1\r\n4\n5\r\n6");
        assert_eq!(e.restore(""), "");
    }
}
