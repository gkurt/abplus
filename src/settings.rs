//! What the app remembers, and which app opens which files.

use std::collections::BTreeMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;
use std::{env, fs};

use crate::files::home;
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
    /// The viewer picked last for each extension.
    pub viewers: BTreeMap<String, Viewer>,
    /// The app that opened each extension last from "Open in".
    pub open_in: BTreeMap<String, PathBuf>,
    /// Files and folders kept at the top of the side panel, in order.
    pub favorites: Vec<PathBuf>,
    /// The app that opened each extension before AB+ took it over.
    pub before: BTreeMap<String, PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { theme: Theme::System, hidden: false, panel: true, panel_width: 240.0, root: None, viewers: BTreeMap::new(), open_in: BTreeMap::new(), favorites: Vec::new(), before: BTreeMap::new() }
    }
}

/// Test builds leave the real settings alone.
fn file() -> Option<PathBuf> {
    (!cfg!(any(test, feature = "tooling"))).then(|| home().join("Library/Application Support/AB+/settings.txt"))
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
        let mut out = format!("theme={theme}\nhidden={}\npanel={}\npanel_width={}\n", self.hidden, self.panel, self.panel_width);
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
                "hidden" => s.hidden = value == "true",
                "panel" => s.panel = value == "true",
                "panel_width" => s.panel_width = value.parse().unwrap_or(240.0f32).clamp(160.0, 600.0),
                "favorite" => s.favorites.push(value.into()),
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

/// The types AB+ can take over, by what they are.
pub const GROUPS: &[(&str, &[&str])] = &[
    ("Tables and data", &["csv", "tsv", "psv", "xlsx", "json", "jsonl", "ndjson", "geojson", "sqlite", "sqlite3", "db", "parquet"]),
    ("Documents", &["pdf", "md", "txt", "log", "docx", "odt", "rtf"]),
    ("Pictures", &["png", "jpg", "gif", "webp", "svg", "bmp", "ico", "heic", "avif", "tiff", "psd", "icns"]),
    ("Archives", &["zip", "tar", "tgz", "gz", "zst", "xz"]),
];

pub fn all_extensions() -> impl Iterator<Item = &'static str> {
    GROUPS.iter().flat_map(|(_, e)| e.iter().copied())
}

/// The app that opens each type, by extension. A type that nothing opens is left out.
pub type Defaults = BTreeMap<String, PathBuf>;

unsafe extern "C" {
    fn ab_default_app(ext: *const c_char, out: *mut c_char, len: usize) -> bool;
    fn ab_set_default_app(ext: *const c_char, app: *const c_char, done: extern "C" fn(*mut c_void, *const c_char), context: *mut c_void);
}

pub fn defaults() -> Defaults {
    let one = |ext: &str| {
        let c = CString::new(ext).ok()?;
        let mut out = [0 as c_char; 2048];
        // SAFETY: `ab_default_app` writes a terminated string of at most `len` bytes.
        unsafe { ab_default_app(c.as_ptr(), out.as_mut_ptr(), out.len()).then(|| PathBuf::from(CStr::from_ptr(out.as_ptr()).to_string_lossy().into_owned())) }
    };
    all_extensions().filter_map(|e| Some((e.to_owned(), one(e)?))).collect()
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
            Err(_) => failed.push((ext.clone(), "macOS did not answer".into())),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taking_types_over_can_be_undone() {
        let (us, old) = (Path::new("/Applications/AB+.app"), PathBuf::from("/System/Applications/Preview.app"));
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
        let mut s = Settings { theme: Theme::Dark, hidden: true, panel: false, panel_width: 300.0, root: Some("/tmp/a=b".into()), ..Default::default() };
        s.before.insert("csv".into(), "/Applications/Some App.app".into());
        s.viewers.insert("json".into(), Viewer::Code);
        s.viewers.insert(String::new(), Viewer::Text);
        s.open_in.insert("csv".into(), "/Applications/Some App.app".into());
        s.open_in.insert(".terminal".into(), "/Applications/iTerm.app".into());
        s.favorites = vec!["/tmp/b".into(), "/tmp/a".into()];
        assert_eq!(Settings::parse(&s.print()), s);
        assert_eq!(Settings::parse("junk\npanel_width=nope\n"), Settings::default());
    }

    #[test]
    fn common_types_have_a_default_app() {
        assert!(defaults().contains_key("txt"));
    }
}
