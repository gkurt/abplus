use std::ffi::{CStr, OsStr, c_char, c_int, c_ulong, c_void};
use std::fs::{self, File, Metadata, OpenOptions, Permissions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, chown, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{c_path, home, tool};

pub const NAME: &str = "Linux";
/// A locale that every such system has, for programs that otherwise read names as ASCII.
pub const UTF8: &str = "C.UTF-8";
pub const REVEAL: &str = "Show in File Manager";
pub const TRASH: &str = "Trash";

const ARM: bool = cfg!(any(target_arch = "aarch64", target_arch = "arm"));
pub const O_NONBLOCK: i32 = 0x800;
pub const O_NOFOLLOW: i32 = if ARM { 0x8000 } else { 0x20000 };

/// Files from this size on are mapped even without a snapshot. Smaller ones are read, because most disks can't make one.
pub const MAPPED: u64 = 1 << 30;

const NOT_SUPPORTED: i32 = 95;

unsafe extern "C" {
    fn renameat2(from_dir: c_int, from: *const c_char, to_dir: c_int, to: *const c_char, flags: u32) -> c_int;
    fn ioctl(file: c_int, request: c_ulong, ...) -> c_int;
    fn llistxattr(path: *const c_char, list: *mut c_char, size: usize) -> isize;
    fn lgetxattr(path: *const c_char, name: *const c_char, value: *mut c_void, size: usize) -> isize;
    fn lsetxattr(path: *const c_char, name: *const c_char, value: *const c_void, size: usize, flags: c_int) -> c_int;
    safe fn setpriority(which: c_int, who: u32, priority: c_int) -> c_int;
}

pub fn settings_folder() -> PathBuf {
    let set = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
    set.unwrap_or_else(|| home().join(".config")).join("abplus")
}

/// A program that most systems have, by its place when it is there.
pub fn own_tool(name: &str) -> PathBuf {
    tool(name).unwrap_or_else(|| name.into())
}

/// Opens an address in the app that it is for.
pub fn open_address(address: impl AsRef<OsStr>) -> io::Result<bool> {
    Command::new(own_tool("xdg-open")).arg(address).status().map(|s| s.success())
}

pub fn os_text(text: &CStr) -> &OsStr {
    OsStr::from_bytes(text.to_bytes())
}

pub fn flags(_: &Metadata) -> u32 {
    0
}

/// Finds out which of the things in a folder are folders with nothing in them.
pub fn empties(_: &Path, _: usize) -> impl Fn(&Path, &Metadata) -> bool {
    |path, _| fs::read_dir(path).is_ok_and(|mut d| d.next().is_none())
}

pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    const HERE: c_int = -100;
    const NO_REPLACE: u32 = 1;
    let (a, b) = (c_path(from).map_err(io::Error::other)?, c_path(to).map_err(io::Error::other)?);
    // SAFETY: both end with a zero.
    if unsafe { renameat2(HERE, a.as_ptr(), HERE, b.as_ptr(), NO_REPLACE) } == 0 {
        return Ok(());
    }
    let why = io::Error::last_os_error();
    if why.kind() == io::ErrorKind::AlreadyExists || from.symlink_metadata()?.is_dir() {
        return Err(why);
    }
    // Disks that don't know that flag can often give a file a second name, which never takes the place of another one.
    fs::hard_link(from, to)?;
    fs::remove_file(from).inspect_err(|_| _ = fs::remove_file(to))
}

/// A copy of a file that nothing else can change, without a name. It shares the file's blocks, which only some disks can do.
pub fn snapshot(path: &Path) -> Option<File> {
    const O_TMPFILE: i32 = 0x40_0000 | if ARM { 0x4000 } else { 0x10000 };
    const FICLONE: c_ulong = 0x4004_9409;
    let from = File::open(path).ok()?;
    let copy = OpenOptions::new().read(true).write(true).custom_flags(O_TMPFILE).mode(0o600).open(path.canonicalize().ok()?.parent()?).ok()?;
    // SAFETY: both files are open.
    (unsafe { ioctl(copy.as_raw_fd(), FICLONE, from.as_raw_fd()) } == 0).then_some(copy)
}

/// Copies the owner, permissions, extended attributes and the date.
pub fn copy_metadata(from: &Path, to: &Path) -> io::Result<()> {
    let about = fs::metadata(from)?;
    copy_attributes(from, to)?;
    let new = fs::metadata(to)?;
    let mut mode = about.mode() & 0o777;
    if new.gid() != about.gid() && chown(to, None, Some(about.gid())).is_err() {
        // What the old group could do is not for the new one.
        mode = mode & !0o070 | (mode & 0o007) << 3;
    }
    if new.uid() != about.uid() {
        let _ = chown(to, Some(about.uid()), None);
    }
    // Before the permissions, which can keep it from being opened.
    if let Ok(file) = File::open(to) {
        let _ = file.set_modified(about.modified()?);
    }
    fs::set_permissions(to, Permissions::from_mode(mode))
}

fn copy_attributes(from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (c_path(from).map_err(io::Error::other)?, c_path(to).map_err(io::Error::other)?);
    let mut names = vec![0u8; 64 << 10];
    // SAFETY: here and below, the names end with a zero and the buffers have the size that is passed.
    let length = unsafe { llistxattr(from.as_ptr(), names.as_mut_ptr().cast(), names.len()) };
    names.truncate(usize::try_from(length).unwrap_or(0));
    let mut value = vec![0u8; 64 << 10];
    for name in names.split_inclusive(|b| *b == 0) {
        let size = unsafe { lgetxattr(from.as_ptr(), name.as_ptr().cast(), value.as_mut_ptr().cast(), value.len()) };
        let Ok(size) = usize::try_from(size) else { continue };
        let done = unsafe { lsetxattr(to.as_ptr(), name.as_ptr().cast(), value.as_ptr().cast(), size, 0) };
        // The rest belongs to the system, which sets it as it needs.
        if done != 0 && name.starts_with(b"user.") {
            let why = io::Error::last_os_error();
            if why.raw_os_error() != Some(NOT_SUPPORTED) {
                return Err(why);
            }
        }
    }
    Ok(())
}

pub fn copy_link(from: &Path, to: &Path) -> io::Result<()> {
    symlink(fs::read_link(from)?, to)
}

/// Nothing asks before a downloaded file runs here, and unpacked files can't be run.
pub fn copy_download_mark(_: &Path, _: &Path) {}

/// Lets everything else go first.
pub fn step_back() {
    const THREAD: c_int = 0;
    setpriority(THREAD, 0, 10);
}

/// The fonts for text in SVG files, and the one that stands in for those that are missing.
pub fn svg_fonts() -> (&'static str, Vec<PathBuf>) {
    const KNOWN: [&str; 8] = [
        "DejaVuSans.ttf",
        "DejaVuSans-Bold.ttf",
        "DejaVuSansMono.ttf",
        "LiberationSans-Regular.ttf",
        "LiberationSans-Bold.ttf",
        "LiberationSerif-Regular.ttf",
        "LiberationMono-Regular.ttf",
        "NotoSans-Regular.ttf",
    ];
    const MOST: usize = 5000;
    let mut todo = vec![PathBuf::from("/usr/share/fonts"), "/usr/local/share/fonts".into(), home().join(".local/share/fonts")];
    let mut found: Vec<PathBuf> = Vec::new();
    for _ in 0..MOST {
        let Some(dir) = todo.pop() else { break };
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                todo.push(e.path());
            } else if KNOWN.iter().any(|k| e.file_name() == *k) {
                found.push(e.path());
            }
        }
    }
    let has = |name: &str| found.iter().any(|f| f.ends_with(name));
    let family = match () {
        () if has(KNOWN[3]) => "Liberation Sans",
        () if has(KNOWN[0]) => "DejaVu Sans",
        () => "Noto Sans",
    };
    (family, found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::Folder;

    #[test]
    fn a_copy_that_shares_blocks_has_no_name() {
        let f = Folder::new(&std::env::temp_dir()).unwrap();
        let path = f.path().join("a");
        fs::write(&path, "one").unwrap();
        // Most disks can't, and then nothing may be left either.
        if let Some(copy) = snapshot(&path) {
            fs::write(&path, "two").unwrap();
            assert_eq!(io::read_to_string(copy).unwrap(), "one");
        }
        assert_eq!(fs::read_dir(f.path()).unwrap().count(), 1);
    }

    #[test]
    fn attributes_and_permissions_are_copied() {
        let f = Folder::new(&std::env::temp_dir()).unwrap();
        let (a, b) = (f.path().join("a"), f.path().join("b"));
        fs::write(&a, "").unwrap();
        fs::write(&b, "").unwrap();
        fs::set_permissions(&a, Permissions::from_mode(0o640)).unwrap();
        copy_metadata(&a, &b).unwrap();
        let (a, b) = (fs::metadata(a).unwrap(), fs::metadata(b).unwrap());
        assert_eq!((a.mode(), a.modified().unwrap()), (b.mode(), b.modified().unwrap()));
    }
}
