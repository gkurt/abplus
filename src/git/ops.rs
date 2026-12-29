//! What changes a repository. Every function here runs because the person asked for that very thing.
//!
//! Reading a repository never runs programs that it names. Changing one can need them: hooks that check a commit, or
//! filters without which a file would be stored wrong. So those run only in repositories that the person has allowed.

use std::ffi::{CStr, CString, OsStr, c_char};
use std::fs;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use super::{Status, command_with, harmless, own_settings, run, runs_on_fetch, status, text};
use crate::settings::side_file;

/// How to join two sides that both have commits of their own.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Join {
    Merge,
    Rebase,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Op {
    Stage(Vec<String>),
    Unstage(Vec<String>),
    /// Some lines of a file, as a patch.
    Lines {
        patch: String,
        stage: bool,
    },
    /// Puts files back as Git has them. What was on disk goes to the Trash.
    Discard {
        known: Vec<String>,
        new: Vec<String>,
    },
    Commit {
        message: String,
        amend: bool,
        all: bool,
        push: bool,
    },
    /// Takes the last commit back and keeps its changes staged.
    Undo(String),
    Fetch,
    Pull(Option<Join>),
    Push,
    Switch(String),
    /// A branch of the other side, with a branch here that follows it.
    Track(String),
    CheckOut(String),
    NewBranch {
        name: String,
        from: String,
    },
    Rename {
        from: String,
        to: String,
    },
    DeleteBranch {
        name: String,
        force: bool,
    },
    Merge(String),
    CherryPick(String),
    Revert(String),
    Tag {
        name: String,
        at: String,
    },
    Stash(String),
    /// A stash by its name, and its commit to be sure that it is still the same one.
    Apply {
        name: String,
        hash: String,
        drop: bool,
    },
    DropStash {
        name: String,
        hash: String,
    },
    Continue,
    Skip,
    Abort,
    /// Settles a conflict with one side's file.
    Take {
        path: String,
        ours: bool,
    },
    AddWorktree {
        path: PathBuf,
        branch: String,
    },
    RemoveWorktree {
        path: PathBuf,
        force: bool,
    },
    Prune,
}

/// Why something was not done.
#[derive(Clone, PartialEq, Debug)]
pub enum Trouble {
    /// The repository names programs that this would run. With `skippable` it also works without them.
    Programs {
        names: Vec<String>,
        skippable: bool,
    },
    /// Both sides have commits of their own, so someone has to say how to join them.
    Diverged,
    /// Commits of the branch are nowhere else.
    NotMerged(String),
    /// The worktree has changes that would be lost.
    Changed(PathBuf),
    Said(String),
}

impl From<String> for Trouble {
    fn from(why: String) -> Trouble {
        Trouble::Said(why)
    }
}

impl From<&str> for Trouble {
    fn from(why: &str) -> Trouble {
        Trouble::Said(why.into())
    }
}

/// What to do about the programs that a repository names.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Programs {
    /// Run them where the person has allowed it, and else ask.
    Ask,
    /// Leave its hooks out, this once.
    Skip,
}

type Settings = Vec<(String, String)>;

const COMMITTING: [&str; 4] = ["pre-commit", "prepare-commit-msg", "commit-msg", "post-commit"];
const JOINING: [&str; 5] = ["pre-merge-commit", "post-merge", "pre-rebase", "post-rewrite", "post-checkout"];

impl Op {
    fn talks(&self) -> bool {
        matches!(self, Op::Fetch | Op::Pull(_) | Op::Push | Op::Commit { push: true, .. })
    }

    fn hooks(&self) -> Vec<&'static str> {
        let mut out = vec!["reference-transaction", "post-index-change"];
        match self {
            Op::Commit { push, .. } => {
                out.extend(COMMITTING);
                out.push("post-rewrite");
                out.extend(push.then_some("pre-push"));
            }
            Op::Push => out.push("pre-push"),
            Op::Pull(_) | Op::Merge(_) | Op::CherryPick(_) | Op::Revert(_) | Op::Continue | Op::Skip => {
                out.extend(COMMITTING);
                out.extend(JOINING);
            }
            Op::Switch(_) | Op::Track(_) | Op::CheckOut(_) | Op::NewBranch { .. } | Op::AddWorktree { .. } => out.push("post-checkout"),
            _ => {}
        }
        out
    }
}

/// Whether macOS moved a file to the Trash, or why not.
fn trash(path: &Path) -> Result<(), String> {
    unsafe extern "C" {
        fn ab_trash(path: *const c_char) -> *mut c_char;
        fn free(what: *mut std::ffi::c_void);
    }
    let path = CString::new(path.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
    // SAFETY: the path outlives the call, and the answer is null or a text that is ours to free.
    unsafe {
        let why = ab_trash(path.as_ptr());
        if why.is_null() {
            return Ok(());
        }
        let said = CStr::from_ptr(why).to_string_lossy().into_owned();
        free(why.cast());
        Err(said)
    }
}

/// The folders that programs are in, as the person's shell has them. An app from Finder knows only macOS's own.
fn search_path() -> &'static OsStr {
    static FOUND: OnceLock<std::ffi::OsString> = OnceLock::new();
    FOUND.get_or_init(|| {
        let now = std::env::var_os("PATH").unwrap_or_default();
        let usual = |all: &OsStr| {
            let mut out = all.to_owned();
            for more in ["/opt/homebrew/bin", "/usr/local/bin"] {
                if !std::env::split_paths(all).any(|p| p == Path::new(more)) {
                    out.push(":");
                    out.push(more);
                }
            }
            out
        };
        // Tests have the path of a terminal already.
        if cfg!(test) {
            return usual(&now);
        }
        let shell = std::env::var("SHELL").unwrap_or("/bin/zsh".into());
        let asked = Command::new(shell)
            .args(["-lic", "printf '\\037%s\\037' \"$PATH\""])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let Ok(mut child) = asked else { return usual(&now) };
        let start = Instant::now();
        while child.try_wait().is_ok_and(|s| s.is_none()) {
            if start.elapsed() > Duration::from_secs(5) {
                let _ = child.kill();
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let said = child.wait_with_output().map(|o| text(o.stdout)).unwrap_or_default();
        said.split('\x1f').nth(1).filter(|p| p.contains('/')).map_or_else(|| usual(&now), |p| usual(OsStr::new(p)))
    })
}

/// What all worktrees of a repository share. It stands for the repository in the list of allowed ones.
fn common_dir(root: &Path) -> Result<PathBuf, String> {
    let said = text(run(root, &[], ["rev-parse", "--git-common-dir"])?);
    root.join(said.trim_end_matches('\n')).canonicalize().map_err(|e| e.to_string())
}

fn is_allowed(common: &Path) -> bool {
    let all = side_file("trusted.txt").and_then(|f| fs::read_to_string(f).ok()).unwrap_or_default();
    all.lines().any(|l| Path::new(l) == common)
}

/// Lets a repository run the programs it names, from now on.
pub fn allow(root: &Path) -> Result<(), String> {
    let (common, file) = (common_dir(root)?, side_file("trusted.txt").ok_or("There is nowhere to remember this")?);
    if is_allowed(&common) {
        return Ok(());
    }
    let mut all = fs::read_to_string(&file).unwrap_or_default();
    all += &format!("{}\n", common.display());
    file.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| fs::write(file, all)).map_err(|e| e.to_string())
}

/// The hooks that a repository has for `wanted`. Those that the person has set up for all repositories are not its own.
fn hooks(root: &Path, own: &Settings, wanted: &[&str]) -> Vec<String> {
    let ours = own.iter().any(|(k, _)| k.eq_ignore_ascii_case("core.hookspath"));
    let mut ask = match command_with(root, &["core.fsmonitor=false"], &[]) {
        Ok(c) => c,
        Err(_) => return Vec::new(),
    };
    if !ours && ask.args(["config", "--get", "core.hooksPath"]).output().is_ok_and(|o| !o.stdout.trim_ascii().is_empty()) {
        return Vec::new();
    }
    let Ok(mut ask) = command_with(root, &["core.fsmonitor=false"], &[]) else { return Vec::new() };
    let Ok(said) = ask.args(["rev-parse", "--git-path", "hooks"]).output() else { return Vec::new() };
    let dir = root.join(text(said.stdout).trim_end_matches('\n'));
    let runs = |name: &&&str| fs::metadata(dir.join(name)).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    wanted.iter().filter(runs).map(|n| format!("{n} hook")).collect()
}

/// Programs in a repository's settings that changing it could run, apart from hooks.
fn programs(own: &Settings, talks: bool) -> Vec<String> {
    let mut out: Vec<String> = harmless(own).into_iter().map(|(k, _)| k).filter(|k| k.starts_with("filter.") && !k.ends_with("required")).collect();
    for (key, _) in own {
        let low = key.to_ascii_lowercase();
        let runs = (low.starts_with("merge.") && low.ends_with(".driver"))
            || (low.starts_with("gpg.") && (low.ends_with("program") || low.ends_with("command")))
            || (low.starts_with("hook.") && low.ends_with(".command"))
            || (talks && low.ends_with(".receivepack"));
        if runs {
            out.push(key.clone());
        }
    }
    if talks && runs_on_fetch(own) {
        out.push("settings for how to reach the other side".into());
    }
    out
}

/// The part of what Git said that helps, without its advice for the command line.
fn said(out: &std::process::Output) -> String {
    let both = [&out.stderr[..], &out.stdout[..]].map(String::from_utf8_lossy);
    let mut lines: Vec<&str> = Vec::new();
    for l in both.iter().flat_map(|t| t.lines()) {
        let l = l.trim_end();
        if l.is_empty() || l.starts_with("hint:") || l.starts_with("remote: ") && l.len() < 9 {
            continue;
        }
        lines.push(l.trim_start_matches("fatal: ").trim_start_matches("error: "));
    }
    // A hook can write pages, and why it said no comes last.
    let from = lines.len().saturating_sub(30);
    if lines.is_empty() { "Git failed without saying why".into() } else { lines[from..].join("\n") }
}

struct Runner<'a> {
    root: &'a Path,
    sets: Vec<&'static str>,
    extra: Settings,
    /// Git may ask the other side.
    network: bool,
}

impl Runner<'_> {
    fn output(&self, args: &[&str], input: Option<&[u8]>) -> Result<std::process::Output, String> {
        let mut c = command_with(self.root, &self.sets, &self.extra)?;
        c.env_remove("GIT_OPTIONAL_LOCKS").env("PATH", search_path());
        // Nobody can type in an editor here. The message that Git suggests stays.
        c.env("GIT_EDITOR", ":").env("GIT_SEQUENCE_EDITOR", ":").env("GIT_MERGE_AUTOEDIT", "no");
        if self.network {
            c.env_remove("GIT_NO_LAZY_FETCH").env("GIT_ALLOW_PROTOCOL", "https:http:ssh:git:file");
        }
        c.args(args).stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = c.spawn().map_err(|e| format!("git: {e}"))?;
        let mut stdin = child.stdin.take();
        std::thread::scope(|s| {
            // Git may write before it has read everything.
            s.spawn(move || stdin.as_mut().zip(input).map(|(to, i)| to.write_all(i)));
            child.wait_with_output().map_err(|e| e.to_string())
        })
    }

    fn go(&self, args: &[&str]) -> Result<String, Trouble> {
        self.with(args, None)
    }

    fn with(&self, args: &[&str], input: Option<&[u8]>) -> Result<String, Trouble> {
        let out = self.output(args, input)?;
        if out.status.success() { Ok(text(out.stdout)) } else { Err(Trouble::Said(said(&out))) }
    }

    /// Runs a command on files, however many there are.
    fn on(&self, args: &[&str], paths: &[String]) -> Result<String, Trouble> {
        let mut all = vec!["--literal-pathspecs"];
        all.extend(args);
        all.extend(["--pathspec-from-file=-", "--pathspec-file-nul"]);
        self.with(&all, Some(paths.join("\0").as_bytes()))
    }

    fn try_line(&self, args: &[&str]) -> Option<String> {
        self.go(args).ok().map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
    }
}

/// The remote and the branch there that `branch` follows.
fn follows(r: &Runner, branch: &str) -> Option<(String, String)> {
    let get = |key: &str| r.try_line(&["config", "--get", &format!("branch.{branch}.{key}")]);
    Some((get("remote").filter(|r| r != ".")?, get("merge")?))
}

fn push(r: &Runner, s: &Status) -> Result<(), Trouble> {
    let branch = s.branch.as_deref().ok_or("This is not on a branch, so there is nothing to push. Make a branch first")?;
    let gone = s.branches.iter().any(|b| b.here && b.gone);
    let followed = follows(r, branch).filter(|_| s.upstream.is_some() || gone);
    let new = followed.is_none();
    let (remote, there) = match followed {
        Some(f) => f,
        None => {
            let all = r.go(&["remote"])?;
            let first = all
                .lines()
                .find(|l| *l == "origin")
                .or(all.lines().next())
                .ok_or("There is no other side to push to. Add one with git remote add")?;
            (first.to_owned(), format!("refs/heads/{branch}"))
        }
    };
    let mut args = vec!["push", "--no-recurse-submodules"];
    if new {
        args.push("-u");
    }
    let what = format!("refs/heads/{branch}:{there}");
    args.extend(["--", &remote, &what]);
    r.go(&args).map(drop).map_err(|t| match t {
        Trouble::Said(why) if why.contains("(fetch first)") || why.contains("(non-fast-forward)") => {
            "The other side has commits that you don't have. Pull first, then push".into()
        }
        t => t,
    })
}

fn fetch(r: &Runner) -> Result<(), Trouble> {
    r.go(&["fetch", "--quiet", "--no-recurse-submodules"]).map(drop)
}

fn name_is_fine(r: &Runner, name: &str) -> Result<(), Trouble> {
    match r.go(&["check-ref-format", "--branch", name]) {
        Ok(n) if n.trim() == name => Ok(()),
        _ => Err(format!("\"{name}\" can't be the name of a branch").into()),
    }
}

/// Fails unless the stash is still the one that the person saw. Their numbers move when one is added or dropped.
fn same_stash(r: &Runner, name: &str, hash: &str) -> Result<(), Trouble> {
    let now = r.try_line(&["rev-parse", "--verify", "--quiet", name]);
    if now.as_deref() == Some(hash) { Ok(()) } else { Err("The stashes have changed meanwhile. Look again and pick one".into()) }
}

fn discard(r: &Runner, known: &[String], new: &[String]) -> Result<(), Trouble> {
    for path in known.iter().chain(new) {
        let whole = r.root.join(path.trim_end_matches('/'));
        let Ok(m) = fs::symlink_metadata(&whole) else { continue };
        if m.is_dir() && (known.contains(path) || whole.join(".git").exists()) {
            return Err(format!("{path} is a repository of its own, so its changes have to be discarded there").into());
        }
        trash(&whole).map_err(|e| format!("{path} can't go to the Trash, so it stays as it is: {e}"))?;
    }
    if known.is_empty() { Ok(()) } else { r.on(&["restore", "--worktree"], known).map(drop) }
}

/// Does what was asked for. The person sees `Ok`'s text when there is one.
pub fn act(root: &Path, op: &Op, how: Programs) -> Result<Option<String>, Trouble> {
    let own = own_settings(root);
    // A copied repository can point at files elsewhere, which its changes would then go to.
    let top = text(run(root, &[], ["rev-parse", "--show-toplevel"])?);
    let real = |p: &Path| p.canonicalize().ok();
    if real(Path::new(top.trim_end_matches('\n'))) != real(root) {
        return Err("The settings of this repository say that its files are in another folder, so AB+ leaves them alone".into());
    }
    let mut sets =
        vec!["core.fsmonitor=false", "core.quotePath=false", "color.ui=false", "gc.auto=0", "maintenance.auto=false", "submodule.recurse=false"];
    if is_allowed(&common_dir(root)?) {
        // Runs what it wants.
    } else {
        let names = programs(&own, op.talks());
        if !names.is_empty() {
            return Err(Trouble::Programs { names, skippable: false });
        }
        let names = hooks(root, &own, &op.hooks());
        if !names.is_empty() {
            if how == Programs::Ask {
                return Err(Trouble::Programs { names, skippable: true });
            }
            sets.push("core.hooksPath=/dev/null");
        }
    }
    let r = Runner { root, sets, extra: Vec::new(), network: true };
    let s = status(root)?;
    let head = || s.head.as_deref().ok_or(Trouble::Said("There are no commits yet".into()));
    let quiet = |args: &[&str]| r.go(args).map(drop);
    match op {
        Op::Stage(paths) => r.on(&["add", "-A"], paths).map(drop)?,
        Op::Unstage(paths) => match s.head {
            Some(_) => r.on(&["reset", "-q"], paths).map(drop)?,
            None => r.on(&["rm", "-r", "-q", "--cached"], paths).map(drop)?,
        },
        Op::Lines { patch, stage } => {
            let mut args = vec!["apply", "--cached", "--recount", "--unidiff-zero", "--whitespace=nowarn"];
            args.extend((!stage).then_some("-R"));
            args.push("-");
            r.with(&args, Some(patch.as_bytes()))?;
        }
        Op::Discard { known, new } => discard(&r, known, new)?,
        Op::Commit { message, amend, all, push: then_push } => {
            if s.changes.iter().any(|c| c.conflict) {
                return Err("Some files are still in conflict. Settle and stage them first".into());
            }
            if *all {
                quiet(&["add", "-A"])?;
            }
            let mut args = vec!["commit", "--quiet"];
            args.extend(amend.then_some("--amend"));
            if message.trim().is_empty() && *amend {
                args.push("--no-edit");
                quiet(&args)?;
            } else {
                args.extend(["-F", "-"]);
                r.with(&args, Some(message.trim().as_bytes()))?;
            }
            if *then_push && let Err(t) = push(&r, &status(root)?) {
                // The commit is made, so doing all of this again would be wrong.
                let why = if let Trouble::Said(w) = t { w } else { "Push it by itself".into() };
                return Err(format!("The commit is made, but it was not pushed: {why}").into());
            }
        }
        Op::Undo(hash) => {
            if head()? != hash {
                return Err("The last commit is another one by now".into());
            }
            if r.go(&["rev-parse", "--verify", "--quiet", "HEAD~1"]).is_ok() {
                quiet(&["reset", "--soft", "HEAD~1"])?;
            } else {
                // The first commit has nothing before it.
                quiet(&["update-ref", "-d", "HEAD", hash])?;
            }
        }
        Op::Fetch => fetch(&r)?,
        Op::Push => push(&r, &s)?,
        Op::Pull(join) => {
            if s.branch.is_none() || s.upstream.is_none() {
                return Err("This branch follows none on the other side, so there is nothing to pull".into());
            }
            fetch(&r)?;
            let now = status(root)?;
            match (now.ahead, now.behind, join) {
                (_, 0, _) => return Ok(Some("Nothing new on the other side.".into())),
                (0, ..) => quiet(&["merge", "--ff-only", "--quiet", "@{upstream}"])?,
                (.., None) => return Err(Trouble::Diverged),
                (.., Some(Join::Merge)) => quiet(&["merge", "--no-edit", "--autostash", "@{upstream}"])?,
                (.., Some(Join::Rebase)) => quiet(&["rebase", "--autostash", "@{upstream}"])?,
            }
        }
        Op::Switch(name) => quiet(&["switch", "--quiet", "--no-guess", name])?,
        Op::Track(remote) => {
            let here = remote.split_once('/').map_or(&**remote, |(_, b)| b);
            if s.branches.iter().any(|b| !b.remote && b.name == here) {
                quiet(&["switch", "--quiet", "--no-guess", here])?;
            } else {
                quiet(&["switch", "--quiet", "-c", here, "--track", &format!("refs/remotes/{remote}")])?;
            }
        }
        Op::CheckOut(hash) => quiet(&["switch", "--quiet", "--detach", hash])?,
        Op::NewBranch { name, from } => {
            name_is_fine(&r, name)?;
            quiet(&["switch", "--quiet", "--no-track", "-c", name, from])?;
        }
        Op::Rename { from, to } => {
            name_is_fine(&r, to)?;
            quiet(&["branch", "-m", from, to])?;
        }
        Op::DeleteBranch { name, force } => {
            quiet(&["branch", if *force { "-D" } else { "-d" }, "--", name]).map_err(|t| match t {
                Trouble::Said(why) if why.contains("not fully merged") => Trouble::NotMerged(name.clone()),
                t => t,
            })?;
        }
        Op::Merge(name) => quiet(&["merge", "--no-edit", name])?,
        Op::CherryPick(hash) => quiet(&["cherry-pick", hash])?,
        Op::Revert(hash) => quiet(&["revert", "--no-edit", hash])?,
        Op::Tag { name, at } => {
            r.go(&["check-ref-format", &format!("refs/tags/{name}")]).map_err(|_| Trouble::Said(format!("\"{name}\" can't be the name of a tag")))?;
            quiet(&["tag", "--no-sign", "--", name, at])?;
        }
        Op::Stash(message) => {
            let mut args = vec!["stash", "push", "--quiet", "--include-untracked"];
            if !message.trim().is_empty() {
                args.extend(["-m", message.trim()]);
            }
            quiet(&args)?;
        }
        Op::Apply { name, hash, drop } => {
            same_stash(&r, name, hash)?;
            quiet(&["stash", if *drop { "pop" } else { "apply" }, "--quiet", name])?;
        }
        Op::DropStash { name, hash } => {
            same_stash(&r, name, hash)?;
            quiet(&["stash", "drop", "--quiet", name])?;
        }
        Op::Continue | Op::Skip | Op::Abort => {
            let what = s.doing.and_then(|d| d.command()).ok_or("Nothing is under way that AB+ can finish")?;
            quiet(&[
                what,
                if *op == Op::Continue {
                    "--continue"
                } else if *op == Op::Skip {
                    "--skip"
                } else {
                    "--abort"
                },
            ])?;
        }
        Op::Take { path, ours } => {
            // While commits are moved, Git calls the branch they go to "ours".
            let side = if *ours { "--ours" } else { "--theirs" };
            let paths = [path.clone()];
            match r.on(&["checkout", side], &paths) {
                Ok(_) => r.on(&["add", "-A"], &paths).map(drop)?,
                Err(Trouble::Said(why)) if why.contains("does not have") => r.on(&["rm", "--quiet"], &paths).map(drop)?,
                Err(t) => return Err(t),
            }
        }
        Op::AddWorktree { path, branch } => {
            if path.exists() && fs::read_dir(path).map_or(true, |mut d| d.next().is_some()) {
                return Err(format!("{} is there already", path.display()).into());
            }
            let place = path.to_str().ok_or("The folder's name can't be used")?;
            let there = s.branches.iter().find(|b| b.remote && b.name.split_once('/').is_some_and(|(_, n)| n == branch));
            if s.branches.iter().any(|b| !b.remote && b.name == *branch) {
                quiet(&["worktree", "add", "--quiet", "--", place, branch])?;
            } else {
                name_is_fine(&r, branch)?;
                match there {
                    Some(b) => quiet(&["worktree", "add", "--quiet", "--track", "-b", branch, "--", place, &format!("refs/remotes/{}", b.name)])?,
                    None => quiet(&["worktree", "add", "--quiet", "--no-track", "-b", branch, "--", place, head()?])?,
                }
            }
        }
        Op::RemoveWorktree { path, force } => {
            let place = path.to_str().ok_or("The folder's name can't be used")?;
            let mut args = vec!["worktree", "remove"];
            args.extend(force.then_some("--force"));
            args.extend(["--", place]);
            quiet(&args).map_err(|t| match t {
                Trouble::Said(why) if why.contains("contains modified or untracked files") => Trouble::Changed(path.clone()),
                t => t,
            })?;
        }
        Op::Prune => quiet(&["worktree", "prune"])?,
    }
    Ok(None)
}

/// The part of a file's patch that has only the lines picked: `old` and `new` say whether a line number of that side is.
/// With `stage` it goes onto what is staged, else it comes off it.
pub fn part(patch: &str, stage: bool, old: impl Fn(u32) -> bool, new: impl Fn(u32) -> bool) -> Option<String> {
    let at = patch.find("\n@@ ")? + 1;
    let mut out = patch[..at].to_owned();
    // A new or deleted file that keeps some lines is only a changed one.
    let whole = patch[..at].lines().any(|l| l.starts_with("new file") || l.starts_with("deleted file") || l.starts_with("rename "));
    if whole {
        return None;
    }
    let (mut a, mut b) = (0u32, 0u32);
    let (mut hunk, mut any, mut kept) = (String::new(), false, true);
    let mut found = false;
    for line in patch[at..].split_inclusive('\n') {
        match line.as_bytes()[0] {
            b'@' => {
                if any {
                    out += &hunk;
                }
                (hunk, any) = (line.to_owned(), false);
                let mut n = line.split(' ').skip(1).map(|p| p[1..].split(',').next().and_then(|n| n.parse().ok()).unwrap_or(0));
                (a, b) = (n.next().unwrap_or(0), n.next().unwrap_or(0));
            }
            c @ (b'+' | b'-') => {
                let picked = if c == b'+' { new(b) } else { old(a) };
                if c == b'+' {
                    b += 1
                } else {
                    a += 1
                }
                // A line that is not picked is there on both sides, or on neither.
                let stays = (c == b'-') == stage;
                kept = picked || stays;
                if picked {
                    hunk += line;
                    (any, found) = (true, true);
                } else if stays {
                    hunk.push(' ');
                    hunk += &line[1..];
                }
            }
            // "\ No newline at end of file" goes with the line before it.
            b'\\' => {
                if kept {
                    hunk += line;
                }
            }
            _ => {
                (a, b, kept) = (a + 1, b + 1, true);
                hunk += line;
            }
        }
    }
    if any {
        out += &hunk;
    }
    found.then_some(out)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{example, git};
    use super::super::{What, patch};
    use super::*;

    fn go(root: &Path, op: Op) -> Result<Option<String>, Trouble> {
        act(root, &op, Programs::Ask)
    }

    fn set_up(name: &str) -> PathBuf {
        let here = example(name);
        git(&here, &["config", "user.name", "T"]);
        git(&here, &["config", "user.email", "t@example.com"]);
        git(&here, &["config", "commit.gpgsign", "false"]);
        here
    }

    fn done_with(here: &Path) {
        fs::remove_dir_all(here.parent().unwrap()).unwrap();
    }

    fn commit(message: &str) -> Op {
        Op::Commit { message: message.into(), amend: false, all: false, push: false }
    }

    fn files(root: &Path) -> Vec<(String, Option<char>, Option<char>)> {
        status(root).unwrap().changes.into_iter().map(|c| (c.path, c.staged, c.open)).collect()
    }

    #[test]
    fn staging_and_committing() {
        let here = set_up("commit");
        go(&here, Op::Unstage(vec!["c.txt".into()])).unwrap();
        assert!(files(&here).iter().all(|f| f.1.is_none()));
        go(&here, Op::Stage(vec!["a.txt".into()])).unwrap();
        go(&here, commit("Third\n\n# not a comment\nMore")).unwrap();
        let s = status(&here).unwrap();
        assert_eq!((s.ahead, s.changes.len()), (2, 2));
        let p = patch(&here, &What::Commit(s.head.clone().unwrap())).unwrap();
        assert_eq!(p.message, "Third\n\n# not a comment\nMore");
        go(&here, Op::Undo("abc".into())).unwrap_err();
        go(&here, Op::Undo(s.head.unwrap())).unwrap();
        assert!(files(&here).contains(&("a.txt".into(), Some('M'), None)));
        go(&here, Op::Commit { message: "All".into(), amend: false, all: true, push: true }).unwrap();
        let s = status(&here).unwrap();
        assert_eq!((s.ahead, s.behind, s.changes.len()), (0, 0, 0));
        go(&here, Op::Commit { message: String::new(), amend: true, all: false, push: false }).unwrap();
        assert!(matches!(go(&here, commit("Nothing")), Err(Trouble::Said(_))));
        done_with(&here);
    }

    #[test]
    fn single_lines_are_staged() {
        let here = set_up("lines");
        let file = |staged| What::File { path: "a.txt".into(), from: None, staged, new: false };
        let whole = patch(&here, &file(false)).unwrap().text;
        // The file goes from "one, 2" to "one, 3, four".
        let some = part(&whole, true, |_| false, |n| n == 3).unwrap();
        go(&here, Op::Lines { patch: some, stage: true }).unwrap();
        let staged = patch(&here, &file(true)).unwrap().text;
        assert!(staged.contains("+four") && !staged.contains("+3") && !staged.contains("-2"), "{staged}");
        let rest = patch(&here, &file(false)).unwrap().text;
        go(&here, Op::Lines { patch: part(&rest, true, |_| true, |_| true).unwrap(), stage: true }).unwrap();
        let staged = patch(&here, &file(true)).unwrap().text;
        let back = part(&staged, false, |n| n == 2, |n| n == 2).unwrap();
        go(&here, Op::Lines { patch: back, stage: false }).unwrap();
        let staged = patch(&here, &file(true)).unwrap().text;
        assert!(staged.contains("+four") && !staged.contains("+3"), "{staged}");
        assert_eq!(part(&whole, true, |_| false, |_| false), None);
        done_with(&here);
    }

    #[test]
    fn branches_come_and_go() {
        let here = set_up("branches");
        go(&here, Op::Stash("For later".into())).unwrap();
        let s = status(&here).unwrap();
        assert_eq!((s.changes.len(), s.stashes.len()), (0, 1), "new files are in the stash too");
        let (first, head) = (s.branches.iter().find(|b| b.remote).unwrap().hash.clone(), s.head.clone().unwrap());
        go(&here, Op::NewBranch { name: "side".into(), from: first.clone() }).unwrap();
        for bad in ["a b", "-x", "a..b", ""] {
            assert!(go(&here, Op::NewBranch { name: bad.into(), from: head.clone() }).is_err(), "{bad}");
        }
        fs::write(here.join("a.txt"), "side\n").unwrap();
        go(&here, Op::Commit { message: "Side".into(), amend: false, all: true, push: false }).unwrap();
        go(&here, Op::Rename { from: "side".into(), to: "other".into() }).unwrap();
        go(&here, Op::Switch("main".into())).unwrap();
        assert_eq!(go(&here, Op::DeleteBranch { name: "other".into(), force: false }), Err(Trouble::NotMerged("other".into())));
        assert!(go(&here, Op::Merge("other".into())).is_err());
        let s = status(&here).unwrap();
        assert!(s.doing.is_some() && s.changes[0].conflict);
        let seen = patch(&here, &What::File { path: "a.txt".into(), from: None, staged: false, new: false }).unwrap().text;
        assert!(seen.starts_with("diff --git ") && seen.contains("+>>>>>>> other"), "{seen}");
        assert!(go(&here, commit("Too early")).is_err());
        go(&here, Op::Take { path: "a.txt".into(), ours: false }).unwrap();
        go(&here, Op::Continue).unwrap();
        assert_eq!(fs::read_to_string(here.join("a.txt")).unwrap(), "side\n");
        go(&here, Op::DeleteBranch { name: "other".into(), force: false }).unwrap();
        go(&here, Op::Tag { name: "v1".into(), at: first.clone() }).unwrap();
        go(&here, Op::CheckOut(first)).unwrap();
        let s = status(&here).unwrap();
        assert_eq!((s.branch, s.tags), (None, 1));
        let stash = &s.stashes[0];
        assert!(go(&here, Op::DropStash { name: stash.name.clone(), hash: head }).is_err());
        go(&here, Op::DropStash { name: stash.name.clone(), hash: stash.hash.clone() }).unwrap();
        done_with(&here);
    }

    #[test]
    fn both_sides_have_commits() {
        let here = set_up("pull");
        go(&here, commit("Mine")).unwrap();
        go(&here, Op::Stash(String::new())).unwrap();
        let there = here.with_file_name("there.git");
        let other = here.with_file_name("other");
        git(&here, &["clone", "-q", there.to_str().unwrap(), other.to_str().unwrap()]);
        fs::write(other.join("z.txt"), "z\n").unwrap();
        git(&other, &["add", "."]);
        git(&other, &["commit", "-qm", "Theirs"]);
        git(&other, &["push", "-q"]);
        assert!(matches!(go(&here, Op::Push), Err(Trouble::Said(why)) if why.contains("Pull first")));
        assert_eq!(go(&here, Op::Pull(None)), Err(Trouble::Diverged));
        go(&here, Op::Pull(Some(Join::Rebase))).unwrap();
        let s = status(&here).unwrap();
        assert_eq!((s.ahead, s.behind), (2, 0));
        go(&here, Op::Push).unwrap();
        assert!(go(&here, Op::Pull(None)).unwrap().is_some());
        go(&here, Op::NewBranch { name: "x/new".into(), from: "HEAD".into() }).unwrap();
        go(&here, Op::Push).unwrap();
        assert_eq!(status(&here).unwrap().upstream.as_deref(), Some("origin/x/new"));
        done_with(&here);
    }

    #[test]
    fn worktrees_come_and_go() {
        let here = set_up("trees");
        let place = here.with_file_name("second tree");
        go(&here, Op::AddWorktree { path: place.clone(), branch: "feature/a".into() }).unwrap();
        assert!(go(&here, Op::AddWorktree { path: place.clone(), branch: "b".into() }).is_err());
        let s = status(&here).unwrap();
        let all: Vec<_> = s.worktrees.iter().map(|w| (w.branch.as_deref(), w.here, w.main)).collect();
        assert_eq!(all, [(Some("main"), true, true), (Some("feature/a"), false, false)]);
        let second = status(&place).unwrap();
        assert_eq!(second.worktrees.iter().map(|w| w.here).collect::<Vec<_>>(), [false, true]);
        fs::write(place.join("new.txt"), "x").unwrap();
        assert_eq!(go(&here, Op::RemoveWorktree { path: place.clone(), force: false }), Err(Trouble::Changed(place.clone())));
        go(&here, Op::RemoveWorktree { path: place.clone(), force: true }).unwrap();
        assert!(!place.exists() && status(&here).unwrap().worktrees.len() == 1);
        done_with(&here);
    }

    /// The Trash itself is left out of tests, apart from the one below.
    #[test]
    fn a_repository_asks_before_its_programs_run() {
        let here = set_up("hooks");
        let proof = here.join("ran");
        let hook = here.join(".git/hooks/pre-commit");
        fs::create_dir_all(hook.parent().unwrap()).unwrap();
        fs::write(&hook, format!("#!/bin/sh\ntouch '{}'\n", proof.display())).unwrap();
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
        let asks = go(&here, commit("A"));
        assert_eq!(asks, Err(Trouble::Programs { names: vec!["pre-commit hook".into()], skippable: true }));
        act(&here, &commit("A"), Programs::Skip).unwrap();
        assert!(!proof.exists());
        for (key, op) in [
            ("filter.x.clean", Op::Stage(vec!["b.txt".into()])),
            ("merge.x.driver", Op::Merge("main".into())),
            ("gpg.program", commit("B")),
            ("core.sshCommand", Op::Push),
            ("remote.origin.receivepack", Op::Push),
            ("credential.helper", Op::Fetch),
        ] {
            git(&here, &["config", key, &format!("touch '{}'", proof.display())]);
            assert!(matches!(act(&here, &op, Programs::Skip), Err(Trouble::Programs { skippable: false, .. })), "{key}");
            git(&here, &["config", "--unset", key]);
        }
        git(&here, &["config", "core.worktree", "/"]);
        assert!(matches!(go(&here, Op::Stage(vec!["b.txt".into()])), Err(Trouble::Said(_))));
        assert!(!proof.exists());
        done_with(&here);
    }

    #[test]
    #[ignore = "puts a file in the Trash"]
    fn discarded_files_go_to_the_trash() {
        let here = set_up("discard");
        go(&here, Op::Discard { known: vec!["a.txt".into()], new: vec!["b.txt".into()] }).unwrap();
        assert_eq!(fs::read_to_string(here.join("a.txt")).unwrap(), "one\n2\n");
        assert!(!here.join("b.txt").exists());
        done_with(&here);
    }
}
