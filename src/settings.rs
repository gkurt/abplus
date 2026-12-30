//! What the app remembers, and which app opens which files.

use std::collections::BTreeMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;
use std::{env, fs};

use crate::system::{IS_MACOS, NAME, settings_folder};
use crate::viewer::Viewer;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Settings {
    pub theme: Theme,
    pub hidden: bool,
    pub panel: bool,
    pub panel_width: f32,
    pub root: Option<PathBuf>,
    /// Tabs and windows come back at the next start.
    pub reopen: bool,
    /// AB+ has an icon in the menu bar, and goes on without windows.
    pub menu_bar: bool,
    /// Look for a new version of AB+ once a day.
    pub updates: bool,
    /// When that was done last, in seconds since 1970.
    pub update_checked: u64,
    /// The version that is not offered again.
    pub skipped: Option<String>,
    /// The viewer picked last for each extension.
    pub viewers: BTreeMap<String, Viewer>,
    /// The app that opened each extension last from "Open in".
    pub open_in: BTreeMap<String, PathBuf>,
    /// Files and folders kept at the top of the side panel, in order.
    pub favorites: Vec<PathBuf>,
    /// The owners whose repositories are folded in the side panel.
    pub closed_owners: Vec<String>,
    /// The app that opened each extension before AB+ took it over.
    pub before: BTreeMap<String, PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: Theme::System,
            hidden: false,
            panel: true,
            panel_width: 240.0,
            root: None,
            reopen: true,
            menu_bar: IS_MACOS,
            updates: true,
            update_checked: 0,
            skipped: None,
            viewers: BTreeMap::new(),
            open_in: BTreeMap::new(),
            favorites: Vec::new(),
            closed_owners: Vec::new(),
            before: BTreeMap::new(),
        }
    }
}

/// Test builds leave the real settings alone. `ABP_SETTINGS` names another file.
fn file() -> Option<PathBuf> {
    if let Some(f) = env::var_os("ABP_SETTINGS") {
        return Some(f.into());
    }
    (!cfg!(any(test, feature = "tooling"))).then(|| settings_folder().join("settings.txt"))
}

/// Another file in the settings' folder.
pub fn side_file(name: &str) -> Option<PathBuf> {
    file().map(|f| f.with_file_name(name))
}

/// Files whose place is kept.
const MOST_PLACES: usize = 300;

/// Where the person was in a file when it was closed, as `keep_place` wrote it in `list`.
pub fn place_in(list: &str, path: &Path) -> Option<usize> {
    let (all, path) = (fs::read_to_string(side_file(list)?).ok()?, path.to_string_lossy());
    all.lines().find_map(|l| l.split_once('\t').filter(|(_, p)| *p == path).and_then(|(n, _)| n.parse().ok()))
}

pub fn keep_place(list: &str, path: &Path, place: usize) {
    let Some(file) = side_file(list) else { return };
    let all = fs::read_to_string(&file).unwrap_or_default();
    let new = with_place(&all, &path.to_string_lossy(), place);
    if new != all {
        let _ = file.parent().map(fs::create_dir_all);
        // Losing a place is not worth an error on screen.
        let _ = fs::write(file, new);
    }
}

/// The list of places with one more, the newest first.
fn with_place(all: &str, path: &str, place: usize) -> String {
    let others = all.lines().filter(|l| l.split_once('\t').is_some_and(|(_, p)| p != path)).take(MOST_PLACES - 1);
    std::iter::once(format!("{place}\t{path}\n")).chain(others.map(|l| format!("{l}\n"))).collect()
}

impl Settings {
    pub fn load() -> Settings {
        file().and_then(|f| fs::read_to_string(f).ok()).map_or_else(Settings::default, |t| Settings::parse(&t))
    }

    pub fn save(&self) {
        let Some(f) = file() else { return };
        // Losing a preference is not worth an error on screen.
        let _ = f.parent().map(fs::create_dir_all);
        let _ = fs::write(f, self.print());
    }

    fn print(&self) -> String {
        let theme = match self.theme {
            Theme::System => "system",
            Theme::Light => "light",
            Theme::Dark => "dark",
        };
        let mut out = format!(
            "theme={theme}\nhidden={}\npanel={}\npanel_width={}\nreopen={}\nmenu_bar={}\nupdates={}\nupdate_checked={}\n",
            self.hidden, self.panel, self.panel_width, self.reopen, self.menu_bar, self.updates, self.update_checked
        );
        if let Some(v) = &self.skipped {
            out += &format!("skipped={v}\n");
        }
        if let Some(r) = &self.root {
            out += &format!("root={}\n", r.display());
        }
        for (ext, viewer) in &self.viewers {
            out += &format!("viewer.{ext}={}\n", viewer.name());
        }
        for (ext, app) in &self.open_in {
            out += &format!("open_in.{ext}={}\n", app.display());
        }
        for f in &self.favorites {
            out += &format!("favorite={}\n", f.display());
        }
        for o in &self.closed_owners {
            out += &format!("closed_owner={o}\n");
        }
        for (ext, app) in &self.before {
            out += &format!("before.{ext}={}\n", app.display());
        }
        out
    }

    fn parse(text: &str) -> Settings {
        let mut s = Settings::default();
        for (key, value) in text.lines().filter_map(|l| l.split_once('=')) {
            match key {
                "theme" => {
                    s.theme = match value {
                        "light" => Theme::Light,
                        "dark" => Theme::Dark,
                        _ => Theme::System,
                    }
                }
                "reopen" => s.reopen = value == "true",
                "menu_bar" => s.menu_bar = IS_MACOS && value == "true",
                "updates" => s.updates = value == "true",
                "update_checked" => s.update_checked = value.parse().unwrap_or(0),
                "skipped" => s.skipped = Some(value.into()),
                "hidden" => s.hidden = value == "true",
                "panel" => s.panel = value == "true",
                "panel_width" => s.panel_width = value.parse().unwrap_or(240.0f32).clamp(200.0, 600.0),
                "favorite" => s.favorites.push(value.into()),
                "closed_owner" => s.closed_owners.push(value.into()),
                "root" => s.root = Some(value.into()),
                _ => {
                    if let Some(ext) = key.strip_prefix("before.") {
                        s.before.insert(ext.into(), value.into());
                    } else if let Some(ext) = key.strip_prefix("open_in.") {
                        s.open_in.insert(ext.into(), value.into());
                    } else if let (Some(ext), Some(v)) = (key.strip_prefix("viewer."), Viewer::parse(value)) {
                        s.viewers.insert(ext.into(), v);
                    }
                }
            }
        }
        s
    }
}

/// Types that AB+ can take over, by what they are.
pub struct Group {
    pub name: &'static str,
    pub extensions: &'static [&'static str],
    /// Part of the button for all types. Code is not, because it usually belongs to an editor.
    pub in_all: bool,
}

/// HTML is left out: on macOS its default app is tied to the default browser.
pub const GROUPS: &[Group] = &[
    Group { name: "Tables and data", extensions: &["csv", "tsv", "psv", "xlsx", "xls", "ods", "sqlite", "sqlite3", "db", "parquet"], in_all: true },
    Group {
        name: "JSON and config",
        extensions: &["json", "jsonl", "ndjson", "geojson", "yaml", "yml", "toml", "ini", "conf", "plist", "xml"],
        in_all: true,
    },
    Group {
        name: "Documents",
        extensions: &["pdf", "md", "txt", "log", "docx", "doc", "odt", "rtf", "pptx", "ppsx", "ppt", "pps", "odp", "epub", "ipynb"],
        in_all: true,
    },
    Group { name: "Pictures", extensions: &["png", "jpg", "gif", "webp", "svg", "bmp", "ico", "heic", "avif", "tiff", "psd", "icns"], in_all: true },
    Group { name: "3D models", extensions: &["glb", "gltf", "stl", "obj", "ply", "3mf", "usdz", "dae"], in_all: true },
    Group { name: "Fonts", extensions: &["ttf", "otf", "ttc", "woff", "woff2"], in_all: false },
    Group { name: "Video and sound", extensions: &["mp4", "mov", "m4v", "mkv", "webm", "avi", "mp3", "m4a", "wav", "aiff", "flac"], in_all: true },
    Group { name: "Archives", extensions: &["zip", "tar", "tgz", "gz", "zst", "xz", "7z", "rar"], in_all: true },
    Group {
        name: "Code",
        extensions: &["js", "jsx", "tsx", "css", "py", "rb", "rs", "go", "c", "h", "cpp", "java", "kt", "swift", "php", "lua", "sh", "sql"],
        in_all: false,
    },
];

/// The types of the button for all of them.
pub fn all_extensions() -> impl Iterator<Item = &'static str> {
    GROUPS.iter().filter(|g| g.in_all).flat_map(|g| g.extensions.iter().copied())
}

/// The app that opens each type, by extension. A type that nothing opens is left out.
pub type Defaults = BTreeMap<String, PathBuf>;

/// Whether AB+ can become the app that opens a type of file.
#[cfg(target_os = "macos")]
pub const SETS_DEFAULTS: bool = true;

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn ab_in_finder() -> bool;
    fn ab_show_finder_settings();
    fn ab_default_app(ext: *const c_char, out: *mut c_char, len: usize) -> bool;
    fn ab_set_default_app(ext: *const c_char, app: *const c_char, done: extern "C" fn(*mut c_void, *const c_char), context: *mut c_void);
}

#[cfg(target_os = "linux")]
#[path = "settings/linux.rs"]
pub mod native;
#[cfg(windows)]
#[path = "settings/windows.rs"]
pub mod native;
#[cfg(not(target_os = "macos"))]
pub use native::*;

pub fn defaults() -> Defaults {
    let one = |ext: &str| {
        let c = CString::new(ext).ok()?;
        let mut out = [0 as c_char; 2048];
        // SAFETY: `ab_default_app` writes a terminated string of at most `len` bytes.
        unsafe {
            ab_default_app(c.as_ptr(), out.as_mut_ptr(), out.len())
                .then(|| PathBuf::from(CStr::from_ptr(out.as_ptr()).to_string_lossy().into_owned()))
        }
    };
    GROUPS.iter().flat_map(|g| g.extensions).filter_map(|e| Some((e.to_string(), one(e)?))).collect()
}

/// This app's bundle, or `None` when it runs without one and so can't be a default.
pub fn bundle() -> Option<PathBuf> {
    let exe = env::current_exe().ok()?;
    exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")).map(Path::to_owned)
}

/// Makes each app the default for its extension, and returns what macOS refused.
/// Blocks: macOS can ask the person about a change.
pub fn set_defaults(changes: &Defaults) -> Vec<(String, String)> {
    extern "C" fn done(context: *mut c_void, error: *const c_char) {
        // SAFETY: `context` is the box made below, and AppKit answers once.
        let send = unsafe { Box::from_raw(context.cast::<Sender<Option<String>>>()) };
        let error = (!error.is_null()).then(|| unsafe { CStr::from_ptr(error) }.to_string_lossy().into_owned());
        let _ = send.send(error);
    }
    let mut failed = Vec::new();
    for (ext, app) in changes {
        let (Ok(e), Ok(a)) = (CString::new(ext.as_str()), CString::new(app.to_string_lossy().into_owned())) else { continue };
        let (send, receive) = channel::<Option<String>>();
        unsafe { ab_set_default_app(e.as_ptr(), a.as_ptr(), done, Box::into_raw(Box::new(send)).cast()) };
        match receive.recv_timeout(Duration::from_secs(120)) {
            Ok(None) => {}
            Ok(Some(why)) => failed.push((ext.clone(), why)),
            Err(_) => failed.push((ext.clone(), format!("{NAME} did not answer"))),
        }
    }
    failed
}

/// The changes that make `app` open `extensions`. Notes the app that each one had in `before`.
pub fn take_over(extensions: &[&str], app: &Path, now: &Defaults, before: &mut Defaults) -> Defaults {
    let mut changes = Defaults::new();
    for ext in extensions {
        match now.get(*ext) {
            Some(a) if a == app => continue,
            Some(a) => drop(before.insert((*ext).into(), a.clone())),
            None => {}
        }
        changes.insert((*ext).into(), app.to_owned());
    }
    changes
}

/// The changes that undo `take_over`, for types that `app` still has and old apps that still exist.
pub fn give_back(app: &Path, now: &Defaults, before: &Defaults) -> Defaults {
    let ours = |ext: &String| now.get(ext).is_some_and(|a| a == app);
    before.iter().filter(|(ext, old)| ours(ext) && old.exists()).map(|(e, a)| (e.clone(), a.clone())).collect()
}

/// Whether Finder's menu has AB+. macOS asks the person, not the app.
pub fn in_finder() -> bool {
    // SAFETY: it takes nothing and returns a flag.
    bundle().is_some() && unsafe { ab_in_finder() }
}

/// Opens the list in System Settings where it is turned on.
pub fn show_finder_settings() {
    // SAFETY: called on the main thread, as button presses are.
    unsafe { ab_show_finder_settings() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_kept_once_for_each_file() {
        let all = with_place("5\t/a\n7\t/b\nbroken\n", "/b", 2040);
        assert_eq!(all, "2040\t/b\n5\t/a\n");
    }

    #[test]
    fn taking_types_over_can_be_undone() {
        let (us, old) = (Path::new("/Applications/AB+.app"), env::temp_dir());
        let mut now: Defaults = [("png".into(), old.clone()), ("csv".into(), us.to_owned())].into();
        let mut before = Defaults::new();
        let changes = take_over(&["png", "csv", "db"], us, &now, &mut before);
        assert_eq!(changes.keys().collect::<Vec<_>>(), ["db", "png"]);
        assert_eq!(before, [("png".into(), old.clone())].into());
        now.extend(changes);
        // Doing it twice must not record this app as the old one.
        assert!(take_over(&["png", "csv", "db"], us, &now, &mut before).is_empty());
        assert_eq!(give_back(us, &now, &before), before);
        // A type that has since moved to another app is left alone.
        now.insert("png".into(), "/Applications/Other.app".into());
        assert!(give_back(us, &now, &before).is_empty());
    }

    #[test]
    fn settings_survive_a_round_trip() {
        let mut s =
            Settings { theme: Theme::Dark, hidden: true, panel: false, panel_width: 300.0, root: Some("/tmp/a=b".into()), ..Default::default() };
        s.before.insert("csv".into(), "/Applications/Some App.app".into());
        s.viewers.insert("json".into(), Viewer::Code);
        s.viewers.insert(String::new(), Viewer::Text);
        s.open_in.insert("csv".into(), "/Applications/Some App.app".into());
        s.open_in.insert(".terminal".into(), "/Applications/iTerm.app".into());
        s.favorites = vec!["/tmp/b".into(), "/tmp/a".into()];
        (s.updates, s.update_checked, s.skipped) = (false, 1_800_000_000, Some("0.2.0".into()));
        assert_eq!(Settings::parse(&s.print()), s);
        assert_eq!(Settings::parse("junk\npanel_width=nope\n"), Settings::default());
    }

    #[test]
    #[cfg_attr(not(target_os = "macos"), ignore = "later: default apps")]
    fn common_types_have_a_default_app() {
        assert!(defaults().contains_key("txt"));
    }
}
