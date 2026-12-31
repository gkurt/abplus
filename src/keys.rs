//! Shortcuts that both a menu and a tooltip name.

use std::borrow::Cow;

use crate::system::IS_MACOS;

/// F1 does the same.
pub const COMMANDS: &str = "mod+shift+p";
pub const SETTINGS: &str = "mod+,";
pub const NEW_TAB: &str = "mod+t";
pub const CLOSE_TAB: &str = "mod+w";
pub const REOPEN_TAB: &str = "mod+shift+t";
pub const CLOSE_PANEL: &str = "mod+shift+w";
pub const OPEN: &str = "mod+o";
pub const CONVERT: &str = "mod+alt+s";
pub const SAVE_AS: &str = "mod+shift+s";
pub const SAVE: &str = "mod+s";
pub const EDIT: &str = "mod+e";
pub const FIND: &str = "mod+f";
/// Cmd-Shift-F is taken by full screen.
pub const SEARCH: &str = "mod+alt+f";
pub const COMPARE: &str = "mod+shift+d";
pub const OPEN_LAST: &str = "mod+shift+e";
// `mod` is Ctrl outside macOS, so these need another key there. `cmd` would be the key with the logo.
pub const TERMINAL: &str = if IS_MACOS { "mod+ctrl+t" } else { "mod+shift+c" };
pub const TAB_TO_WINDOW: &str = if IS_MACOS { "mod+ctrl+n" } else { "mod+alt+n" };
pub const MERGE: &str = if IS_MACOS { "mod+ctrl+m" } else { "mod+alt+m" };
pub const SIDE: &str = "mod+b";
pub const DETAILS: &str = "mod+i";
pub const REPO: &str = "mod+shift+g";
pub const THEME: &str = "mod+shift+l";
pub const MAXIMIZE: &str = "mod+shift+m";
pub const FULL_SCREEN: &str = "mod+shift+f";
/// The same two while nothing is being typed.
pub const MAXIMIZE_LETTER: &str = "M";
pub const FULL_SCREEN_LETTER: &str = "F";
/// These are left out of the menus, where they would take the arrows from text fields.
pub const BACK: &str = "alt+left";
pub const FORWARD: &str = "alt+right";
pub const ACTUAL_SIZE: &str = "mod+0";
/// Alone, as Cmd-1 is left for tabs.
pub const WHOLE_SIZE: &str = "1";
pub const ZOOM_IN: &str = "mod+=";
pub const ZOOM_OUT: &str = "mod+-";

/// A text with macOS's signs for keys, in the words of the system it runs on: `⇧⌘P` is Ctrl+Shift+P elsewhere.
pub fn in_words(text: &str) -> Cow<'_, str> {
    if IS_MACOS { text.into() } else { spelled(text).into() }
}

fn spelled(text: &str) -> String {
    const SIGNS: [(char, &str); 4] = [('⌃', "Ctrl"), ('⌘', "Ctrl"), ('⌥', "Alt"), ('⇧', "Shift")];
    let (mut out, mut held) = (String::new(), Vec::new());
    for c in text.chars() {
        if let Some(at) = SIGNS.iter().position(|s| s.0 == c) {
            held.push(at);
            continue;
        }
        held.sort_unstable();
        for at in held.drain(..) {
            out += SIGNS[at].1;
            // A key that is held for a click, or alone.
            if !matches!(c, '-' | ' ' | '.') {
                out.push('+');
            }
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_become_words() {
        let all = [
            ("F1 or ⇧⌘P", "F1 or Ctrl+Shift+P"),
            ("⌥← and ⌥→", "Alt+← and Alt+→"),
            ("⌥-click a tab", "Alt-click a tab"),
            ("⌥ in the menu", "Alt in the menu"),
            ("10 with ⇧. Then", "10 with Shift. Then"),
            ("Drop a file", "Drop a file"),
        ];
        for (signs, words) in all {
            assert_eq!(spelled(signs), words);
        }
    }
}
