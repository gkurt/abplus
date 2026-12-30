//! The apps of macOS that open files: which ones people use, and what AppKit says and does.

use std::ffi::{CStr, CString, OsStr, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;

use super::{Raw, Start, code_address};
use crate::load::file_name;
use crate::system::{c_path, home};

/// Where apps are, and what their names end in.
pub const APPS: &str = "/Applications";
pub const APP: &str = "app";
pub const OURS: &str = "local.lab.abplus";

// Popular apps by bundle id, best first. An id also stands for the ids that start with it, such as
// `com.adobe.Photoshop` for every year's Photoshop.

pub const EDITORS: &[&str] = &[
    "com.todesktop.230313mzl4w4u92", // Cursor
    "com.microsoft.VSCode",
    "dev.zed.Zed",
    "com.exafunction.windsurf",
    "com.sublimetext.4",
    "com.sublimetext.3",
    "com.apple.dt.Xcode",
    "com.jetbrains.intellij",
    "com.jetbrains.WebStorm",
    "com.jetbrains.pycharm",
    "com.jetbrains.goland",
    "com.jetbrains.rustrover",
    "com.jetbrains.CLion",
    "com.jetbrains.PhpStorm",
    "com.jetbrains.rubymine",
    "com.jetbrains.rider",
    "com.panic.Nova",
    "com.barebones.bbedit",
    "com.google.android.studio",
    "com.vscodium",
    "com.macromates.TextMate",
    "com.coteditor.CotEditor",
    "com.neovide.neovide",
    "org.vim.MacVim",
    "org.gnu.Emacs",
    "com.apple.TextEdit",
];
pub const MARKDOWN: &[&str] = &["abnerworks.Typora", "md.obsidian", "pro.writer.mac"];
pub const BROWSERS: &[&str] = &[
    "com.apple.Safari",
    "com.google.Chrome",
    "company.thebrowser",
    "org.mozilla.firefox",
    "com.microsoft.edgemac",
    "com.brave.Browser",
    "com.vivaldi.Vivaldi",
    "com.operasoftware.Opera",
    "com.kagi.kagimacOS",
    "app.zen-browser.zen",
];
pub const TABLES: &[&str] = &["com.apple.iWork.Numbers", "com.apple.Numbers", "com.microsoft.Excel", "org.libreoffice", "asc.onlyoffice.ONLYOFFICE"];
pub const PICTURES: &[&str] = &[
    "com.apple.Preview",
    "com.adobe.Photoshop",
    "com.figma.Desktop",
    "com.pixelmatorteam.pixelmator",
    "com.seriflabs.affinity",
    "com.canva.affinity",
    "com.bohemiancoding.sketch3",
    "com.adobe.illustrator",
    "com.flyingmeat.Acorn",
    "org.gimp.gimp",
    "com.apple.Photos",
];
pub const PDFS: &[&str] =
    &["com.apple.Preview", "com.adobe.Acrobat", "com.adobe.Reader", "com.readdle.PDFExpert-Mac", "net.sourceforge.skim-app.skim"];
pub const PLAYERS: &[&str] = &[
    "org.videolan.vlc",
    "com.colliderli.iina",
    "com.apple.QuickTimePlayerX",
    "com.firecore.infuse",
    "com.apple.Music",
    "com.apple.TV",
    "org.audacityteam.audacity",
];
pub const DATABASES: &[&str] = &[
    "com.tinyapp.TablePlus",
    "net.sourceforge.sqlitebrowser",
    "com.jetbrains.datagrip",
    "org.jkiss.dbeaver.core.product",
    "io.beekeeperstudio.desktop",
];
pub const DOCUMENTS: &[&str] =
    &["com.microsoft.Word", "com.apple.iWork.Pages", "com.apple.Pages", "org.libreoffice", "asc.onlyoffice.ONLYOFFICE", "com.apple.TextEdit"];
pub const SLIDES: &[&str] = &["com.apple.iWork.Keynote", "com.apple.Keynote", "com.microsoft.Powerpoint", "org.libreoffice"];
pub const ARCHIVES: &[&str] = &["com.apple.archiveutility", "com.aone.keka", "cx.c3.theunarchiver", "com.macitbetter.betterzip"];

/// Apps that say they open nearly everything, but are not for looking at a file.
pub const ODD: &[&str] = &[
    "com.apple.Automator",
    "com.apple.shortcuts",
    "com.apple.ScriptEditor2",
    "com.apple.Console",
    "com.apple.FontBook",
    "com.apple.ColorSyncUtility",
    "com.apple.BluetoothFileExchange",
    "com.apple.installer",
    "com.google.Chrome.app.",
    "com.microsoft.edgemac.app.",
];

/// Terminals by bundle id. macOS's own comes last: a person who has another one picked it.
pub const TERMINALS: &[(&str, Start)] = &[
    ("com.mitchellh.ghostty", Start::Folder),
    ("com.googlecode.iterm2", Start::Folder),
    ("dev.warp.Warp-Stable", Start::Folder),
    ("dev.warp.Warp-Preview", Start::Folder),
    // `wezterm-gui start --cwd DIR`. It ignores folders it is asked to open.
    ("com.github.wez.wezterm", Start::Args(&["start", "--cwd"])),
    ("net.kovidgoyal.kitty", Start::Args(&["--directory"])),
    ("org.alacritty", Start::Args(&["--working-directory"])),
    ("com.raphaelamorim.rio", Start::Args(&["--working-dir"])),
    // The new copy hands `open DIR` to the running one and quits.
    ("org.tabby", Start::Args(&["open"])),
    // Opens a tab and types `cd DIR` in it.
    ("co.zeit.hyper", Start::Folder),
    ("com.cmuxterm.app", Start::Folder),
    ("com.apple.Terminal", Start::Folder),
];

/// Claude's app opens files in a chat, unless it gets an address that names Claude Code.
pub const CLAUDE: &str = "com.anthropic.claudefordesktop";

pub fn matches(id: &str, known: &str) -> bool {
    id.get(..known.len()).is_some_and(|start| start.eq_ignore_ascii_case(known))
}

/// Whether an app is where people keep their apps, and not a part of another app or a copy in a build folder.
pub fn is_installed(path: &Path) -> bool {
    let nested = path.parent().is_some_and(|p| p.ancestors().any(|a| a.extension() == Some(OsStr::new("app"))));
    let places = [
        "/Applications",
        "/System/Applications",
        "/System/Cryptexes",
        "/System/Volumes/Preboot/Cryptexes",
        "/System/Library/CoreServices/Applications",
    ];
    !nested && (places.iter().any(|p| path.starts_with(p)) || path.starts_with(home().join("Applications")))
}

unsafe extern "C" {
    fn ab_apps(file: *const c_char, ids: *const *const c_char, id_count: usize, paths: *const *const c_char, path_count: usize) -> *mut c_char;
    fn ab_app_icon(app: *const c_char, rgba: *mut u8, side: usize) -> bool;
    #[allow(clippy::too_many_arguments)]
    fn ab_open_in(
        app: *const c_char,
        path: *const c_char,
        kind: u8,
        args: *const *const c_char,
        count: usize,
        done: extern "C" fn(*mut c_void, *const c_char),
        context: *mut c_void,
    );
    fn ab_reveal(path: *const c_char);
    fn free(p: *mut c_void);
}

fn c_string(s: impl AsRef<OsStr>) -> CString {
    // Paths and arguments can't hold a zero byte.
    c_path(s.as_ref().as_ref()).unwrap_or_default()
}

/// The strings and the pointers to them. The strings have to outlive the pointers.
fn c_list<T: AsRef<OsStr>>(items: impl IntoIterator<Item = T>) -> (Vec<CString>, Vec<*const c_char>) {
    let strings: Vec<CString> = items.into_iter().map(c_string).collect();
    let pointers = strings.iter().map(|s| s.as_ptr()).collect();
    (strings, pointers)
}

/// Reads what `ab_apps` writes.
fn parse(text: &str) -> Vec<Raw> {
    let one = |line: &str| {
        let mut parts = line.splitn(4, '\t');
        Some(Raw { flag: parts.next()?.chars().next()?, id: parts.next()?.into(), name: parts.next()?.into(), path: parts.next()?.into() })
    };
    text.lines().filter_map(one).collect()
}

/// The apps for a file, best first, then those of `ids` and the one in `last` that are installed.
pub fn apps(file: &Path, ids: &[&str], last: Option<&Path>) -> Vec<Raw> {
    let (_ids, ids) = c_list(ids);
    let (_paths, paths) = c_list(last);
    let file = c_string(file);
    // SAFETY: the lists hold as many valid strings as their lengths say, and the answer is a string that we free.
    let answer = unsafe {
        let p = ab_apps(file.as_ptr(), ids.as_ptr(), ids.len(), paths.as_ptr(), paths.len());
        let answer = if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() };
        free(p.cast());
        answer
    };
    parse(&answer)
}

pub fn icon_of(app: &Path, side: u32) -> Option<(u32, u32, Vec<u8>)> {
    let mut rgba = vec![0; (side * side * 4) as usize];
    // SAFETY: the buffer holds `side` rows of `side` pixels.
    unsafe { ab_app_icon(c_string(app).as_ptr(), rgba.as_mut_ptr(), side as usize) }.then_some((side, side, rgba))
}

pub fn app_name(app: &Path) -> String {
    file_name(app).trim_end_matches(".app").to_owned()
}

pub fn file_manager() -> PathBuf {
    "/System/Library/CoreServices/Finder.app".into()
}

pub fn reveal(file: &Path) -> Result<(), String> {
    // SAFETY: the string outlives the call.
    unsafe { ab_reveal(c_string(file).as_ptr()) };
    Ok(())
}

pub fn start_claude_code(app: &Path, file: &Path) -> Result<(), String> {
    start(app, Path::new(&code_address(file)), Start::Address)
}

/// Opens a file, a folder or an address with an app, and waits until macOS has answered.
pub fn start(app: &Path, target: &Path, how: Start) -> Result<(), String> {
    extern "C" fn done(context: *mut c_void, error: *const c_char) {
        // SAFETY: `context` is the box made below, and AppKit answers once.
        let send = unsafe { Box::from_raw(context.cast::<Sender<Option<String>>>()) };
        let error = (!error.is_null()).then(|| unsafe { CStr::from_ptr(error) }.to_string_lossy().into_owned());
        let _ = send.send(error);
    }
    let name = app.file_stem().unwrap_or_default().to_string_lossy();
    if !app.exists() {
        return Err(format!("{name} is no longer installed."));
    }
    let args = match how {
        Start::Folder | Start::Address => vec![],
        Start::Args(before) => before.iter().map(OsStr::new).chain([target.as_os_str()]).collect(),
    };
    let (_args, args) = c_list(args);
    let (app, path) = (c_string(app), c_string(target));
    let (send, receive) = channel::<Option<String>>();
    // SAFETY: the strings outlive the call, which copies them. `done` gets the box back.
    let kind = if how == Start::Address { 2 } else { u8::from(target.is_dir()) };
    unsafe { ab_open_in(app.as_ptr(), path.as_ptr(), kind, args.as_ptr(), args.len(), done, Box::into_raw(Box::new(send)).cast()) };
    match receive.recv_timeout(Duration::from_secs(60)) {
        Ok(None) => Ok(()),
        Ok(Some(why)) => Err(format!("{name} did not open: {why}")),
        Err(_) => Err(format!("{name} did not respond.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_lines_from_macos_are_skipped() {
        assert_eq!(
            parse("d\ta.b\tName\t/x/Name.app\njunk\n\n"),
            [Raw { flag: 'd', id: "a.b".into(), name: "Name".into(), path: "/x/Name.app".into() }]
        );
    }

    #[test]
    fn an_id_stands_for_longer_ones() {
        assert!(matches("com.adobe.Photoshop", "com.adobe.photoshop") && !matches("com.adobe", "com.adobe.Photoshop"));
    }
}
