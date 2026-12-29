//! The buttons, menus and questions of a repository.

use std::path::PathBuf;

use rune::{El, Icon, Key, KeyEvent, PointerPress, ScrollSpec, TextEdit, Tx, col, el, icon, row, text};
use rune_kit::diff::{LineRange, Side};
use rune_kit::{Button, ButtonVariant, Checkbox, Dialog, IconButton, IconButtonVariant, Kit, MenuItem, TextArea, TextInput, context_menu};

use super::{BRANCH, Done, Item, List, RED, Repo, ink, on, short};
use crate::State;
use crate::files::home;
use crate::git::{self, Doing, Join, Op, Programs, Trouble, What};
use crate::load::file_name;
use crate::pane::PaneId;
use crate::view::selection;

/// Something to answer before anything happens.
pub enum Ask {
    Sure {
        title: String,
        why: String,
        button: &'static str,
        op: Op,
    },
    /// A name to type.
    Name {
        title: String,
        why: String,
        button: &'static str,
        make: Make,
    },
    Worktree,
    Diverged,
    /// It may run programs of the repository.
    Programs {
        op: Op,
        names: Vec<String>,
        skippable: bool,
    },
}

pub enum Make {
    Branch(String),
    Rename(String),
    Tag(String),
    Stash,
}

pub struct Acting {
    /// The operation under way, as the button says it.
    pub busy: Option<&'static str>,
    pub message: TextEdit,
    pub amend: bool,
    /// What was typed before "Amend" put the last message there.
    draft: String,
    pub ask: Option<Ask>,
    pub name: TextEdit,
    pub place: TextEdit,
    /// The folder was typed, so it no longer follows the branch's name.
    placed: bool,
    pub menu: Option<(Item, PointerPress)>,
}

impl Acting {
    pub fn new() -> Acting {
        Acting {
            busy: None,
            message: TextEdit::new(""),
            amend: false,
            draft: String::new(),
            ask: None,
            name: TextEdit::new(""),
            place: TextEdit::new(""),
            placed: false,
            menu: None,
        }
    }
}

fn doing(op: &Op) -> &'static str {
    match op {
        Op::Fetch => "Fetching…",
        Op::Pull(_) => "Pulling…",
        Op::Push => "Pushing…",
        Op::Commit { .. } => "Committing…",
        Op::Merge(_) => "Merging…",
        _ => "Working…",
    }
}

/// What can't be undone by another click, or happens on the other side, isn't started twice.
impl Repo {
    pub fn act(&mut self, op: Op) {
        self.start(op, Programs::Ask);
    }

    fn start(&mut self, op: Op, how: Programs) {
        if self.acting.busy.is_some() {
            return;
        }
        self.acting.busy = Some(doing(&op));
        (self.trouble, self.news, self.acting.ask) = (None, None, None);
        let root = self.root.clone();
        self.work(move || {
            let result = git::act(&root, &op, how);
            Done::Acted { op, result, status: git::status(&root).map(std::sync::Arc::new) }
        });
    }

    pub fn acted(&mut self, op: Op, result: Result<Option<String>, Trouble>) {
        self.acting.busy = None;
        git::look_soon(&self.root);
        match result {
            Ok(news) => {
                self.news = news;
                if let Op::Commit { .. } = op {
                    (self.acting.message, self.acting.amend) = (TextEdit::new(""), false);
                    self.acting.draft.clear();
                }
                if let Op::AddWorktree { branch, .. } = &op {
                    let new = self.status.worktrees.iter().find(|w| w.branch.as_ref() == Some(branch)).map(|w| What::Worktree(w.path.clone()));
                    self.show(List::Worktrees);
                    self.pick(new);
                }
                if let Op::Undo(_) = op {
                    self.show(List::Changes);
                }
            }
            Err(Trouble::Diverged) => self.acting.ask = Some(Ask::Diverged),
            Err(Trouble::Programs { names, skippable }) => self.acting.ask = Some(Ask::Programs { op, names, skippable }),
            Err(Trouble::NotMerged(name)) => {
                self.acting.ask = Some(Ask::Sure {
                    title: format!("Delete {name} with its commits?"),
                    why: "It has commits that are in no other branch that you use. Without the branch they are hard to find again.".into(),
                    button: "Delete Branch",
                    op: Op::DeleteBranch { name, force: true },
                });
            }
            Err(Trouble::Changed(path)) => {
                self.acting.ask = Some(Ask::Sure {
                    title: format!("Remove {} with its changes?", file_name(&path)),
                    why: "Files in it have changes that are not committed. They are deleted for good, not moved to the Trash.".into(),
                    button: "Remove Worktree",
                    op: Op::RemoveWorktree { path, force: true },
                });
            }
            Err(Trouble::Said(why)) => {
                // Git's text for a conflict lists each file, which the list shows better.
                let stuck = self.status.doing.is_some() && self.status.changes.iter().any(|c| c.conflict);
                self.trouble = Some(if stuck {
                    self.show(List::Changes);
                    "Both sides changed the same lines. Settle the files under Conflicts, then continue.".into()
                } else {
                    why
                });
            }
        }
    }

    fn ask(&mut self, ask: Ask) {
        self.acting.name = TextEdit::new("");
        self.acting.ask = Some(ask);
    }

    fn ask_name(&mut self, title: String, why: &str, button: &'static str, make: Make, first: &str) {
        self.ask(Ask::Name { title, why: why.into(), button, make });
        self.acting.name = TextEdit::new(first);
    }

    pub fn ask_worktree(&mut self, branch: &str) {
        self.ask(Ask::Worktree);
        self.acting.name = TextEdit::new(branch);
        self.acting.placed = false;
        self.follow_name();
    }

    /// Suggests a folder beside the repository, named after both.
    fn follow_name(&mut self) {
        if self.acting.placed {
            return;
        }
        let main = self.status.worktrees.iter().find(|w| w.main).map_or(&self.root, |w| &w.path);
        let name: String = self.acting.name.text.trim().chars().map(|c| if c == '/' || c.is_whitespace() { '-' } else { c }).collect();
        let place = main.with_file_name(format!("{}-{}", file_name(main), if name.is_empty() { "worktree" } else { &name }));
        self.acting.place = TextEdit::new(short_path(&place));
    }

    /// The name that was typed, as Git can have it.
    fn typed(&self) -> String {
        self.acting.name.text.split_whitespace().collect::<Vec<_>>().join("-")
    }

    fn answer(&mut self) {
        let typed = self.typed();
        let op = match &self.acting.ask {
            Some(Ask::Sure { op, .. }) => op.clone(),
            Some(Ask::Name { make: Make::Stash, .. }) => Op::Stash(self.acting.name.text.to_string()),
            Some(Ask::Name { .. } | Ask::Worktree) if typed.is_empty() => return,
            Some(Ask::Name { make, .. }) => match make {
                Make::Branch(from) => Op::NewBranch { name: typed, from: from.clone() },
                Make::Rename(from) => Op::Rename { from: from.clone(), to: typed },
                Make::Tag(at) => Op::Tag { name: typed, at: at.clone() },
                Make::Stash => return,
            },
            Some(Ask::Worktree) => {
                let place = self.acting.place.text.trim().to_owned();
                let path = place.strip_prefix("~/").map_or_else(|| PathBuf::from(&place), |rest| home().join(rest));
                if !path.is_absolute() {
                    self.trouble = Some("The folder needs a whole path, such as ~/Work/project-branch".into());
                    self.acting.ask = None;
                    return;
                }
                Op::AddWorktree { path, branch: typed }
            }
            _ => return,
        };
        self.act(op);
    }

    fn set_amend(&mut self, on: bool) {
        self.acting.amend = on;
        if !on {
            self.acting.message = TextEdit::new(std::mem::take(&mut self.acting.draft));
            return;
        }
        self.acting.draft = self.acting.message.text.to_string();
        if self.acting.draft.trim().is_empty() {
            let (root, head) = (self.root.clone(), self.status.head.clone().unwrap_or_default());
            self.work(move || Done::LastMessage(git::patch(&root, &What::Commit(head)).map(|p| p.message).unwrap_or_default()));
        }
    }

    pub fn commit(&mut self, push: bool) {
        let all = !self.any_staged() && !self.acting.amend;
        if self.can_commit() {
            self.act(Op::Commit { message: self.acting.message.text.to_string(), amend: self.acting.amend, all, push });
        }
    }

    fn any_staged(&self) -> bool {
        self.status.changes.iter().any(|c| c.staged.is_some())
    }

    fn can_commit(&self) -> bool {
        let written = !self.acting.message.text.trim().is_empty() || self.acting.amend;
        written && (self.acting.amend || !self.status.changes.is_empty()) && !self.status.changes.iter().any(|c| c.conflict)
    }

    /// Stages a file, or takes it back out.
    pub fn flip(&mut self, item: Item) {
        let Item::Change { at, staged } = item else { return };
        let Some(c) = self.status.changes.get(at) else { return };
        if c.conflict {
            return;
        }
        let paths = [Some(c.path.clone()), c.from.clone()].into_iter().flatten().collect();
        self.act(if staged { Op::Unstage(paths) } else { Op::Stage(paths) });
    }

    pub fn ask_discard(&mut self, item: Item) {
        let Item::Change { at, staged: false } = item else { return };
        let Some(c) = self.status.changes.get(at).filter(|c| !c.conflict) else { return };
        let (path, new) = (c.path.clone(), c.open == Some('?'));
        let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or(&path).to_owned();
        self.ask(Ask::Sure {
            title: if new { format!("Move {name} to the Trash?") } else { format!("Discard the changes in {name}?") },
            why: if new {
                "Git doesn't have this yet, so the Trash is the only place it is left in.".into()
            } else {
                "The file goes back to how Git has it. A copy of how it is now goes to the Trash.".into()
            },
            button: if new { "Move to Trash" } else { "Discard Changes" },
            op: if new { Op::Discard { known: Vec::new(), new: vec![path] } } else { Op::Discard { known: vec![path], new: Vec::new() } },
        });
    }

    /// Stages the lines that are selected, or takes them back out.
    fn flip_lines(&mut self, lines: LineRange) {
        let Some(What::File { staged, new: false, .. }) = &self.picked else { return };
        let stage = !staged;
        let (a, b) = (lines.start, lines.end);
        // A selection can start on one side and end on the other. Lines are in order on each.
        let side = |side: Side| {
            let ends: Vec<u32> = [a, b].iter().filter(|r| r.side == side).map(|r| r.line).collect();
            match ends[..] {
                [x, y] => Some((x.min(y), x.max(y))),
                [x] => Some((x, x)),
                _ => None,
            }
        };
        let (old, new) = (side(Side::Old), side(Side::New));
        let within = |r: Ends| move |n: u32| r.is_some_and(|(from, to)| (from..=to).contains(&n));
        let (old, new) = if a.side == b.side { (old, new) } else { span(&self.said.text, old, new) };
        match git::part(&self.said.text, stage, within(old), within(new)) {
            Some(patch) => self.act(Op::Lines { patch, stage }),
            None => self.trouble = Some("There is nothing changed in these lines, or the file is new as a whole. Stage the file instead.".into()),
        }
        self.diff.set_selection(None);
    }
}

/// The first and last line of a range.
type Ends = Option<(u32, u32)>;

/// The lines of both sides between one on the old and one on the new side, in the order of the patch.
fn span(patch: &str, old: Ends, new: Ends) -> (Ends, Ends) {
    let (Some((o, _)), Some((n, _))) = (old, new) else { return (old, new) };
    let (mut a, mut b) = (0, 0);
    let mut inside = false;
    let (mut olds, mut news): (Vec<u32>, Vec<u32>) = Default::default();
    for line in patch.lines() {
        if line.starts_with("@@ ") {
            let mut p = line.split(' ').skip(1).map(|p| p[1..].split(',').next().and_then(|n| n.parse().ok()).unwrap_or(0));
            (a, b) = (p.next().unwrap_or(0), p.next().unwrap_or(0));
            continue;
        }
        let (is_old, is_new) = (line.starts_with('-'), line.starts_with('+'));
        if a == 0 && b == 0 {
            continue;
        }
        let end = (is_old && a == o) || (is_new && b == n);
        if end || inside {
            olds.extend((!is_new).then_some(a));
            news.extend((!is_old).then_some(b));
        }
        inside ^= end;
        a += u32::from(!is_new);
        b += u32::from(!is_old);
    }
    let ends = |v: &[u32]| v.first().copied().zip(v.last().copied());
    (ends(&olds), ends(&news))
}

/// A path with the home folder as `~`.
pub fn short_path(path: &std::path::Path) -> String {
    path.strip_prefix(home()).map_or_else(|_| path.display().to_string(), |p| format!("~/{}", p.display()))
}

fn small(name: impl Into<String>, id: PaneId, key: &str, k: &Kit, f: impl Fn(&mut Repo) + 'static) -> El {
    Button::new(name).variant(ButtonVariant::Neutral).on_press(move |s: &mut State| on(s, id, &f)).build(k).key(key.to_owned())
}

impl Repo {
    /// Pull and push, as far as they make sense now.
    pub fn sync_buttons(&self, id: PaneId, wide: bool, k: &Kit) -> Vec<El> {
        let s = &self.status;
        let still = self.acting.busy.is_some();
        let button = |name: String, help: &str, key: &str, strong: bool, op: Op| {
            Button::new(name)
                .variant(if strong { ButtonVariant::Submit } else { ButtonVariant::Neutral })
                .disabled(still)
                .help(help)
                .on_press(move |s: &mut State| on(s, id, |r| r.act(op.clone())))
                .build(k)
                .key(key.to_owned())
        };
        if let Some(busy) = self.acting.busy {
            return vec![Button::new(busy).variant(ButtonVariant::Neutral).disabled(true).build(k).key("busy")];
        }
        let mut out = Vec::new();
        if !s.has_remote {
            return out;
        }
        if wide || (s.ahead == 0 && s.behind == 0) {
            out.push(button("Fetch".into(), "Ask the other side for what is new. Your files stay as they are.", "fetch", false, Op::Fetch));
        }
        if s.upstream.is_some() && s.branch.is_some() && (wide || s.behind > 0) {
            let name = if s.behind > 0 { format!("Pull {}", s.behind) } else { "Pull".into() };
            out.push(button(name, "Bring the commits of the other side into this branch", "pull", s.behind > 0, Op::Pull(None)));
        }
        if s.branch.is_some() && s.head.is_some() {
            let new = s.upstream.is_none();
            if new || s.ahead > 0 {
                let name = if new { "Publish Branch".into() } else { format!("Push {}", s.ahead) };
                let help = if new { "Push this branch to the other side for the first time" } else { "Send your commits to the other side" };
                out.push(button(name, help, "push", s.behind == 0, Op::Push));
            }
        }
        out
    }

    /// What is under way, with the ways out of it.
    pub fn under_way(&self, id: PaneId, k: &Kit) -> Option<El> {
        let doing = self.status.doing?;
        let stuck = self.status.changes.iter().filter(|c| c.conflict).count();
        let mut out = row().key("doing").w_full().px(12.0).py(6.0).gap(8.0).center_y().fill(k.c.surface_raised);
        let says = match (doing.command(), stuck) {
            (None, _) => format!("{} under way. Finish it in a terminal.", doing.name()),
            (_, 0) => format!("{} under way. Nothing is in conflict, so you can continue.", doing.name()),
            (_, n) => format!("{} under way. {} to settle first.", doing.name(), crate::view::count(n, "conflict")),
        };
        out = out.child(text(says).font(k.ty.text_small).color(k.c.text_base).wrap().grow(1.0).min_w(0.0).role("status"));
        if doing.command().is_some() {
            out = out.child(small("Stop", id, "abort", k, |r| r.act(Op::Abort)).help("Go back to how it was before"));
            if matches!(doing, Doing::Rebase | Doing::Mail) {
                out = out.child(small("Skip Commit", id, "skip", k, |r| r.act(Op::Skip)).help("Go on without the commit that is in conflict"));
            }
            out = out.child(
                Button::new("Continue")
                    .variant(ButtonVariant::Submit)
                    .disabled(stuck > 0 || self.acting.busy.is_some())
                    .on_press(move |s: &mut State| on(s, id, |r| r.act(Op::Continue)))
                    .build(k)
                    .key("continue"),
            );
        }
        Some(out)
    }

    /// What went wrong or came of the last thing, until it is closed.
    pub fn told(&self, id: PaneId, k: &Kit) -> Option<El> {
        let what = self.trouble.as_ref().or(self.news.as_ref())?;
        let words = text(what)
            .font(k.ty.text_small)
            .color(if self.trouble.is_some() { ink(RED, k) } else { k.c.text_base })
            .selectable(true)
            .selection_color(selection())
            .wrap()
            .w_full()
            .role(if self.trouble.is_some() { "alert" } else { "status" });
        let close = IconButton::new(k.glyph.close).variant(IconButtonVariant::Ghost).help("Hide this").on_press(move |s: &mut State| {
            on(s, id, |r| (r.trouble, r.news) = (None, None));
        });
        Some(
            row()
                .key("told")
                .w_full()
                .pl(12.0)
                .pr(6.0)
                .py(6.0)
                .gap(8.0)
                .items_start()
                .fill(k.c.surface_raised)
                .child(col().key("words").grow(1.0).min_w(0.0).py(3.0).max_h(150.0).scroll(ScrollSpec::default()).child(words))
                .child(close.build(k).key("close-told")),
        )
    }

    /// Where a commit is written, under the changes.
    pub fn commit_box(&self, id: PaneId, k: &Kit) -> El {
        let a = &self.acting;
        let field = TextArea::new(&a.message)
            .label("Commit message")
            .placeholder(if a.amend { "Message of the last commit" } else { "Message" })
            .width(None)
            .auto_grow(2, 7)
            .return_inserts_newline(true)
            .on_edit(move |s: &mut State| message_of(s, id))
            .on_key_preview(move |s: &mut State, ev: &KeyEvent, _| {
                let go = ev.key == Key::Enter && (ev.mods.cmd);
                if go {
                    on(s, id, |r| r.commit(false));
                }
                go
            });
        let all = !self.any_staged() && !a.amend;
        let name = if a.amend {
            "Amend"
        } else if all {
            "Commit All"
        } else {
            "Commit"
        };
        let ready = self.can_commit() && a.busy.is_none();
        let mut buttons = row().key("buttons").w_full().gap(8.0).center_y().child(
            Checkbox::new(a.amend)
                .label("Amend")
                .disabled(self.status.head.is_none())
                .on_toggle(move |s: &mut State| on(s, id, |r| r.set_amend(!r.acting.amend)))
                .build(k)
                .key("amend")
                .help("Change the last commit instead of making a new one"),
        );
        buttons = buttons.child(el().grow(1.0));
        if self.status.has_remote && self.status.branch.is_some() && !a.amend && self.status.behind == 0 {
            buttons = buttons.child(
                Button::new("and Push")
                    .variant(ButtonVariant::Neutral)
                    .disabled(!ready)
                    .help("Commit, then push")
                    .on_press(move |s: &mut State| on(s, id, |r| r.commit(true)))
                    .build(k)
                    .key("commit-push"),
            );
        }
        buttons = buttons.child(
            Button::new(name)
                .variant(ButtonVariant::Submit)
                .disabled(!ready)
                .help(if all { "Nothing is staged, so this takes all changes and new files" } else { "Commit what is staged" })
                .shortcut("cmd+return")
                .on_press(move |s: &mut State| on(s, id, |r| r.commit(false)))
                .build(k)
                .key("commit"),
        );
        let inside = col()
            .key("commit-box")
            .w_full()
            .shrink_by(0.0)
            .px(10.0)
            .py(10.0)
            .gap(8.0)
            .child(field.build(k).key(format!("message-{id}")))
            .child(buttons);
        col().w_full().shrink_by(0.0).child(el().key("line").w_full().h(1.0).fill(k.c.border_muted)).child(inside)
    }

    /// The button at the end of a group's title.
    pub fn group_button(&self, id: PaneId, title: &'static str, k: &Kit) -> Option<El> {
        let still = self.acting.busy.is_some();
        let (name, help, op): (_, _, Op) = match title {
            "Staged" => {
                let all = self.status.changes.iter().filter(|c| c.staged.is_some()).flat_map(|c| [Some(c.path.clone()), c.from.clone()]);
                ("Unstage All", "Take everything back out of the next commit", Op::Unstage(all.flatten().collect()))
            }
            "Not staged" => {
                let all = self.status.changes.iter().filter(|c| !c.conflict && c.open.is_some_and(|o| o != '?')).map(|c| c.path.clone());
                ("Stage All", "Put these in the next commit", Op::Stage(all.collect()))
            }
            "New files" => {
                let all = self.status.changes.iter().filter(|c| c.open == Some('?')).map(|c| c.path.clone());
                ("Stage All", "Put these in the next commit", Op::Stage(all.collect()))
            }
            _ => return None,
        };
        Some(
            Button::new(name)
                .variant(ButtonVariant::GhostMuted)
                .disabled(still)
                .help(help)
                .on_press(move |s: &mut State| on(s, id, |r| r.act(op.clone())))
                .build(k)
                .key(format!("all-{title}")),
        )
    }

    /// Puts a row's file in the next commit, or takes it out.
    pub fn stage_button(&self, id: PaneId, i: usize, staged: bool, k: &Kit) -> El {
        IconButton::new(if staged { &MINUS } else { &PLUS })
            .variant(IconButtonVariant::Ghost)
            .help(if staged { "Unstage" } else { "Stage" })
            .on_press(move |s: &mut State| {
                on(s, id, |r| {
                    if let Some(item) = r.items.get(i).copied() {
                        r.flip(item);
                    }
                });
            })
            .build(k)
            .key("stage")
    }

    /// Over the changes of a file.
    pub fn file_buttons(&self, id: PaneId, k: &Kit) -> Vec<El> {
        let Some(at) = self.at() else { return Vec::new() };
        let item = self.items[at];
        let Item::Change { at, staged } = item else { return Vec::new() };
        let Some(c) = self.status.changes.get(at) else { return Vec::new() };
        if c.conflict {
            let take = |ours: bool| {
                let path = c.path.clone();
                move |r: &mut Repo| r.act(Op::Take { path: path.clone(), ours })
            };
            // While commits are moved onto another branch, that branch is what Git calls "ours".
            let (a, b) = if self.status.doing == Some(Doing::Rebase) { ("Use Theirs", "Use Mine") } else { ("Use Mine", "Use Theirs") };
            let path = c.path.clone();
            return vec![
                small(a, id, "ours", k, take(true)).help("Settle it with the whole file of this side"),
                small(b, id, "theirs", k, take(false)).help("Settle it with the whole file of the other side"),
                small("Mark as Settled", id, "settled", k, move |r| r.act(Op::Stage(vec![path.clone()]))).help("The file is as it should be now"),
            ];
        }
        let mut out = Vec::new();
        if let Some(lines) = self.diff.selection() {
            let name = if staged { "Unstage Lines" } else { "Stage Lines" };
            out.push(small(name, id, "stage-lines", k, move |r| r.flip_lines(lines)));
        }
        if !staged {
            out.push(small("Discard…", id, "discard", k, move |r| r.ask_discard(item)));
        }
        out.push(
            Button::new(if staged { "Unstage" } else { "Stage" })
                .variant(ButtonVariant::Neutral)
                .shortcut("space")
                .on_press(move |s: &mut State| on(s, id, |r| r.flip(item)))
                .build(k)
                .key("flip"),
        );
        out
    }

    /// What can be done with the picked commit, branch, stash or worktree.
    pub fn more_buttons(&self, id: PaneId, k: &Kit) -> Vec<El> {
        let Some(at) = self.at() else { return Vec::new() };
        let still = self.acting.busy.is_some();
        self.choices(self.items[at])
            .into_iter()
            .flatten()
            .filter(|c| c.first)
            .map(|c| {
                let does = c.does;
                Button::new(c.name)
                    .variant(ButtonVariant::Neutral)
                    .disabled(still)
                    .on_press(move |s: &mut State, tx: &mut Tx| does(s, id, tx))
                    .build(k)
                    .key(c.key)
            })
            .collect()
    }

    /// Everything that a row's menu has, in groups.
    fn choices(&self, item: Item) -> Vec<Vec<Choice>> {
        let s = &self.status;
        match item {
            Item::Change { at, staged } => {
                let Some(c) = s.changes.get(at) else { return Vec::new() };
                let path = self.root.join(c.path.trim_end_matches('/'));
                let (open, show, copy) = (path.clone(), path.clone(), c.path.clone());
                let mut acts = Vec::new();
                if !c.conflict {
                    acts.push(Choice::act(if staged { "Unstage" } else { "Stage" }, move |r| r.flip(item)));
                    if !staged {
                        acts.push(Choice::act("Discard…", move |r| r.ask_discard(item)).danger());
                    }
                }
                let mut files = Vec::new();
                if path.is_file() {
                    files.push(Choice::new("Open File", move |s, _, tx| {
                        let w = s.window_of(tx.window_key());
                        s.go_to(w, &open);
                    }));
                }
                if path.exists() {
                    files.push(Choice::new("Reveal in Finder", move |_, _, tx| _ = tx.reveal_path(&show)));
                }
                files.push(Choice::new("Copy Path", move |_, _, tx| tx.copy(copy.clone())));
                vec![acts, files]
            }
            Item::Commit(i) => {
                let Some(c) = self.commits.get(i) else { return Vec::new() };
                let hash = || c.hash.clone();
                let last = s.head.as_deref() == Some(&c.hash);
                let (branch, tag, out, pick, back, copy, undo) = (hash(), hash(), hash(), hash(), hash(), hash(), hash());
                let of = short(&c.hash).to_owned();
                let of_tag = of.clone();
                let mut first = vec![
                    Choice::act("New Branch…", move |r| {
                        let why = "The branch starts at this commit, and AB+ switches to it.";
                        r.ask_name(format!("New branch at {of}"), why, "Create Branch", Make::Branch(branch.clone()), "");
                    })
                    .first(),
                ];
                first.push(Choice::act("New Tag…", move |r| {
                    r.ask_name(
                        format!("New tag at {of_tag}"),
                        "The tag is only here until it is pushed in a terminal.",
                        "Create Tag",
                        Make::Tag(tag.clone()),
                        "",
                    );
                }));
                if !last {
                    first.push(Choice::act("Check Out This Commit", move |r| r.act(Op::CheckOut(out.clone()))));
                }
                let mut change = Vec::new();
                // A merge has two parents, and Git would have to be told which one to compare with.
                if c.parents.len() < 2 {
                    if !last && s.branch.is_some() {
                        change.push(Choice::act("Cherry-Pick", move |r| r.act(Op::CherryPick(pick.clone()))).first());
                    }
                    change.push(Choice::act("Revert", move |r| r.act(Op::Revert(back.clone()))).first());
                }
                if last && (s.upstream.is_none() || s.ahead > 0) && s.branch.is_some() && s.doing.is_none() {
                    change.push(Choice::act("Undo Commit", move |r| r.act(Op::Undo(undo.clone()))).first());
                }
                vec![first, change, vec![Choice::new("Copy Hash", move |_, _, tx| tx.copy(copy.clone()))]]
            }
            Item::Branch(i) => {
                let Some(b) = s.branches.get(i) else { return Vec::new() };
                let name = || b.name.clone();
                let (go, from, merge, rename, delete, copy, tree) = (name(), name(), name(), name(), name(), name(), name());
                let elsewhere = s.worktrees.iter().find(|w| !w.here && !b.remote && w.branch.as_deref() == Some(&b.name));
                let mut first = Vec::new();
                match elsewhere {
                    Some(w) => first.push(open_tree("Open Its Worktree", w.path.clone()).first()),
                    None if b.remote => first.push(Choice::act("Switch to It", move |r| r.act(Op::Track(go.clone()))).first()),
                    None if !b.here => first.push(Choice::act("Switch to It", move |r| r.act(Op::Switch(go.clone()))).first()),
                    None => {}
                }
                first.push(
                    Choice::act("New Branch…", move |r| {
                        let why = "AB+ switches to the new branch.";
                        r.ask_name(format!("New branch from {from}"), why, "Create Branch", Make::Branch(from.clone()), "");
                    })
                    .first(),
                );
                let mut change = Vec::new();
                if !b.here && s.branch.is_some() {
                    let into = s.branch.clone().unwrap_or_default();
                    change.push(Choice::act(format!("Merge into {into}"), move |r| r.act(Op::Merge(merge.clone()))).keyed("merge").first());
                }
                if !b.here && elsewhere.is_none() {
                    let short_name = if b.remote { tree.split_once('/').map_or(&*tree, |t| t.1).to_owned() } else { tree };
                    change.push(Choice::act("New Worktree…", move |r| r.ask_worktree(&short_name)));
                }
                if !b.remote {
                    change.push(Choice::act("Rename…", move |r| {
                        r.ask_name(
                            format!("Rename {rename}"),
                            "The branch on the other side keeps its name.",
                            "Rename",
                            Make::Rename(rename.clone()),
                            &rename,
                        );
                    }));
                    if !b.here && elsewhere.is_none() {
                        change.push(
                            Choice::act("Delete…", move |r| {
                                r.ask(Ask::Sure {
                                    title: format!("Delete the branch {delete}?"),
                                    why: "The branch on the other side stays.".into(),
                                    button: "Delete Branch",
                                    op: Op::DeleteBranch { name: delete.clone(), force: false },
                                });
                            })
                            .danger(),
                        );
                    }
                }
                vec![first, change, vec![Choice::new("Copy Name", move |_, _, tx| tx.copy(copy.clone()))]]
            }
            Item::Stash(i) => {
                let Some(t) = s.stashes.get(i).cloned() else { return Vec::new() };
                let (pop, apply, drop) = (t.clone(), t.clone(), t);
                let take = |t: git::Stash, drop: bool| move |r: &mut Repo| r.act(Op::Apply { name: t.name.clone(), hash: t.hash.clone(), drop });
                vec![
                    vec![Choice::act("Restore", take(pop, true)).first(), Choice::act("Restore and Keep Stash", take(apply, false)).first()],
                    vec![
                        Choice::act("Delete…", move |r| {
                            r.ask(Ask::Sure {
                                title: "Delete this stash?".into(),
                                why: format!("\"{}\" and its changes are gone after that.", drop.subject),
                                button: "Delete Stash",
                                op: Op::DropStash { name: drop.name.clone(), hash: drop.hash.clone() },
                            });
                        })
                        .danger()
                        .first(),
                    ],
                ]
            }
            Item::Worktree(i) => {
                let Some(w) = s.worktrees.get(i) else { return Vec::new() };
                let (show, copy, path) = (w.path.clone(), w.path.display().to_string(), w.path.clone());
                if w.gone {
                    return vec![vec![Choice::act("Forget Missing Worktrees", |r| r.act(Op::Prune)).first()]];
                }
                let mut first = Vec::new();
                if !w.here {
                    first.push(open_tree("Open", w.path.clone()).first());
                    let there = w.path.clone();
                    first.push(
                        Choice::new("Open in New Window", move |s, _, tx| {
                            let w = s.open_window(None, crate::window::Place::Beside, tx);
                            s.set_root(w, there.clone());
                            s.open_repo(w, &there);
                        })
                        .first(),
                    );
                }
                let mut change = Vec::new();
                if !w.main && !w.here && w.locked.is_none() {
                    change.push(
                        Choice::act("Remove…", move |r| {
                            r.ask(Ask::Sure {
                                title: format!("Remove the worktree {}?", file_name(&path)),
                                why: "Its folder is deleted for good, with files that Git ignores, such as .env. The branch and its commits stay."
                                    .into(),
                                button: "Remove Worktree",
                                op: Op::RemoveWorktree { path: path.clone(), force: false },
                            });
                        })
                        .danger()
                        .first(),
                    );
                }
                let files = vec![
                    Choice::new("Reveal in Finder", move |_, _, tx| _ = tx.reveal_path(&show)),
                    Choice::new("Copy Path", move |_, _, tx| tx.copy(copy.clone())),
                ];
                vec![first, change, files]
            }
            Item::Title(..) | Item::More => Vec::new(),
        }
    }

    /// Menus and questions, over everything else.
    pub fn over(&self, id: PaneId, k: &Kit, layer: &mut Vec<El>) {
        if let Some((item, at)) = self.acting.menu {
            let mut menu =
                context_menu("repo-menu", el(), Some(at)).label("Actions").on_close(move |s: &mut State| on(s, id, |r| r.acting.menu = None));
            let mut later = false;
            for group in self.choices(item).into_iter().filter(|g| !g.is_empty()) {
                if later {
                    menu = menu.separator();
                }
                later = true;
                for c in group {
                    let does = c.does;
                    menu = menu.item(MenuItem::new(c.name).key(c.key).danger(c.danger).on_select_tx(move |s: &mut State, tx: &mut Tx| {
                        on(s, id, |r| r.acting.menu = None);
                        does(s, id, tx);
                    }));
                }
            }
            let trigger = menu.build(k, layer);
            layer.push(trigger);
        }
        let Some(ask) = &self.acting.ask else { return };
        let close = move |s: &mut State| on(s, id, |r| r.acting.ask = None);
        let cancel = || Button::new("Cancel").variant(ButtonVariant::Neutral).on_press(close).build(k).key("cancel");
        let does = |name: String, variant: ButtonVariant, key: &str, f: fn(&mut Repo)| {
            Button::new(name).variant(variant).on_press(move |s: &mut State| on(s, id, f)).build(k).key(key.to_owned())
        };
        let foot = |buttons: Vec<El>| row().w_full().gap(8.0).center_y().child(el().grow(1.0)).children(buttons);
        let words = |t: &str| text(t).font(k.ty.text_small).color(k.c.text_muted).wrap().w_full();
        let field = |label: &str, edit: &TextEdit, first: bool, of: fn(&mut Repo) -> &mut TextEdit, changed: fn(&mut Repo)| {
            let mut f = TextInput::new(edit)
                .label(label)
                .width(None)
                .on_edit(move |s: &mut State| field_of(s, id, of))
                .on_change(move |s: &mut State, _| on(s, id, changed))
                .on_key_preview(move |s: &mut State, ev: &KeyEvent, _| {
                    let go = ev.key == Key::Enter;
                    if go {
                        on(s, id, Repo::answer);
                    }
                    go
                });
            if first {
                f = f.autofocus();
            }
            col()
                .key(label.to_owned())
                .w_full()
                .gap(5.0)
                .child(text(label).font(k.ty.text_small_medium).color(k.c.text_base).a11y_hidden())
                .child(f.build(k).w_full())
        };
        let dialog = |title: String| Dialog::new(format!("ask-{id}"), title).open(true).width(440.0).fit().body_padded(true).on_close(close);
        let dialog = match ask {
            Ask::Sure { title, why, button, .. } => dialog(title.clone())
                .child(words(why))
                .footer(foot(vec![cancel(), does((*button).into(), ButtonVariant::Danger, "sure", Repo::answer)])),
            Ask::Name { title, why, button, make } => {
                let label = match make {
                    Make::Stash => "What is it? (optional)",
                    Make::Tag(_) => "Tag",
                    _ => "Branch",
                };
                dialog(title.clone())
                    .child(col().w_full().gap(12.0).child(words(why)).child(field(label, &self.acting.name, true, |r| &mut r.acting.name, |_| {})))
                    .footer(foot(vec![cancel(), does((*button).into(), ButtonVariant::Submit, "sure", Repo::answer)]))
            }
            Ask::Worktree => {
                let typed = self.typed();
                let there =
                    self.status.branches.iter().find(|b| b.name == typed || (b.remote && b.name.split_once('/').is_some_and(|x| x.1 == typed)));
                let says = match there {
                    _ if typed.is_empty() => "A second folder with the files of another branch, so that both can be open at once.".into(),
                    Some(b) => format!("The folder gets the files of {}.", b.name),
                    None => format!("{typed} is a new branch. It starts where you are now."),
                };
                dialog("New worktree".into())
                    .child(
                        col()
                            .w_full()
                            .gap(12.0)
                            .child(words(&says))
                            .child(field("Branch", &self.acting.name, true, |r| &mut r.acting.name, Repo::follow_name))
                            .child(field("Folder", &self.acting.place, false, |r| &mut r.acting.place, |r| r.acting.placed = true)),
                    )
                    .footer(foot(vec![cancel(), does("Create Worktree".into(), ButtonVariant::Submit, "sure", Repo::answer)]))
            }
            Ask::Diverged => dialog("Both sides have new commits".into())
                .child(words(
                    "Merge keeps your commits as they are and adds one that joins the two sides. Rebase puts your commits after theirs, \
                     which gives a straight history and new hashes for yours.",
                ))
                .footer(foot(vec![
                    cancel(),
                    does("Rebase".into(), ButtonVariant::Neutral, "rebase", |r| r.act(Op::Pull(Some(Join::Rebase)))),
                    does("Merge".into(), ButtonVariant::Submit, "merge", |r| r.act(Op::Pull(Some(Join::Merge)))),
                ])),
            Ask::Programs { names, skippable, .. } => {
                let mut buttons = vec![cancel()];
                if *skippable {
                    buttons.push(does("Go On Without".into(), ButtonVariant::Neutral, "without", |r| r.programs(false)));
                }
                buttons.push(does("Allow Them".into(), ButtonVariant::Submit, "allow", |r| r.programs(true)));
                let list = col()
                    .w_full()
                    .gap(4.0)
                    .children(names.iter().take(8).map(|n| text(n).font(k.ty.text_small_medium).color(k.c.text_base).truncate().w_full()));
                let more = if *skippable {
                    "Going on without them skips checks that the project may count on."
                } else {
                    "Without them the result would be wrong, so AB+ doesn't go on without."
                };
                dialog("This repository runs programs of its own".into())
                    .child(
                        col()
                            .w_full()
                            .gap(12.0)
                            .child(words(
                                "They come from the folder itself, so allow them only if you trust it. AB+ remembers this for the repository.",
                            ))
                            .child(list)
                            .child(words(more)),
                    )
                    .footer(foot(buttons))
            }
        };
        dialog.build(k, layer);
    }

    fn programs(&mut self, allow: bool) {
        let Some(Ask::Programs { op, .. }) = self.acting.ask.take() else { return };
        if !allow {
            return self.start(op, Programs::Skip);
        }
        match git::allow(&self.root) {
            Ok(()) => self.act(op),
            Err(why) => self.trouble = Some(why),
        }
    }

    /// The button beside the names of the lists.
    pub fn list_button(&self, id: PaneId, k: &Kit) -> Option<El> {
        let button = |name: &str, help: &str, key: &str, f: fn(&mut Repo)| {
            Some(
                Button::new(name).variant(ButtonVariant::Neutral).help(help).on_press(move |s: &mut State| on(s, id, f)).build(k).key(key.to_owned()),
            )
        };
        match self.list {
            List::Changes if !self.status.changes.is_empty() && self.status.head.is_some() && self.status.doing.is_none() => {
                button("Stash…", "Put all changes and new files aside", "stash", |r| {
                    r.ask_name(
                        "Stash all changes".into(),
                        "Changes and new files go aside, and come back from the list of stashes.",
                        "Stash",
                        Make::Stash,
                        "",
                    );
                })
            }
            List::Branches if self.status.head.is_some() => button("New Branch…", "Start a branch where you are now", "new-branch", |r| {
                let why = "It starts where you are now and takes your changes along.";
                r.ask_name("New branch".into(), why, "Create Branch", Make::Branch("HEAD".into()), "");
            }),
            List::Worktrees if self.status.head.is_some() => {
                button("New Worktree…", "Open another branch in a folder of its own", "new-worktree", |r| r.ask_worktree(""))
            }
            List::History => Some(
                Checkbox::new(self.all).label("All branches").on_toggle(move |s: &mut State| on(s, id, Repo::flip_all)).build(k).key("all-branches"),
            ),
            _ => None,
        }
    }
}

type Does = Box<dyn Fn(&mut State, PaneId, &mut Tx)>;

struct Choice {
    name: String,
    key: String,
    danger: bool,
    /// Also a button over the details.
    first: bool,
    does: Does,
}

impl Choice {
    fn new(name: impl Into<String>, does: impl Fn(&mut State, PaneId, &mut Tx) + 'static) -> Choice {
        let name = name.into();
        Choice { key: name.clone(), name, danger: false, first: false, does: Box::new(does) }
    }

    fn act(name: impl Into<String>, does: impl Fn(&mut Repo) + 'static) -> Choice {
        Choice::new(name, move |s, id, _| on(s, id, &does))
    }

    fn keyed(self, key: &str) -> Choice {
        Choice { key: key.into(), ..self }
    }

    fn danger(self) -> Choice {
        Choice { danger: true, ..self }
    }

    fn first(self) -> Choice {
        Choice { first: true, ..self }
    }
}

fn open_tree(name: &str, path: PathBuf) -> Choice {
    Choice::new(name, move |s, _, tx| {
        let w = s.window_of(tx.window_key());
        s.set_root(w, path.clone());
        s.open_repo(w, &path);
    })
}

/// A field, or one that nobody sees when the panel has something else by now.
fn field_of(s: &mut State, id: PaneId, of: fn(&mut Repo) -> &mut TextEdit) -> &mut TextEdit {
    if s.body::<Repo>(id).is_none() {
        return &mut s.no_text;
    }
    of(s.body_mut::<Repo>(id).expect("just seen"))
}

fn message_of(s: &mut State, id: PaneId) -> &mut TextEdit {
    field_of(s, id, |r| &mut r.acting.message)
}

pub fn tree_icon(k: &Kit) -> El {
    crate::side::file_icon(crate::folder_icons::of(std::path::Path::new(""), false), k)
}

pub fn branch_icon(k: &Kit) -> El {
    icon(&BRANCH, 14.0).color(k.c.text_muted).shrink_by(0.0)
}

static PLUS: Icon = Icon {
    name: "ab-stage",
    view: 16.0,
    body: r#"<path d="M8 3.500V12.500M3.500 8H12.500" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" fill="none"/>"#,
};
static MINUS: Icon = Icon {
    name: "ab-unstage",
    view: 16.0,
    body: r#"<path d="M3.500 8H12.500" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" fill="none"/>"#,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_selection_over_both_sides_takes_what_is_between() {
        let patch = "@@ -1,4 +1,4 @@\n a\n-b\n-c\n+x\n+y\n d\n";
        assert_eq!(span(patch, Some((3, 3)), Some((2, 2))), (Some((3, 3)), Some((2, 2))));
        assert_eq!(span(patch, Some((2, 2)), Some((3, 3))), (Some((2, 3)), Some((2, 3))));
        assert_eq!(span(patch, Some((2, 2)), None), (Some((2, 2)), None));
    }
}
