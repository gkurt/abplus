//! The apps of Windows that open files, as the shell lists them. Nobody has run this yet.

use std::ffi::{OsStr, OsString, c_void};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::{null, null_mut};

use super::{Raw, Start, project};
use crate::system::{tool, why_not_started};

/// Where apps are, and what their names end in.
pub const APPS: &str = r"C:\Program Files";
pub const APP: &str = "exe";
pub const OURS: &str = "abp";
/// Not an app of its own: `claude` in a window of a terminal.
pub const CLAUDE: &str = "claude";

// Popular apps by the names of their programs, best first.

pub const EDITORS: &[&str] = &["cursor", "code", "zed", "windsurf", "sublime_text", "idea64", "devenv", "notepad++", "notepad"];
pub const MARKDOWN: &[&str] = &["typora", "obsidian"];
pub const BROWSERS: &[&str] = &["msedge", "chrome", "firefox", "brave", "vivaldi", "opera"];
pub const TABLES: &[&str] = &["excel", "scalc"];
pub const PICTURES: &[&str] = &["photoshop", "mspaint", "gimp", "inkscape", "krita"];
pub const PDFS: &[&str] = &["acrobat", "acrord32", "sumatrapdf", "msedge"];
pub const PLAYERS: &[&str] = &["vlc", "mpv", "wmplayer", "audacity"];
pub const DATABASES: &[&str] = &["db browser for sqlite", "dbeaver", "datagrip64"];
pub const DOCUMENTS: &[&str] = &["winword", "swriter", "wordpad"];
pub const SLIDES: &[&str] = &["powerpnt", "simpress"];
pub const ARCHIVES: &[&str] = &["7zfm", "winrar", "explorer"];
pub const ODD: &[&str] = &[];

/// Terminals by the names of their programs.
pub const TERMINALS: &[(&str, Start)] =
    &[("wt", Start::Args(&["-d"])), ("pwsh", Start::Folder), ("powershell", Start::Folder), ("cmd", Start::Folder)];

const NEW_CONSOLE: u32 = 0x10;

type Unknown = [*const c_void; 3];
type GetText = unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> i32;

/// `IEnumAssocHandlers`.
#[repr(C)]
struct List {
    unknown: Unknown,
    next: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void, *mut u32) -> i32,
}

/// `IAssocHandler`, as far as it is used.
#[repr(C)]
struct Handler {
    unknown: Unknown,
    name: GetText,
    title: GetText,
}

#[link(name = "shell32", kind = "raw-dylib")]
unsafe extern "system" {
    fn SHAssocEnumHandlers(ending: *const u16, filter: i32, out: *mut *mut c_void) -> i32;
}

#[link(name = "shlwapi", kind = "raw-dylib")]
unsafe extern "system" {
    fn AssocQueryStringW(flags: u32, what: i32, ending: *const u16, verb: *const u16, out: *mut u16, length: *mut u32) -> i32;
}

#[link(name = "ole32", kind = "raw-dylib")]
unsafe extern "system" {
    fn CoInitializeEx(_: *mut c_void, how: u32) -> i32;
    fn CoUninitialize();
    fn CoTaskMemFree(what: *mut c_void);
}

pub fn matches(id: &str, known: &str) -> bool {
    id.eq_ignore_ascii_case(known)
}

pub fn is_installed(path: &Path) -> bool {
    path.is_file()
}

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

/// The program that opens a type of file.
pub fn default_app(ending: &str) -> Option<PathBuf> {
    const EXECUTABLE: i32 = 2;
    let (ending, mut out, mut length) = (wide(OsStr::new(&format!(".{ending}"))), [0u16; 1024], 1024);
    // SAFETY: the text ends with a zero, and the buffer has the length that is passed.
    let answer = unsafe { AssocQueryStringW(0, EXECUTABLE, ending.as_ptr(), null(), out.as_mut_ptr(), &mut length) };
    let end = out.iter().position(|c| *c == 0)?;
    let path = PathBuf::from(OsString::from_wide(&out[..end]));
    (answer == 0 && path.is_file()).then_some(path)
}

/// Asks for one text of an app.
///
/// # Safety
/// `handler` has to be a live `IAssocHandler`.
unsafe fn text(handler: *mut c_void, get: GetText) -> Option<OsString> {
    let mut out = null_mut();
    // SAFETY: the answer is a text that ends with a zero and is ours to free.
    unsafe {
        if get(handler, &mut out) != 0 || out.is_null() {
            return None;
        }
        let length = (0..).take_while(|i| *out.add(*i) != 0).count();
        let said = OsString::from_wide(std::slice::from_raw_parts(out, length));
        CoTaskMemFree(out.cast());
        Some(said)
    }
}

fn listed(ending: &str) -> Vec<(PathBuf, String)> {
    const ALL: i32 = 0;
    const MOST: usize = 100;
    let mut out = Vec::new();
    let ending = wide(OsStr::new(&format!(".{ending}")));
    // SAFETY: every object is used through its own table, whose layout is that of the interface, and released once.
    unsafe {
        let ready = CoInitializeEx(null_mut(), 0) >= 0;
        let release = |object: *mut c_void| {
            let table = *object.cast::<*const Unknown>();
            let release: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute((*table)[2]);
            release(object);
        };
        let mut list = null_mut();
        if SHAssocEnumHandlers(ending.as_ptr(), ALL, &mut list) >= 0 && !list.is_null() {
            for _ in 0..MOST {
                let (mut handler, mut count) = (null_mut(), 0);
                if ((**list.cast::<*const List>()).next)(list, 1, &mut handler, &mut count) != 0 || handler.is_null() {
                    break;
                }
                let table = *handler.cast::<*const Handler>();
                if let (Some(path), Some(title)) = (text(handler, (*table).name), text(handler, (*table).title)) {
                    out.push((PathBuf::from(path), title.to_string_lossy().into_owned()));
                }
                release(handler);
            }
            release(list);
        }
        if ready {
            CoUninitialize();
        }
    }
    out
}

fn raw(flag: char, path: PathBuf, name: Option<String>) -> Raw {
    let id = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    Raw { flag, name: name.unwrap_or_else(|| id.clone()), id, path }
}

/// The apps for a file, best first, then those of `ids` and the one in `last` that are installed.
pub fn apps(file: &Path, ids: &[&str], last: Option<&Path>) -> Vec<Raw> {
    let ending = file.extension().unwrap_or_default().to_string_lossy().into_owned();
    // Apps from the Store have no program that can be started with a file.
    let mut out: Vec<Raw> = listed(&ending).into_iter().filter(|a| a.0.is_file()).map(|(path, name)| raw('l', path, Some(name))).collect();
    if let Some(first) = default_app(&ending) {
        let name = out.iter().find(|r| r.path == first).map(|r| r.name.clone());
        out.insert(0, raw('d', first, name));
    }
    out.extend(ids.iter().filter_map(|i| tool(i)).chain(last.map(Path::to_owned)).map(|p| raw('i', p, None)));
    out.extend(tool("claude").map(|p| raw('l', p, Some("Claude Code".into()))));
    out
}

pub fn icon_of(app: &Path, side: u32) -> Option<(u32, u32, Vec<u8>)> {
    rune::image::app_icon_rgba(app, side).ok()
}

pub fn app_name(app: &Path) -> String {
    app.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

pub fn file_manager() -> PathBuf {
    std::env::var_os("SystemRoot").map_or_else(|| r"C:\Windows".into(), PathBuf::from).join("explorer.exe")
}

pub fn reveal(file: &Path) -> Result<(), String> {
    rune::reveal_path(file).map_err(|e| e.to_string())
}

pub fn start_claude_code(app: &Path, file: &Path) -> Result<(), String> {
    launch(Command::new(app).current_dir(project(file)).creation_flags(NEW_CONSOLE), app)
}

/// Opens a file or a folder with an app, or a terminal in a folder.
pub fn start(app: &Path, target: &Path, how: Start) -> Result<(), String> {
    let mut command = Command::new(app);
    match how {
        Start::Args(before) => command.args(before).arg(target),
        Start::Folder if TERMINALS.iter().any(|t| matches(&app_name(app), t.0)) => command.current_dir(target).creation_flags(NEW_CONSOLE),
        Start::Folder => command.arg(target),
    };
    launch(&mut command, app)
}

fn launch(command: &mut Command, app: &Path) -> Result<(), String> {
    command.spawn().map(drop).map_err(|e| format!("{} did not open: {}", app_name(app), why_not_started(&app.to_string_lossy(), &e)))
}
