//! "Open in": the other apps that can open a file.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, CString, OsStr, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;

use rune::{El, FileDialogOptions, Pixels, Tx, el, icon, row};
use rune_kit::{ButtonSkin, ButtonVariant, IconButton, IconButtonVariant, Kit, Menu, MenuEntry, MenuItem, MenuState, Placement};

use crate::load::file_name;
use crate::pane::{Open, PaneId};
use crate::system::{REVEAL, c_path, home};
use crate::viewer::{Viewer, plain_name};
use crate::window::WinId;
use crate::{Done, State};

/// Suggested apps in the menu itself. The rest go under "More".
const SHORT: usize = 8;
const ICON: f32 = 16.0;
/// Where `Settings::open_in` keeps the terminal. No extension has a dot in it.
const TERMINAL: &str = ".terminal";
const OURS: &str = "local.lab.abplus";
const FINDER: &str = "/System/Library/CoreServices/Finder.app";

// Popular apps by bundle id, best first. An id also stands for the ids that start with it, such as
// `com.adobe.Photoshop` for every year's Photoshop.

const EDITORS: &[&str] = &[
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
const MARKDOWN: &[&str] = &["abnerworks.Typora", "md.obsidian", "pro.writer.mac"];
const BROWSERS: &[&str] = &[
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
const TABLES: &[&str] = &["com.apple.iWork.Numbers", "com.apple.Numbers", "com.microsoft.Excel", "org.libreoffice", "asc.onlyoffice.ONLYOFFICE"];
const PICTURES: &[&str] = &[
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
const PDFS: &[&str] = &["com.apple.Preview", "com.adobe.Acrobat", "com.adobe.Reader", "com.readdle.PDFExpert-Mac", "net.sourceforge.skim-app.skim"];
const PLAYERS: &[&str] = &[
    "org.videolan.vlc",
    "com.colliderli.iina",
    "com.apple.QuickTimePlayerX",
    "com.firecore.infuse",
    "com.apple.Music",
    "com.apple.TV",
    "org.audacityteam.audacity",
];
const DATABASES: &[&str] = &[
    "com.tinyapp.TablePlus",
    "net.sourceforge.sqlitebrowser",
    "com.jetbrains.datagrip",
    "org.jkiss.dbeaver.core.product",
    "io.beekeeperstudio.desktop",
];
const DOCUMENTS: &[&str] =
    &["com.microsoft.Word", "com.apple.iWork.Pages", "com.apple.Pages", "org.libreoffice", "asc.onlyoffice.ONLYOFFICE", "com.apple.TextEdit"];
const SLIDES: &[&str] = &["com.apple.iWork.Keynote", "com.apple.Keynote", "com.microsoft.Powerpoint", "org.libreoffice"];
const ARCHIVES: &[&str] = &["com.apple.archiveutility", "com.aone.keka", "cx.c3.theunarchiver", "com.macitbetter.betterzip"];

/// Apps that say they open nearly everything, but are not for looking at a file.
const ODD: &[&str] = &[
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

/// How a terminal is told which folder to start in.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Start {
    /// It takes a folder the way other apps take a file.
    Folder,
    /// It takes an address.
    Address,
    /// It takes these arguments and then the folder, in a new copy of the app.
    Args(&'static [&'static str]),
}

/// Terminals by bundle id. macOS's own comes last: a person who has another one picked it.
const TERMINALS: &[(&str, Start)] = &[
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

/// The popular apps for a file, by kind, best kind first. `text` is whether the file is plain text.
fn popular(name: &str, text: bool) -> Vec<&'static [&'static str]> {
    match &*extension(name) {
        "csv" | "tsv" | "psv" => vec![TABLES, EDITORS],
        "xlsx" | "xls" | "xlsm" | "xlsb" | "ods" | "numbers" => vec![TABLES],
        "md" | "markdown" | "mdx" => vec![MARKDOWN, EDITORS],
        "html" | "htm" | "xhtml" | "mhtml" | "webarchive" => vec![BROWSERS, EDITORS],
        "svg" => vec![BROWSERS, EDITORS, PICTURES],
        "pdf" => vec![PDFS, BROWSERS],
        "docx" | "doc" | "odt" | "rtf" | "rtfd" | "pages" => vec![DOCUMENTS],
        "pptx" | "ppt" | "odp" | "key" if !text => vec![SLIDES],
        "sqlite" | "sqlite3" | "db" | "db3" | "duckdb" => vec![DATABASES],
        "sql" => vec![EDITORS, DATABASES],
        "zip" | "tar" | "tgz" | "gz" | "bz2" | "xz" | "zst" | "7z" | "rar" => vec![ARCHIVES],
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "icns" | "heic" | "heif" | "avif" | "tiff" | "tif" | "psd" | "jxl" => {
            vec![PICTURES, BROWSERS]
        }
        "mp4" | "mov" | "m4v" | "mkv" | "webm" | "avi" | "mpg" | "mpeg" | "mp3" | "m4a" | "wav" | "aac" | "flac" | "aiff" | "aif" | "ogg"
        | "opus" | "caf" => vec![PLAYERS],
        // MPEG transport streams share their extension with TypeScript.
        "ts" | "mts" if !text => vec![PLAYERS],
        _ if text => vec![EDITORS],
        _ => vec![],
    }
}

/// The part after the last dot, in lower case. A compressed file is what it is on disk, so `a.csv.gz` is `gz`.
fn extension(name: &str) -> String {
    Path::new(name).extension().unwrap_or_default().to_string_lossy().to_lowercase()
}

fn matches(id: &str, known: &str) -> bool {
    id.get(..known.len()).is_some_and(|start| start.eq_ignore_ascii_case(known))
}

/// An app as macOS describes it.
#[derive(Clone, PartialEq, Debug)]
struct Raw {
    flag: char,
    id: String,
    name: String,
    path: PathBuf,
}

/// Reads what `ab_apps` writes.
fn parse(text: &str) -> Vec<Raw> {
    let one = |line: &str| {
        let mut parts = line.splitn(4, '\t');
        Some(Raw { flag: parts.next()?.chars().next()?, id: parts.next()?.into(), name: parts.next()?.into(), path: parts.next()?.into() })
    };
    text.lines().filter_map(one).collect()
}

/// Whether an app is where people keep their apps, and not a part of another app or a copy in a build folder.
fn is_installed(path: &Path) -> bool {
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

/// The apps to suggest, best first: the default one, the one picked last, popular ones, then the others in macOS's order.
fn rank(all: &[Raw], groups: &[&[&str]], last: Option<&Path>) -> Vec<Raw> {
    let known: Vec<&str> = groups.iter().flat_map(|g| g.iter().copied()).collect();
    // macOS takes TypeScript's `.ts` for video, so a player is no default for text.
    let wrong = |r: &Raw| PLAYERS.iter().any(|p| matches(&r.id, p) && !known.contains(p));
    let place = |r: &Raw| match r {
        r if r.flag == 'd' && !wrong(r) => 0,
        r if last == Some(&r.path) => 1,
        r => 2 + known.iter().position(|k| matches(&r.id, k)).unwrap_or(known.len()),
    };
    let wanted = |r: &&Raw| {
        if matches(&r.id, OURS) || TERMINALS.iter().any(|t| matches(&r.id, t.0)) {
            return false;
        }
        let odd = r.flag == 'h' || ODD.iter().any(|o| matches(&r.id, o)) || !is_installed(&r.path);
        place(r) < 2 || !odd
    };
    let mut out: Vec<Raw> = all.iter().filter(wanted).cloned().collect();
    out.sort_by_key(place);
    let mut seen = HashSet::new();
    out.retain(|r| seen.insert(r.id.to_lowercase()));
    out
}

/// The apps suggested for the file of a panel, by name.
pub fn suggested(s: &State, pane: PaneId) -> Vec<(String, PathBuf)> {
    let Some(found) = open(s, pane).and_then(|o| s.apps.found.get(&type_of(o))) else { return Vec::new() };
    found.apps.iter().take(SHORT).map(|a| (a.raw.title().to_owned(), a.raw.path.clone())).collect()
}

impl Raw {
    /// Its name, or that of the part of it that opens files.
    fn title(&self) -> &str {
        if matches(&self.id, CLAUDE) { "Claude Code" } else { &self.name }
    }
}

struct App {
    raw: Raw,
    icon: Pixels,
}

/// The apps for one type of file.
pub struct Found {
    apps: Vec<App>,
    terminals: Vec<App>,
    finder: Pixels,
}

impl Found {
    fn same(&self, other: &Found) -> bool {
        let raws = |f: &Found| f.apps.iter().chain(&f.terminals).map(|a| a.raw.clone()).collect::<Vec<_>>();
        raws(self) == raws(other)
    }

    /// The app that the button opens.
    fn pick(&self, last: Option<&PathBuf>) -> Option<&App> {
        self.apps.iter().find(|a| Some(&a.raw.path) == last).or(self.apps.first())
    }
}

/// What the window keeps for "Open in".
#[derive(Default)]
pub struct Apps {
    found: HashMap<String, Found>,
    /// Types that a worker is looking up.
    asked: RefCell<HashSet<String>>,
    menus: HashMap<PaneId, MenuState>,
}

impl Apps {
    pub fn waiting(&self) -> bool {
        !self.asked.borrow().is_empty()
    }

    pub fn arrived(&mut self, key: String, found: Found) {
        self.asked.get_mut().remove(&key);
        // The menu asks again each time it opens, and the answer is nearly always the same.
        if !self.found.get(&key).is_some_and(|old| old.same(&found)) {
            self.found.insert(key, found);
        }
    }
}

#[cfg(target_os = "macos")]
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
}

#[cfg(target_os = "linux")]
#[path = "openin/linux.rs"]
pub mod native;
#[cfg(windows)]
#[path = "openin/windows.rs"]
pub mod native;
#[cfg(not(target_os = "macos"))]
pub use native::*;

unsafe extern "C" {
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

/// The ranked apps for a file, and the terminals. Slow, so it belongs on a worker.
fn look_up(file: &Path, text: bool, last: Option<&Path>) -> (Vec<Raw>, Vec<Raw>) {
    let groups = popular(&file_name(file), text);
    // Editors and database tools open more than they tell macOS about.
    let more = groups.iter().filter(|g| **g == EDITORS || **g == DATABASES).flat_map(|g| g.iter().copied());
    let (_ids, ids) = c_list(more.chain(TERMINALS.iter().map(|t| t.0)));
    let (_paths, paths) = c_list(last.filter(|p| p.is_dir()));
    let file = c_string(file);
    // SAFETY: the lists hold as many valid strings as their lengths say, and the answer is a string that we free.
    let answer = unsafe {
        let p = ab_apps(file.as_ptr(), ids.as_ptr(), ids.len(), paths.as_ptr(), paths.len());
        let answer = if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().into_owned() };
        free(p.cast());
        answer
    };
    let all = parse(&answer);
    let terminals = TERMINALS.iter().filter_map(|t| all.iter().find(|r| r.id.eq_ignore_ascii_case(t.0)).cloned()).collect();
    (rank(&all, &groups, last), terminals)
}

pub fn app_icon(app: &Path) -> Pixels {
    let side = ICON as usize * 2;
    let mut rgba = vec![0; side * side * 4];
    // SAFETY: the buffer holds `side` rows of `side` pixels.
    let drawn = unsafe { ab_app_icon(c_string(app).as_ptr(), rgba.as_mut_ptr(), side) };
    if drawn { Pixels::from_rgba(side as u32, side as u32, rgba) } else { Pixels::new() }
}

/// Claude's app opens files in a chat, unless it gets an address that names Claude Code.
const CLAUDE: &str = "com.anthropic.claudefordesktop";

/// What to do with a file outside AB+.
enum Act {
    Open(PathBuf),
    ClaudeCode(PathBuf),
    Terminal(PathBuf, Start),
    Reveal,
}

/// Does it, and waits until macOS has answered. For a worker.
fn act(file: &Path, act: &Act) -> Result<(), String> {
    if !file.exists() {
        return Err(format!("{} no longer exists.", file_name(file)));
    }
    let folder = file.parent().unwrap_or(Path::new("/"));
    if cfg!(any(test, feature = "tooling")) {
        return Err(match act {
            Act::Open(app) => format!("Test build: would open {} with {}", file.display(), app.display()),
            Act::ClaudeCode(app) => format!("Test build: would open {} with {}", code_address(file), app.display()),
            Act::Terminal(app, how) => format!("Test build: would open {} in {} ({how:?})", folder.display(), app.display()),
            Act::Reveal => format!("Test build: would show {} in Finder", file.display()),
        });
    }
    match act {
        Act::Open(app) => start(app, file, Start::Folder),
        Act::ClaudeCode(app) => start(app, Path::new(&code_address(file)), Start::Address),
        Act::Terminal(app, how) => start(app, folder, *how),
        Act::Reveal => {
            // SAFETY: the string outlives the call.
            unsafe { ab_reveal(c_string(file).as_ptr()) };
            Ok(())
        }
    }
}

/// A new session of Claude Code in the file's repository, or in its folder, with the file added.
fn code_address(file: &Path) -> String {
    let safe = |p: &Path| {
        let bytes = p.as_os_str().as_encoded_bytes().iter();
        bytes
            .map(|b| if b.is_ascii_alphanumeric() || b"-._~/".contains(b) { (*b as char).to_string() } else { format!("%{b:02X}") })
            .collect::<String>()
    };
    if file.is_dir() {
        return format!("claude://code/new?folder={}", safe(file));
    }
    let folder = file.parent().unwrap_or(Path::new("/"));
    let root = crate::git::root(folder).unwrap_or_else(|| folder.to_owned());
    format!("claude://code/new?folder={}&file={}", safe(&root), safe(file))
}

fn start(app: &Path, target: &Path, how: Start) -> Result<(), String> {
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

fn is_text(o: &Open) -> bool {
    let name = file_name(&o.path);
    plain_name(&name) == name && o.choices.iter().any(|v| matches!(v, Viewer::Text | Viewer::Code | Viewer::Data | Viewer::Reader))
}

/// What a file is remembered under: its extension, or what is in it when it has none.
fn type_of(o: &Open) -> String {
    match extension(&file_name(&o.path)) {
        e if !e.is_empty() => e,
        _ if is_text(o) => String::new(),
        _ => ".data".into(),
    }
}

/// Looks up the apps for a file on a worker, unless one is at it.
fn find(s: &State, o: &Open) {
    let key = type_of(o);
    if !s.apps.asked.borrow_mut().insert(key.clone()) {
        return;
    }
    // Until an app is picked, the one that had the type before AB+ took it is the best guess.
    let last = s.settings.open_in.get(&key).or(s.settings.before.get(&key)).cloned();
    let (path, text) = (o.path.clone(), is_text(o));
    s.work(move || {
        let (apps, terminals) = look_up(&path, text, last.as_deref());
        let with_icon = |raw: Raw| App { icon: app_icon(&raw.path), raw };
        let found = Found {
            apps: apps.into_iter().map(with_icon).collect(),
            terminals: terminals.into_iter().map(with_icon).collect(),
            finder: app_icon(Path::new(FINDER)),
        };
        Done::Apps { key, found }
    });
}

fn open(s: &State, pane: PaneId) -> Option<&Open> {
    s.pane(pane)?.open.as_ref()
}

fn say(s: &mut State, pane: PaneId, what: Option<String>) {
    if let Some(p) = s.pane_mut(pane) {
        p.error = what;
    }
}

fn run(s: &mut State, pane: PaneId, what: Act) {
    let Some(path) = open(s, pane).map(|o| o.path.clone()) else { return };
    say(s, pane, None);
    s.work(move || Done::OpenedIn { pane, result: act(&path, &what) });
}

/// Opens the file with an app, which becomes the one for its type.
pub fn open_with(s: &mut State, pane: PaneId, app: PathBuf) {
    let Some(key) = open(s, pane).map(type_of) else { return };
    if s.settings.open_in.insert(key.clone(), app.clone()).as_ref() != Some(&app) {
        s.save_settings();
    }
    let raw = s.apps.found.get(&key).and_then(|f| f.apps.iter().find(|a| a.raw.path == app)).map(|a| &a.raw);
    let code = raw.is_some_and(|r| matches(&r.id, CLAUDE));
    run(s, pane, if code { Act::ClaudeCode(app) } else { Act::Open(app) });
}

fn terminal_with(s: &mut State, pane: PaneId, id: &str, app: PathBuf) {
    let Some((_, how)) = TERMINALS.iter().find(|t| t.0.eq_ignore_ascii_case(id)) else { return };
    if s.settings.open_in.insert(TERMINAL.into(), app.clone()).as_ref() != Some(&app) {
        s.save_settings();
    }
    run(s, pane, Act::Terminal(app, *how));
}

/// Opens the panel's file in the app used last for its type.
pub fn open_last(s: &mut State, pane: PaneId) {
    let Some(key) = open(s, pane).map(type_of) else { return };
    let last = s.settings.open_in.get(&key);
    match s.apps.found.get(&key).map(|f| f.pick(last).map(|a| a.raw.path.clone())) {
        Some(Some(app)) => open_with(s, pane, app),
        Some(None) => say(s, pane, Some("No other app opens this type of file.".into())),
        None => say(s, pane, Some("The list of apps is not ready yet.".into())),
    }
}

/// Opens the file's folder in the terminal used last.
pub fn open_terminal(s: &mut State, pane: PaneId) {
    let Some(key) = open(s, pane).map(type_of) else { return };
    let last = s.settings.open_in.get(TERMINAL);
    let terminals = s.apps.found.get(&key).map(|f| &f.terminals);
    match terminals.map(|t| t.iter().find(|a| Some(&a.raw.path) == last).or(t.first()).map(|a| a.raw.clone())) {
        Some(Some(t)) => terminal_with(s, pane, &t.id, t.path),
        Some(None) => say(s, pane, Some("No terminal was found.".into())),
        None => say(s, pane, Some("The list of terminals is not ready yet.".into())),
    }
}

/// macOS has answered, or refused.
pub fn opened(s: &mut State, pane: PaneId, result: Result<(), String>) {
    if let Err(e) = result {
        say(s, pane, Some(e));
    }
}

fn choose(s: &mut State, pane: PaneId, tx: &mut Tx) {
    let Some(name) = open(s, pane).map(|o| file_name(&o.path)) else { return };
    let options = FileDialogOptions { title: format!("Open {name} in"), directory: Some("/Applications".into()), ..Default::default() };
    tx.open_file(options.filter("Apps", &["app"]), move |s: &mut State, result, _| match result {
        Ok(Some(app)) if app.extension().is_some_and(|e| e == "app") => {
            open_with(s, pane, app);
            // Its icon goes on the button.
            if let Some(o) = open(s, pane) {
                find(s, o);
            }
        }
        Ok(Some(other)) => say(s, pane, Some(format!("{} is not an app.", file_name(&other)))),
        Ok(None) => {}
        Err(e) => say(s, pane, Some(e.to_string())),
    });
}

pub fn picture(p: &Pixels) -> El {
    el().size(ICON, ICON).pixels(p).a11y_hidden()
}

fn app_item(pane: PaneId, a: &App) -> MenuItem {
    let path = a.raw.path.clone();
    let item = MenuItem::new(a.raw.title()).key(path.to_string_lossy()).lead(picture(&a.icon));
    let item = if a.raw.flag == 'd' { item.shortcut("Default") } else { item };
    item.on_select(move |s: &mut State| open_with(s, pane, path.clone()))
}

/// The toolbar button and its menu. What floats goes in `layer`.
pub fn button(s: &State, w: WinId, pane: PaneId, k: &Kit, layer: &mut Vec<El>) -> Option<El> {
    let o = open(s, pane)?;
    let key = type_of(o);
    let Some(found) = s.apps.found.get(&key) else {
        find(s, o);
        return None;
    };
    let closed = MenuState::default();
    let app = found.pick(s.settings.open_in.get(&key));
    let mut menu = Menu::new(format!("open-in-{pane}"))
        .label("Open in")
        .placement(Placement::BottomEnd)
        .min_width(220.0)
        .open_state(s.apps.menus.get(&pane).unwrap_or(&closed), move |s: &mut State| s.apps.menus.entry(pane).or_default())
        .on_toggle(move |s: &mut State| {
            if s.apps.menus.get(&pane).is_some_and(MenuState::is_open)
                && let Some(o) = open(s, pane)
            {
                find(s, o);
            }
        });
    // One app too many fits better than a "More" with one app in it.
    let short = if found.apps.len() <= SHORT + 1 { found.apps.len() } else { SHORT };
    if !found.apps.is_empty() {
        menu = menu.group_label("Open in");
    }
    for a in &found.apps[..short] {
        menu = menu.item(app_item(pane, a));
    }
    if short < found.apps.len() {
        let rest = found.apps[short..].iter().map(|a| MenuEntry::item(app_item(pane, a))).collect();
        menu = menu.item(MenuItem::new("More").key("more").lead(el().size(ICON, ICON)).submenu_entries(rest));
    }
    if !found.terminals.is_empty() {
        menu = menu.group_label("Folder in terminal");
    }
    for t in &found.terminals {
        let (id, path) = (t.raw.id.clone(), t.raw.path.clone());
        menu = menu.item(
            MenuItem::new(&t.raw.name)
                .key(path.to_string_lossy())
                .lead(picture(&t.icon))
                .on_select(move |s: &mut State| terminal_with(s, pane, &id, path.clone())),
        );
    }
    menu = menu.separator();
    if let Some(host) = s.web_host(&o.path) {
        menu = menu.item(MenuItem::new(format!("Open in {host}")).key("web").lead(el().size(ICON, ICON)).on_select(move |s: &mut State| {
            if let Some(path) = open(s, pane).map(|o| o.path.clone()) {
                s.open_on_web(w, &path);
            }
        }));
    }
    let menu = menu
        .item(MenuItem::new(REVEAL).key("finder").lead(picture(&found.finder)).on_select(move |s: &mut State| run(s, pane, Act::Reveal)))
        .item(MenuItem::new("Other…").key("other").lead(el().size(ICON, ICON)).on_select_tx(move |s: &mut State, tx| choose(s, pane, tx)))
        .item(
            MenuItem::new("Copy Path")
                .key("copy-path")
                .lead(el().size(ICON, ICON).center().child(icon(k.glyph.copy, 14.0).color(k.c.icon_muted)))
                .on_select_tx(move |s: &mut State, tx| {
                    if let Some(o) = open(s, pane) {
                        tx.copy(o.path.to_string_lossy());
                    }
                }),
        );
    let arrow = IconButton::new(k.glyph.chevron_down)
        .variant(IconButtonVariant::Ghost)
        .width(20.0)
        .help("Open in another app")
        .build(k)
        .key(format!("open-in-arrow-{pane}"));
    let arrow = menu.trigger(arrow).build(k, layer);
    // Two buttons on the face of one.
    let face = ButtonSkin::for_variant(k, ButtonVariant::Neutral);
    let mut both = face.paint(k, row().key("open-in").center_y().radius(k.radius.md), rune_kit::State::Rest, false);
    if let Some(a) = app {
        let help = format!("Open in {}", a.raw.title());
        let press = move |s: &mut State| open_last(s, pane);
        let main = IconButton::from_el(picture(&a.icon))
            .variant(IconButtonVariant::Ghost)
            .help(help)
            .shortcut(crate::keys::OPEN_LAST)
            .on_press(press)
            .build(k);
        both = both.child(main.key(format!("open-in-main-{pane}"))).child(el().w(1.0).h(16.0).fill(k.c.border_base));
    }
    Some(both.child(arrow))
}

#[cfg(test)]
mod tests {
    use super::*;

    const VSCODE: &str = "com.microsoft.VSCode";

    fn app(flag: char, id: &str, path: &str) -> Raw {
        Raw { flag, id: id.into(), name: file_name(Path::new(path)).trim_end_matches(".app").into(), path: path.into() }
    }

    fn names(apps: &[Raw]) -> Vec<&str> {
        apps.iter().map(|a| &*a.name).collect()
    }

    #[test]
    fn popular_apps_come_after_the_default_and_the_last_one() {
        let all = [
            app('d', "com.apple.dt.Xcode", "/Applications/Xcode.app"),
            app('l', "com.apple.dt.Xcode", "/Applications/Xcode.app"),
            app('l', "org.example.other", "/Applications/Other.app"),
            app('l', "com.apple.TextEdit", "/System/Applications/TextEdit.app"),
            app('i', VSCODE, "/Applications/Visual Studio Code.app"),
            app('i', EDITORS[0], "/Applications/Cursor.app"),
        ];
        assert_eq!(names(&rank(&all, &[EDITORS], None)), ["Xcode", "Cursor", "Visual Studio Code", "TextEdit", "Other"]);
        assert_eq!(names(&rank(&all, &[EDITORS], Some(Path::new("/Applications/Other.app"))))[..3], ["Xcode", "Other", "Cursor"]);
    }

    #[test]
    fn claude_code_starts_in_the_repository_of_the_file() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let safe = root.display().to_string().replace(' ', "%20");
        assert_eq!(code_address(&root.join("samples/a b&c.txt")), format!("claude://code/new?folder={safe}&file={safe}/samples/a%20b%26c.txt"));
        assert_eq!(code_address(Path::new("/")), "claude://code/new?folder=/");
    }

    #[test]
    fn a_video_player_is_not_the_first_app_for_source_code() {
        let vlc = app('d', PLAYERS.iter().find(|p| p.contains("vlc")).unwrap(), "/Applications/VLC.app");
        let code = app(' ', "com.microsoft.VSCode", "/Applications/Visual Studio Code.app");
        let all = [vlc, code];
        assert_eq!(rank(&all, &popular("server.ts", true), None)[0].id, "com.microsoft.VSCode");
        assert!(rank(&all, &popular("clip.ts", false), None)[0].id.contains("vlc"));
    }

    #[test]
    fn this_app_terminals_copies_and_helpers_are_left_out() {
        let all = [
            app('d', OURS, "/Applications/AB+.app"),
            app('l', "com.googlecode.iterm2", "/Applications/iTerm.app"),
            app('l', VSCODE, "/Applications/Visual Studio Code.app"),
            app('l', VSCODE, "/Applications/Old/Visual Studio Code.app"),
            app('l', "com.apple.FileMerge", "/Applications/Xcode.app/Contents/Applications/FileMerge.app"),
            app('l', "org.example.build", "/Users/me/project/build/Thing.app"),
            app('h', "org.example.agent", "/Applications/Agent.app"),
            app('l', "com.apple.Automator", "/System/Applications/Automator.app"),
        ];
        assert_eq!(names(&rank(&all, &[EDITORS], None)), ["Visual Studio Code"]);
        // An app that was picked by hand stays, wherever it is.
        assert_eq!(names(&rank(&all, &[EDITORS], Some(Path::new("/Users/me/project/build/Thing.app"))))[0], "Thing");
    }

    #[test]
    fn each_kind_of_file_has_its_popular_apps() {
        assert_eq!(popular("a.rs", true), [EDITORS]);
        assert_eq!(popular("Makefile", true), [EDITORS]);
        assert_eq!(popular("a.CSV", true), [TABLES, EDITORS]);
        // This is a compressed file to every other app.
        assert_eq!(popular("a.csv.gz", true), [ARCHIVES]);
        assert_eq!(popular("a.ts", true), [EDITORS]);
        assert_eq!(popular("a.ts", false), [PLAYERS]);
        assert_eq!(popular("server.key", true), [EDITORS]);
        assert!(popular("raw.bin", false).is_empty());
        assert!(matches("com.adobe.Photoshop", "com.adobe.photoshop") && !matches("com.adobe", "com.adobe.Photoshop"));
    }

    #[test]
    fn odd_lines_from_macos_are_skipped() {
        assert_eq!(parse("d\ta.b\tName\t/x/Name.app\njunk\n\n"), [app('d', "a.b", "/x/Name.app")]);
    }

    /// `cargo test real_apps -- --nocapture` lists what this Mac has for the samples.
    #[test]
    #[cfg_attr(not(target_os = "macos"), ignore = "later: the list of apps")]
    fn real_apps() {
        let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples");
        let mut files: Vec<PathBuf> = std::fs::read_dir(samples).unwrap().map(|e| e.unwrap().path()).collect();
        files.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/main.rs"));
        files.sort();
        for f in files {
            let text = ["csv", "tsv", "json", "jsonl", "md", "rs", "svg", "yaml", "html"].contains(&&*extension(&file_name(&f)));
            let started = std::time::Instant::now();
            let (apps, terminals) = look_up(&f, text, None);
            println!(
                "{} ({:?}): {:?}\n    in {:?}",
                file_name(&f),
                started.elapsed(),
                apps.iter().map(|a| format!("{}{}", a.name, if a.flag == 'd' { "*" } else { "" })).collect::<Vec<_>>(),
                names(&terminals)
            );
            assert!(terminals.iter().any(|t| t.id == "com.apple.Terminal"));
        }
        assert_eq!(app_icon(Path::new(FINDER)).size(), (32, 32));
    }

    #[test]
    fn a_missing_file_is_reported() {
        assert_eq!(act(Path::new("/nowhere/a.txt"), &Act::Reveal), Err("a.txt no longer exists.".into()));
    }

    /// Opens a real app, so it runs only when asked: `ABP_TEST_APP=/path/Test.app cargo test -- --ignored`. The app should
    /// log what it was given, to be read by hand.
    #[test]
    #[ignore]
    fn files_and_folders_reach_the_app() {
        let test_app = PathBuf::from(std::env::var("ABP_TEST_APP").unwrap());
        let folder = std::env::temp_dir().join("abp open \"test\" $HOME; ü");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("a b.txt");
        std::fs::write(&file, "x").unwrap();
        start(&test_app, &file, Start::Folder).unwrap();
        start(&test_app, &folder, Start::Folder).unwrap();
        for (_, how) in TERMINALS.iter().filter(|t| t.1 != Start::Folder) {
            start(&test_app, &folder, *how).unwrap();
        }
        assert!(start(Path::new("/nowhere/Gone.app"), &file, Start::Folder).unwrap_err().contains("not installed"));
    }
}
