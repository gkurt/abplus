//! The apps of Linux that open files, from their `.desktop` files.

use std::ffi::OsString;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::{Raw, Start, code_address, project};
use crate::load::file_name;
use crate::system::freedesktop::{Entry, Registry};
use crate::system::{home, tool, why_not_started};

/// Where apps are, and what their names end in.
pub const APPS: &str = "/usr/share/applications";
pub const APP: &str = "desktop";
pub const OURS: &str = "local.lab.abplus";
/// Not an app of its own: `claude` in a terminal, or what it has registered for its links.
pub const CLAUDE: &str = "claude-code";
/// An app that ends within this time with an error did not open.
const START: Duration = Duration::from_millis(700);

// Popular apps by the names of their `.desktop` files, best first. A name also stands for longer ones, such as
// `jetbrains-idea` for `jetbrains-idea-ce`.

pub const EDITORS: &[&str] = &[
    "cursor",
    "code",
    "com.visualstudio.code",
    "dev.zed.Zed",
    "windsurf",
    "sublime_text",
    "com.sublimetext",
    "jetbrains",
    "com.jetbrains",
    "android-studio",
    "codium",
    "com.vscodium",
    "org.gnome.Builder",
    "org.kde.kate",
    "org.gnome.TextEditor",
    "org.gnome.gedit",
    "org.kde.kwrite",
    "org.xfce.mousepad",
    "xed",
    "pluma",
    "geany",
    "neovide",
    "nvim",
    "gvim",
    "vim",
    "emacs",
];
pub const MARKDOWN: &[&str] = &["typora", "md.obsidian", "obsidian", "org.gnome.gitlab.somas.Apostrophe", "com.github.marktext"];
pub const BROWSERS: &[&str] = &[
    "org.mozilla.firefox",
    "firefox",
    "google-chrome",
    "com.google.Chrome",
    "chromium",
    "org.chromium.Chromium",
    "brave-browser",
    "com.brave.Browser",
    "microsoft-edge",
    "com.microsoft.Edge",
    "vivaldi",
    "opera",
    "app.zen_browser.zen",
    "org.gnome.Epiphany",
];
pub const TABLES: &[&str] =
    &["libreoffice-calc", "org.libreoffice.LibreOffice.calc", "onlyoffice-desktopeditors", "org.onlyoffice", "gnumeric", "org.gnumeric"];
pub const PICTURES: &[&str] = &[
    "org.gnome.Loupe",
    "org.gnome.eog",
    "org.kde.gwenview",
    "org.xfce.ristretto",
    "gimp",
    "org.gimp.GIMP",
    "org.inkscape.Inkscape",
    "org.kde.krita",
    "com.github.PintaProject.Pinta",
    "org.gnome.Shotwell",
];
pub const PDFS: &[&str] =
    &["org.gnome.Papers", "org.gnome.Evince", "org.kde.okular", "atril", "xreader", "com.github.xournalpp.xournalpp", "org.pwmt.zathura"];
pub const PLAYERS: &[&str] = &[
    "vlc",
    "org.videolan.VLC",
    "mpv",
    "io.mpv.Mpv",
    "io.github.celluloid_player.Celluloid",
    "org.gnome.Showtime",
    "org.gnome.Totem",
    "org.gnome.Decibels",
    "org.kde.haruna",
    "org.kde.dragonplayer",
    "org.gnome.Rhythmbox3",
    "audacity",
    "org.audacityteam.Audacity",
];
pub const DATABASES: &[&str] = &["sqlitebrowser", "org.sqlitebrowser", "jetbrains-datagrip", "dbeaver", "io.dbeaver", "beekeeper-studio"];
pub const DOCUMENTS: &[&str] =
    &["libreoffice-writer", "org.libreoffice.LibreOffice.writer", "onlyoffice-desktopeditors", "org.onlyoffice", "abiword"];
pub const SLIDES: &[&str] = &["libreoffice-impress", "org.libreoffice.LibreOffice.impress", "onlyoffice-desktopeditors", "org.onlyoffice"];
pub const ARCHIVES: &[&str] = &["org.gnome.FileRoller", "org.kde.ark", "engrampa", "xarchiver", "io.github.peazip"];

/// Apps that say they open files of others.
pub const ODD: &[&str] = &["wine-extension", "display-im6", "display-im7"];

/// Terminals by the names of their `.desktop` files. Those that come with a desktop are last: a person who has another one picked it.
pub const TERMINALS: &[(&str, Start)] = &[
    ("com.mitchellh.ghostty", Start::Args(&["--working-directory="])),
    ("org.wezfurlong.wezterm", Start::Args(&["start", "--cwd"])),
    ("kitty", Start::Args(&["--directory"])),
    ("Alacritty", Start::Args(&["--working-directory"])),
    ("foot", Start::Args(&["--working-directory="])),
    ("com.gexperts.Tilix", Start::Args(&["--working-directory="])),
    ("terminator", Start::Args(&["--working-directory="])),
    ("org.gnome.Ptyxis", Start::Args(&["--new-window", "--working-directory="])),
    ("org.gnome.Console", Start::Args(&["--working-directory="])),
    ("org.gnome.Terminal", Start::Args(&["--working-directory="])),
    ("org.kde.konsole", Start::Args(&["--workdir"])),
    ("xfce4-terminal", Start::Args(&["--working-directory="])),
    ("mate-terminal", Start::Args(&["--working-directory="])),
    ("io.elementary.terminal", Start::Args(&["--working-directory="])),
    ("lxterminal", Start::Args(&["--working-directory="])),
    ("qterminal", Start::Args(&["--workdir"])),
];

/// What comes before a command that a terminal should run. The others take `-e`.
const RUNS: &[(&str, &[&str])] = &[
    ("org.wezfurlong.wezterm", &["start", "--"]),
    ("kitty", &[]),
    ("foot", &[]),
    ("terminator", &["-x"]),
    ("org.gnome.Ptyxis", &["--new-window", "--"]),
    ("org.gnome.Console", &["--"]),
    ("org.gnome.Terminal", &["--"]),
    ("xfce4-terminal", &["-x"]),
    ("mate-terminal", &["-x"]),
];

pub fn matches(id: &str, known: &str) -> bool {
    let Some((start, rest)) = id.split_at_checked(known.len()) else { return false };
    start.eq_ignore_ascii_case(known) && !rest.starts_with(char::is_alphanumeric)
}

/// Nothing puts the apps of build folders in the lists of a desktop.
pub fn is_installed(_: &Path) -> bool {
    true
}

fn raw(e: &Entry, flag: char) -> Raw {
    Raw { flag: if e.hidden && flag != 'd' { 'h' } else { flag }, id: e.id.clone(), name: e.name.clone(), path: e.path.clone() }
}

/// The apps for a file, best first, then those of `ids` and the one in `last` that are installed, and the terminals.
pub fn apps(file: &Path, ids: &[&str], last: Option<&Path>) -> Vec<Raw> {
    let all = Registry::now();
    let (listed, first) = all.apps_for(&all.type_of(file));
    let mut out: Vec<Raw> = first.map(|e| raw(e, 'd')).into_iter().chain(listed.iter().map(|e| raw(e, 'l'))).collect();
    out.extend(all.apps().iter().filter(|e| ids.iter().any(|i| matches(&e.id, i))).map(|e| raw(e, 'i')));
    let claude = claude(&all);
    if let Some(last) = last.filter(|l| claude.as_deref() != Some(l)) {
        let id = last.file_stem().unwrap_or_default().to_string_lossy();
        out.extend(all.apps().iter().find(|e| e.path == last).cloned().or_else(|| Entry::read(last, &id)).map(|e| raw(&e, 'i')));
    }
    let known = |e: &&Entry| TERMINALS.iter().any(|t| matches(&e.id, t.0));
    out.extend(all.apps().iter().filter(|e| e.is_terminal && !e.hidden && !known(e)).map(|e| raw(e, 't')));
    out.extend(claude.map(|path| Raw { flag: 'l', id: CLAUDE.into(), name: "Claude Code".into(), path }));
    out
}

/// What starts Claude Code: the handler of its links, Claude's app, or the program itself.
fn claude(all: &Registry) -> Option<PathBuf> {
    let handler = ["claude-cli", "claude"].iter().find_map(|s| all.apps_for(&format!("x-scheme-handler/{s}")).1);
    if let Some(e) = handler {
        return Some(e.path.clone());
    }
    let own = [".local/bin/claude", ".claude/local/claude"].map(|p| home().join(p));
    let program = tool("claude").or_else(|| own.into_iter().find(|p| p.is_file()))?;
    terminal(all, &[]).map(|_| program)
}

pub fn icon_of(app: &Path, side: u32) -> Option<(u32, u32, Vec<u8>)> {
    rune::image::app_icon_rgba(app, side).ok().or_else(|| {
        let claude = file_name(app).contains("claude");
        let names: &[&str] = if claude { &["claude", "utilities-terminal"] } else { &["application-x-executable", "application-default-icon"] };
        rune::image::themed_icon_rgba(names, None, side, 1).ok().flatten()
    })
}

pub fn app_name(app: &Path) -> String {
    let stem = app.file_stem().unwrap_or_default().to_string_lossy();
    Entry::read(app, &stem).map_or_else(|| stem.into_owned(), |e| e.name)
}

/// The app that shows folders.
pub fn file_manager() -> PathBuf {
    let all = Registry::now();
    all.apps_for("inode/directory").1.map(|e| e.path.clone()).unwrap_or_default()
}

pub fn reveal(file: &Path) -> Result<(), String> {
    rune::reveal_path(file).map_err(|e| e.to_string())
}

pub fn start_claude_code(app: &Path, file: &Path) -> Result<(), String> {
    let root = project(file);
    let all = Registry::now();
    let handles = |s: &str| all.apps_for(&format!("x-scheme-handler/{s}")).1.is_some_and(|e| e.path == app);
    if handles("claude-cli") {
        let inside = file.strip_prefix(&root).ok().filter(|p| !p.as_os_str().is_empty()).map(|p| format!("@{} ", p.display()));
        let address = format!("claude-cli://open?cwd={}&q={}", encoded(&root.to_string_lossy()), encoded(&inside.unwrap_or_default()));
        return start(app, Path::new(&address), Start::Address);
    }
    if handles("claude") {
        return start(app, Path::new(&code_address(file)), Start::Address);
    }
    let command = terminal(&all, &[app.into()]).ok_or("No terminal was found.")?;
    launch(command, &root, "Claude Code")
}

fn encoded(text: &str) -> String {
    let one = |b: u8| if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") };
    text.bytes().map(one).collect()
}

/// A terminal that runs a command.
fn terminal(all: &Registry, command: &[OsString]) -> Option<Vec<OsString>> {
    let mut out = if let Some(chosen) = tool("xdg-terminal-exec") {
        vec![chosen.into()]
    } else {
        let known = TERMINALS.iter().find_map(|t| all.apps().iter().find(|e| matches(&e.id, t.0)));
        let app = known.or_else(|| all.apps().iter().find(|e| e.is_terminal))?;
        let before = RUNS.iter().find(|r| matches(&app.id, r.0)).map_or(&["-e"][..], |r| r.1);
        app.program().into_iter().chain(before.iter().map(OsString::from)).collect()
    };
    out.extend_from_slice(command);
    Some(out)
}

/// Opens a file, a folder or an address with an app, or a terminal in a folder.
pub fn start(app: &Path, target: &Path, how: Start) -> Result<(), String> {
    let stem = app.file_stem().unwrap_or_default().to_string_lossy();
    if !app.exists() {
        return Err(format!("{stem} is no longer installed."));
    }
    let entry = Entry::read(app, &stem).ok_or_else(|| format!("{stem} can't be started. Its program is missing."))?;
    let mut command = match how {
        Start::Args(before) => given(entry.program(), before, target),
        Start::Folder if entry.is_terminal => entry.program(),
        Start::Folder | Start::Address => entry.command(target),
    };
    if entry.in_terminal {
        command = terminal(&Registry::now(), &command).ok_or("No terminal was found.")?;
    }
    let folder = if target.is_dir() { target } else { target.parent().filter(|p| p.is_absolute()).unwrap_or(Path::new("/")) };
    launch(command, folder, &entry.name)
}

/// The last of `before` can end in `=`, and then the folder belongs to it.
fn given(mut command: Vec<OsString>, before: &[&str], folder: &Path) -> Vec<OsString> {
    command.extend(before.iter().map(OsString::from));
    match command.last_mut() {
        Some(last) if before.last().is_some_and(|b| b.ends_with('=')) => last.push(folder),
        _ => command.push(folder.into()),
    }
    command
}

/// Starts a program that goes on when AB+ quits.
fn launch(command: Vec<OsString>, folder: &Path, name: &str) -> Result<(), String> {
    let [program, args @ ..] = &command[..] else { return Err(format!("{name} has no program.")) };
    let quiet = Stdio::null;
    let mut child = Command::new(program)
        .args(args)
        .current_dir(folder)
        .stdin(quiet())
        .stdout(quiet())
        .stderr(quiet())
        .process_group(0)
        .spawn()
        .map_err(|e: io::Error| format!("{name} did not open: {}", why_not_started(&program.to_string_lossy(), &e)))?;
    let started = Instant::now();
    while started.elapsed() < START {
        match child.try_wait() {
            Ok(Some(how)) if !how.success() => return Err(format!("{name} did not open. It ended with an error ({how}).")),
            Ok(Some(_)) => return Ok(()),
            _ => thread::sleep(Duration::from_millis(20)),
        }
    }
    // Something has to take note of its end.
    thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::Folder;
    use std::fs;

    #[test]
    fn names_stand_for_longer_ones() {
        assert!(matches("jetbrains-idea-ce", "jetbrains") && matches("code-oss", "code") && matches("Code", "code"));
        assert!(!matches("codeblocks", "code") && !matches("cod", "code"));
    }

    #[test]
    fn terminals_get_the_folder() {
        let words = |before: &'static [&'static str]| given(vec!["t".into()], before, Path::new("/a b"));
        assert_eq!(words(&["start", "--cwd"]), ["t", "start", "--cwd", "/a b"]);
        assert_eq!(words(&["--new", "--dir="]), ["t", "--new", "--dir=/a b"]);
    }

    #[test]
    fn files_reach_a_program_and_failures_are_told() {
        let f = Folder::new(&std::env::temp_dir()).unwrap();
        let at = |p: &str| f.path().join(p);
        let app = |name: &str, exec: &str| fs::write(at(name), format!("[Desktop Entry]\nName=Test\nExec={exec}\n")).unwrap();
        app("copy.desktop", &format!("cp %f {}", at("out").display()));
        app("fail.desktop", "false %f");
        app("gone.desktop", "no-such-program %f");
        fs::write(at("a b $HOME;ü.txt"), "text").unwrap();
        start(&at("copy.desktop"), &at("a b $HOME;ü.txt"), Start::Folder).unwrap();
        assert_eq!(fs::read(at("out")).unwrap(), b"text");
        let why = |name: &str| start(&at(name), &at("out"), Start::Folder).unwrap_err();
        assert!(why("fail.desktop").contains("ended with an error"));
        assert!(why("gone.desktop").contains("missing") && why("none.desktop").contains("no longer installed"));
        assert_eq!(app_name(&at("copy.desktop")), "Test");
    }
}
