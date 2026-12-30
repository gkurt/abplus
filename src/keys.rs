//! Shortcuts that both a menu and a tooltip name.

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
/// Cmd-Shift-F is taken by full screen.
pub const SEARCH: &str = "cmd+alt+f";
pub const COMPARE: &str = "cmd+shift+d";
pub const OPEN_LAST: &str = "cmd+shift+e";
pub const TERMINAL: &str = "cmd+ctrl+t";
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
