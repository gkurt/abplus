//! What AB+ is asked to show from outside: files on the command line, addresses, and what a second start hands to the first one.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use rune::{LaunchArgs, Tx};

use crate::system::IS_MACOS;
use crate::window::{Place, WinId};
use crate::{State, compare, links};

/// The name that the first start keeps, so that later ones find it.
const ID: &str = "local.lab.abplus";

/// Something to show.
#[derive(Clone, PartialEq, Debug)]
pub enum Asked {
    File(PathBuf),
    /// An address of ours.
    Address(String),
    Compare(PathBuf, PathBuf),
}

/// Reads a command line whose relative names start in `folder`.
pub fn read(args: &[OsString], folder: &Path) -> Vec<Asked> {
    let whole = |name: &OsString| std::path::absolute(folder.join(name)).unwrap_or_else(|_| name.into());
    if let [command, a, b, ..] = args
        && command == compare::COMMAND
    {
        return vec![Asked::Compare(whole(a), whole(b))];
    }
    let one = |arg: &OsString| match arg.to_str() {
        Some(text) if text.starts_with('-') => None,
        Some(text) if text.starts_with("abplus:") => Some(Asked::Address(text.into())),
        Some(text) if text.starts_with("file://") => local(text).map(Asked::File),
        _ => Some(Asked::File(whole(arg))),
    };
    args.iter().filter_map(one).collect()
}

/// The file that a `file://` address names. Desktops hand over files like that.
fn local(address: &str) -> Option<PathBuf> {
    let rest = address.strip_prefix("file://")?;
    let path = links::decoded(&rest[rest.find('/')?..]);
    // Before the letter of a disk there is one more.
    Some(if cfg!(windows) { path.trim_start_matches('/').into() } else { path.into() })
}

/// The files and folders in an address of ours, which is how Finder's menu and the command ask. Anything can open such an address, so it
/// may only show something.
pub fn files_in(url: &str, what: &str) -> Vec<PathBuf> {
    let Some(list) = url.strip_prefix("abplus:").and_then(|u| u.trim_start_matches('/').strip_prefix(what)?.strip_prefix('?')) else {
        return Vec::new();
    };
    list.split('&')
        .filter_map(|p| p.strip_prefix("file="))
        .take(1000)
        .map(|p| PathBuf::from(links::decoded(p)))
        .filter(|p| p.is_absolute() && p.exists())
        .collect()
}

/// Whether this is the only start of AB+. Otherwise the first one has got what this one was asked for. macOS sees to that itself, and a
/// start with settings of its own is apart from the others.
pub fn is_first() -> bool {
    if IS_MACOS {
        return true;
    }
    // Desktops find the icon and the name of a window by this.
    rune::set_app_id(ID);
    let apart = cfg!(any(test, feature = "tooling")) || std::env::var_os("ABP_SETTINGS").is_some();
    apart || rune::single_instance(ID)
}

/// Another start has handed over what it was asked for.
pub fn started_again(s: &mut State, again: LaunchArgs, tx: &mut Tx) {
    let folder = again.cwd().map_or_else(crate::system::home, Path::to_owned);
    if again.args().iter().any(|a| a == "--new-window") {
        s.front = s.open_window(None, Place::Beside, tx);
    }
    let w = s.some_window(tx);
    for asked in read(again.args(), &folder) {
        s.show_asked(w, asked);
    }
    s.raise(s.front);
}

impl State {
    pub fn show_asked(&mut self, w: WinId, asked: Asked) {
        match asked {
            Asked::File(path) => self.show_from_outside(w, &path),
            Asked::Address(url) => self.show_address(w, &url),
            Asked::Compare(a, b) => self.compare(w, &a, &b),
        }
    }

    pub fn show_address(&mut self, w: WinId, url: &str) {
        match &files_in(url, "compare")[..] {
            [a, b] => self.compare(w, a, b),
            _ => self.ask_convert(w, files_in(url, "convert").into_iter().filter(|p| p.is_file()).collect()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_line_names_what_to_show() {
        let folder = std::env::temp_dir();
        let read = |args: &[&str]| read(&args.iter().map(OsString::from).collect::<Vec<_>>(), &folder);
        let file = |name: &str| Asked::File(folder.join(name));
        assert_eq!(read(&["a.csv", "--", "b c.csv"]), [file("a.csv"), file("b c.csv")]);
        assert_eq!(read(&["--compare", "a", "b"]), [Asked::Compare(folder.join("a"), folder.join("b"))]);
        assert_eq!(read(&["abplus:convert?file=/a"]), [Asked::Address("abplus:convert?file=/a".into())]);
        #[cfg(unix)]
        assert_eq!(read(&["file:///tmp/a%20b", "file://host/c"]), [Asked::File("/tmp/a b".into()), Asked::File("/c".into())]);
        assert!(read(&[]).is_empty());
    }
}
