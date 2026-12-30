//! The files that a page on disk may load, for the systems where every request of a page comes to AB+.

use std::fs::{File, OpenOptions};
use std::path::{Component, Path};

use crate::viewer::extension;

/// Opens a file of a page's folder, with its type. Links are followed, but nothing that leads out of the folder is opened.
pub fn beside(folder: &Path, asked: &Path) -> Option<(File, &'static str)> {
    // On Windows a name such as `C:x` or `//server/x` would leave the folder by itself.
    if !asked.components().all(|c| matches!(c, Component::Normal(_) | Component::ParentDir | Component::CurDir)) {
        return None;
    }
    let path = folder.join(asked).canonicalize().ok()?;
    path.starts_with(folder.canonicalize().ok()?).then(|| open(&path))?
}

/// Opens the page itself, wherever its name leads.
pub fn open(path: &Path) -> Option<(File, &'static str)> {
    let mut how = OpenOptions::new();
    how.read(true);
    // A pipe would otherwise wait for someone to write.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut how, crate::system::O_NONBLOCK);
    #[cfg(windows)]
    if !path.is_file() {
        return None;
    }
    let file = how.open(path).ok()?;
    file.metadata().is_ok_and(|m| m.is_file()).then(|| (file, mime(path)))
}

fn mime(path: &Path) -> &'static str {
    match &*extension(&path.to_string_lossy()) {
        "html" | "htm" => "text/html",
        "xhtml" | "xht" => "application/xhtml+xml",
        "css" => "text/css",
        "js" | "mjs" => "text/javascript",
        "json" | "map" => "application/json",
        "xml" => "text/xml",
        "wasm" => "application/wasm",
        "txt" | "md" | "csv" | "log" => "text/plain",
        "vtt" => "text/vtt",
        "png" | "apng" => "image/png",
        "jpg" | "jpeg" | "jfif" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "ogv" => "video/ogg",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        _ => "application/octet-stream",
    }
}

/// The path of an address, without the slash at the start and with its `%20`s as they are meant. For addresses at `home`.
#[cfg(any(windows, test))]
pub fn path_of(url: &str, home: &str) -> Option<String> {
    let rest = url.strip_prefix(home)?;
    Some(crate::links::decoded(rest.split(['?', '#']).next()?))
}

/// The address of a file in the folder that `home` stands for.
#[cfg(any(windows, test))]
pub fn address(home: &str, name: &str) -> String {
    use std::fmt::Write as _;
    let mut out = home.to_owned();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::Folder;
    use std::fs;

    #[test]
    fn a_page_gets_only_the_files_of_its_folder() {
        let f = Folder::new(&std::env::temp_dir()).unwrap();
        let home = f.path().join("page");
        fs::create_dir_all(home.join("sub")).unwrap();
        fs::write(home.join("sub/a b.png"), "in").unwrap();
        fs::write(f.path().join("secret.txt"), "out").unwrap();
        let has = |p: &str| beside(&home, Path::new(p)).is_some();
        assert_eq!(beside(&home, Path::new("sub/a b.png")).unwrap().1, "image/png");
        assert!(has("sub/../sub/a b.png"));
        for bad in ["../secret.txt", "sub/../../secret.txt", "/etc/passwd", "", "sub", "missing", "a\0b"] {
            assert!(!has(bad), "{bad:?}");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink("sub/a b.png", home.join("near.png")).unwrap();
            symlink("../secret.txt", home.join("far.txt")).unwrap();
            symlink("..", home.join("up")).unwrap();
            assert!(has("near.png"));
            assert!(!has("far.txt") && !has("up/secret.txt"));
            // The page itself can be a link.
            assert!(open(&home.join("far.txt")).is_some());
            // The folder can be reached through one.
            symlink(&home, f.path().join("other")).unwrap();
            assert!(beside(&f.path().join("other"), Path::new("sub/a b.png")).is_some());
            let pipe = home.join("pipe");
            assert!(std::process::Command::new("mkfifo").arg(&pipe).status().unwrap().success());
            assert!(!has("pipe"));
        }
    }

    #[test]
    fn addresses_lead_back_to_names() {
        let home = "abplus-part://page/";
        for name in ["a b'(ü)[x]+.html", "50%.html", "what?#.html"] {
            assert_eq!(path_of(&address(home, name), home).as_deref(), Some(name));
        }
        assert_eq!(path_of("abplus-part://page/a.css?v=1#x", home).as_deref(), Some("a.css"));
        assert_eq!(path_of("abplus-part://other/a.css", home), None);
    }
}
