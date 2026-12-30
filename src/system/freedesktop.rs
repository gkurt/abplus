//! What the desktops of Linux share: the folders for data, the types of files, the apps, and which app opens what.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{is_program, tool};

/// Lists and entries larger than this are not read.
const LARGEST: u64 = 4 << 20;
const MOST_APPS: usize = 5000;
const FRESH: Duration = Duration::from_secs(2);

fn home() -> PathBuf {
    super::home()
}

/// The folder that a variable names, or its usual place in the home folder.
fn own_folder(variable: &str, usual: &str) -> PathBuf {
    std::env::var_os(variable).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(usual))
}

fn folders(variable: &str, usual: &str) -> Vec<PathBuf> {
    let set = std::env::var_os(variable).filter(|v| !v.is_empty()).unwrap_or_else(|| usual.into());
    std::env::split_paths(&set).filter(|p| p.is_absolute()).collect()
}

pub fn data_home() -> PathBuf {
    own_folder("XDG_DATA_HOME", ".local/share")
}

pub fn cache_home() -> PathBuf {
    own_folder("XDG_CACHE_HOME", ".cache")
}

pub fn config_home() -> PathBuf {
    own_folder("XDG_CONFIG_HOME", ".config")
}

/// Where apps and types are described, the most important place first.
pub fn data_folders() -> Vec<PathBuf> {
    let mut out = vec![data_home()];
    out.extend(folders("XDG_DATA_DIRS", "/usr/local/share:/usr/share"));
    // Some sessions leave these out, and then their apps would be missing.
    out.extend([home().join(".local/share/flatpak/exports/share"), "/var/lib/flatpak/exports/share".into(), "/var/lib/snapd/desktop".into()]);
    let mut seen = Vec::new();
    out.retain(|p| {
        !seen.contains(p) && {
            seen.push(p.clone());
            true
        }
    });
    out
}

fn read(path: &Path) -> Option<String> {
    let mut bytes = Vec::new();
    fs::File::open(path).ok()?.take(LARGEST).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// The lines `key=value` of a group.
fn group<'a>(text: &'a str, name: &str) -> impl Iterator<Item = (&'a str, &'a str)> {
    let head = format!("[{name}]");
    let inside = text.lines().map(str::trim).skip_while(move |l| *l != head).skip(1).take_while(|l| !l.starts_with('['));
    inside.filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim_end(), v.trim_start()))
}

/// A value of a `.desktop` file without its escapes.
fn plain(value: &str) -> String {
    let (mut out, mut chars) = (String::new(), value.chars());
    while let Some(c) = chars.next() {
        out.push(match c {
            '\\' => match chars.next() {
                Some('s') => ' ',
                Some('n') => '\n',
                Some('t') => '\t',
                Some('r') => '\r',
                Some(other) => other,
                None => break,
            },
            c => c,
        });
    }
    out
}

/// An app, as its `.desktop` file describes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// The name of its file without the ending, with `-` for the folders it is in.
    pub id: String,
    pub path: PathBuf,
    pub name: String,
    pub icon: String,
    exec: String,
    pub in_terminal: bool,
    /// It is not for menus.
    pub hidden: bool,
    pub is_terminal: bool,
    pub types: Vec<String>,
}

impl Entry {
    pub fn read(path: &Path, id: &str) -> Option<Entry> {
        let text = read(path)?;
        let keys: HashMap<&str, &str> = group(&text, "Desktop Entry").collect();
        let is = |key: &str| keys.get(key) == Some(&"true");
        let listed = |key: &str| {
            let here = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
            keys.get(key).map(|v| v.split(';').any(|d| here.split(':').any(|h| h.eq_ignore_ascii_case(d))))
        };
        let exec = plain(keys.get("Exec")?);
        if is("Hidden") || keys.get("Type").is_some_and(|t| *t != "Application") {
            return None;
        }
        // A program that has been removed can leave its entry behind.
        if keys.get("TryExec").is_some_and(|t| found(t).is_none()) || words(&exec).first().is_none_or(|p| found(p).is_none()) {
            return None;
        }
        Some(Entry {
            id: id.to_owned(),
            path: path.to_owned(),
            name: plain(keys.get("Name").copied().unwrap_or(id)),
            icon: plain(keys.get("Icon").copied().unwrap_or_default()),
            exec,
            in_terminal: is("Terminal"),
            hidden: is("NoDisplay") || listed("OnlyShowIn") == Some(false) || listed("NotShowIn") == Some(true),
            is_terminal: keys.get("Categories").is_some_and(|c| c.split(';').any(|c| c == "TerminalEmulator")),
            types: keys.get("MimeType").map(|t| t.split(';').filter(|t| !t.is_empty()).map(str::to_owned).collect()).unwrap_or_default(),
        })
    }

    /// The program and what it is given for a file or an address.
    pub fn command(&self, target: &Path) -> Vec<OsString> {
        let mut out = Vec::new();
        let mut given = false;
        for word in words(&self.exec) {
            match &*word {
                "%f" | "%F" => out.push(target.as_os_str().to_owned()),
                "%u" | "%U" => out.push(address(target).into()),
                "%i" if !self.icon.is_empty() => out.extend(["--icon".into(), OsString::from(&self.icon)]),
                "%i" => continue,
                _ => out.push(self.expanded(&word, target, &mut given)),
            }
            given |= matches!(&*word, "%f" | "%F" | "%u" | "%U");
        }
        if !given {
            out.push(target.as_os_str().to_owned());
        }
        out
    }

    /// The program alone, for arguments of our own.
    pub fn program(&self) -> Vec<OsString> {
        words(&self.exec).into_iter().filter(|w| !w.starts_with(['%', '@'])).map(OsString::from).collect()
    }

    fn expanded(&self, word: &str, target: &Path, given: &mut bool) -> OsString {
        let (mut out, mut rest) = (Vec::new(), word);
        while let Some((before, after)) = rest.split_once('%') {
            out.extend_from_slice(before.as_bytes());
            let mut chars = after.chars();
            match chars.next() {
                Some('%') => out.push(b'%'),
                Some('f' | 'F') => out.extend_from_slice(target.as_os_str().as_bytes()),
                Some('u' | 'U') => out.extend_from_slice(address(target).as_bytes()),
                Some('c') => out.extend_from_slice(self.name.as_bytes()),
                Some('k') => out.extend_from_slice(self.path.as_os_str().as_bytes()),
                _ => {}
            }
            *given |= after.starts_with(['f', 'F', 'u', 'U']);
            rest = chars.as_str();
        }
        out.extend_from_slice(rest.as_bytes());
        OsString::from_vec(out)
    }
}

/// The words of `Exec`, in which only double quotes and `\` in them mean something.
fn words(exec: &str) -> Vec<String> {
    let (mut out, mut word, mut quoted, mut any) = (Vec::new(), String::new(), false, false);
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => (quoted, any) = (!quoted, true),
            '\\' if quoted => word.extend(chars.next()),
            ' ' | '\t' | '\n' if !quoted => {
                if any || !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                }
                any = false;
            }
            c => word.push(c),
        }
    }
    if any || !word.is_empty() {
        out.push(word);
    }
    out
}

/// Where a program is, by its name or its whole path.
fn found(program: &str) -> Option<PathBuf> {
    let path = Path::new(program);
    if path.is_absolute() {
        return path.metadata().is_ok_and(|m| m.is_file() && is_program(&m)).then(|| path.to_owned());
    }
    tool(program)
}

/// A file as an address, or what is one already.
pub fn address(target: &Path) -> String {
    if !target.is_absolute() {
        return target.to_string_lossy().into_owned();
    }
    let mut out = String::from("file://");
    for b in target.as_os_str().as_bytes() {
        // As GLib writes them, because the names of thumbnails come from the address.
        if b.is_ascii_alphanumeric() || b"-._~/!$&'()*+,;=:@".contains(b) { out.push(*b as char) } else { out += &format!("%{b:02X}") }
    }
    out
}

/// The files that a list of addresses names, one on each line.
pub fn files_in(list: &str) -> Vec<PathBuf> {
    let one = |line: &str| {
        let rest = line.trim_end().strip_prefix("file://")?;
        let path = &rest[rest.find('/')?..];
        let mut out = Vec::new();
        let mut bytes = path.bytes();
        while let Some(b) = bytes.next() {
            if b != b'%' {
                out.push(b);
                continue;
            }
            let digit = |d: Option<u8>| (d? as char).to_digit(16);
            out.push((digit(bytes.next())? * 16 + digit(bytes.next())?) as u8);
        }
        (!out.contains(&0)).then(|| PathBuf::from(OsString::from_vec(out)))
    };
    list.lines().filter_map(one).collect()
}

/// One pattern for the names of a type.
struct Glob {
    weight: u32,
    pattern: String,
    with_case: bool,
    kind: String,
}

impl Glob {
    fn fits(&self, name: &str, small: &str) -> bool {
        let name = if self.with_case { name } else { small };
        match (self.pattern.strip_prefix('*'), self.pattern.strip_suffix('*')) {
            (Some(end), _) => name.ends_with(end),
            (_, Some(start)) => name.starts_with(start),
            _ => name == self.pattern,
        }
    }
}

/// Types and apps as they were when this was read.
#[derive(Default)]
pub struct Registry {
    globs: Vec<Glob>,
    /// Other names of types.
    aliases: HashMap<String, String>,
    /// The types that a type is a kind of.
    parents: HashMap<String, Vec<String>>,
    apps: Vec<Entry>,
    lists: Vec<String>,
}

static LAST: Mutex<Option<(Instant, Arc<Registry>)>> = Mutex::new(None);

impl Registry {
    /// What is there now, or was two seconds ago, because looking at every type asks a hundred times.
    pub fn now() -> Arc<Registry> {
        let mut last = LAST.lock().unwrap();
        if let Some((_, r)) = last.as_ref().filter(|l| l.0.elapsed() < FRESH) {
            return r.clone();
        }
        let new = Arc::new(Registry::load(&data_folders(), &config_folders()));
        *last = Some((Instant::now(), new.clone()));
        new
    }

    /// After a change of our own.
    pub fn forget() {
        *LAST.lock().unwrap() = None;
    }

    fn load(data: &[PathBuf], config: &[PathBuf]) -> Registry {
        let mut out = Registry::default();
        for dir in data {
            out.read_types(&dir.join("mime"));
            out.read_apps(&dir.join("applications"), "");
        }
        out.globs.sort_by_key(|g| std::cmp::Reverse((g.weight, g.pattern.len())));
        let own: Vec<String> =
            std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().split(':').map(|d| format!("{}-mimeapps.list", d.to_lowercase())).collect();
        for dir in config.iter().cloned().chain(data.iter().map(|d| d.join("applications"))) {
            let names = own.iter().map(String::as_str).chain(["mimeapps.list"]);
            out.lists.extend(names.filter_map(|n| read(&dir.join(n))));
        }
        out
    }

    fn read_types(&mut self, dir: &Path) {
        for line in read(&dir.join("globs2")).unwrap_or_default().lines() {
            let mut parts = line.splitn(4, ':');
            let (Some(Ok(weight)), Some(kind), Some(pattern)) = (parts.next().map(str::parse), parts.next(), parts.next()) else { continue };
            let with_case = parts.next().is_some_and(|f| f.split(',').any(|f| f == "cs"));
            let pattern = if with_case { pattern.to_owned() } else { pattern.to_lowercase() };
            self.globs.push(Glob { weight, pattern, with_case, kind: kind.into() });
        }
        for line in read(&dir.join("aliases")).unwrap_or_default().lines() {
            if let Some((other, kind)) = line.split_once(' ') {
                self.aliases.entry(other.into()).or_insert_with(|| kind.into());
            }
        }
        for line in read(&dir.join("subclasses")).unwrap_or_default().lines() {
            if let Some((kind, parent)) = line.split_once(' ') {
                self.parents.entry(kind.into()).or_default().push(parent.into());
            }
        }
    }

    fn read_apps(&mut self, dir: &Path, before: &str) {
        let mut all: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().collect();
        all.sort_by_key(fs::DirEntry::file_name);
        for e in all {
            let (path, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
            if self.apps.len() >= MOST_APPS {
                return;
            }
            // One folder in another is as deep as this goes, so links can't lead in circles.
            if before.is_empty() && path.is_dir() {
                self.read_apps(&path, &format!("{name}-"));
            } else if let Some(id) = name.strip_suffix(".desktop").map(|n| format!("{before}{n}"))
                && !self.apps.iter().any(|a| a.id == id)
            {
                self.apps.extend(Entry::read(&path, &id));
            }
        }
    }

    /// The type of a file by its name, and otherwise by its first bytes.
    pub fn type_of(&self, path: &Path) -> String {
        if path.is_dir() {
            return "inode/directory".into();
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        self.named(&name).map_or_else(|| if starts_as_text(path) { "text/plain" } else { "application/octet-stream" }.into(), str::to_owned)
    }

    /// The type that a name stands for.
    pub fn named(&self, name: &str) -> Option<&str> {
        let small = name.to_lowercase();
        self.globs.iter().find(|g| g.fits(name, &small)).map(|g| &*g.kind)
    }

    fn real<'a>(&'a self, kind: &'a str) -> &'a str {
        self.aliases.get(kind).map_or(kind, String::as_str)
    }

    /// A type, and then those that it is a kind of, the closest first.
    fn wider(&self, kind: &str) -> Vec<String> {
        let mut out = vec![self.real(kind).to_owned()];
        let mut at = 0;
        while at < out.len() {
            for p in self.parents.get(&out[at]).into_iter().flatten().map(|p| self.real(p).to_owned()) {
                if !out.contains(&p) {
                    out.push(p);
                }
            }
            at += 1;
        }
        let also =
            [(kind.starts_with("text/"), "text/plain"), (!kind.starts_with("inode/") && !kind.contains("x-scheme"), "application/octet-stream")];
        out.extend(also.into_iter().filter(|(is, _)| *is).map(|(_, k)| k.to_owned()));
        let mut seen = Vec::new();
        out.retain(|k| {
            !seen.contains(k) && {
                seen.push(k.clone());
                true
            }
        });
        out
    }

    pub fn app(&self, id: &str) -> Option<&Entry> {
        self.apps.iter().find(|a| a.id == id)
    }

    pub fn apps(&self) -> &[Entry] {
        &self.apps
    }

    /// The apps that a list names for exactly this type.
    fn listed<'a>(&'a self, text: &'a str, what: &str, kind: &str) -> Vec<&'a Entry> {
        let ours = group(text, what).filter(|(k, _)| self.real(k) == kind);
        ours.flat_map(|(_, v)| v.split(';')).filter_map(|id| self.app(id.trim().strip_suffix(".desktop")?)).collect()
    }

    /// The apps for exactly this type, and whether the first was chosen as the default.
    fn exactly(&self, kind: &str) -> (Vec<&Entry>, bool) {
        let mut out: Vec<&Entry> = self.lists.iter().flat_map(|l| self.listed(l, "Default Applications", kind)).collect();
        let chosen = !out.is_empty();
        out.extend(self.lists.iter().flat_map(|l| self.listed(l, "Added Associations", kind)));
        let removed: Vec<&Entry> = self.lists.iter().flat_map(|l| self.listed(l, "Removed Associations", kind)).collect();
        out.extend(self.apps.iter().filter(|a| a.types.iter().any(|t| self.real(t) == kind) && !removed.contains(a)));
        (out, chosen)
    }

    /// The apps for a type, the closest first, and the one that opens it.
    pub fn apps_for(&self, kind: &str) -> (Vec<&Entry>, Option<&Entry>) {
        let kinds: Vec<_> = self.wider(kind).iter().map(|k| self.exactly(k)).collect();
        let chosen = kinds.iter().find(|k| k.1).or_else(|| kinds.iter().find(|k| !k.0.is_empty())).and_then(|k| k.0.first().copied());
        // What opens every file says nothing of this one, unless it was chosen.
        let mut out: Vec<&Entry> = Vec::new();
        for e in kinds.into_iter().flat_map(|k| k.0) {
            if !out.iter().any(|o| o.id == e.id) {
                out.push(e);
            }
        }
        (out, chosen)
    }
}

fn config_folders() -> Vec<PathBuf> {
    let mut out = vec![config_home()];
    out.extend(folders("XDG_CONFIG_DIRS", "/etc/xdg"));
    out
}

fn starts_as_text(path: &Path) -> bool {
    let mut start = Vec::new();
    let Ok(file) = super::open_plain(path) else { return false };
    if !file.metadata().is_ok_and(|m| m.is_file()) || file.take(4096).read_to_end(&mut start).is_err() || start.contains(&0) {
        return false;
    }
    // The last letter can be cut in two.
    std::str::from_utf8(&start).map_or_else(|e| e.error_len().is_none(), |_| true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::Folder;

    fn entry(more: &str) -> String {
        format!("[Desktop Entry]\nType=Application\nName=App\nExec=sh %f\n{more}")
    }

    #[test]
    fn an_app_gets_its_file_where_it_asks_for_it() {
        let f = Folder::new(&std::env::temp_dir()).unwrap();
        let path = f.path().join("a.desktop");
        let command = |exec: &str| -> Vec<String> {
            fs::write(&path, format!("[Desktop Entry]\nName=An App\nIcon=art\nExec={exec}\n[Desktop Action x]\nExec=no\n")).unwrap();
            let e = Entry::read(&path, "a").unwrap();
            e.command(Path::new("/x/a b%.txt")).into_iter().map(|w| w.into_string().unwrap()).collect()
        };
        assert_eq!(command("sh -a %f"), ["sh", "-a", "/x/a b%.txt"]);
        assert_eq!(command("sh %U"), ["sh", "file:///x/a%20b%25.txt"]);
        assert_eq!(command("sh"), ["sh", "/x/a b%.txt"]);
        assert_eq!(
            command(r#"sh "two \\"words\\"" --at=%f 100%% %i %c"#),
            ["sh", "two \"words\"", "--at=/x/a b%.txt", "100%", "--icon", "art", "An App"]
        );
        fs::write(&path, "[Desktop Entry]\nExec=no-such-program %f\n").unwrap();
        assert_eq!(Entry::read(&path, "a"), None);
    }

    #[test]
    fn the_app_of_a_type_is_the_one_that_was_chosen() {
        let f = Folder::new(&std::env::temp_dir()).unwrap();
        let (data, config) = (f.path().join("share"), f.path().join("config"));
        for dir in [data.join("mime"), data.join("applications/deep"), config.clone()] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(data.join("mime/globs2"), "# all\n50:text/csv:*.csv\n50:text/x-c:*.c:cs\n50:text/x-c++src:*.C:cs\n80:text/x-make:makefile\n50:application/x-gz:*.gz\n60:application/x-tar-gz:*.tar.gz\n")
            .unwrap();
        fs::write(data.join("mime/aliases"), "text/x-csv text/csv\n").unwrap();
        fs::write(data.join("mime/subclasses"), "text/x-c++src text/x-c\n").unwrap();
        let app = |name: &str, more: &str| fs::write(data.join("applications").join(name), entry(more)).unwrap();
        app("sheet.desktop", "MimeType=text/x-csv;\n");
        app("deep/other.desktop", "MimeType=text/csv;\n");
        app("edit.desktop", "MimeType=text/plain;text/x-c;\nNoDisplay=true\n");
        app("gone.desktop", "MimeType=text/csv;\nHidden=true\n");
        let load = || Registry::load(std::slice::from_ref(&data), std::slice::from_ref(&config));
        let ids = |r: &Registry, kind: &str| {
            let (all, first) = r.apps_for(kind);
            (all.iter().map(|a| a.id.clone()).collect::<Vec<_>>(), first.map(|a| a.id.clone()).unwrap_or_default())
        };

        let r = load();
        let named = |name: &str| r.named(name).unwrap_or_default().to_owned();
        assert_eq!(
            ["A.CSV", "a.c", "a.C", "Makefile", "a.tar.gz", "none"].map(named),
            ["text/csv", "text/x-c", "text/x-c++src", "text/x-make", "application/x-tar-gz", ""]
        );
        assert_eq!(ids(&r, "text/csv"), (vec!["deep-other".into(), "sheet".into(), "edit".into()], "deep-other".into()));
        assert_eq!(ids(&r, "text/x-c++src"), (vec!["edit".into()], "edit".into()));
        assert!(r.app("edit").unwrap().hidden);

        fs::write(
            config.join("mimeapps.list"),
            "[Default Applications]\ntext/csv=none.desktop;sheet.desktop;\n[Removed Associations]\ntext/csv=deep-other.desktop\n",
        )
        .unwrap();
        assert_eq!(ids(&load(), "text/csv"), (vec!["sheet".into(), "edit".into()], "sheet".into()));
        fs::write(data.join("no-ending"), "a text").unwrap();
        assert_eq!((r.type_of(&data.join("no-ending")), r.type_of(&data)), ("text/plain".into(), "inode/directory".into()));
    }

    #[test]
    fn addresses_name_files() {
        let odd = Path::new("/tmp/a b/ü#?%[1].txt");
        assert_eq!(address(odd), "file:///tmp/a%20b/%C3%BC%23%3F%25%5B1%5D.txt");
        assert_eq!(address(Path::new("claude-cli://open?q=1")), "claude-cli://open?q=1");
        assert_eq!(files_in(&format!("copy\n{}\r\nfile://host/x\nhttp://a/b\nfile:///bad%2\n", address(odd))), [odd, Path::new("/x")]);
    }
}
