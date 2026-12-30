//! What macOS, Linux and Windows do in different ways, apart from the viewers. `unix.rs` is for both macOS and Linux.
//!
//! What only macOS's frameworks can do is declared where it is used. For the other systems a file named `other.rs` beside
//! it has functions of the same names.

use std::ffi::{CString, c_void};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rune::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use rune::{FileDialogError, NativeView};

#[cfg(target_os = "linux")]
pub mod freedesktop;
#[cfg(target_os = "linux")]
mod library;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub(crate) use library::library;
#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(target_os = "macos")]
pub use macos::*;
#[cfg(unix)]
pub use unix::*;
#[cfg(windows)]
pub use windows::*;

pub const IS_MACOS: bool = cfg!(target_os = "macos");

/// Flags of a file, as `flags` gives them.
pub const HIDDEN: u32 = 0x8000;
/// It is only in iCloud or the like, and reading it would download it.
pub const NOT_HERE: u32 = 0x4000_0000;

/// A path for a C function, in UTF-8 on Windows.
pub fn c_path(path: &Path) -> Result<CString, String> {
    let bytes = if cfg!(windows) {
        path.to_str().ok_or("The name has characters that can't be read")?.as_bytes()
    } else {
        path.as_os_str().as_encoded_bytes()
    };
    CString::new(bytes).map_err(|e| e.to_string())
}

/// The container that a viewer of the system's own goes in: an `NSView`, a window of X11 or a surface of Wayland, or an
/// `HWND`. `None` without a window system, as in tests. Linux has none either until the slot has been drawn once.
pub fn holder(slot: &NativeView) -> Option<*mut c_void> {
    Some(match slot.window_handle().ok()?.as_raw() {
        RawWindowHandle::AppKit(h) => h.ns_view.as_ptr(),
        RawWindowHandle::Win32(h) => h.hwnd.get() as *mut c_void,
        RawWindowHandle::Wayland(h) => h.surface.as_ptr(),
        RawWindowHandle::Xlib(h) => h.window as usize as *mut c_void,
        RawWindowHandle::Xcb(h) => h.window.get() as usize as *mut c_void,
        _ => return None,
    })
}

/// A text that is made as C does, for a caller that frees it.
#[cfg(not(target_os = "macos"))]
pub fn given(text: &str) -> *mut std::ffi::c_char {
    use std::ffi::c_char;
    unsafe extern "C" {
        fn strdup(text: *const c_char) -> *mut c_char;
    }
    let text = CString::new(text.replace('\0', "")).unwrap_or_default();
    // SAFETY: the text ends with a zero, and is copied.
    unsafe { strdup(text.as_ptr()) }
}

/// Copies a file or folder with all that is in it. Links stay links.
#[cfg(not(target_os = "macos"))]
pub fn copy_all(from: &Path, to: &Path) -> io::Result<()> {
    let about = fs::symlink_metadata(from)?;
    if about.is_symlink() {
        return copy_link(from, to);
    }
    if about.is_file() {
        fs::copy(from, to)?;
    } else if about.is_dir() {
        fs::create_dir(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_all(&entry.path(), &to.join(entry.file_name()))?;
        }
    } else {
        return Err(io::Error::other(format!("{} is not a file or folder", from.display())));
    }
    copy_metadata(from, to)
}

pub fn why_not_started(program: &str, e: &io::Error) -> String {
    if e.kind() == io::ErrorKind::NotFound { format!("{program} isn't installed") } else { format!("{program}: {e}") }
}

/// Why the window for picking files did not open.
pub fn why_no_dialog(e: &FileDialogError) -> String {
    if cfg!(target_os = "linux") && e.0.contains("portal") {
        return "The window for picking files needs xdg-desktop-portal, which this desktop doesn't have. Files can also be dropped here.".into();
    }
    e.to_string()
}

/// Characters that a name can't have, or that mean something else in one.
pub const NOT_IN_NAMES: &[char] = if cfg!(windows) { &['/', ':', '\0', '\\', '<', '>', '"', '|', '?', '*'] } else { &['/', ':', '\0'] };

/// Windows gives these names to devices, whatever their ending.
pub fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let numbered =
        |s: &str| stem.strip_prefix(s).is_some_and(|n| matches!(n, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"));
    cfg!(windows) && (matches!(&*stem, "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") || numbered("COM") || numbered("LPT"))
}

/// Moves a file or folder to a name that nothing has. Fails with `AlreadyExists` when something has it.
pub fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    match rename_new(from, to) {
        Err(e) if cfg!(unix) && e.kind() != io::ErrorKind::AlreadyExists => {}
        done => return done,
    }
    // Some disks can't do both at once.
    if to.symlink_metadata().is_ok() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    fs::rename(from, to)
}

/// A program that the person has installed. Apps start without the folders of a terminal on macOS.
pub fn tool(name: &str) -> Option<PathBuf> {
    let known = if IS_MACOS { &["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"][..] } else { &[] };
    let path = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default();
    let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    known.iter().map(PathBuf::from).chain(path).filter(|p| p.is_absolute()).map(|p| p.join(&name)).find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::Folder;

    #[test]
    fn nothing_is_moved_over_something_else() {
        let f = Folder::new(&std::env::temp_dir()).unwrap();
        let at = |p: &str| f.path().join(p);
        fs::write(at("a"), "new").unwrap();
        fs::write(at("b"), "old").unwrap();
        fs::create_dir(at("empty")).unwrap();
        fs::create_dir(at("dir")).unwrap();
        for (from, to) in [("a", "b"), ("a", "empty"), ("dir", "b"), ("dir", "empty")] {
            assert_eq!(move_new(&at(from), &at(to)).unwrap_err().kind(), io::ErrorKind::AlreadyExists, "{from} {to}");
            assert!(at(from).exists());
        }
        assert_eq!(fs::read(at("b")).unwrap(), b"old");
        move_new(&at("a"), &at("c")).unwrap();
        move_new(&at("dir"), &at("empty/dir")).unwrap();
        assert!(!at("a").exists() && fs::read(at("c")).unwrap() == b"new" && at("empty/dir").is_dir());
        assert!(move_new(&at("a"), &at("d")).is_err());
    }

    #[test]
    fn a_file_is_replaced_as_a_whole() {
        let f = Folder::new(&std::env::temp_dir()).unwrap();
        let (new, old) = (f.path().join("new"), f.path().join("old"));
        for _ in 0..2 {
            fs::write(&new, "new").unwrap();
            replace(&new, &old).unwrap();
            assert_eq!((fs::read(&old).unwrap(), new.exists()), (b"new".to_vec(), false));
        }
        assert_eq!(fs::read_dir(f.path()).unwrap().count(), 1);
    }
}
