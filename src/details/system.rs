//! What the file system says about a file.

use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use super::{Group, size_of, when};
use crate::load::file_name;

pub fn about(path: &Path) -> Group {
    let mut g = Group::new("");
    g.say("Name", file_name(path));
    let Ok(m) = fs::metadata(path) else { return g };
    g.say("Size", size_of(m.len()));
    g.say("Where", path.parent().map(|p| p.display().to_string()).unwrap_or_default());
    if fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink())
        && let Ok(to) = fs::read_link(path)
    {
        g.say("Link to", to.display().to_string());
    }
    let date = |t: std::io::Result<SystemTime>| {
        let t = t.ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
        (t > 0).then(|| when(t))
    };
    g.say("Made on", date(m.created()).unwrap_or_default());
    g.say("Changed on", date(m.modified()).unwrap_or_default());
    g.say("Opened on", date(m.accessed()).unwrap_or_default());
    rights(&m, &mut g);
    if let Some((app, from)) = download(path) {
        g.say("Downloaded with", app);
        g.say("Downloaded from", from);
    }
    g
}

#[cfg(unix)]
fn rights(m: &fs::Metadata, g: &mut Group) {
    use std::os::unix::fs::MetadataExt;
    let mode = m.mode();
    let part = |shift: u32| match (mode >> shift & 4 != 0, mode >> shift & 2 != 0, mode >> shift & 1 != 0) {
        (false, false, false) => "nothing",
        (true, false, false) => "read",
        (true, true, false) => "read and change",
        (true, false, true) => "read and start",
        (true, true, true) => "read, change and start",
        (false, true, _) => "change",
        (false, false, true) => "start",
    };
    g.say("Permissions", format!("Owner: {}. Group: {}. Others: {}. ({:o})", part(6), part(3), part(0), mode & 0o7777));
}

#[cfg(not(unix))]
fn rights(m: &fs::Metadata, g: &mut Group) {
    g.say("Permissions", if m.permissions().readonly() { "Read only" } else { "Read and change" });
}

/// The app that downloaded a file and the address, as macOS notes them.
#[cfg(target_os = "macos")]
fn download(path: &Path) -> Option<(String, String)> {
    let note = extra(path, "com.apple.quarantine").map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let app = note.split(';').nth(2).unwrap_or_default().to_owned();
    // A property list with the address of the file, and of the page that led to it.
    let from = extra(path, "com.apple.metadata:kMDItemWhereFroms").and_then(|b| {
        let at = b.windows(4).position(|w| w == b"http")?;
        let words: Vec<u8> = b[at..].iter().copied().take_while(|c| (0x21..0x7f).contains(c)).collect();
        // The length before it says where it ends.
        let len = match b.get(..at)? {
            [.., 0x5f, 0x10, n] => usize::from(*n),
            [.., 0x5f, 0x11, a, b] => usize::from(*a) << 8 | usize::from(*b),
            [.., n] if n & 0xf0 == 0x50 => usize::from(n & 15),
            _ => words.len(),
        };
        String::from_utf8(words[..len.min(words.len())].to_vec()).ok()
    });
    (!app.is_empty() || from.is_some()).then(|| (app, from.unwrap_or_default()))
}

#[cfg(target_os = "macos")]
fn extra(path: &Path, name: &str) -> Option<Vec<u8>> {
    use std::ffi::{CString, c_char, c_int, c_void};
    use std::os::unix::ffi::OsStrExt;
    unsafe extern "C" {
        fn getxattr(path: *const c_char, name: *const c_char, value: *mut c_void, size: usize, position: u32, options: c_int) -> isize;
    }
    let (path, name) = (CString::new(path.as_os_str().as_bytes()).ok()?, CString::new(name).ok()?);
    let mut out = vec![0u8; 16 << 10];
    // SAFETY: both names end with a zero, and `out` has the room that is given.
    let size = unsafe { getxattr(path.as_ptr(), name.as_ptr(), out.as_mut_ptr().cast(), out.len(), 0, 0) };
    out.truncate(usize::try_from(size).ok()?);
    Some(out)
}

#[cfg(not(target_os = "macos"))]
fn download(_: &Path) -> Option<(String, String)> {
    None
}
