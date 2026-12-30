use std::ffi::{CStr, OsStr, c_char, c_int, c_void};
use std::fs::{self, File, Metadata};
use std::io;
use std::os::macos::fs::MetadataExt as _;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU64, Ordering};
use std::{env, process};

use super::{NOT_HERE, c_path, home};

pub const NAME: &str = "macOS";
/// A locale that every such system has, for programs that otherwise read names as ASCII.
pub const UTF8: &str = "en_US.UTF-8";
pub const REVEAL: &str = "Reveal in Finder";
pub const TRASH: &str = "Trash";

pub const O_NONBLOCK: i32 = 0x4;
pub const O_NOFOLLOW: i32 = 0x100;

/// Files from this size on are mapped even without a snapshot. Volumes that can't make one are rare.
pub const MAPPED: u64 = 64 << 20;

unsafe extern "C" {
    fn renamex_np(from: *const c_char, to: *const c_char, flags: u32) -> c_int;
    fn clonefile(from: *const c_char, to: *const c_char, flags: u32) -> c_int;
    fn copyfile(from: *const c_char, to: *const c_char, state: *mut c_void, flags: u32) -> c_int;
    fn getxattr(path: *const c_char, name: *const c_char, value: *mut c_void, size: usize, position: u32, options: c_int) -> isize;
    fn setxattr(path: *const c_char, name: *const c_char, value: *const c_void, size: usize, position: u32, options: c_int) -> c_int;
    fn pthread_set_qos_class_self_np(class: u32, priority: i32) -> i32;
}

pub fn settings_folder() -> PathBuf {
    home().join("Library/Application Support/AB+")
}

/// A program that comes with the system.
pub fn own_tool(name: &str) -> PathBuf {
    Path::new("/usr/bin").join(name)
}

/// Opens an address in the app that it is for.
pub fn open_address(address: impl AsRef<OsStr>) -> io::Result<bool> {
    Command::new("/usr/bin/open").arg(address).status().map(|s| s.success())
}

pub fn flags(about: &Metadata) -> u32 {
    about.st_flags()
}

/// Finds out which of the `count` things in `dir` are folders with nothing in them.
///
/// Apple's file systems count what is in a folder as links to it, which can be seen without opening the folder. macOS would ask the
/// person about some of them. Other file systems don't count so, and this folder shows which kind it is on.
pub fn empties(dir: &Path, count: usize) -> impl Fn(&Path, &Metadata) -> bool {
    let counts = fs::metadata(dir).ok().filter(|m| m.nlink() == count as u64 + 2).map(|m| m.dev());
    move |_, m| Some(m.dev()) == counts && m.nlink() == 2 && m.st_flags() & NOT_HERE == 0
}

pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    const EXCLUSIVE: u32 = 4;
    let (from, to) = (c_path(from).map_err(io::Error::other)?, c_path(to).map_err(io::Error::other)?);
    // SAFETY: both end with a zero.
    if unsafe { renamex_np(from.as_ptr(), to.as_ptr(), EXCLUSIVE) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// A copy of a file that nothing else can change. It has no name, so it goes when it is closed. It shares the file's blocks, which takes
/// no time or space.
pub fn snapshot(path: &Path) -> Option<File> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let to = env::temp_dir().join(format!("abplus-map-{}-{}", process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let (from, name) = (c_path(path).ok()?, c_path(&to).ok()?);
    // SAFETY: both are paths that end in a zero byte.
    if unsafe { clonefile(from.as_ptr(), name.as_ptr(), 0) } != 0 {
        return None;
    }
    let file = File::open(&to);
    let _ = fs::remove_file(&to);
    file.ok()
}

/// Copies tags, permissions, dates and the like.
pub fn copy_metadata(from: &Path, to: &Path) -> io::Result<()> {
    const COPYFILE_METADATA: u32 = 0b111;
    let (from, to) = (c_path(from).map_err(io::Error::other)?, c_path(to).map_err(io::Error::other)?);
    // SAFETY: both end with a zero.
    let done = unsafe { copyfile(from.as_ptr(), to.as_ptr(), null_mut(), COPYFILE_METADATA) };
    if done == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// Marks a file as downloaded if the archive is, so that macOS asks before it runs.
pub fn copy_download_mark(from: &Path, to: &Path) {
    const NAME: &CStr = c"com.apple.quarantine";
    let (Ok(from), Ok(to)) = (c_path(from), c_path(to)) else { return };
    let mut value = [0u8; 1024];
    // SAFETY: the names end in a zero, and `value` has the size that is passed.
    unsafe {
        let len = getxattr(from.as_ptr(), NAME.as_ptr(), value.as_mut_ptr().cast(), value.len(), 0, 0);
        if len > 0 {
            setxattr(to.as_ptr(), NAME.as_ptr(), value.as_ptr().cast(), len as usize, 0, 0);
        }
    }
}

/// Lets everything else go first.
pub fn step_back() {
    const UTILITY: u32 = 0x11;
    // SAFETY: it only changes this thread.
    unsafe { pthread_set_qos_class_self_np(UTILITY, 0) };
}

/// The fonts for text in SVG files, and the one that stands in for those that are missing.
pub fn svg_fonts() -> (&'static str, Vec<PathBuf>) {
    let names = [
        "Helvetica.ttc",
        "Times.ttc",
        "Courier.ttc",
        "Menlo.ttc",
        "Supplemental/Arial.ttf",
        "Supplemental/Arial Bold.ttf",
        "Supplemental/Georgia.ttf",
        "Supplemental/Verdana.ttf",
        "Supplemental/Times New Roman.ttf",
        "Supplemental/Courier New.ttf",
    ];
    ("Helvetica", names.map(|n| Path::new("/System/Library/Fonts").join(n)).into())
}
