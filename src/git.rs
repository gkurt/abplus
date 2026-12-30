//! Reads Git repositories with the `git` command. What changes one is in `git/ops.rs`.
//!
//! A repository that came from somewhere else has settings of its own, and some of them name programs that Git runs for
//! commands as harmless as `status`. Those are switched off here.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Once, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

mod ops;

pub use ops::{Join, Op, Programs, Trouble, act, allow, part};

use crate::live::{Stamp, stamp};
use crate::load::file_name;
use crate::pane::{PaneId, next_version};
use crate::repo::Repo;
use crate::system::{IS_MACOS, open_address, tool};
use crate::viewer::Viewer;
use crate::window::WinId;
use crate::{APP, Done, State};

/// More of a patch than this isn't shown.
pub const MOST_PATCH: usize = 4 << 20;
/// More changes than this aren't listed.
pub const MOST_CHANGES: usize = 5_000;
/// Commits that are listed at once. More come when asked for.
pub const MOST_COMMITS: usize = 1_000;

/// Lines that a change adds and removes.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Lines {
    pub added: u32,
    pub removed: u32,
}

/// A file that is not as it was in the last commit.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Change {
    /// From the top of the repository.
    pub path: String,
    /// Its name before it was moved.
    pub from: Option<String>,
    /// What the next commit has of it, as Git's letter.
    pub staged: Option<char>,
    /// What it doesn't have yet.
    pub open: Option<char>,
    pub conflict: bool,
    pub staged_lines: Option<Lines>,
    pub open_lines: Option<Lines>,
    /// Its state on disk, so that every edit shows.
    pub stamp: Stamp,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Branch {
    pub name: String,
    pub here: bool,
    pub remote: bool,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// The branch it followed is gone from the other side.
    pub gone: bool,
    pub at: i64,
    pub hash: String,
    pub subject: String,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Stash {
    pub name: String,
    pub hash: String,
    pub at: i64,
    pub subject: String,
}

/// A folder with the files of one branch. A repository can have several.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Worktree {
    pub path: PathBuf,
    pub branch: Option<String>,
    pub hash: String,
    /// The one that is shown.
    pub here: bool,
    /// The first one, which holds the repository itself.
    pub main: bool,
    /// Why it may not be removed.
    pub locked: Option<String>,
    /// Its folder is gone.
    pub gone: bool,
}

/// Something that Git has begun and not finished.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Doing {
    Rebase,
    /// Patches from mails.
    Mail,
    Merge,
    CherryPick,
    Revert,
    Bisect,
}

impl Doing {
    pub fn name(self) -> &'static str {
        match self {
            Doing::Rebase => "Rebase",
            Doing::Mail => "Applying patches",
            Doing::Merge => "Merge",
            Doing::CherryPick => "Cherry-pick",
            Doing::Revert => "Revert",
            Doing::Bisect => "Bisect",
        }
    }

    /// The command that goes on with it or stops it.
    pub fn command(self) -> Option<&'static str> {
        Some(match self {
            Doing::Rebase => "rebase",
            Doing::Mail => "am",
            Doing::Merge => "merge",
            Doing::CherryPick => "cherry-pick",
            Doing::Revert => "revert",
            Doing::Bisect => return None,
        })
    }
}

/// How a repository stands.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Status {
    pub root: PathBuf,
    /// Where Git keeps what it knows, which is elsewhere for a second worktree.
    pub dir: PathBuf,
    /// `None` when a commit is checked out rather than a branch.
    pub branch: Option<String>,
    /// `None` before the first commit.
    pub head: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub changes: Vec<Change>,
    /// Changes left out because there are so many.
    pub more: usize,
    pub branches: Vec<Branch>,
    pub tags: usize,
    pub stashes: Vec<Stash>,
    pub worktrees: Vec<Worktree>,
    /// What is under way.
    pub doing: Option<Doing>,
    /// When Git last asked the other side, in seconds since 1970.
    pub fetched: Option<i64>,
    /// The page of the repository on the web.
    pub page: Option<String>,
    pub has_remote: bool,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Commit {
    pub hash: String,
    pub parents: Vec<String>,
    pub author: String,
    pub at: i64,
    pub refs: Vec<String>,
    pub subject: String,
    /// It is only here, or only on the other side.
    pub ours: bool,
    pub theirs: bool,
}

fn program() -> Option<&'static Path> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOUND
        .get_or_init(|| {
            if !IS_MACOS {
                return tool("git");
            }
            let own = ["/opt/homebrew/bin/git", "/usr/local/bin/git", "/opt/local/bin/git"].map(PathBuf::from);
            own.into_iter().find(|p| p.exists()).or_else(|| {
                // Apple's stand-in offers to install its tools when they aren't there.
                let real = ["/Library/Developer/CommandLineTools/usr/bin/git", "/Applications/Xcode.app/Contents/Developer/usr/bin/git"];
                real.map(PathBuf::from).into_iter().find(|p| p.exists())
            })
        })
        .as_deref()
}

/// The repository that a folder is in. A folder named `.git` alone doesn't make one.
pub fn root(dir: &Path) -> Option<PathBuf> {
    dir.ancestors().find(|d| is_root(d)).map(Path::to_owned)
}

pub fn is_root(dir: &Path) -> bool {
    let git = dir.join(".git");
    git.is_file() || git.join("HEAD").exists()
}

/// For reading: runs no program that the repository names.
fn command(root: &Path, extra: &[(String, String)]) -> Result<Command, String> {
    const SETS: [&str; 6] =
        ["core.fsmonitor=false", "core.hooksPath=/dev/null", "core.quotePath=false", "color.ui=false", "gc.auto=0", "maintenance.auto=false"];
    let mut c = command_with(root, &SETS, extra)?;
    c.arg("--literal-pathspecs");
    Ok(c)
}

fn command_with(root: &Path, sets: &[&str], extra: &[(String, String)]) -> Result<Command, String> {
    let mut c = Command::new(program().ok_or("Git isn't installed")?);
    c.arg("-C").arg(root);
    for set in sets {
        c.args(["-c", set]);
    }
    // These go through the environment, because a name with `=` in it would be cut on the command line.
    c.env("GIT_CONFIG_COUNT", extra.len().to_string());
    for (i, (key, value)) in extra.iter().enumerate() {
        c.env(format!("GIT_CONFIG_KEY_{i}"), key).env(format!("GIT_CONFIG_VALUE_{i}"), value);
    }
    c.arg("--no-pager");
    c.env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE");
    // A repository can leave parts out and name where to get them. Only what the person asks for may go there.
    c.env("GIT_NO_LAZY_FETCH", "1").env("GIT_ALLOW_PROTOCOL", "");
    c.stdin(Stdio::null());
    Ok(c)
}

fn run<A: AsRef<OsStr>>(root: &Path, extra: &[(String, String)], args: impl IntoIterator<Item = A>) -> Result<Vec<u8>, String> {
    done(command(root, extra)?.args(args))
}

fn done(c: &mut Command) -> Result<Vec<u8>, String> {
    let out = c.output().map_err(|e| format!("git: {e}"))?;
    if out.status.success() {
        return Ok(out.stdout);
    }
    let why = String::from_utf8_lossy(&out.stderr);
    Err(why
        .lines()
        .find(|l| !l.trim().is_empty())
        .map_or("Git failed".into(), |l| l.trim_start_matches("fatal: ").trim_start_matches("error: ").to_owned()))
}

/// The settings that a repository has itself, apart from those of the person: their names and values.
fn own_settings(root: &Path) -> Vec<(String, String)> {
    let Ok(all) = run(root, &[], ["config", "--show-scope", "--includes", "-z", "--list"]) else { return Vec::new() };
    let all = String::from_utf8_lossy(&all).into_owned();
    let mut parts = all.split('\0');
    let mut out = Vec::new();
    while let (Some(scope), Some(setting)) = (parts.next(), parts.next()) {
        if matches!(scope, "local" | "worktree") {
            let (key, value) = setting.split_once('\n').unwrap_or((setting, ""));
            out.push((key.to_owned(), value.to_owned()));
        }
    }
    out
}

/// Settings that take away the programs that a repository wants to run on its files. Git LFS is known and stays.
fn harmless(own: &[(String, String)]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (key, value) in own {
        if let Some(name) = key.strip_prefix("hook.").and_then(|k| k.strip_suffix(".command")) {
            out.push((format!("hook.{name}.enabled"), "false".into()));
        }
        let Some((name, what)) = key.strip_prefix("filter.").and_then(|k| k.rsplit_once('.')) else { continue };
        let known = name == "lfs"
            && (value.starts_with("git-lfs clean ") || value.starts_with("git-lfs smudge ") || value.starts_with("git-lfs filter-process"));
        match what {
            "clean" | "smudge" | "process" if !known => out.push((key.clone(), String::new())),
            "required" if name != "lfs" => out.push((key.clone(), "false".into())),
            _ => {}
        }
    }
    out
}

/// A setting of the repository that would run a program when it fetches.
fn runs_on_fetch(own: &[(String, String)]) -> bool {
    own.iter().any(|(key, value)| {
        let key = key.to_ascii_lowercase();
        matches!(&*key, "core.sshcommand" | "core.gitproxy" | "core.askpass" | "core.alternaterefscommand")
            || (key.starts_with("credential") && key.ends_with("helper"))
            || key.ends_with(".uploadpack")
            || (key.starts_with("remote.") && (key.ends_with("url") || key.ends_with(".vcs")) && (value.contains("::") || key.ends_with(".vcs")))
            || key.starts_with("url.")
            || key.starts_with("protocol.")
    })
}

fn text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// Reads what `git status --porcelain=v2 --branch -z` says.
fn parse_status(out: &str, s: &mut Status) {
    let mut parts = out.split('\0');
    while let Some(line) = parts.next() {
        let (kind, rest) = line.split_once(' ').unwrap_or((line, ""));
        match kind {
            "#" => {
                let (key, value) = rest.split_once(' ').unwrap_or((rest, ""));
                match key {
                    "branch.oid" => s.head = (value != "(initial)").then(|| value.to_owned()),
                    "branch.head" => s.branch = (value != "(detached)").then(|| value.to_owned()),
                    "branch.upstream" => s.upstream = Some(value.to_owned()),
                    "branch.ab" => {
                        let mut n = value.split(' ').map(|n| n.get(1..).and_then(|n| n.parse().ok()).unwrap_or(0));
                        (s.ahead, s.behind) = (n.next().unwrap_or(0), n.next().unwrap_or(0));
                    }
                    _ => {}
                }
            }
            "1" | "2" | "u" => {
                let fields = match kind {
                    "1" => 8,
                    "2" => 9,
                    _ => 10,
                };
                let all: Vec<&str> = rest.splitn(fields, ' ').collect();
                let (Some(xy), Some(path)) = (all.first(), all.last().filter(|_| all.len() == fields)) else { continue };
                let mut letters = xy.chars();
                let mut letter = || letters.next().filter(|c| *c != '.');
                let (staged, open) = (letter(), letter());
                let from = if kind == "2" { parts.next().map(str::to_owned) } else { None };
                let conflict = kind == "u";
                let path = (*path).to_owned();
                s.changes.push(if conflict {
                    Change { path, conflict, open: Some('!'), ..Change::default() }
                } else {
                    Change { path, from, staged, open, ..Change::default() }
                });
            }
            "?" => s.changes.push(Change { path: rest.to_owned(), open: Some('?'), ..Change::default() }),
            _ => {}
        }
    }
}

/// Lines added and removed for each file, from `git diff --numstat -z`.
fn parse_lines(out: &str) -> HashMap<String, Lines> {
    let mut all = HashMap::new();
    let mut parts = out.split('\0');
    while let Some(line) = parts.next() {
        let mut f = line.splitn(3, '\t');
        let (Some(added), Some(removed), Some(path)) = (f.next(), f.next(), f.next()) else { continue };
        // A file that was moved has its two names after an empty one.
        let path = if path.is_empty() {
            parts.next();
            parts.next().unwrap_or_default()
        } else {
            path
        };
        if let (Ok(added), Ok(removed)) = (added.parse(), removed.parse()) {
            all.insert(path.to_owned(), Lines { added, removed });
        }
    }
    all
}

fn parse_worktrees(out: &str, root: &Path) -> Vec<Worktree> {
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_owned());
    let here = real(root);
    let mut all: Vec<Worktree> = Vec::new();
    for line in out.split('\0') {
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        if key == "worktree" {
            let path = PathBuf::from(value);
            all.push(Worktree { here: real(&path) == here, main: all.is_empty(), path, ..Worktree::default() });
        }
        let Some(w) = all.last_mut() else { continue };
        match key {
            "HEAD" => w.hash = value.into(),
            "branch" => w.branch = Some(value.trim_start_matches("refs/heads/").into()),
            "locked" => w.locked = Some(value.into()),
            "prunable" => w.gone = true,
            _ => {}
        }
    }
    all
}

/// `[ahead 2, behind 1]` or `[gone]`.
fn parse_track(track: &str, b: &mut Branch) {
    let inside = track.trim_matches(['[', ']']);
    b.gone = inside == "gone";
    for part in inside.split(", ") {
        let (what, n) = part.split_once(' ').unwrap_or((part, ""));
        let n = n.parse().unwrap_or(0);
        match what {
            "ahead" => b.ahead = n,
            "behind" => b.behind = n,
            _ => {}
        }
    }
}

fn parse_branches(out: &str) -> (Vec<Branch>, usize) {
    let mut branches = Vec::new();
    let mut tags = 0;
    for line in out.lines() {
        let f: Vec<&str> = line.splitn(7, '\x1f').collect();
        let &[name, here, upstream, track, hash, at, subject] = &f[..] else { continue };
        if name.starts_with("refs/tags/") {
            tags += 1;
            continue;
        }
        let remote = name.strip_prefix("refs/remotes/");
        let short = remote.or(name.strip_prefix("refs/heads/")).unwrap_or(name);
        if remote.is_some() && short.ends_with("/HEAD") {
            continue;
        }
        let mut b = Branch {
            name: short.into(),
            here: here == "*",
            remote: remote.is_some(),
            upstream: (!upstream.is_empty()).then(|| upstream.into()),
            at: at.parse().unwrap_or(0),
            hash: hash.into(),
            subject: subject.into(),
            ..Branch::default()
        };
        parse_track(track, &mut b);
        branches.push(b);
    }
    (branches, tags)
}

/// The web page of a repository, from the address that Git uses for it. Names and passwords in it are left out.
fn page(url: &str) -> Option<String> {
    let url = url.trim();
    let rest = match url.split_once("://") {
        Some(("https" | "http" | "ssh" | "git", rest)) => rest.to_owned(),
        Some(_) => return None,
        // git@github.com:owner/name.git
        None => {
            let (host, path) = url.split_once(':')?;
            if host.contains('/') || path.starts_with('/') {
                return None;
            }
            format!("{host}/{path}")
        }
    };
    let (host, path) = rest.split_once('/')?;
    let host = host.rsplit('@').next()?.split(':').next()?;
    let path = path.trim_end_matches('/').trim_end_matches(".git");
    let clean = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-._~/%+".contains(c));
    (host.contains('.') && clean(host) && clean(path)).then(|| format!("https://{host}/{path}"))
}

/// The folder that every worktree of a repository shares, found without starting Git.
fn shared_folder(dir: &Path) -> Option<PathBuf> {
    let git = dir.join(".git");
    if git.is_dir() {
        return Some(git);
    }
    let own = dir.join(fs::read_to_string(&git).ok()?.strip_prefix("gitdir:")?.trim());
    let shared = fs::read_to_string(own.join("commondir")).ok();
    Some(shared.map_or(own.clone(), |s| own.join(s.trim())))
}

/// The web page of the remote called origin, or else of the first remote, read without starting Git.
pub fn origin(dir: &Path) -> Option<String> {
    let text = fs::read_to_string(shared_folder(dir)?.join("config")).ok()?;
    let (mut section, mut first) = (None, None);
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line.strip_prefix("[remote \"").and_then(|r| r.strip_suffix("\"]"));
            continue;
        }
        let Some((key, url)) = line.split_once('=') else { continue };
        if section.is_none() || key.trim() != "url" {
            continue;
        }
        let url = url.trim().trim_matches('"');
        if section == Some("origin") {
            return page(url);
        }
        first = first.or_else(|| page(url));
    }
    first
}

/// The name of a website that shows files of repositories, and what goes between a repository and a file there.
fn website(page: &str) -> Option<(&'static str, &'static str, &'static str)> {
    let host = page.trim_start_matches("https://").split('/').next()?;
    match host {
        "bitbucket.org" => Some(("Bitbucket", "src", "src")),
        h if h.starts_with("github.") => Some(("GitHub", "blob", "tree")),
        h if h.starts_with("gitlab.") => Some(("GitLab", "-/blob", "-/tree")),
        _ => None,
    }
}

fn open_url(url: String) -> Result<(), String> {
    if cfg!(any(test, feature = "tooling")) {
        return Err(format!("Test build: would open {url}"));
    }
    let done = open_address(url).map_err(|e| e.to_string())?;
    if done { Ok(()) } else { Err("The browser did not open".into()) }
}

/// The address of a file or folder on the website of its repository, at the branch there that the open one follows.
fn web_address(root: &Path, path: &Path) -> Result<String, String> {
    let page = origin(root).ok_or("This repository has no website")?;
    let (name, file, folder) = website(&page).ok_or("This repository has no website")?;
    let inside = path.strip_prefix(root).map_err(|e| e.to_string())?;
    if inside.as_os_str().is_empty() {
        return Ok(page);
    }
    let extra = harmless(&own_settings(root));
    let followed = run(root, &extra, ["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{upstream}"]).map(text).unwrap_or_default();
    let branch = followed.trim().strip_prefix("origin/");
    let there = branch.map_or("refs/remotes/origin/HEAD".into(), |b| format!("refs/remotes/origin/{b}"));
    let args = ["ls-tree".as_ref(), "--name-only".as_ref(), there.as_ref(), "--".as_ref(), inside.as_os_str()];
    // Without a copy of the remote's branch only the website can tell.
    if run(root, &extra, args).is_ok_and(|found| found.is_empty()) {
        return Err(format!("{} is not on {name}: it is not in {}", file_name(path), branch.unwrap_or("the main branch")));
    }
    let safe = |t: &str| {
        t.bytes()
            .map(|b| if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
            .collect::<String>()
    };
    let kind = if path.is_dir() { folder } else { file };
    Ok(format!("{page}/{kind}/{}/{}", safe(branch.unwrap_or("HEAD")), safe(&inside.to_string_lossy())))
}

/// How the repository at `root` stands now.
pub fn status(root: &Path) -> Result<Status, String> {
    let extra = harmless(&own_settings(root));
    let mut s = Status { root: root.to_owned(), ..Status::default() };
    // A module inside has settings of its own, so what changed in it isn't looked at.
    let args = ["status", "--porcelain=v2", "--branch", "-z", "--untracked-files=normal", "--ignore-submodules=dirty"];
    parse_status(&text(run(root, &extra, args)?), &mut s);
    s.more = s.changes.len().saturating_sub(MOST_CHANGES);
    s.changes.truncate(MOST_CHANGES);
    s.changes.iter_mut().for_each(|c| c.stamp = stamp(&root.join(&c.path)));
    let numbers = |cached: &[&str]| {
        let args = ["diff", "--numstat", "-z", "-M", "--no-ext-diff", "--no-textconv", "--ignore-submodules=dirty"];
        run(root, &extra, args.iter().chain(cached)).map(|o| parse_lines(&text(o))).unwrap_or_default()
    };
    if s.changes.iter().any(|c| c.staged.is_some()) {
        let lines = numbers(&["--cached"]);
        s.changes.iter_mut().filter(|c| c.staged.is_some()).for_each(|c| c.staged_lines = lines.get(&c.path).copied());
    }
    if s.changes.iter().any(|c| c.open.is_some_and(|o| o != '?')) {
        let lines = numbers(&[]);
        s.changes.iter_mut().filter(|c| c.open.is_some()).for_each(|c| c.open_lines = lines.get(&c.path).copied());
    }
    let format =
        "--format=%(refname)%1f%(HEAD)%1f%(upstream:short)%1f%(upstream:track)%1f%(objectname)%1f%(committerdate:unix)%1f%(contents:subject)";
    if let Ok(refs) = run(root, &extra, ["for-each-ref", "--sort=-committerdate", format, "refs/heads", "refs/remotes", "refs/tags"]) {
        (s.branches, s.tags) = parse_branches(&text(refs));
    }
    if let Ok(list) = run(root, &extra, ["stash", "list", "--format=%gd%x1f%ct%x1f%H%x1f%gs"]) {
        let list = text(list);
        s.stashes = list
            .lines()
            .filter_map(|l| {
                let mut f = l.splitn(4, '\x1f');
                Some(Stash { name: f.next()?.into(), at: f.next()?.parse().ok()?, hash: f.next()?.into(), subject: f.next()?.into() })
            })
            .collect();
    }
    if let Ok(dir) = run(root, &extra, ["rev-parse", "--absolute-git-dir", "--git-common-dir"]) {
        let dirs = text(dir);
        let mut dirs = dirs.lines();
        let own = PathBuf::from(dirs.next().unwrap_or_default());
        let common = root.join(dirs.next().unwrap_or_default());
        let marks = [
            ("rebase-merge", Doing::Rebase),
            ("rebase-apply/applying", Doing::Mail),
            ("rebase-apply", Doing::Rebase),
            ("MERGE_HEAD", Doing::Merge),
            ("CHERRY_PICK_HEAD", Doing::CherryPick),
            ("REVERT_HEAD", Doing::Revert),
            ("BISECT_LOG", Doing::Bisect),
        ];
        s.doing = marks.iter().find(|(file, _)| own.join(file).exists()).map(|m| m.1);
        let changed = |p: PathBuf| fs::metadata(p).ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs() as i64);
        s.dir.clone_from(&own);
        s.fetched = changed(own.join("FETCH_HEAD")).max(changed(common.join("FETCH_HEAD")));
    }
    if let Ok(all) = run(root, &extra, ["worktree", "list", "--porcelain", "-z"]) {
        s.worktrees = parse_worktrees(&text(all), root);
    }
    let remotes = run(root, &extra, ["remote"]).map(text).unwrap_or_default();
    s.has_remote = !remotes.trim().is_empty();
    let followed = s.upstream.as_deref().and_then(|u| u.split('/').next()).filter(|r| remotes.lines().any(|l| l == *r));
    if let Some(remote) = followed.or(remotes.lines().find(|r| *r == "origin")).or(remotes.lines().next()) {
        s.page = run(root, &extra, ["remote", "get-url", remote]).ok().and_then(|u| page(&text(u)));
    }
    Ok(s)
}

/// The last commits here and on the other side, or with `all` those of every branch, newest first.
pub fn commits(root: &Path, s: &Status, all: bool, most: usize) -> Result<Vec<Commit>, String> {
    let Some(head) = &s.head else { return Ok(Vec::new()) };
    let mut args = vec![
        "log".to_owned(),
        format!("--max-count={most}"),
        "--topo-order".into(),
        "--decorate=full".into(),
        "--no-show-signature".into(),
        "--format=%H%x1f%P%x1f%an%x1f%at%x1f%D%x1f%s".into(),
        head.clone(),
    ];
    let upstream = s.upstream.as_deref().filter(|_| s.behind > 0 || s.ahead > 0);
    args.extend(upstream.map(|_| "@{upstream}".into()));
    if all {
        args.extend(["--branches", "--remotes", "--tags"].map(String::from));
    }
    args.push("--".into());
    let out = text(run(root, &[], args)?);
    let only = |range: &str| -> Vec<String> {
        let args = ["rev-list".to_owned(), format!("--max-count={MOST_COMMITS}"), range.to_owned(), "--".into()];
        run(root, &[], args).map(|o| text(o).lines().map(str::to_owned).collect()).unwrap_or_default()
    };
    let (ours, theirs) = if upstream.is_some() { (only("@{upstream}..HEAD"), only("HEAD..@{upstream}")) } else { Default::default() };
    Ok(parse_commits(&out, &ours, &theirs))
}

fn parse_commits(out: &str, ours: &[String], theirs: &[String]) -> Vec<Commit> {
    out.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.splitn(6, '\x1f').collect();
            let &[hash, parents, author, at, refs, subject] = &f[..] else { return None };
            let short = |r: &str| {
                let r = r.trim().trim_start_matches("HEAD -> ");
                let r = r.strip_prefix("tag: ").unwrap_or(r);
                let r = r.strip_prefix("refs/heads/").or(r.strip_prefix("refs/remotes/")).or(r.strip_prefix("refs/tags/")).unwrap_or(r);
                (!r.is_empty() && r != "HEAD" && !r.ends_with("/HEAD")).then(|| r.to_owned())
            };
            let has = |list: &[String]| list.iter().any(|h| h == hash);
            Some(Commit {
                parents: parents.split_whitespace().map(str::to_owned).collect(),
                author: author.into(),
                at: at.parse().unwrap_or(0),
                refs: refs.split(", ").filter_map(short).collect(),
                subject: subject.into(),
                ours: has(ours),
                theirs: has(theirs),
                hash: hash.into(),
            })
        })
        .collect()
}

/// What a patch is of.
#[derive(Clone, PartialEq, Debug)]
pub enum What {
    File {
        path: String,
        from: Option<String>,
        staged: bool,
        new: bool,
    },
    Commit(String),
    /// The last commit of a branch.
    Branch {
        name: String,
        hash: String,
    },
    Stash(String),
    /// A folder, which has no patch.
    Worktree(PathBuf),
}

/// What changed, and what was said about it.
#[derive(Default, Debug)]
pub struct Patch {
    pub text: String,
    pub message: String,
    /// Who made a commit, and when.
    pub by: String,
}

pub fn patch(root: &Path, what: &What) -> Result<Patch, String> {
    let extra = harmless(&own_settings(root));
    const PLAIN: [&str; 4] = ["--no-ext-diff", "--no-textconv", "-M", "--ignore-submodules=dirty"];
    let (mut message, mut by) = (String::new(), String::new());
    let only = |message: String| Ok(Patch { message, ..Patch::default() });
    let bytes = match what {
        What::File { path, new: true, .. } => {
            // A new file has nothing to compare with, and Git then says so with its exit code.
            let whole = root.join(path);
            if whole.is_dir() {
                return only("This folder is not tracked by Git, so there are no changes to show.".into());
            }
            if fs::metadata(&whole).is_ok_and(|m| m.len() > MOST_PATCH as u64) {
                return only("This new file is too large to show here.".into());
            }
            let out = command(root, &extra)?
                .args(["diff", "--no-index"])
                .args(PLAIN)
                .args(["--", "/dev/null", path])
                .output()
                .map_err(|e| e.to_string())?;
            out.stdout
        }
        What::File { path, from, staged, .. } => {
            let mut args = vec!["diff"];
            args.extend(PLAIN);
            args.extend(staged.then_some("--cached"));
            args.push("--");
            args.extend(from.as_deref());
            args.push(path);
            let out = run(root, &extra, args.clone())?;
            if out.starts_with(b"diff --cc ") || out.starts_with(b"* Unmerged path ") {
                // Git compares a conflict with both sides at once. The change to one side is easier to read.
                args.insert(1, "--ours");
                let out = run(root, &extra, args)?;
                let from = text(out.clone()).find("diff --git ").unwrap_or(out.len());
                out[from..].to_vec()
            } else {
                out
            }
        }
        What::Commit(hash) | What::Branch { hash, .. } => {
            let args = ["show", "--no-patch", "--no-show-signature", "--date=format:%b %e, %Y at %H:%M", "--format=%an%x1f%ad%x1f%B", hash, "--"];
            let said = text(run(root, &extra, args)?);
            let mut parts = said.splitn(3, '\x1f');
            by = format!("{}  ·  {}", parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
            message = parts.next().unwrap_or_default().trim().to_owned();
            let mut args = vec!["show", "--format=", "--first-parent", "--diff-merges=first-parent", "--no-show-signature"];
            args.extend(PLAIN);
            args.extend([hash.as_str(), "--"]);
            run(root, &extra, args)?
        }
        What::Worktree(_) => return Ok(Patch::default()),
        What::Stash(name) => {
            let mut args = vec!["stash", "show", "-p", "--include-untracked"];
            args.extend(PLAIN);
            args.push(name);
            run(root, &extra, args)?
        }
    };
    let mut patch = text(bytes);
    if patch.len() > MOST_PATCH {
        let mut end = MOST_PATCH;
        while !patch.is_char_boundary(end) {
            end -= 1;
        }
        // The last file is cut, so it goes.
        let end = patch[..end].rfind("\ndiff --git ").map_or(0, |i| i + 1);
        patch.truncate(end);
        message = format!("{message}\n\nThis change is too large, so only its first files are shown.").trim().to_owned();
    }
    Ok(Patch { text: patch, message, by })
}

struct Watched {
    /// When to look again even if nothing hints at a change.
    next: Instant,
    hints: Vec<Stamp>,
    last: Option<Arc<Status>>,
}

/// The folders whose repositories are on screen.
static WATCHED: Mutex<Option<HashMap<PathBuf, Watched>>> = Mutex::new(None);
const EVERY: Duration = Duration::from_secs(2);
/// Another app is in front.
static AWAY: AtomicBool = AtomicBool::new(false);

/// The app came to the front, or left it. What changed meanwhile shows at once.
pub fn in_front(on: bool) {
    let was_away = AWAY.swap(!on, Ordering::Relaxed);
    if on && was_away {
        WATCHED.lock().unwrap().iter_mut().flat_map(HashMap::values_mut).for_each(|w| w.next = Instant::now());
    }
}

/// Looks at these repositories again and again, and no longer at others.
pub fn watch(roots: &[PathBuf]) {
    static THREAD: Once = Once::new();
    // Headless runs have no app to tell.
    if APP.get().is_none() || cfg!(feature = "tooling") {
        return;
    }
    let mut all = WATCHED.lock().unwrap();
    let all = all.get_or_insert_default();
    all.retain(|r, _| roots.contains(r));
    for r in roots {
        all.entry(r.clone()).or_insert(Watched { next: Instant::now(), hints: Vec::new(), last: None });
    }
    THREAD.call_once(|| {
        thread::spawn(look);
    });
}

/// Something in a repository has changed on disk.
pub fn look_soon(path: &Path) {
    WATCHED.lock().unwrap().iter_mut().flatten().filter(|(r, _)| path.starts_with(r)).for_each(|(_, w)| w.next = Instant::now());
}

/// Files that change when Git does something, and those that are listed as changed. Looking at them is quick.
fn hints(s: &Status) -> Vec<Stamp> {
    let own = ["index", "HEAD", "logs/HEAD", "FETCH_HEAD"].map(|f| s.dir.join(f));
    own.into_iter().chain(s.changes.iter().take(200).map(|c| s.root.join(&c.path))).map(|p| stamp(&p)).collect()
}

fn look() {
    loop {
        thread::sleep(Duration::from_millis(500));
        let all: Vec<_> = {
            let all = WATCHED.lock().unwrap();
            all.iter().flatten().map(|(r, w)| (r.clone(), w.next, w.last.clone(), w.hints.clone())).collect()
        };
        for (root, next, last, before) in all {
            if Instant::now() < next && last.is_none_or(|l| hints(&l) == before) {
                continue;
            }
            let start = Instant::now();
            let found = status(&root).ok().map(Arc::new);
            let hints = found.as_deref().map(hints).unwrap_or_default();
            let mut all = WATCHED.lock().unwrap();
            let Some(w) = all.as_mut().and_then(|a| a.get_mut(&root)) else { continue };
            // A large repository takes long and keeps several cores busy, so it is looked at less often.
            let pause = if AWAY.load(Ordering::Relaxed) { (EVERY * 2).max(start.elapsed() * 200) } else { EVERY.max(start.elapsed() * 50) };
            w.next = Instant::now() + pause;
            w.hints = hints;
            let Some(found) = found.filter(|f| w.last.as_ref() != Some(f)) else { continue };
            w.last = Some(found.clone());
            drop(all);
            if let Some(app) = APP.get() {
                app.update(move |s, _| s.repo_read(root, Ok(found)));
            }
        }
    }
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// How long ago a moment was, such as `3 h ago`.
pub fn ago(at: i64) -> String {
    match now() - at {
        i64::MIN..60 => "just now".into(),
        s @ 60..3_600 => format!("{} min ago", s / 60),
        s @ 3_600..86_400 => format!("{} h ago", s / 3_600),
        86_400..172_800 => "yesterday".into(),
        s @ 172_800..2_592_000 => format!("{} days ago", s / 86_400),
        s @ 2_592_000..31_536_000 => {
            let n = s / 2_592_000;
            format!("{n} month{} ago", if n == 1 { "" } else { "s" })
        }
        s => {
            let n = s / 31_536_000;
            format!("{n} year{} ago", if n == 1 { "" } else { "s" })
        }
    }
}

/// What the side panel knows of a repository.
pub struct Known {
    pub status: Result<Arc<Status>, String>,
    /// What is different, by whole path. Folders have a dot when something in them is.
    marks: HashMap<PathBuf, char>,
    /// New folders, whose files Git doesn't name.
    fresh: Vec<PathBuf>,
}

impl Known {
    fn new(root: &Path, status: Result<Arc<Status>, String>) -> Known {
        let mut out = Known { marks: HashMap::new(), fresh: Vec::new(), status };
        for c in out.status.iter().flat_map(|s| &s.changes) {
            let path = root.join(&c.path);
            let mark = if c.conflict { '!' } else { c.open.or(c.staged).unwrap_or('M') };
            for dir in path.ancestors().skip(1).take_while(|d| *d != root) {
                if out.marks.insert(dir.to_owned(), '•').is_some() {
                    break;
                }
            }
            if c.path.ends_with('/') {
                out.fresh.push(path.clone());
            }
            out.marks.insert(path, mark);
        }
        out
    }

    fn mark(&self, path: &Path) -> Option<char> {
        self.marks.get(path).copied().or_else(|| self.fresh.iter().any(|f| path.starts_with(f)).then_some('?'))
    }
}

/// The repositories on screen.
#[derive(Default)]
pub struct Repos {
    known: HashMap<PathBuf, Known>,
    watched: Vec<PathBuf>,
    /// Workers under way.
    pub reading: usize,
    /// Which repository a folder is in, as far as anyone has looked.
    places: RefCell<HashMap<PathBuf, Option<PathBuf>>>,
    /// The website of each repository, by name.
    hosts: RefCell<HashMap<PathBuf, Option<&'static str>>>,
    /// Differs whenever a mark can have changed.
    pub version: u64,
}

impl State {
    /// The repository that a folder is in.
    pub fn repo_at(&self, dir: &Path) -> Option<PathBuf> {
        let mut places = self.repos.places.borrow_mut();
        if let Some(is) = places.get(dir) {
            return is.clone();
        }
        let is = root(dir);
        places.insert(dir.to_owned(), is.clone());
        is
    }

    /// The repository of the side panel's folder, or else of the file in use.
    pub fn repo_of(&self, w: WinId) -> Option<PathBuf> {
        self.repo_at(&self.win(w).files.root).or_else(|| {
            let file = self.pane(self.focused(w))?.path()?;
            self.repo_at(file.parent()?)
        })
    }

    pub fn repo(&self, root: &Path) -> Option<&Known> {
        self.repos.known.get(root)
    }

    /// What Git says about a file or folder in the side panel.
    pub fn mark(&self, path: &Path) -> Option<char> {
        self.repos.known.iter().filter(|(root, _)| path.starts_with(root)).max_by_key(|(root, _)| root.as_os_str().len())?.1.mark(path)
    }

    /// The name of the website that has a file or folder of a repository, such as GitHub.
    pub fn web_host(&self, path: &Path) -> Option<&'static str> {
        let root = self.repo_at(path)?;
        let mut hosts = self.repos.hosts.borrow_mut();
        *hosts.entry(root).or_insert_with_key(|root| website(&origin(root)?).map(|w| w.0))
    }

    /// Opens the page of a file or folder on that website.
    pub fn open_on_web(&mut self, w: WinId, path: &Path) {
        let Some(root) = self.repo_at(path) else { return };
        let path = path.to_owned();
        self.work(move || Done::Told { win: w, result: web_address(&root, &path).and_then(open_url).map_err(|e| format!("{e}.")) });
    }

    /// Opens a page of the web in the browser.
    pub fn open_page(&mut self, w: WinId, url: String) {
        self.work(move || Done::Told { win: w, result: open_url(url).map_err(|e| format!("{e}.")) });
    }

    /// Repositories can have been made or deleted.
    pub fn forget_places(&mut self) {
        self.repos.places.get_mut().clear();
        self.repos.hosts.get_mut().clear();
    }

    fn read_repo(&mut self, root: PathBuf) {
        self.repos.reading += 1;
        self.work(move || {
            let result = status(&root).map(Arc::new);
            Done::Repo { root, result }
        });
    }

    /// Keeps an eye on the repositories that are on screen. Runs before each frame.
    pub fn keep_repos(&mut self) {
        let mut roots: Vec<PathBuf> = if self.settings.panel { self.windows.iter().filter_map(|w| self.repo_of(w.id)).collect() } else { Vec::new() };
        roots.extend(self.panes.iter().filter_map(|p| p.open.as_ref()).filter(|o| o.viewer == Viewer::Repo).map(|o| o.path.clone()));
        roots.sort();
        roots.dedup();
        if roots == self.repos.watched {
            return;
        }
        watch(&roots);
        self.repos.known.retain(|r, _| roots.contains(r));
        for r in roots.iter().filter(|r| !self.repos.watched.contains(r)).cloned().collect::<Vec<_>>() {
            self.read_repo(r);
        }
        self.repos.watched = roots;
        self.repos.version = next_version();
    }

    pub fn repo_read(&mut self, root: PathBuf, status: Result<Arc<Status>, String>) {
        if !self.repos.watched.contains(&root) {
            return;
        }
        if let Ok(new) = &status {
            let ids: Vec<PaneId> = self.panes.iter().filter(|p| p.path() == Some(&root)).map(|p| p.id).collect();
            for id in ids {
                if let Some(r) = self.body_mut::<Repo>(id) {
                    r.take(new.clone());
                }
            }
        }
        self.repos.known.insert(root.clone(), Known::new(&root, status));
        self.repos.version = next_version();
    }

    /// Goes to the tab that has a repository. Returns whether there is one.
    pub fn show_repo(&mut self, w: WinId, root: &Path) -> bool {
        self.show_pane_with(w, |p| p.path().is_some_and(|x| x == root) && p.viewer() == Some(Viewer::Repo))
    }

    /// Shows a repository in a tab, or goes to the tab that has it.
    pub fn open_repo(&mut self, w: WinId, root: &Path) {
        if !self.show_repo(w, root) {
            self.show_in(w, root, Some(Viewer::Repo), None, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_status_is_read() {
        let mut s = Status::default();
        let out = "# branch.oid abc\0# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -1\0\
                   1 M. N... 100644 100644 100644 a b src/a b.rs\0\
                   2 R. N... 100644 100644 100644 a b R100 new.rs\0old.rs\0\
                   1 .D N... 100644 100644 000000 a b gone\0\
                   u UU N... 100644 100644 100644 100644 a b c both.rs\0? new dir/\0";
        parse_status(out, &mut s);
        assert_eq!((s.branch.as_deref(), s.upstream.as_deref(), s.ahead, s.behind), (Some("main"), Some("origin/main"), 2, 1));
        let all: Vec<_> = s.changes.iter().map(|c| (&*c.path, c.from.as_deref(), c.staged, c.open, c.conflict)).collect();
        assert_eq!(
            all,
            [
                ("src/a b.rs", None, Some('M'), None, false),
                ("new.rs", Some("old.rs"), Some('R'), None, false),
                ("gone", None, None, Some('D'), false),
                ("both.rs", None, None, Some('!'), true),
                ("new dir/", None, None, Some('?'), false),
            ]
        );
        let mut s = Status::default();
        parse_status("# branch.oid (initial)\0# branch.head (detached)\0", &mut s);
        assert_eq!((s.head, s.branch), (None, None));
    }

    #[test]
    fn lines_and_tracks_are_read() {
        let l = parse_lines("3\t1\ta.rs\0-\t-\tb.png\x002\t0\t\0old\0new\0");
        assert_eq!((l.len(), l["a.rs"], l["new"]), (2, Lines { added: 3, removed: 1 }, Lines { added: 2, removed: 0 }));
        let mut b = Branch::default();
        parse_track("[ahead 3, behind 12]", &mut b);
        assert_eq!((b.ahead, b.behind, b.gone), (3, 12, false));
        parse_track("[gone]", &mut b);
        assert!(b.gone);
    }

    #[test]
    fn addresses_become_pages_without_secrets() {
        for (url, is) in [
            ("git@github.com:a/b.git", Some("https://github.com/a/b")),
            ("https://me:token@gitlab.com/a/b/c.git\n", Some("https://gitlab.com/a/b/c")),
            ("ssh://git@host.org:2222/a/b", Some("https://host.org/a/b")),
            ("/srv/git/a.git", None),
            ("../a", None),
            ("file:///a/b", None),
            ("ext::sh -c x", None),
        ] {
            assert_eq!(page(url).as_deref(), is, "{url}");
        }
    }

    pub fn git(dir: &Path, args: &[&str]) {
        let who = ["-c", "user.name=T", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"];
        let out = Command::new(program().unwrap()).current_dir(dir).args(who).args(args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    /// A repository with a commit, and another one that it follows.
    pub fn example(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("abplus-git-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (here, there) = (dir.join("here"), dir.join("there.git"));
        fs::create_dir_all(&here).unwrap();
        let git = |args: &[&str]| git(&here, args);
        git(&["init", "-q", "-b", "main"]);
        git(&["init", "-q", "--bare", there.to_str().unwrap()]);
        fs::write(here.join("a.txt"), "one\ntwo\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "First\n\nWith more."]);
        git(&["remote", "add", "origin", there.to_str().unwrap()]);
        git(&["push", "-qu", "origin", "main"]);
        fs::write(here.join("a.txt"), "one\n2\n").unwrap();
        git(&["commit", "-qam", "Second"]);
        fs::write(here.join("a.txt"), "one\n3\nfour\n").unwrap();
        fs::write(here.join("b.txt"), "new\n").unwrap();
        fs::write(here.join("c.txt"), "staged\n").unwrap();
        git(&["add", "c.txt"]);
        here
    }

    #[test]
    fn a_real_repository_is_read() {
        let here = example("read");
        fs::create_dir_all(here.join("x/y")).unwrap();
        fs::create_dir_all(here.join("x/.git")).unwrap();
        assert_eq!(root(&here.join("x/y")), Some(here.clone()));
        let s = status(&here).unwrap();
        assert_eq!((s.branch.as_deref(), s.ahead, s.behind, s.has_remote, s.page.is_none()), (Some("main"), 1, 0, true, true));
        let c: Vec<_> = s.changes.iter().map(|c| (&*c.path, c.staged, c.open, c.open_lines, c.staged_lines)).collect();
        let lines = |added, removed| Some(Lines { added, removed });
        assert_eq!(
            c,
            [("a.txt", None, Some('M'), lines(2, 1), None), ("c.txt", Some('A'), None, None, lines(1, 0)), ("b.txt", None, Some('?'), None, None)]
        );
        let log = commits(&here, &s, false, 100).unwrap();
        assert_eq!(log.iter().map(|c| (&*c.subject, c.ours)).collect::<Vec<_>>(), [("Second", true), ("First", false)]);
        assert_eq!(log[1].refs, ["origin/main"]);
        let before = hints(&s);
        assert_eq!(before, hints(&s));
        fs::write(here.join("a.txt"), "again\n").unwrap();
        assert_ne!(before, hints(&s), "an edit of a listed file");
        let before = hints(&s);
        done(command(&here, &[]).unwrap().args(["add", "b.txt"])).unwrap();
        assert_ne!(before, hints(&s), "something was staged");
        done(command(&here, &[]).unwrap().args(["rm", "-q", "--cached", "b.txt"])).unwrap();
        fs::write(here.join("a.txt"), "one\n3\nfour\n").unwrap();
        let file = |path: &str, staged, new| patch(&here, &What::File { path: path.into(), from: None, staged, new }).unwrap().text;
        assert!(file("a.txt", false, false).contains("+four"));
        assert!(file("b.txt", false, true).contains("+new"));
        assert!(file("c.txt", true, false).contains("+staged"));
        let p = patch(&here, &What::Commit(log[1].hash.clone())).unwrap();
        assert!(p.text.contains("+two") && p.message == "First\n\nWith more." && p.by.starts_with("T  ·  "));
        act(&here, &Op::Fetch, Programs::Ask).unwrap();
        assert!(status(&here).unwrap().fetched.is_some());
        fs::remove_dir_all(here.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_repository_cannot_run_its_own_programs() {
        let here = example("safe");
        let proof = here.join("ran");
        let config = fs::read_to_string(here.join(".git/config")).unwrap();
        let run = format!("touch {}", proof.display());
        let bad = format!(
            "{config}\n[core]\n\tfsmonitor = {run}\n\tsshCommand = {run}\n[filter \"a=b\"]\n\tclean = {run}\n[filter \"x\"]\n\tclean = {run}\n\tprocess = {run}\n\trequired = true\n[diff \"x\"]\n\ttextconv = {run}\n\tcommand = {run}\n[diff]\n\texternal = {run}\n"
        );
        fs::write(here.join(".git/config"), bad).unwrap();
        fs::write(here.join(".gitattributes"), "* filter=x diff=x\na.txt filter=a=b\n").unwrap();
        fs::write(here.join("a.txt"), "changed\n").unwrap();
        let s = status(&here).unwrap();
        commits(&here, &s, false, 100).unwrap();
        for (path, staged, new) in [("a.txt", false, false), ("b.txt", false, true), ("c.txt", true, false)] {
            patch(&here, &What::File { path: path.into(), from: None, staged, new }).unwrap();
        }
        patch(&here, &What::Commit("HEAD".into())).unwrap();
        let _ = web_address(&here, &here.join("a.txt"));
        assert!(matches!(act(&here, &Op::Fetch, Programs::Skip), Err(Trouble::Programs { .. })));
        assert!(!proof.exists());
        fs::remove_dir_all(here.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_file_has_an_address_on_the_website() {
        let here = example("web");
        assert_eq!(origin(&here), None, "a folder on this Mac");
        git(&here, &["remote", "add", "other", "https://gitlab.com/x/y.git"]);
        git(&here, &["remote", "set-url", "origin", "git@github.com:me/it.git"]);
        assert_eq!(origin(&here).as_deref(), Some("https://github.com/me/it"));
        assert_eq!(web_address(&here, &here).unwrap(), "https://github.com/me/it");
        assert_eq!(web_address(&here, &here.join("a.txt")).unwrap(), "https://github.com/me/it/blob/main/a.txt");
        assert!(web_address(&here, &here.join("new.txt")).unwrap_err().contains("is not on GitHub"));
        git(&here, &["switch", "-qc", "mine"]);
        assert_eq!(web_address(&here, &here.join("a b#.txt")).unwrap(), "https://github.com/me/it/blob/HEAD/a%20b%23.txt");
        fs::remove_dir_all(here.parent().unwrap()).unwrap();
    }

    #[test]
    fn changed_files_mark_their_folders() {
        let change = |path: &str, open| Change { path: path.into(), open: Some(open), ..Change::default() };
        let s = Status { changes: vec![change("a/b/c.rs", 'M'), change("new/", '?')], ..Status::default() };
        let k = Known::new(Path::new("/r"), Ok(Arc::new(s)));
        let mark = |p: &str| k.mark(Path::new(p));
        assert_eq!((mark("/r/a/b/c.rs"), mark("/r/a"), mark("/r/a/b"), mark("/r"), mark("/r/x")), (Some('M'), Some('•'), Some('•'), None, None));
        assert_eq!((mark("/r/new"), mark("/r/new/in/it.rs"), mark("/r/newer")), (Some('?'), Some('?'), None));
    }
}
