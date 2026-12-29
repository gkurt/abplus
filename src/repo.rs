//! A Git repository in a tab: how it stands with the other side, what has changed, its history, its branches and its
//! stashes. `repo/act.rs` has what changes it.

mod act;
mod graph;

use std::borrow::Cow;
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Duration;

use act::Acting;
use rune::{Color, El, Icon, Key, KeyEvent, ScrollSpec, Tx, Waker, col, el, icon, row, text};
use rune_kit::diff::{DiffMode, DiffState, DiffView, FileDiff, parse};
use rune_kit::{Button, ButtonVariant, IconButton, Kit, ScrollBar, SegmentedControl, SplitAxis, SplitPane};

use crate::compare::narrow_numbers;
use crate::git::{self, Change, Commit, Lines, MOST_COMMITS, Op, Patch, Status, Trouble, What, ago};
use crate::pane::{Pane, PaneId, next_version};
use crate::view::{count, message, notice, selection, thousands};
use crate::viewer::{Body, Make, Source};
use crate::window::WinId;
use crate::{State, icons, keys, links, side};

const LOW: f32 = 28.0;
const HIGH: f32 = 46.0;

#[derive(Clone, Copy, PartialEq, Debug)]
enum List {
    Changes,
    History,
    Branches,
    Stashes,
    Worktrees,
}

const LISTS: [(List, &str); 5] = [
    (List::Changes, "Changes"),
    (List::History, "History"),
    (List::Branches, "Branches"),
    (List::Worktrees, "Worktrees"),
    (List::Stashes, "Stashes"),
];

/// A row of the list. Numbers are places in the status or the history.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Item {
    Title(&'static str, usize),
    Change {
        at: usize,
        staged: bool,
    },
    Commit(usize),
    Branch(usize),
    Stash(usize),
    Worktree(usize),
    /// Older commits.
    More,
}

enum Done {
    Read {
        ticket: u64,
        files: Vec<FileDiff>,
        patch: Patch,
    },
    Failed {
        ticket: u64,
        why: String,
    },
    Commits {
        ticket: u64,
        commits: Result<Vec<Commit>, String>,
    },
    Acted {
        op: Op,
        result: Result<Option<String>, Trouble>,
        status: Result<Arc<Status>, String>,
    },
    /// Of the last commit, to amend it.
    LastMessage(String),
}

pub struct Repo {
    root: PathBuf,
    status: Arc<Status>,
    commits: Vec<Commit>,
    graph: Vec<graph::Row>,
    /// The history has all branches, not only this one.
    all: bool,
    most: usize,
    list: List,
    items: Rc<Vec<Item>>,
    version: u64,
    needle: String,
    picked: Option<What>,
    /// The number of a request to scroll to the picked row.
    go: Option<u64>,
    diff: DiffState,
    /// What was said about what is picked, and by whom.
    said: Patch,
    split: bool,
    wrap: bool,
    ratio: f32,
    /// The panel's, as the toolbar was last given it.
    width: Cell<f32>,
    ticket: u64,
    waiting: bool,
    /// The history that is being read.
    reading_commits: Option<u64>,
    acting: Acting,
    trouble: Option<String>,
    /// What came of the last thing that was done.
    news: Option<String>,
    send: Sender<Done>,
    receive: Receiver<Done>,
    waker: Waker,
}

pub fn prepare(source: Source) -> Result<Make, String> {
    let status = Arc::new(git::status(&source.path)?);
    let commits = git::commits(&source.path, &status, false, MOST_COMMITS)?;
    Ok(Box::new(move |waker| Box::new(Repo::new(source.path, status, commits, waker))))
}

fn on(s: &mut State, id: PaneId, f: impl FnOnce(&mut Repo)) {
    if let Some(r) = s.body_mut::<Repo>(id) {
        f(r);
    }
}

/// Its changes, or none when the panel has something else by now.
fn diff_of(s: &mut State, id: PaneId) -> &mut DiffState {
    if s.body::<Repo>(id).is_none() {
        return &mut s.no_diff;
    }
    &mut s.body_mut::<Repo>(id).expect("just seen").diff
}

impl Repo {
    fn new(root: PathBuf, status: Arc<Status>, commits: Vec<Commit>, waker: Waker) -> Repo {
        let (send, receive) = channel();
        let list = if status.changes.is_empty() && !commits.is_empty() { List::History } else { List::Changes };
        let mut diff = DiffState::default();
        diff.set_wrap(true);
        let mut out = Repo {
            root,
            status,
            graph: graph::rows(&commits),
            commits,
            all: false,
            most: MOST_COMMITS,
            list,
            items: Rc::default(),
            version: 0,
            needle: String::new(),
            picked: None,
            go: None,
            diff,
            said: Patch::default(),
            split: false,
            wrap: true,
            ratio: 0.4,
            width: Cell::new(900.0),
            ticket: 0,
            waiting: false,
            reading_commits: None,
            acting: Acting::new(),
            trouble: None,
            news: None,
            send,
            receive,
            waker,
        };
        out.arrange();
        out.pick_first();
        out
    }

    /// Lists what the chosen list has, as far as the filter lets it through.
    fn arrange(&mut self) {
        let s = &self.status;
        let has = |texts: &[&str]| self.needle.is_empty() || texts.iter().any(|t| t.to_lowercase().contains(&self.needle));
        let mut out = Vec::new();
        let mut group = |title: &'static str, rows: Vec<Item>| {
            if !rows.is_empty() {
                out.push(Item::Title(title, rows.len()));
                out.extend(rows);
            }
        };
        match self.list {
            List::Changes => {
                let changes = |staged: bool, wanted: &dyn Fn(&Change) -> bool| {
                    let all = s.changes.iter().enumerate();
                    all.filter(|(_, c)| wanted(c) && has(&[&c.path])).map(|(at, _)| Item::Change { at, staged }).collect::<Vec<_>>()
                };
                group("Conflicts", changes(false, &|c| c.conflict));
                group("Staged", changes(true, &|c| c.staged.is_some()));
                group("Not staged", changes(false, &|c| !c.conflict && c.open.is_some_and(|o| o != '?')));
                group("New files", changes(false, &|c| c.open == Some('?')));
            }
            List::History => {
                let all = self.commits.iter().enumerate();
                out.extend(
                    all.filter(|(_, c)| has(&[&c.subject, &c.author, &c.hash]) || has(&c.refs.iter().map(String::as_str).collect::<Vec<_>>()))
                        .map(|(i, _)| Item::Commit(i)),
                );
                out.extend((self.commits.len() >= self.most).then_some(Item::More));
            }
            List::Branches => {
                let branches = |remote: bool| {
                    let all = s.branches.iter().enumerate();
                    all.filter(|(_, b)| b.remote == remote && has(&[&b.name, &b.subject])).map(|(i, _)| Item::Branch(i)).collect::<Vec<_>>()
                };
                group("Here", branches(false));
                group("On the other side", branches(true));
            }
            List::Worktrees => {
                let all = s.worktrees.iter().enumerate();
                let name = |w: &git::Worktree| format!("{} {}", w.path.display(), w.branch.as_deref().unwrap_or_default());
                out.extend(all.filter(|(_, w)| has(&[&name(w)])).map(|(i, _)| Item::Worktree(i)));
            }
            List::Stashes => out.extend(s.stashes.iter().enumerate().filter(|(_, t)| has(&[&t.subject])).map(|(i, _)| Item::Stash(i))),
        }
        self.items = Rc::new(out);
        self.version = next_version();
    }

    /// What a row shows on the other side.
    fn what(&self, item: Item) -> Option<What> {
        Some(match item {
            Item::Title(..) | Item::More => return None,
            Item::Worktree(i) => What::Worktree(self.status.worktrees.get(i)?.path.clone()),
            Item::Change { at, staged } => {
                let c = self.status.changes.get(at)?;
                What::File { path: c.path.clone(), from: c.from.clone().filter(|_| staged), staged, new: !staged && c.open == Some('?') }
            }
            Item::Commit(i) => What::Commit(self.commits.get(i)?.hash.clone()),
            Item::Branch(i) => {
                let b = self.status.branches.get(i)?;
                What::Branch { name: b.name.clone(), hash: b.hash.clone() }
            }
            Item::Stash(i) => What::Stash(self.status.stashes.get(i)?.name.clone()),
        })
    }

    fn pick(&mut self, what: Option<What>) {
        self.picked = what;
        self.version = next_version();
        self.read();
    }

    fn pick_first(&mut self) {
        let first = self.items.iter().find_map(|i| self.what(*i));
        self.pick(first);
    }

    fn show(&mut self, list: List) {
        self.list = list;
        self.arrange();
        self.pick_first();
        self.go = Some(next_version());
    }

    /// The picked row, among those listed.
    fn at(&self) -> Option<usize> {
        let picked = self.picked.as_ref()?;
        self.items.iter().position(|i| self.what(*i).as_ref() == Some(picked))
    }

    fn step(&mut self, by: isize) {
        let mut at = self.at().map_or(-1, |a| a as isize);
        loop {
            at += by;
            let Some(item) = usize::try_from(at).ok().and_then(|a| self.items.get(a)) else { return };
            if let Some(what) = self.what(*item) {
                self.pick(Some(what));
                self.go = Some(next_version());
                return;
            }
        }
    }

    /// Reads the changes of what is picked, on a worker.
    fn read(&mut self) {
        self.ticket = next_version();
        self.waiting = self.picked.as_ref().is_some_and(|w| !matches!(w, What::Worktree(_)));
        let Some(what) = self.picked.clone().filter(|_| self.waiting) else {
            self.said = Patch::default();
            return self.diff.set_files(Vec::new());
        };
        let (root, ticket) = (self.root.clone(), self.ticket);
        self.work(move || match git::patch(&root, &what) {
            Ok(patch) => Done::Read { ticket, files: parse(&patch.text), patch },
            Err(why) => Done::Failed { ticket, why },
        });
    }

    fn work(&self, f: impl FnOnce() -> Done + Send + 'static) {
        let (send, waker) = (self.send.clone(), self.waker.clone());
        thread::spawn(move || {
            let _ = send.send(f());
            waker();
        });
    }

    /// Takes in how the repository stands now.
    pub fn take(&mut self, new: Arc<Status>) {
        if *self.status == *new {
            return;
        }
        let old = std::mem::replace(&mut self.status, new.clone());
        if old.head != new.head || old.upstream != new.upstream || old.branches != new.branches || old.tags != new.tags {
            self.read_commits();
        }
        self.arrange();
        let Some(What::File { path, staged, .. }) = self.picked.clone() else { return };
        let before = old.changes.iter().find(|c| c.path == path);
        let now = self.status.changes.iter().position(|c| c.path == path);
        if before == now.map(|i| &self.status.changes[i]) {
            return;
        }
        // A file that has been staged, or no longer is, stays in view.
        let next = now.and_then(|at| {
            let c = &self.status.changes[at];
            let staged = if staged { c.staged.is_some() } else { c.open.is_none() };
            self.what(Item::Change { at, staged })
        });
        let next = next.or_else(|| self.items.iter().find_map(|i| self.what(*i)));
        self.pick(next);
    }

    fn read_commits(&mut self) {
        let ticket = next_version();
        self.reading_commits = Some(ticket);
        let (root, status, all, most) = (self.root.clone(), self.status.clone(), self.all, self.most);
        self.work(move || Done::Commits { ticket, commits: git::commits(&root, &status, all, most) });
    }

    fn flip_all(&mut self) {
        self.all ^= true;
        self.read_commits();
    }

    fn read_more(&mut self) {
        self.most += 4 * MOST_COMMITS;
        self.read_commits();
    }

    fn next_done(&self) -> Option<Done> {
        // Headless frames don't take real time.
        if cfg!(feature = "tooling") && (self.waiting || self.reading_commits.is_some() || self.acting.busy.is_some()) {
            return self.receive.recv_timeout(Duration::from_secs(20)).ok();
        }
        self.receive.try_recv().ok()
    }

    fn open_file(&self) -> Option<PathBuf> {
        match &self.picked {
            Some(What::File { path, .. }) => Some(self.root.join(path)).filter(|p| p.is_file()),
            _ => None,
        }
    }
}

const GREEN: (u32, u32) = (0x18794e, 0x4cc38a);
const RED: (u32, u32) = (0xcd2b31, 0xff6369);
const AMBER: (u32, u32) = (0xad5700, 0xf1a10d);
const BLUE: (u32, u32) = (0x006adc, 0x52a9ff);

fn ink((light, dark): (u32, u32), k: &Kit) -> Color {
    Color::srgb(if k.dark { dark } else { light })
}

/// The letter for a change, its colour, and what it stands for.
fn letter(c: char) -> (&'static str, (u32, u32), &'static str) {
    match c {
        'A' => ("A", GREEN, "Added"),
        '?' => ("N", GREEN, "New, and not in Git yet"),
        'D' => ("D", RED, "Deleted"),
        'R' => ("R", BLUE, "Moved"),
        'C' => ("C", BLUE, "Copied"),
        'T' => ("T", AMBER, "Another type"),
        '!' => ("!", RED, "In conflict"),
        '•' => ("•", AMBER, "Holds changes"),
        _ => ("M", AMBER, "Changed"),
    }
}

/// What Git says about a row of the side panel.
pub fn mark(c: Option<char>, k: &Kit) -> Option<El> {
    let (name, colour, what) = letter(c?);
    Some(text(name).key("git").font(k.ty.text_xsmall_medium).color(ink(colour, k)).shrink_by(0.0).label(what).help(what))
}

fn tracks(ahead: u32, behind: u32, k: &Kit) -> Option<El> {
    if ahead + behind == 0 {
        return None;
    }
    let part = |glyph: &str, n: u32| (n > 0).then(|| format!("{glyph}{}", thousands(n as usize)));
    let both: Vec<String> = part("↑", ahead).into_iter().chain(part("↓", behind)).collect();
    Some(text(both.join(" ")).key("tracks").font(k.ty.text_xsmall_medium).color(k.c.text_accent).shrink_by(0.0))
}

/// The repository of the side panel's folder, on a row under its name.
pub fn side_row(s: &State, w: WinId, k: &Kit) -> Option<El> {
    let root = s.repo_of(w)?;
    let mut out = row()
        .key("repo")
        .w_full()
        .h(side::ROW)
        .px(side::PAD)
        .gap(side::GAP)
        .center_y()
        .radius(6.0)
        .hover_fill(k.c.surface_hover)
        .role("button")
        .label("Show the Git repository")
        .child(icon(&BRANCH, 14.0).color(k.c.text_muted));
    let name = match s.repo(&root).map(|r| &r.status) {
        None => "Reading Git…".into(),
        Some(Err(why)) => {
            out = out.help(format!("Git: {why}"));
            "Git can't read this".into()
        }
        Some(Ok(st)) => {
            let help = if st.changes.is_empty() {
                "Show the repository. Nothing has changed.".into()
            } else {
                format!("Show the repository. {}.", changed(st))
            };
            out = out.help(help).shortcut_hint(keys::REPO);
            branch_name(st)
        }
    };
    out = out.child(text(name).key("branch").font(k.ty.text_small).color(k.c.text_base).grow(1.0).min_w(0.0).truncate_middle());
    if let Some(Ok(st)) = s.repo(&root).map(|r| &r.status) {
        out = out.children(tracks(st.ahead, st.behind, k));
        if !st.changes.is_empty() {
            let n = text(thousands(st.changes.len() + st.more)).font(k.ty.text_xsmall_medium).color(ink(AMBER, k));
            out = out.child(row().key("changed").h(18.0).px(6.0).center_y().radius(9.0).fill(ink(AMBER, k).alpha(0.14)).child(n).shrink_by(0.0));
        }
    }
    Some(row().key("repo-row").w_full().px(side::PAD).pb(4.0).child(out.on_press(move |s: &mut State| s.open_repo(w, &root))))
}

fn changed(s: &Status) -> String {
    format!("{} changed", count(s.changes.len() + s.more, "file"))
}

fn branch_name(s: &Status) -> String {
    match (&s.branch, &s.head) {
        (Some(b), _) => b.clone(),
        (None, Some(h)) => format!("At {}", short(h)),
        (None, None) => "No branch".into(),
    }
}

fn short(hash: &str) -> &str {
    hash.get(..8).unwrap_or(hash)
}

/// How a repository stands with the other side, and the colour for it.
fn sync(s: &Status) -> (String, (u32, u32)) {
    let gone = s.branches.iter().any(|b| b.here && b.gone);
    match (&s.head, &s.branch, &s.upstream) {
        (None, ..) => ("No commits yet".into(), AMBER),
        (_, None, _) => ("Not on a branch".into(), AMBER),
        _ if gone => ("The branch it follows is gone".into(), RED),
        (.., None) if s.has_remote => ("Only here, not pushed".into(), AMBER),
        (.., None) => ("No remote".into(), AMBER),
        (.., Some(up)) => match (s.ahead, s.behind) {
            (0, 0) => (format!("In sync with {up}"), GREEN),
            (a, 0) => (format!("{} to push to {up}", count(a as usize, "commit")), BLUE),
            (0, b) => (format!("{} to pull from {up}", count(b as usize, "commit")), BLUE),
            (a, b) => (format!("{a} to push and {b} to pull, {up}"), AMBER),
        },
    }
}

fn chip(label: String, colour: Color, k: &Kit) -> El {
    row()
        .h(18.0)
        .px(6.0)
        .center_y()
        .radius(4.0)
        .shrink_by(0.0)
        .max_w(180.0)
        .fill(colour.alpha(0.13))
        .child(text(label).font(k.ty.text_xsmall_medium).color(colour).truncate())
}

fn lines_of(l: Option<Lines>, k: &Kit) -> Vec<El> {
    let Some(l) = l else { return Vec::new() };
    let part = |sign: &str, n: u32, colour| {
        (n > 0).then(|| text(format!("{sign}{}", thousands(n as usize))).font(k.ty.text_xsmall).color(ink(colour, k)).shrink_by(0.0))
    };
    part("+", l.added, GREEN).into_iter().chain(part("−", l.removed, RED)).collect()
}

impl Repo {
    /// How it stands, over the lists.
    fn band(&self, id: PaneId, width: f32, k: &Kit) -> El {
        let s = &self.status;
        let (says, colour) = sync(s);
        let small = |t: String| text(t).font(k.ty.text_small).color(k.c.text_muted).shrink_by(0.0);
        let mut out = row().key("band").w_full().min_h(40.0).px(12.0).pb(8.0).gap(10.0).center_y().fill(k.c.page);
        out = out
            .child(icon(&BRANCH, 16.0).color(k.c.text_muted).shrink_by(0.0))
            .child(
                text(branch_name(s))
                    .key("branch")
                    .font(k.ty.body_medium)
                    .color(k.c.text_base)
                    .selectable(true)
                    .selection_color(selection())
                    .truncate_middle()
                    .min_w(40.0)
                    .shrink(),
            )
            .child(chip(says, ink(colour, k), k).key("sync").max_w(320.0).shrink());
        if width > 760.0 {
            let total = s
                .changes
                .iter()
                .flat_map(|c| [c.staged_lines, c.open_lines])
                .flatten()
                .fold(Lines::default(), |a, b| Lines { added: a.added + b.added, removed: a.removed + b.removed });
            out = out
                .child(small(if s.changes.is_empty() { "Nothing changed".into() } else { changed(s) }).key("changed"))
                .children(lines_of(Some(total), k));
            if s.tags > 0 && width > 980.0 {
                out = out.child(small(count(s.tags, "tag")).key("tags"));
            }
        }
        out = out.child(el().grow(1.0));
        if s.has_remote && width > 860.0 && self.acting.busy.is_none() {
            out = out.child(small(s.fetched.map_or("Never fetched".into(), |f| format!("Fetched {}", ago(f)))).key("fetched"));
        }
        out = out.children(self.sync_buttons(id, width > 620.0, k));
        if let Some(page) = s.page.clone() {
            let host = page.trim_start_matches("https://").split('/').next().unwrap_or_default().to_owned();
            out = out.child(
                IconButton::new(&OUT)
                    .help(format!("Open on {host}"))
                    .on_press(move |s: &mut State, tx: &mut Tx| links::open(s, id, &page, tx))
                    .build(k)
                    .key("page"),
            );
        }
        out
    }

    fn lists(&self, id: PaneId, k: &Kit) -> El {
        let s = &self.status;
        let some: Vec<List> = LISTS.iter().map(|l| l.0).filter(|l| *l != List::Stashes || !s.stashes.is_empty() || self.list == *l).collect();
        let label = |l: &List| {
            let name = LISTS.iter().find(|x| x.0 == *l).map_or("", |x| x.1);
            // The others say nothing that has to be dealt with.
            let n = if *l == List::Changes { s.changes.len() + s.more } else { 0 };
            if n == 0 { name.to_owned() } else { format!("{name} {}", thousands(n)) }
        };
        let labels: Vec<String> = some.iter().map(label).collect();
        let now = some.iter().position(|l| *l == self.list);
        let picker = row().key("lists").w_full().px(8.0).pt(8.0).pb(4.0).child(
            SegmentedControl::new(&labels, now)
                .label("What to list")
                .fit()
                .scrolls(true)
                .on_pick(move |s: &mut State, i, _| {
                    let list = some[i];
                    on(s, id, |r| r.show(list));
                })
                .build(k),
        );
        let more = self.list_button(id, k).map(|b| row().key("list-more").w_full().h(36.0).px(12.0).center_y().child(el().grow(1.0)).child(b));
        col().key("top").w_full().pb(4.0).child(picker).children(more)
    }

    fn row(&self, id: PaneId, i: usize, k: &Kit) -> El {
        let Some(&item) = self.items.get(i) else { return el() };
        if let Item::Title(name, n) = item {
            return row()
                .w_full()
                .h(LOW)
                .pl(12.0)
                .pr(8.0)
                .gap(6.0)
                .center_y()
                .child(text(name).font(k.ty.text_xsmall_medium).color(k.c.text_muted))
                .child(text(thousands(n)).font(k.ty.text_xsmall).color(k.c.text_faint))
                .child(el().grow(1.0))
                .children(self.group_button(id, name, k));
        }
        if item == Item::More {
            let name = if self.reading_commits.is_some() { "Reading…" } else { "Show Older Commits" };
            let button = Button::new(name).disabled(self.reading_commits.is_some()).on_press(move |s: &mut State| on(s, id, Repo::read_more));
            return row().w_full().h(HIGH).center().child(button.build(k).key("older"));
        }
        let what = self.what(item);
        let picked = what.is_some() && what == self.picked;
        let height = if matches!(item, Item::Change { .. }) { LOW } else { HIGH };
        let mut out = row().w_full().h(height).px(8.0).gap(8.0).center_y().radius(6.0).role("button").focusable(false);
        out = if picked { out.fill(side::chosen(k)) } else { out.hover_fill(k.c.surface_hover) };
        let two = |top: El, below: String| {
            col()
                .key("two")
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(top)
                .child(text(below).key("below").font(k.ty.text_xsmall).color(k.c.text_muted).truncate().w_full())
        };
        let strong = |t: &str| text(t).key("name").font(k.ty.text_small).color(k.c.text_base).min_w(0.0).shrink().truncate().help_when_truncated(t);
        out = match item {
            Item::Title(..) | Item::More => out,
            Item::Change { at, staged } => {
                let Some(c) = self.status.changes.get(at) else { return el() };
                let (path, folder) = (c.path.trim_end_matches('/'), c.path.ends_with('/'));
                let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
                let art = if folder { &icons::FOLDER } else { icons::of(name) };
                let (mark, colour, says) = letter(if staged { c.staged } else { c.open }.unwrap_or('M'));
                let from = c.from.as_ref().filter(|_| staged).map(|f| format!("from {f}"));
                let place = from.unwrap_or_else(|| dir.to_owned());
                out.child(side::file_icon(art, k))
                    .child(strong(name))
                    .child(text(place).key("dir").font(k.ty.text_xsmall).color(k.c.text_faint).grow(1.0).min_w(0.0).truncate_middle())
                    .children(lines_of(if staged { c.staged_lines } else { c.open_lines }, k))
                    .child(text(mark).key("mark").font(k.ty.text_small_medium).color(ink(colour, k)).w(12.0).shrink_by(0.0).label(says).help(says))
                    .children((!c.conflict).then(|| self.stage_button(id, i, staged, k)))
            }
            Item::Commit(i) => {
                let Some(c) = self.commits.get(i) else { return el() };
                let mut top = row().key("top").w_full().gap(6.0).center_y().child(strong(&c.subject)).child(el().grow(1.0));
                top = top.children(c.refs.iter().take(2).map(|r| chip(r.clone(), k.c.text_accent, k)));
                if c.refs.len() > 2 {
                    top = top.child(chip(format!("+{}", c.refs.len() - 2), k.c.text_accent, k).help(c.refs[2..].join(", ")));
                }
                let mark = match (c.ours, c.theirs) {
                    (true, _) => Some(("↑", "Only here, to push", BLUE)),
                    (_, true) => Some(("↓", "Only on the other side, to pull", AMBER)),
                    _ => None,
                };
                top = top.children(mark.map(|(glyph, says, colour)| {
                    text(glyph).key("dot").font(k.ty.text_small_medium).color(ink(colour, k)).shrink_by(0.0).label(says).help(says)
                }));
                // The lines make no sense when commits between them are left out.
                let lines = self.graph.get(i).filter(|_| self.needle.is_empty());
                out.pl(6.0)
                    .children(lines.map(|g| g.draw(height, k.c.bg_base, k)))
                    .child(two(top, format!("{}  ·  {}  ·  {}", c.author, ago(c.at), short(&c.hash))))
            }
            Item::Branch(i) => {
                let Some(b) = self.status.branches.get(i) else { return el() };
                let mut top = row().key("top").w_full().gap(6.0).center_y().child(strong(&b.name));
                if b.here {
                    top = top.child(chip("In use".into(), ink(GREEN, k), k));
                }
                top = top.child(el().grow(1.0));
                if b.gone {
                    top = top.child(chip("Gone from the other side".into(), ink(RED, k), k));
                } else if !b.remote && b.upstream.is_none() && self.status.has_remote {
                    top = top.child(chip("Only here".into(), ink(AMBER, k), k));
                }
                top = top.children(tracks(b.ahead, b.behind, k));
                out.child(act::branch_icon(k)).child(two(top, format!("{}  ·  {}", ago(b.at), b.subject)))
            }
            Item::Worktree(i) => {
                let Some(w) = self.status.worktrees.get(i) else { return el() };
                let name = w.branch.clone().unwrap_or_else(|| format!("At {}", short(&w.hash)));
                let mut top = row().key("top").w_full().gap(6.0).center_y().child(strong(&name));
                let colours = [(w.here, "Shown here", GREEN), (w.gone, "Folder is gone", RED), (w.locked.is_some(), "Locked", AMBER)];
                top = top.children(colours.into_iter().filter(|c| c.0).map(|(_, says, colour)| chip(says.into(), ink(colour, k), k).key(says)));
                out.child(act::tree_icon(k)).child(two(top, act::short_path(&w.path)))
            }
            Item::Stash(i) => {
                let Some(t) = self.status.stashes.get(i) else { return el() };
                out.child(two(strong(&t.subject), format!("{}  ·  {}", ago(t.at), t.name)))
            }
        };
        let pick = move |s: &mut State| {
            on(s, id, |r| {
                let what = r.items.get(i).and_then(|item| r.what(*item));
                if what != r.picked {
                    r.pick(what);
                }
            })
        };
        row().w_full().px(6.0).child(out.on_press(pick).on_secondary_press(move |s: &mut State, at, _| {
            pick(s);
            on(s, id, |r| r.acting.menu = Some((item, at)));
        }))
    }

    /// The list on one side.
    fn side(&self, id: PaneId, k: &Kit) -> El {
        let mut out = col().key("list").w_full().h_full().min_h(0.0).fill(k.c.bg_base).child(self.lists(id, k));
        if self.status.more > 0 && self.list == List::Changes {
            out = out.child(notice(&format!("{} more changes are not listed.", thousands(self.status.more)), k));
        }
        if self.items.is_empty() {
            let what = match self.list {
                _ if !self.needle.is_empty() => "Nothing matches.",
                List::Changes => "Nothing has changed since the last commit.",
                List::History => "No commits yet.",
                List::Branches => "No branches yet.",
                List::Worktrees => "No worktrees.",
                List::Stashes => "No stashes.",
            };
            return out.child(message(what, k)).children((self.list == List::Changes).then(|| self.commit_box(id, k)));
        }
        let kit = k.clone();
        let height = if self.list == List::Changes { LOW } else { HIGH };
        let rows = col()
            .key("rows")
            .w_full()
            .pb(8.0)
            .virtual_rows(
                self.items.len(),
                height,
                |_: &State, i| Cow::Owned(format!("item-{i}")),
                move |s: &State, i| s.body::<Repo>(id).map_or_else(el, |r| r.row(id, i, &kit)),
            )
            .virtual_rows_version(self.version);
        out = out.child(col().key(format!("repo-{id}")).w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(rows).scroll_bar(k));
        if let Some((go, at)) = self.go.zip(self.at()) {
            // Only handlers can scroll, and this one runs as soon as it is drawn.
            out = out.child(el().key(format!("go-{go}")).size(0.0, 0.0).on_mount(move |s: &mut State, tx: &mut Tx| {
                tx.scroll_center_unless_visible_in_instant(format!("repo-{id}"), format!("item-{at}"));
                on(s, id, |r| r.go = None);
            }));
        }
        out.children((self.list == List::Changes).then(|| self.commit_box(id, k)))
    }

    /// What is picked, on the other side.
    fn detail(&self, s: &State, id: PaneId, k: &Kit) -> El {
        let out = col().key("detail").w_full().h_full().min_h(0.0).fill(k.c.page);
        let Some(what) = &self.picked else { return out.child(message("Pick something in the list to see what changed.", k)) };
        let mut head = col().key("about").w_full().px(14.0).py(10.0).gap(4.0);
        let line = |t: &str| text(t).selectable(true).selection_color(selection());
        match what {
            What::File { path, staged, .. } => {
                let mut top = row()
                    .key("top")
                    .w_full()
                    .gap(8.0)
                    .center_y()
                    .child(line(path).key("path").font(k.ty.text_small_medium).color(k.c.text_base).min_w(0.0).grow(1.0).truncate_middle());
                if *staged {
                    top = top.child(chip("Staged".into(), ink(GREEN, k), k));
                }
                let mut buttons = self.file_buttons(id, k);
                if let Some(file) = self.open_file() {
                    buttons.push(
                        Button::new("Open File")
                            .variant(ButtonVariant::Neutral)
                            .help("Open the file in a tab")
                            .shortcut("return")
                            .on_press(move |s: &mut State, tx: &mut Tx| {
                                let w = s.window_of(tx.window_key());
                                s.go_to(w, &file);
                            })
                            .build(k)
                            .key("open-file"),
                    );
                }
                let buttons = row().key("buttons").w_full().pt(4.0).gap(8.0).flex_wrap().children(buttons);
                head = head.child(top).child(buttons);
            }
            What::Commit(hash) | What::Branch { hash, .. } => {
                let (first, rest) = self.said.message.split_once('\n').unwrap_or((&self.said.message, ""));
                let full = hash.clone();
                let hash_button = Button::new(short(hash).to_owned())
                    .variant(ButtonVariant::Ghost)
                    .help("Copy the whole hash")
                    .on_press(move |_: &mut State, tx: &mut Tx| tx.copy(full.clone()))
                    .build(k)
                    .key("hash");
                head = head.child(
                    row()
                        .key("top")
                        .w_full()
                        .gap(8.0)
                        .items_start()
                        .child(line(first).key("subject").font(k.ty.body_medium).color(k.c.text_base).wrap().grow(1.0).min_w(0.0))
                        .child(hash_button),
                );
                if !self.said.by.is_empty() {
                    head = head.child(line(&self.said.by).key("by").font(k.ty.text_small).color(k.c.text_muted));
                }
                let rest = rest.trim();
                if !rest.is_empty() {
                    let words =
                        links::plain(line(rest).key("rest").font(k.ty.text_small).color(k.c.text_base).wrap().w_full(), rest, id, k.c.text_accent);
                    // A long message leaves room for the changes.
                    head = head.child(col().key("message").w_full().pt(4.0).max_h(180.0).scroll(ScrollSpec::default()).child(words));
                }
            }
            What::Worktree(path) => {
                head = head.child(line(&act::short_path(path)).key("subject").font(k.ty.body_medium).color(k.c.text_base).wrap().w_full());
                let w = self.status.worktrees.iter().find(|w| w.path == *path);
                let says = match w {
                    Some(w) if w.gone => "Its folder is gone. Git still remembers it.",
                    Some(w) if w.here => "This is the worktree that you are looking at.",
                    Some(w) if w.main => "The first worktree, which holds the repository itself.",
                    _ => "A folder of its own for this branch. It shares commits, branches and stashes with the others.",
                };
                head = head.child(text(says).font(k.ty.text_small).color(k.c.text_muted).wrap().w_full());
                if let Some(why) = w.and_then(|w| w.locked.as_ref()) {
                    let why = if why.is_empty() { "It is locked, so it can't be removed.".into() } else { format!("Locked: {why}") };
                    head = head.child(text(why).key("locked").font(k.ty.text_small).color(k.c.text_muted).wrap().w_full());
                }
            }
            What::Stash(name) => {
                let t = self.status.stashes.iter().find(|t| t.name == *name);
                head = head.child(line(t.map_or(name, |t| &t.subject)).key("subject").font(k.ty.body_medium).color(k.c.text_base).wrap().w_full());
                head = head.children(t.map(|t| text(format!("{}  ·  {}", ago(t.at), t.name)).font(k.ty.text_small).color(k.c.text_muted)));
            }
        }
        let more = if matches!(what, What::File { .. }) { Vec::new() } else { self.more_buttons(id, k) };
        if !more.is_empty() {
            head = head.child(row().key("more").w_full().pt(4.0).gap(8.0).flex_wrap().children(more));
        }
        let out = out.child(head);
        if matches!(what, What::Worktree(_)) {
            return out;
        }
        if self.diff.files().is_empty() {
            let why = match what {
                _ if self.waiting => "Reading…",
                What::Commit(_) | What::Branch { .. } | What::Stash(_) | What::Worktree(_) => "This changed no files.",
                What::File { .. } if !self.said.message.is_empty() => &self.said.message,
                What::File { .. } => "No lines changed.",
            };
            return out.child(message(why, k));
        }
        let view = DiffView::new(move |s: &State| s.body::<Repo>(id).map_or(&s.no_diff, |r| &r.diff), move |s: &mut State| diff_of(s, id))
            .decorate_row(move |s: &State, row, line| narrow_numbers(s.body::<Repo>(id).and_then(|r| r.diff.files().get(row.file)), line));
        // A press on the line numbers selects lines, which can then be staged.
        let view = if matches!(what, What::File { new: false, .. }) { view.on_select(|_, _, _| {}) } else { view };
        out.child(col().key("changes").w_full().grow(1.0).min_h(0.0).child(view.key(format!("diff-{id}")).build(s, k)))
    }
}

impl Body for Repo {
    fn view(&self, s: &State, pane: &Pane, k: &Kit) -> El {
        let id = pane.id;
        let width = self.width.get();
        let mut out = col().key("repository").w_full().grow(1.0).min_h(0.0).fill(k.c.page).child(self.band(id, width, k));
        out = out.children(self.under_way(id, k)).children(self.told(id, k));
        // Beside each other when there is room, else one over the other.
        let narrow = width < 640.0;
        let axis = if narrow { SplitAxis::Vertical } else { SplitAxis::Horizontal };
        // The names of all lists fit.
        let least = match narrow {
            true => 120.0,
            false if width < 760.0 => 260.0,
            false if self.status.stashes.is_empty() => 376.0,
            false if width < 840.0 => 430.0,
            false => 472.0,
        };
        let split = SplitPane::new(axis, self.ratio, self.side(id, k), self.detail(s, id, k))
            .key(format!("repo-split-{id}"))
            .min_sizes(least, if narrow { 120.0 } else { 280.0 })
            .label("Resize the list")
            .on_change(move |s: &mut State, r| on(s, id, |x| x.ratio = r))
            .on_double_press(move |s: &mut State| on(s, id, |x| x.ratio = 0.4))
            .build(k);
        out.child(col().key("parts").w_full().grow(1.0).min_h(0.0).child(split))
    }

    fn tools(&self, pane: &Pane, width: f32, k: &Kit) -> Vec<El> {
        self.width.set(width);
        let id = pane.id;
        let button = |key: &str, i: &'static Icon, help: &str, on_now: bool, f: fn(&mut Repo)| {
            IconButton::new(i).help(help).pressed(on_now).on_press(move |s: &mut State| on(s, id, f)).build(k).key(format!("{key}-{id}"))
        };
        vec![
            button("split", &SPLIT, "Old and new beside each other", self.split, |r| {
                r.split ^= true;
                r.diff.set_mode(if r.split { DiffMode::Split } else { DiffMode::Unified });
            }),
            button("wrap", &crate::code::WRAPS, "Wrap lines", self.wrap, |r| {
                r.wrap ^= true;
                r.diff.set_wrap(r.wrap);
            }),
        ]
    }

    fn search_hint(&self) -> Option<&'static str> {
        Some(match self.list {
            List::Changes => "Filter changes",
            List::History => "Filter commits",
            List::Branches => "Filter branches",
            List::Worktrees => "Filter worktrees",
            List::Stashes => "Filter stashes",
        })
    }

    fn search(&mut self, needle: &str) {
        self.needle = needle.trim().to_lowercase();
        self.arrange();
    }

    fn on_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        match &ev.key {
            Key::Down => self.step(1),
            Key::Up => self.step(-1),
            Key::Text(t) if t == " " => {
                let Some(at) = self.at().filter(|at| matches!(self.items[*at], Item::Change { .. })) else { return false };
                self.flip(self.items[at]);
            }
            Key::Backspace => {
                let Some(at) = self.at() else { return false };
                self.ask_discard(self.items[at]);
            }
            Key::Enter => {
                let Some(file) = self.open_file() else { return false };
                let key = tx.window_key().map(str::to_owned);
                if let Some(app) = crate::APP.get() {
                    app.update(move |s, _| {
                        let w = s.window_of(key.as_deref());
                        s.go_to(w, &file);
                    });
                }
            }
            _ => return false,
        }
        true
    }

    fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Some(done) = self.next_done() {
            match done {
                Done::Read { ticket, files, patch } if ticket == self.ticket => {
                    self.waiting = false;
                    self.said = patch;
                    self.diff.set_files(files);
                }
                Done::Failed { ticket, why } if ticket == self.ticket => {
                    self.waiting = false;
                    self.said = Patch { message: format!("Git can't show this: {why}."), ..Patch::default() };
                    self.diff.set_files(Vec::new());
                }
                Done::Read { .. } | Done::Failed { .. } => continue,
                Done::Commits { ticket, commits } => {
                    if self.reading_commits != Some(ticket) {
                        continue;
                    }
                    self.reading_commits = None;
                    if let Ok(new) = commits {
                        self.graph = graph::rows(&new);
                        self.commits = new;
                        self.arrange();
                    }
                }
                Done::Acted { op, result, status } => {
                    if let Ok(status) = status {
                        self.take(status);
                    }
                    self.acted(op, result);
                }
                Done::LastMessage(said) => {
                    if self.acting.amend && self.acting.message.text.trim().is_empty() {
                        self.acting.message = rune::TextEdit::new(said);
                    }
                }
            }
            changed = true;
        }
        changed
    }

    fn over(&self, pane: &Pane, k: &Kit, layer: &mut Vec<El>) {
        self.over(pane.id, k, layer);
    }

    /// `State::keep_repos` looks after it.
    fn reload(&mut self) -> bool {
        true
    }
}

pub static BRANCH: Icon = Icon {
    name: "ab-branch",
    view: 16.0,
    body: r#"<circle cx="4.5" cy="3.75" r="1.75" stroke="currentColor" fill="none"/><circle cx="4.5" cy="12.25" r="1.75" stroke="currentColor" fill="none"/><circle cx="11.5" cy="5.25" r="1.75" stroke="currentColor" fill="none"/><path d="M4.5 5.5V10.5M11.5 7C11.5 9.25 8 8.75 5.25 10.6" stroke="currentColor" fill="none"/>"#,
};
static OUT: Icon = Icon {
    name: "ab-out",
    view: 16.0,
    body: r#"<path d="M9.5 2.5H13.5V6.5M13.5 2.5L7.5 8.5M11.5 9.5V12A1.5 1.5 0 0 1 10 13.5H4A1.5 1.5 0 0 1 2.5 12V6A1.5 1.5 0 0 1 4 4.5H6.5" stroke="currentColor" fill="none"/>"#,
};
pub static SPLIT: Icon = Icon {
    name: "ab-split",
    view: 16.0,
    body: r#"<rect x="2.5" y="3" width="11" height="10" rx="1.5" stroke="currentColor" fill="none"/><path d="M8 3V13" stroke="currentColor" fill="none"/>"#,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::Branch;

    fn change(path: &str, staged: Option<char>, open: Option<char>) -> Change {
        Change { path: path.into(), staged, open, ..Change::default() }
    }

    fn repo(changes: Vec<Change>) -> Repo {
        let status = Status { changes, head: Some("abc".into()), branch: Some("main".into()), ..Status::default() };
        Repo::new("/nowhere".into(), Arc::new(status), Vec::new(), Arc::new(|| {}))
    }

    #[test]
    fn changes_are_in_groups() {
        let mut r = repo(vec![change("a.rs", Some('M'), Some('M')), change("b.rs", None, Some('?'))]);
        assert_eq!(
            *r.items,
            [
                Item::Title("Staged", 1),
                Item::Change { at: 0, staged: true },
                Item::Title("Not staged", 1),
                Item::Change { at: 0, staged: false },
                Item::Title("New files", 1),
                Item::Change { at: 1, staged: false }
            ]
        );
        assert_eq!(r.at(), Some(1));
        r.step(1);
        r.step(1);
        r.step(1);
        assert_eq!(r.at(), Some(5));
        r.search("A.R");
        assert_eq!((r.items.len(), r.at()), (4, None));
    }

    #[test]
    fn a_file_that_gets_staged_stays_picked() {
        let mut r = repo(vec![change("a.rs", None, Some('M'))]);
        r.take(Arc::new(Status { changes: vec![change("a.rs", Some('M'), None)], ..(*r.status).clone() }));
        assert!(matches!(&r.picked, Some(What::File { path, staged: true, .. }) if path == "a.rs"));
        r.take(Arc::new(Status { changes: Vec::new(), ..(*r.status).clone() }));
        assert_eq!(r.picked, None);
    }

    #[test]
    fn it_says_how_it_stands() {
        let base = Status { head: Some("abc".into()), branch: Some("main".into()), has_remote: true, ..Status::default() };
        let says = |s: Status| sync(&s).0;
        let up = |ahead, behind| Status { upstream: Some("origin/main".into()), ahead, behind, ..base.clone() };
        assert_eq!(says(base.clone()), "Only here, not pushed");
        assert_eq!(says(up(0, 0)), "In sync with origin/main");
        assert_eq!(says(up(1, 0)), "1 commit to push to origin/main");
        assert_eq!(says(up(2, 3)), "2 to push and 3 to pull, origin/main");
        assert_eq!(says(Status { branch: None, ..base.clone() }), "Not on a branch");
        assert_eq!(
            says(Status { branches: vec![Branch { here: true, gone: true, ..Branch::default() }], ..up(0, 0) }),
            "The branch it follows is gone"
        );
        assert_eq!(says(Status::default()), "No commits yet");
    }
}
