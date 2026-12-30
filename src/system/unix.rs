use std::ffi::{OsString, c_char, c_int, c_long};
use std::fs::{self, DirBuilder, File, Metadata, OpenOptions, Permissions};
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::ptr::null;

use super::{O_NOFOLLOW, O_NONBLOCK, c_path};

unsafe extern "C" {
    safe fn kill(pid: c_int, signal: c_int) -> c_int;
    fn access(path: *const c_char, mode: c_int) -> c_int;
    fn localtime_r(time: *const i64, out: *mut Clock) -> *mut Clock;
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| "/".into(), PathBuf::from)
}

/// Bytes that a system function gave for a path or a text.
pub fn os_string(bytes: Vec<u8>) -> OsString {
    OsString::from_vec(bytes)
}

/// When a file was changed, in seconds since 1970.
pub fn changed(about: &Metadata) -> i64 {
    about.mtime()
}

/// What tells one state of a file from another.
pub fn stamp(about: &Metadata) -> (u64, u64, i64, i64) {
    (about.ino(), about.len(), about.mtime(), about.mtime_nsec())
}

/// The disk that something is on, links not followed.
pub fn disk(path: &Path) -> Option<u64> {
    path.symlink_metadata().ok().map(|m| m.dev())
}

/// Whether these are two names of one file.
pub fn is_same(a: (&Path, &Metadata), b: (&Path, &Metadata)) -> bool {
    (a.1.dev(), a.1.ino()) == (b.1.dev(), b.1.ino())
}

/// How many names a file has.
pub fn names(_: &Path, about: &Metadata) -> u64 {
    about.nlink()
}

/// Fails when this user may not write to a file.
pub fn may_write(path: &Path) -> io::Result<()> {
    const W_OK: c_int = 2;
    let path = c_path(path).map_err(io::Error::other)?;
    // SAFETY: the path ends with a zero.
    if unsafe { access(path.as_ptr(), W_OK) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// Whether a file may be run.
pub fn is_program(about: &Metadata) -> bool {
    about.mode() & 0o111 != 0
}

/// Makes a file that is going to take the place of another one. Until it does, only this user can open it.
pub fn new_beside(path: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)
}

/// Gives a new file the permissions that new files have.
pub fn as_new(path: &Path) -> io::Result<()> {
    fs::set_permissions(path, Permissions::from_mode(0o644))
}

/// Puts a whole new file in the place of an old one, at once.
pub fn replace(new: &Path, old: &Path) -> io::Result<()> {
    fs::rename(new, old)
}

/// Makes an empty folder that only this user can enter.
pub fn private_folder(at: &Path) -> io::Result<()> {
    DirBuilder::new().mode(0o700).create(at)
}

/// Makes a file that nobody may change, not even this user.
pub fn make_read_only(file: &File, _: &Path) -> io::Result<()> {
    file.set_permissions(Permissions::from_mode(0o400))
}

/// Opens a file for reading, but no link, and without waiting for a pipe.
pub fn open_plain(path: &Path) -> io::Result<File> {
    OpenOptions::new().read(true).custom_flags(O_NONBLOCK | O_NOFOLLOW).open(path)
}

pub fn is_running(pid: u32) -> bool {
    const NO_SUCH_PROCESS: i32 = 3;
    // Zero and what is negative stand for groups.
    let Some(pid) = c_int::try_from(pid).ok().filter(|p| *p > 0) else { return true };
    kill(pid, 0) == 0 || io::Error::last_os_error().raw_os_error() != Some(NO_SUCH_PROCESS)
}

/// `struct tm`, whose layout macOS and Linux share.
#[repr(C)]
struct Clock {
    parts: [c_int; 9],
    offset: c_long,
    zone: *const c_char,
}

/// Seconds between UTC and the time here, at `time`.
pub fn to_local(time: i64) -> i64 {
    let mut clock = Clock { parts: [0; 9], offset: 0, zone: null() };
    // SAFETY: both point to live values.
    if unsafe { localtime_r(&time, &mut clock) }.is_null() { 0 } else { clock.offset }
}
