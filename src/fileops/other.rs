//! Files on the clipboard, copies and the Trash on Linux and Windows, through Rune.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use rune::{ClipboardContent, ClipboardOffer, Mods, TrashError, Tx};

use super::Clip;
use crate::State;
use crate::system::copy_all;

/// The menu of a file has "Cut". Windows marks such files in a way that Rune has no words for.
pub const CUTS: bool = cfg!(target_os = "linux");

/// Files as file managers of GNOME, Xfce and others put them on the clipboard: `copy` or `cut`, and then an address on each line.
const GNOME: &str = "x-special/gnome-copied-files";
/// KDE says `1` here when the files beside it were cut.
const KDE: &str = "application/x-kde-cutselection";

static ALT: AtomicBool = AtomicBool::new(false);

pub fn ab_alt_down() -> bool {
    ALT.load(Ordering::Relaxed)
}

/// For Rune's hook of a window.
pub fn on_modifiers(_: &mut State, mods: Mods, tx: &mut Tx) {
    ALT.store(mods.alt, Ordering::Relaxed);
    tx.live_only();
}

pub fn trash(path: &Path) -> Result<(), String> {
    rune::trash_paths([path]).map_err(|e| match e {
        TrashError::Batch { failed, .. } => failed.into_iter().map(|f| f.reason).collect::<Vec<_>>().join(", "),
        other => other.to_string(),
    })
}

pub fn copy_to(from: &Path, to: &Path) -> Result<(), String> {
    copy_all(from, to).map_err(|e| e.to_string())
}

pub fn copy_files(paths: &[PathBuf], cut: bool, tx: &mut Tx) {
    let mut offer = ClipboardOffer::new().files(paths.to_vec()).text(super::lines(paths, crate::files::id));
    #[cfg(target_os = "linux")]
    {
        let word = if cut { "cut" } else { "copy" };
        offer = offer.mime(GNOME, format!("{word}\n{}", super::lines(paths, crate::system::freedesktop::address)));
    }
    if cut {
        offer = offer.mime(KDE, "1");
    }
    tx.copy_formats(offer);
}

/// Hands over what is on the clipboard, once the app that has it has answered.
pub fn with_clip(_: &mut State, _ask: bool, tx: &mut Tx, then: impl FnOnce(&mut State, Clip, &mut Tx) + 'static) {
    tx.read_clipboard_format(GNOME, move |s: &mut State, said, tx| {
        if let Some(clip) = said.and_then(|s| from_gnome(&String::from_utf8_lossy(&s))) {
            return then(s, clip, tx);
        }
        tx.read_clipboard_format(KDE, move |_: &mut State, mark, tx| {
            let cut = mark.is_some_and(|m| m.first() == Some(&b'1'));
            tx.read_clipboard(move |s: &mut State, what: &ClipboardContent, tx| {
                let names = what.files().to_vec();
                then(s, Clip { count: names.len(), names: Some(names), cut }, tx);
            });
        });
    });
}

#[cfg(target_os = "linux")]
fn from_gnome(said: &str) -> Option<Clip> {
    let (word, list) = said.split_once('\n')?;
    let names = crate::system::freedesktop::files_in(list);
    (!names.is_empty()).then(|| Clip { count: names.len(), names: Some(names), cut: word.trim() == "cut" })
}

#[cfg(windows)]
fn from_gnome(_: &str) -> Option<Clip> {
    None
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn cut_files_are_told_from_copied_ones() {
        let clip = from_gnome("cut\nfile:///a%20b\nfile:///c").unwrap();
        assert_eq!((clip.cut, clip.count, clip.names.unwrap()), (true, 2, vec!["/a b".into(), "/c".into()]));
        assert!(!from_gnome("copy\nfile:///a").unwrap().cut);
        assert!(from_gnome("copy").is_none() && from_gnome("cut\nsftp://host/a").is_none());
    }
}
