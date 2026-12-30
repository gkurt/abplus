//! Shortcuts that both a menu and a tooltip name.

use std::borrow::Cow;

use crate::system::IS_MACOS;

/// F1 does the same.
pub const COMMANDS: &str = "cmd+shift+p";
pub const SETTINGS: &str = "cmd+,";
pub const NEW_TAB: &str = "cmd+t";
pub const CLOSE_TAB: &str = "cmd+w";
pub const REOPEN_TAB: &str = "cmd+shift+t";
pub const CLOSE_PANEL: &str = "cmd+shift+w";
pub const OPEN: &str = "cmd+o";
pub const CONVERT: &str = "cmd+shift+s";
pub const SAVE: &str = "cmd+s";
pub const EDIT: &str = "cmd+e";
pub const FIND: &str = "cmd+f";
pub const COMPARE: &str = "cmd+shift+d";
pub const OPEN_LAST: &str = "cmd+shift+e";
// Cmd is Ctrl outside macOS, so these need another key there.
pub const TERMINAL: &str = if IS_MACOS { "cmd+ctrl+t" } else { "cmd+shift+c" };
pub const TAB_TO_WINDOW: &str = if IS_MACOS { "cmd+ctrl+n" } else { "cmd+alt+n" };
pub const MERGE: &str = if IS_MACOS { "cmd+ctrl+m" } else { "cmd+alt+m" };
pub const SIDE: &str = "cmd+b";
pub const REPO: &str = "cmd+shift+g";
pub const THEME: &str = "cmd+shift+l";
pub const MAXIMIZE: &str = "cmd+shift+m";
pub const FULL_SCREEN: &str = "cmd+shift+f";
/// The same two while nothing is being typed.
pub const MAXIMIZE_LETTER: &str = "M";
pub const FULL_SCREEN_LETTER: &str = "F";
/// These are left out of the menus, where they would take the arrows from text fields.
pub const BACK: &str = "alt+left";
pub const FORWARD: &str = "alt+right";
pub const ACTUAL_SIZE: &str = "cmd+0";
/// Alone, as Cmd-1 is left for tabs.
pub const WHOLE_SIZE: &str = "1";
pub const ZOOM_IN: &str = "cmd+=";
pub const ZOOM_OUT: &str = "cmd+-";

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
            if !matches!(c, '-' | ' ') {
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
            ("Drop a file", "Drop a file"),
        ];
        for (signs, words) in all {
            assert_eq!(spelled(signs), words);
        }
    }
}
