use std::ffi::{CStr, OsStr, c_int, c_void};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt, symlink_dir, symlink_file};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::time::UNIX_EPOCH;

use super::{HIDDEN, NOT_HERE, tool};

pub const NAME: &str = "Windows";
/// A locale that every such system has, for programs that otherwise read names as ASCII.
pub const UTF8: &str = "C.UTF-8";
pub const REVEAL: &str = "Show in Explorer";
pub const TRASH: &str = "Recycle Bin";

/// Files from this size on are mapped. Smaller ones are read, because a mapped file can't be made shorter by another program.
pub const MAPPED: u64 = 1 << 30;

type Handle = *mut c_void;

#[repr(C)]
#[derive(Default)]
struct FileFacts {
    attributes: u32,
    dates: [u32; 6],
    disk: u32,
    size: [u32; 2],
    names: u32,
    index: [u32; 2],
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> c_int;
    fn ReplaceFileW(old: *const u16, new: *const u16, backup: *const u16, flags: u32, _: *mut c_void, _: *mut c_void) -> c_int;
    fn GetFileInformationByHandle(file: Handle, out: *mut FileFacts) -> c_int;
    fn OpenProcess(access: u32, inherit: c_int, pid: u32) -> Handle;
    fn GetExitCodeProcess(process: Handle, code: *mut u32) -> c_int;
    fn CloseHandle(handle: Handle) -> c_int;
    safe fn GetCurrentThread() -> Handle;
    safe fn AttachConsole(process: u32) -> c_int;
    fn SetThreadPriority(thread: Handle, priority: c_int) -> c_int;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn ShellExecuteW(window: Handle, verb: *const u16, file: *const u16, args: *const u16, folder: *const u16, show: c_int) -> isize;
}

unsafe extern "C" {
    fn _localtime64_s(out: *mut [c_int; 9], time: *const i64) -> c_int;
    fn _mkgmtime64(clock: *mut [c_int; 9]) -> i64;
}

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().filter(|c| *c != 0).chain([0]).collect()
}

/// A path that can be longer than 260 characters.
fn wide_path(path: &Path) -> io::Result<Vec<u16>> {
    let path = std::path::absolute(path)?;
    let long: Vec<u16> = path.as_os_str().encode_wide().collect();
    let starts = |with: &str| long.iter().copied().take(with.len()).eq(with.encode_utf16());
    let (before, from) = match () {
        () if starts(r"\\?\") || starts(r"\\.\") => ("", 0),
        () if starts(r"\\") => (r"\\?\UNC\", 2),
        () => (r"\\?\", 0),
    };
    Ok(before.encode_utf16().chain(long[from..].iter().copied()).chain([0]).collect())
}

fn done(answer: c_int) -> io::Result<()> {
    if answer != 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

fn facts(path: &Path) -> Option<FileFacts> {
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    let file = OpenOptions::new().access_mode(0).custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT).open(path).ok()?;
    let mut out = FileFacts::default();
    // SAFETY: the file is open, and `out` has the layout of `BY_HANDLE_FILE_INFORMATION`.
    (unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut out) } != 0).then_some(out)
}

pub fn home() -> PathBuf {
    std::env::var_os("USERPROFILE").map_or_else(|| r"C:\".into(), PathBuf::from)
}

pub fn settings_folder() -> PathBuf {
    std::env::var_os("APPDATA").map_or_else(|| home().join(r"AppData\Roaming"), PathBuf::from).join("AB+")
}

fn system_folder() -> PathBuf {
    std::env::var_os("SystemRoot").map_or_else(|| r"C:\Windows".into(), PathBuf::from)
}

/// A program that comes with the system. Its `tar` is `bsdtar`.
pub fn own_tool(name: &str) -> PathBuf {
    let file = if name == "bsdtar" { "tar" } else { name };
    let own = system_folder().join("System32").join(format!("{file}.exe"));
    if own.is_file() { own } else { tool(name).unwrap_or_else(|| name.into()) }
}

/// Opens an address in the app that it is for.
pub fn open_address(address: impl AsRef<OsStr>) -> io::Result<bool> {
    const SHOW: c_int = 1;
    let (verb, address) = (wide(OsStr::new("open")), wide(address.as_ref()));
    // SAFETY: the texts end with a zero and outlive the call.
    Ok(unsafe { ShellExecuteW(null_mut(), verb.as_ptr(), address.as_ptr(), null(), null(), SHOW) } > 32)
}

pub fn os_text(text: &CStr) -> &OsStr {
    OsStr::new(text.to_str().unwrap_or_default())
}

/// When a file was changed, in seconds since 1970.
pub fn changed(about: &Metadata) -> i64 {
    since_1970(about).0
}

fn since_1970(about: &Metadata) -> (i64, i64) {
    let Ok(time) = about.modified() else { return (0, 0) };
    match time.duration_since(UNIX_EPOCH) {
        Ok(d) => (d.as_secs() as i64, d.subsec_nanos().into()),
        Err(e) => (-(e.duration().as_secs() as i64), 0),
    }
}

/// What tells one state of a file from another.
pub fn stamp(about: &Metadata) -> (u64, u64, i64, i64) {
    let (seconds, rest) = since_1970(about);
    (about.creation_time(), about.len(), seconds, rest)
}

/// The disk that something is on, links not followed.
pub fn disk(path: &Path) -> Option<u64> {
    facts(path).map(|f| f.disk.into())
}

/// Whether these are two names of one file.
pub fn is_same(a: (&Path, &Metadata), b: (&Path, &Metadata)) -> bool {
    a.1.creation_time() == b.1.creation_time() && facts(a.0).zip(facts(b.0)).is_some_and(|(a, b)| (a.disk, a.index) == (b.disk, b.index))
}

/// How many names a file has.
pub fn names(path: &Path, _: &Metadata) -> u64 {
    facts(path).map_or(1, |f| f.names.into())
}

pub fn flags(about: &Metadata) -> u32 {
    const ATTRIBUTE_HIDDEN: u32 = 0x2;
    // Offline, or one that OneDrive fetches when it is read.
    const ELSEWHERE: u32 = 0x1000 | 0x40_0000;
    let has = |bits: u32, flag: u32| if about.file_attributes() & bits != 0 { flag } else { 0 };
    has(ATTRIBUTE_HIDDEN, HIDDEN) | has(ELSEWHERE, NOT_HERE)
}

/// Finds out which of the things in a folder are folders with nothing in them.
pub fn empties(_: &Path, _: usize) -> impl Fn(&Path, &Metadata) -> bool {
    |path, m| flags(m) & NOT_HERE == 0 && fs::read_dir(path).is_ok_and(|mut d| d.next().is_none())
}

/// Fails when this user may not write to a file.
pub fn may_write(path: &Path) -> io::Result<()> {
    OpenOptions::new().write(true).open(path).map(drop)
}

/// Whether a file may be run. Nothing says it here, and Git runs every hook.
pub fn is_program(_: &Metadata) -> bool {
    true
}

/// Makes a file that is going to take the place of another one.
pub fn new_beside(path: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).open(path)
}

/// New files get their permissions from their folder.
pub fn as_new(_: &Path) -> io::Result<()> {
    Ok(())
}

/// Never replaces a file, and moves only within a disk.
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    const WRITE_THROUGH: u32 = 8;
    let (from, to) = (wide_path(from)?, wide_path(to)?);
    // SAFETY: both end with a zero.
    done(unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), WRITE_THROUGH) })
}

/// Puts a whole new file in the place of an old one, whose permissions, attributes and other streams it gets.
pub fn replace(new: &Path, old: &Path) -> io::Result<()> {
    if !old.exists() {
        return rename_new(new, old);
    }
    // Without a name for the old file, a failure halfway would lose it.
    let mut kept = new.as_os_str().to_owned();
    kept.push("-old");
    let kept = PathBuf::from(kept);
    let (new, to, aside) = (wide_path(new)?, wide_path(old)?, wide_path(&kept)?);
    // SAFETY: all end with a zero.
    let swapped = done(unsafe { ReplaceFileW(to.as_ptr(), new.as_ptr(), aside.as_ptr(), 0, null_mut(), null_mut()) });
    if swapped.is_err() && !old.exists() {
        rename_new(&kept, old)?;
    }
    if old.exists() {
        let _ = fs::remove_file(kept);
    }
    swapped
}

/// `replace` and `fs::copy` do this here.
pub fn copy_metadata(_: &Path, _: &Path) -> io::Result<()> {
    Ok(())
}

pub fn copy_link(from: &Path, to: &Path) -> io::Result<()> {
    let target = fs::read_link(from)?;
    if from.is_dir() { symlink_dir(target, to) } else { symlink_file(target, to) }
}

/// Makes an empty folder. The folder for temporary files is this user's own.
pub fn private_folder(at: &Path) -> io::Result<()> {
    fs::create_dir(at)
}

/// Makes a file that nobody may change.
pub fn make_read_only(file: &File, path: &Path) -> io::Result<()> {
    let mut mode = file.metadata()?.permissions();
    mode.set_readonly(true);
    fs::set_permissions(path, mode)
}

/// Opens a file for reading, but no link.
pub fn open_plain(path: &Path) -> io::Result<File> {
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    OpenOptions::new().read(true).custom_flags(OPEN_REPARSE_POINT).open(path)
}

pub fn snapshot(_: &Path) -> Option<File> {
    None
}

/// Marks a file as downloaded if the archive is, so that Windows asks before it runs.
pub fn copy_download_mark(from: &Path, to: &Path) {
    let mark = |p: &Path| {
        let mut name = p.as_os_str().to_owned();
        name.push(":Zone.Identifier");
        name
    };
    if let Ok(said) = fs::read(mark(from)) {
        let _ = fs::write(mark(to), said);
    }
}

pub fn is_running(pid: u32) -> bool {
    const QUERY: u32 = 0x1000;
    const NO_SUCH_PROCESS: i32 = 87;
    const STILL_ACTIVE: u32 = 259;
    // SAFETY: the handle is closed once, and `code` is a live number.
    unsafe {
        let process = OpenProcess(QUERY, 0, pid);
        if process.is_null() {
            return io::Error::last_os_error().raw_os_error() != Some(NO_SUCH_PROCESS);
        }
        let mut code = STILL_ACTIVE;
        GetExitCodeProcess(process, &mut code);
        CloseHandle(process);
        code == STILL_ACTIVE
    }
}

/// Seconds between UTC and the time here, at `time`.
pub fn to_local(time: i64) -> i64 {
    let mut clock = [0; 9];
    // SAFETY: both point to live values, and `clock` has the layout of `struct tm`.
    unsafe { if _localtime64_s(&mut clock, &time) == 0 { _mkgmtime64(&mut clock) - time } else { 0 } }
}

/// Writes to the terminal that this was started from, if there is one. A program with windows has to ask for it.
pub fn use_terminal() {
    const PARENT: u32 = u32::MAX;
    AttachConsole(PARENT);
}

/// Lets everything else go first.
pub fn step_back() {
    const BACKGROUND: c_int = 0x10000;
    // SAFETY: it only changes this thread.
    unsafe { SetThreadPriority(GetCurrentThread(), BACKGROUND) };
}

/// The fonts for text in SVG files, and the one that stands in for those that are missing.
pub fn svg_fonts() -> (&'static str, Vec<PathBuf>) {
    let names = ["arial.ttf", "arialbd.ttf", "georgia.ttf", "verdana.ttf", "times.ttf", "cour.ttf", "consola.ttf", "segoeui.ttf"];
    ("Arial", names.map(|n| system_folder().join("Fonts").join(n)).into())
}
