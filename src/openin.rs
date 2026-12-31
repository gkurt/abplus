//! "Open in": the other apps that can open a file.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use rune::{El, FileDialogOptions, Icon, Pixels, Tx, el, icon, row};
use rune_kit::{ButtonSkin, ButtonVariant, IconButton, IconButtonVariant, Kit, Menu, MenuEntry, MenuItem, MenuState, Placement};

use crate::load::file_name;
use crate::pane::{Open, PaneId};
use crate::system::{REVEAL, why_no_dialog};
use crate::viewer::{Viewer, plain_name};
use crate::window::WinId;
use crate::{Done, State, demo};

/// Suggested apps in the menu itself. The rest go under "More".
const SHORT: usize = 8;
const ICON: f32 = 16.0;
/// Where `Settings::open_in` keeps the terminal. No extension has a dot in it.
const TERMINAL: &str = ".terminal";

/// How a terminal is told which folder to start in.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Start {
    /// It takes a folder the way other apps take a file.
    Folder,
    /// It takes an address.
    #[cfg(unix)]
    Address,
    /// It takes these arguments and then the folder, in a new copy of the app.
    Args(&'static [&'static str]),
}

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
        "ppm" | "pgm" | "pnm" => vec![PICTURES],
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

/// An app as the system describes it. The flag is `d` for the default app of the file, `l` for one that the system lists for it, `h` for one
/// that isn't meant to be picked, `i` for one that is only installed, and `t` for a terminal that isn't in our list.
#[derive(Clone, PartialEq, Debug)]
struct Raw {
    flag: char,
    id: String,
    name: String,
    path: PathBuf,
}

/// The apps to suggest, best first: the default one, the one picked last, popular ones, then the others in the system's order.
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
        if r.flag == 't' || matches(&r.id, OURS) || TERMINALS.iter().any(|t| matches(&r.id, t.0)) {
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
#[path = "openin/macos.rs"]
mod native;
#[cfg(target_os = "linux")]
#[path = "openin/linux.rs"]
mod native;
#[cfg(windows)]
#[path = "openin/windows.rs"]
mod native;
pub use native::app_name;
use native::*;

/// The ranked apps for a file, and the terminals. Slow, so it belongs on a worker.
fn look_up(file: &Path, text: bool, last: Option<&Path>) -> (Vec<Raw>, Vec<Raw>) {
    let groups = popular(&file_name(file), text);
    // Editors and database tools open more than they tell macOS about.
    let more = groups.iter().filter(|g| **g == EDITORS || **g == DATABASES).flat_map(|g| g.iter().copied());
    let ids: Vec<&str> = more.chain(TERMINALS.iter().map(|t| t.0)).collect();
    let mut all = apps(file, &ids, last.filter(|p| p.exists()));
    all.retain(|r| demo::shows_app(&r.id));
    let terminals = TERMINALS.iter().filter_map(|t| all.iter().find(|r| r.id.eq_ignore_ascii_case(t.0)).cloned());
    let terminals = terminals.chain(all.iter().filter(|r| r.flag == 't').cloned()).collect();
    (rank(&all, &groups, last), terminals)
}

pub fn app_icon(app: &Path) -> Pixels {
    icon_of(app, ICON as u32 * 2).map_or_else(Pixels::new, |(w, h, rgba)| Pixels::from_rgba(w, h, rgba))
}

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
    let folder = folder_of(file);
    if cfg!(any(test, feature = "tooling")) {
        return Err(match act {
            Act::Open(app) => format!("Test build: would open {} with {}", file.display(), app.display()),
            Act::ClaudeCode(app) => format!("Test build: would open {} in Claude Code with {}", project(file).display(), app.display()),
            Act::Terminal(app, how) => format!("Test build: would open {} in {} ({how:?})", folder.display(), app.display()),
            Act::Reveal => format!("Test build: would show {} in Finder", file.display()),
        });
    }
    match act {
        Act::Open(app) => start(app, file, Start::Folder),
        Act::ClaudeCode(app) => start_claude_code(app, file),
        Act::Terminal(app, how) => start(app, folder, *how),
        Act::Reveal => reveal(file),
    }
}

/// A folder itself, or the one that a file is in.
fn folder_of(file: &Path) -> &Path {
    if file.is_dir() { file } else { file.parent().unwrap_or(file) }
}

/// The repository of a file, or its folder.
fn project(file: &Path) -> PathBuf {
    let folder = folder_of(file);
    crate::git::root(folder).unwrap_or_else(|| folder.to_owned())
}

/// For Claude's app: a new session of Claude Code in the file's repository, or in its folder, with the file added.
#[cfg(unix)]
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
    format!("claude://code/new?folder={}&file={}", safe(&project(file)), safe(file))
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
            finder: app_icon(&file_manager()),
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
    // One that is not in the list starts in the folder that it is started from.
    let how = TERMINALS.iter().find(|t| t.0.eq_ignore_ascii_case(id)).map_or(Start::Folder, |t| t.1);
    if s.settings.open_in.insert(TERMINAL.into(), app.clone()).as_ref() != Some(&app) {
        s.save_settings();
    }
    run(s, pane, Act::Terminal(app, how));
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
    let options = FileDialogOptions { title: format!("Open {name} in"), directory: Some(APPS.into()), ..Default::default() };
    tx.open_file(options.filter("Apps", &[APP]), move |s: &mut State, result, _| match result {
        Ok(Some(app)) if app.extension().is_some_and(|e| e == APP) => {
            open_with(s, pane, app);
            // Its icon goes on the button.
            if let Some(o) = open(s, pane) {
                find(s, o);
            }
        }
        Ok(Some(other)) => say(s, pane, Some(format!("{} is not an app.", file_name(&other)))),
        Ok(None) => {}
        Err(e) => say(s, pane, Some(why_no_dialog(&e))),
    });
}

/// The icon of an app, or a plain one for an app without.
fn picture(p: &Pixels, k: &Kit) -> El {
    if p.size() == (0, 0) {
        return icon(&NO_ICON, ICON).color(k.c.icon_muted).a11y_hidden();
    }
    el().size(ICON, ICON).pixels(p).a11y_hidden()
}

static NO_ICON: Icon = Icon {
    name: "ab-app",
    view: 16.0,
    body: r#"<rect x="2.5" y="3" width="11" height="10" rx="1.5" stroke="currentColor" fill="none"/><path d="M2.5 6H13.5" stroke="currentColor" fill="none"/>"#,
};

fn app_item(pane: PaneId, a: &App, k: &Kit) -> MenuItem {
    let path = a.raw.path.clone();
    let item = MenuItem::new(a.raw.title()).key(path.to_string_lossy()).lead(picture(&a.icon, k));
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
        menu = menu.item(app_item(pane, a, k));
    }
    if short < found.apps.len() {
        let rest = found.apps[short..].iter().map(|a| MenuEntry::item(app_item(pane, a, k))).collect();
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
                .lead(picture(&t.icon, k))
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
        .item(MenuItem::new(REVEAL).key("finder").lead(picture(&found.finder, k)).on_select(move |s: &mut State| run(s, pane, Act::Reveal)))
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
        let main = IconButton::from_el(picture(&a.icon, k))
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

    #[cfg(target_os = "macos")]
    const VSCODE: &str = "com.microsoft.VSCode";

    #[cfg(target_os = "macos")]
    fn app(flag: char, id: &str, path: &str) -> Raw {
        Raw { flag, id: id.into(), name: file_name(Path::new(path)).trim_end_matches(".app").into(), path: path.into() }
    }

    #[cfg(target_os = "macos")]
    fn names(apps: &[Raw]) -> Vec<&str> {
        apps.iter().map(|a| &*a.name).collect()
    }

    #[test]
    fn a_terminal_opens_in_the_folder_itself() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples");
        assert_eq!(folder_of(&folder), folder);
        assert_eq!(folder_of(&folder.join("words.png")), folder);
        assert_eq!(folder_of(Path::new("/")), Path::new("/"));
    }

    #[cfg(target_os = "macos")]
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

    #[cfg(unix)]
    #[test]
    fn claude_code_starts_in_the_repository_of_the_file() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let safe = root.display().to_string().replace(' ', "%20");
        assert_eq!(code_address(&root.join("samples/a b&c.txt")), format!("claude://code/new?folder={safe}&file={safe}/samples/a%20b%26c.txt"));
        assert_eq!(code_address(Path::new("/")), "claude://code/new?folder=/");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_video_player_is_not_the_first_app_for_source_code() {
        let vlc = app('d', PLAYERS.iter().find(|p| p.contains("vlc")).unwrap(), "/Applications/VLC.app");
        let code = app(' ', "com.microsoft.VSCode", "/Applications/Visual Studio Code.app");
        let all = [vlc, code];
        assert_eq!(rank(&all, &popular("server.ts", true), None)[0].id, "com.microsoft.VSCode");
        assert!(rank(&all, &popular("clip.ts", false), None)[0].id.contains("vlc"));
    }

    #[cfg(target_os = "macos")]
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
    }

    /// `cargo test real_apps -- --nocapture` lists what this Mac has for the samples.
    #[test]
    #[cfg(target_os = "macos")]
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
        assert_eq!(app_icon(&file_manager()).size(), (32, 32));
    }

    #[test]
    fn a_missing_file_is_reported() {
        assert_eq!(act(Path::new("/nowhere/a.txt"), &Act::Reveal), Err("a.txt no longer exists.".into()));
    }

    /// Opens a real app, so it runs only when asked: `ABP_TEST_APP=/path/Test.app cargo test -- --ignored`. The app should
    /// log what it was given, to be read by hand.
    #[cfg(target_os = "macos")]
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
