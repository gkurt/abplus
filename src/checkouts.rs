//! The Git repositories on this Mac, as a list in the side panel. Looking for them goes through many folders, so a worker does it at a low
//! priority, only once the list is asked for, and what it finds is kept for the next time.

use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rune::{El, Icon, ScrollSpec, Tx, col, el, row, text};
use rune_kit::{IconButton, IconButtonVariant, Kit, ScrollBar};

use crate::fileops::{From, grips};
use crate::files::{Kind, home, id};
use crate::finder::{SKIP, is_bundle};
use crate::git::{ago, is_root};
use crate::load::file_name;
use crate::settings::side_file;
use crate::side::{GAP, Look, PAD};
use crate::view::{count, notice, thousands};
use crate::viewer::Viewer;
use crate::window::WinId;
use crate::{Done, State, access, icons, repo};

const ROW: f32 = 42.0;
/// The list is looked up again when it is opened after this long.
const FRESH: Duration = Duration::from_secs(600);
const MOST_TIME: Duration = Duration::from_secs(90);
/// What has been found shows this often.
const EVERY: Duration = Duration::from_secs(1);
/// macOS asks before an app may look into these.
const PRIVATE: [&str; 6] = ["Desktop", "Documents", "Downloads", "Movies", "Music", "Pictures"];

#[derive(Clone, PartialEq, Debug)]
pub struct Checkout {
    pub path: PathBuf,
    /// The branch, or the start of a commit's hash.
    branch: String,
    /// The repository that this is another worktree of.
    of: Option<PathBuf>,
    /// When Git last did something here, in seconds.
    used: i64,
}

#[derive(Default)]
pub struct Checkouts {
    list: Arc<Vec<Checkout>>,
    pub looking: bool,
    looked: Option<Instant>,
    /// The repositories whose other worktrees show.
    unfolded: HashSet<PathBuf>,
}

/// Where Git keeps what it knows of `dir`: a folder in it, or the one that a file in it names.
fn git_folder(dir: &Path) -> Option<PathBuf> {
    let git = dir.join(".git");
    if git.is_dir() {
        return Some(git);
    }
    let text = fs::read_to_string(&git).ok()?;
    Some(dir.join(text.strip_prefix("gitdir:")?.trim()))
}

/// What is known of a repository without starting Git. A submodule belongs to its repository, so it is left out.
fn read(dir: &Path) -> Option<Checkout> {
    let git = git_folder(dir)?;
    let inner = dir.join(".git").is_file();
    let all = git.parent().filter(|p| inner && p.ends_with(".git/worktrees")).and_then(|p| p.parent()?.parent());
    if inner && all.is_none() {
        return None;
    }
    let head = fs::read_to_string(git.join("HEAD")).ok()?;
    let head = head.trim();
    let branch = head.strip_prefix("ref: refs/heads/").map_or_else(|| head.chars().take(8).collect(), str::to_owned);
    let used = ["index", "HEAD", "logs/HEAD"].iter().filter_map(|f| fs::metadata(git.join(f)).ok()).map(|m| m.mtime()).max()?;
    Some(Checkout { path: dir.to_owned(), branch, of: all.map(Path::to_owned), used })
}

/// The other worktrees of a repository, which can be anywhere.
fn worktrees(dir: &Path) -> Vec<PathBuf> {
    let list = fs::read_dir(dir.join(".git/worktrees")).into_iter().flatten().flatten();
    list.filter_map(|e| Some(PathBuf::from(fs::read_to_string(e.path().join("gitdir")).ok()?.trim()).parent()?.to_owned())).collect()
}

/// The folders of repositories under `root`, hidden folders and what builds make left out.
fn search(root: &Path, private: bool, mut tell: impl FnMut(&[PathBuf])) -> Vec<PathBuf> {
    let start = Instant::now();
    let (mut told, mut next) = (0, EVERY);
    let own = home();
    let disk = fs::metadata(root).map(|m| m.dev()).ok();
    let (mut out, mut todo) = (Vec::new(), vec![root.to_owned()]);
    while let Some(dir) = todo.pop() {
        if start.elapsed() > MOST_TIME {
            break;
        }
        if start.elapsed() > next && out.len() > told {
            tell(&out);
            (told, next) = (out.len(), start.elapsed() + EVERY);
        }
        // Another disk can be slow or far away.
        if fs::symlink_metadata(&dir).map(|m| m.dev()).ok() != disk {
            continue;
        }
        if is_root(&dir) {
            out.push(dir.clone());
        }
        let at_home = dir == own;
        for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = e.file_name();
            let name = name.to_string_lossy();
            let left_out = name.starts_with('.')
                || SKIP.contains(&&*name)
                || name == "target"
                || (at_home && (name == "Library" || (!private && PRIVATE.contains(&&*name))));
            if !left_out && e.file_type().is_ok_and(|t| t.is_dir()) && !is_bundle(&e.path()) {
                todo.push(e.path());
            }
        }
    }
    out
}

/// Reads what is known of each folder. The ones used last come first, with their worktrees under them.
fn arrange(dirs: impl IntoIterator<Item = PathBuf>) -> Vec<Checkout> {
    let mut seen = HashSet::new();
    let mut todo: Vec<PathBuf> = dirs.into_iter().collect();
    let mut all = Vec::new();
    while let Some(dir) = todo.pop() {
        if !seen.insert(dir.clone()) {
            continue;
        }
        let Some(c) = read(&dir) else { continue };
        todo.extend(c.of.clone());
        if c.of.is_none() {
            todo.extend(worktrees(&dir));
        }
        all.push(c);
    }
    let (mut main, rest): (Vec<_>, Vec<_>) = all.into_iter().partition(|c| c.of.is_none());
    let newest = |c: &Checkout| rest.iter().filter(|r| r.of.as_ref() == Some(&c.path)).map(|r| r.used).chain([c.used]).max();
    main.sort_by(|a, b| newest(b).cmp(&newest(a)).then_with(|| a.path.cmp(&b.path)));
    let mut out = Vec::new();
    for c in main {
        let mut own: Vec<_> = rest.iter().filter(|r| r.of.as_ref() == Some(&c.path)).cloned().collect();
        own.sort_by_key(|c| -c.used);
        out.push(c);
        out.append(&mut own);
    }
    out
}

fn stored() -> Vec<PathBuf> {
    let text = side_file("repositories.txt").and_then(|f| fs::read_to_string(f).ok()).unwrap_or_default();
    text.lines().map(PathBuf::from).collect()
}

fn store(list: &[Checkout]) {
    let Some(f) = side_file("repositories.txt") else { return };
    let lines: Vec<&str> = list.iter().filter_map(|c| c.path.to_str()).filter(|p| !p.contains('\n')).collect();
    let _ = f.parent().map(fs::create_dir_all);
    let _ = fs::write(f, lines.join("\n") + "\n");
}

/// Lets everything else on the Mac go first.
fn step_back() {
    unsafe extern "C" {
        fn pthread_set_qos_class_self_np(class: u32, priority: i32) -> i32;
    }
    const UTILITY: u32 = 0x11;
    // SAFETY: it only changes this thread.
    unsafe { pthread_set_qos_class_self_np(UTILITY, 0) };
}

impl State {
    /// Shows the repositories in the side panel, or the files again.
    pub fn show_checkouts(&mut self, w: WinId, on: bool) {
        self.win_mut(w).checkouts = on;
        if on && self.checkouts.looked.is_none_or(|t| t.elapsed() > FRESH) {
            self.find_checkouts();
        }
    }

    fn find_checkouts(&mut self) {
        if std::mem::replace(&mut self.checkouts.looking, true) {
            return;
        }
        let root = self.win(self.front).files.root.clone();
        let (send, waker) = (self.send.clone(), self.waker.clone());
        self.work(move || {
            // What is known already shows at once, and then what is new.
            let known = stored();
            let show = |found: &[PathBuf]| {
                let list = arrange(known.iter().chain(found).cloned());
                let _ = send.send(Done::Checkouts { list, whole: false });
                waker();
            };
            show(&[]);
            step_back();
            let own = home();
            let mut dirs = search(&own, access::is_full(), show);
            // The person has opened this one, so macOS has asked for it.
            if root != own && root.parent().is_some() {
                dirs.extend(search(&root, true, |_| ()));
            }
            let list = arrange(dirs);
            store(&list);
            Done::Checkouts { list, whole: true }
        });
    }

    pub fn checkouts_found(&mut self, list: Vec<Checkout>, whole: bool) {
        if whole {
            (self.checkouts.looking, self.checkouts.looked) = (false, Some(Instant::now()));
        }
        self.checkouts.list = Arc::new(list);
    }
}

fn place(path: &Path) -> String {
    let folder = path.parent().unwrap_or(path);
    folder.strip_prefix(home()).map_or_else(|_| id(folder), |p| if p.as_os_str().is_empty() { "~".into() } else { format!("~/{}", p.display()) })
}

pub fn view(s: &State, w: WinId, look: Look, k: &Kit) -> El {
    let c = &s.checkouts;
    let needle = s.win(w).files.filter.text.trim().to_lowercase();
    let fits = |c: &&Checkout| needle.is_empty() || id(&c.path).to_lowercase().contains(&needle) || c.branch.to_lowercase().contains(&needle);
    // A search looks at the folded ones too.
    let folded = |x: &Checkout| needle.is_empty() && x.of.as_ref().is_some_and(|of| !c.unfolded.contains(of));
    let shown: Vec<&Checkout> = c.list.iter().filter(fits).filter(|x| !folded(x)).collect();
    let mains = c.list.iter().filter(fits).filter(|c| c.of.is_none()).count();
    let say = match (c.looking, mains) {
        (true, _) => "Looking…".into(),
        (_, 1) => "1 repository".into(),
        (_, n) => format!("{} repositories", thousands(n)),
    };
    let head = row()
        .key("checkouts-head")
        .w_full()
        .h(28.0)
        .pl(PAD * 2.0)
        .pr(PAD)
        .center_y()
        .child(text(say).key("found").font(k.ty.text_xsmall).color(look.muted).grow(1.0).role("status"))
        .child(
            IconButton::new(&LOOK)
                .variant(IconButtonVariant::Ghost)
                .help("Look again")
                .disabled(c.looking)
                .on_press(|s: &mut State| s.find_checkouts())
                .build(k)
                .key("look-again"),
        );
    let mut out = col().key("checkouts").w_full().grow(1.0).min_h(60.0).child(head);
    if shown.is_empty() && !c.looking {
        out = out.child(notice(
            if needle.is_empty() { "There are no Git repositories in your home folder." } else { "No repository has this in its name." },
            k,
        ));
    }
    let open = s.pane(s.focused(w)).filter(|p| p.viewer() == Some(Viewer::Repo)).and_then(|p| p.path());
    let rows = shown.iter().map(|x| {
        let more = c.list.iter().filter(|o| x.of.is_none() && o.of.as_ref() == Some(&x.path)).count();
        line(w, x, open == Some(&x.path), more, c.unfolded.contains(&x.path), look, k)
    });
    let list = col().key("rows").w_full().px(PAD).pb(PAD).children(rows);
    out = out.child(col().key("checkouts-list").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec::default()).child(list).scroll_bar(k));
    if !s.full_access && !c.looking {
        let why = "Desktop, Documents and Downloads are searched once AB+ has full access.";
        out = out.child(
            text(why)
                .key("access")
                .font(k.ty.text_xsmall)
                .color(look.muted)
                .wrap()
                .px(PAD * 2.0)
                .py(4.0)
                .role("button")
                .help("Show the settings")
                .on_press(move |s: &mut State| s.open_settings(w)),
        );
    }
    out
}

/// `more` is how many other worktrees it has.
fn line(w: WinId, c: &Checkout, chosen: bool, more: usize, unfolded: bool, look: Look, k: &Kit) -> El {
    let name = file_name(&c.path);
    let art = if c.of.is_some() { rune::icon(&repo::BRANCH, 16.0).color(look.muted) } else { look.art(icons::of(".gitignore")) };
    let small = |words: String| text(words).font(k.ty.text_xsmall).color(look.muted);
    let words =
        col().grow(1.0).min_w(0.0).child(text(name.clone()).key("name").font(k.ty.text_small).color(k.c.text_base).w_full().truncate_middle()).child(
            row()
                .key("about")
                .w_full()
                .gap(8.0)
                .child(small(c.branch.clone()).grow(1.0).min_w(0.0).truncate_middle())
                .child(small(ago(c.used)).nowrap().shrink_by(0.0)),
        );
    let (to, root, twice) = (c.path.clone(), c.path.clone(), c.path.clone());
    let files =
        IconButton::new(&FILES).variant(IconButtonVariant::Ghost).help("Show its files").on_press(move |s: &mut State| s.set_root(w, root.clone()));
    let main = c.path.clone();
    let fold = (more > 0).then(|| {
        row()
            .key("worktrees")
            .h(20.0)
            .px(6.0)
            .gap(3.0)
            .shrink_by(0.0)
            .center_y()
            .radius(10.0)
            .fill(look.hover)
            .hover(look.chosen())
            .role("button")
            .label(format!("Show {}", count(more, "worktree")))
            .expanded(unfolded)
            .help(count(more, "worktree"))
            .child(rune::icon(&repo::BRANCH, 11.0).color(look.muted))
            .child(small(more.to_string()))
            .on_press(move |s: &mut State| {
                if !s.checkouts.unfolded.remove(&main) {
                    s.checkouts.unfolded.insert(main.clone());
                }
            })
    });
    let out = row()
        .key(format!("checkout:{}", c.path.display()))
        .w_full()
        .h(ROW)
        .pl(if c.of.is_some() { PAD + 22.0 } else { PAD })
        .pr(4.0)
        .gap(GAP + 2.0)
        .center_y()
        .radius(6.0)
        .hover_group()
        .role("button")
        .label(format!("{name}, {}", c.branch))
        .help(format!("{}/{name}  ·  {}. Double-click to see its files", place(&c.path), c.branch))
        .child(art.shrink_by(0.0))
        .child(words)
        .children(fold)
        .child(el().shrink_by(0.0).group_opacity(0.0, 1.0).child(files.build(k).key("files")))
        .on_press(move |s: &mut State, tx: &mut Tx| {
            s.peek_repo(w, &to);
            if tx.mods().cmd {
                s.keep_tab(w);
            }
        })
        .on_double_press(move |s: &mut State| {
            s.keep_tab(w);
            s.set_root(w, twice.clone());
        });
    let out = if chosen { out.fill(look.chosen()) } else { out.hover(look.hover) };
    grips(out, w, &c.path, &name, Kind::Folder, From::Checkouts)
}

static LOOK: Icon = Icon {
    name: "ab-look-again",
    view: 16.0,
    body: r#"<path d="M12.8 6.5A5 5 0 1 0 13 9M13 3.3v3.4H9.6" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
static FILES: Icon = Icon {
    name: "ab-show-files",
    view: 16.0,
    body: r#"<path d="M2 12.5V4A1 1 0 0 1 3 3H6.2L7.7 4.5H13A1 1 0 0 1 14 5.5V12.5A1 1 0 0 1 13 13.5H3A1 1 0 0 1 2 12.5Z" stroke="currentColor" stroke-linejoin="round" fill="none"/>"#,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::Folder;

    #[test]
    fn repositories_and_their_worktrees_are_found() {
        let f = Folder::new(&std::env::temp_dir()).unwrap();
        let at = |p: &str| f.path().join(p);
        let put = |p: &str, text: &str| {
            fs::create_dir_all(at(p).parent().unwrap()).unwrap();
            fs::write(at(p), text).unwrap();
        };
        put("a/one/.git/HEAD", "ref: refs/heads/feature/x\n");
        put("a/one/inner/.git/HEAD", "0123456789abcdef\n");
        // A submodule, and a folder that only looks like a repository.
        put("a/one/sub/.git", "gitdir: ../.git/modules/sub\n");
        put("a/one/.git/modules/sub/HEAD", "ref: refs/heads/main\n");
        put("not/.git/x", "");
        put("node_modules/b/.git/HEAD", "ref: refs/heads/main\n");
        // A worktree in a hidden folder, where nobody looks.
        put(".hidden/tree/.git", &format!("gitdir: {}\n", at("a/one/.git/worktrees/tree").display()));
        put("a/one/.git/worktrees/tree/HEAD", "ref: refs/heads/other\n");
        put("a/one/.git/worktrees/tree/gitdir", &format!("{}\n", at(".hidden/tree/.git").display()));
        put("a/one/.git/worktrees/lost/gitdir", "/nowhere/.git\n");

        let found = arrange(search(f.path(), true, |_| ()));
        let all: Vec<_> = found.iter().map(|c| (file_name(&c.path), &*c.branch, c.of.is_some())).collect();
        assert_eq!(all.len(), 3, "{all:?}");
        assert!(all.contains(&("inner".into(), "01234567", false)));
        let one = all.iter().position(|c| c.0 == "one").unwrap();
        assert_eq!(all[one..one + 2], [("one".into(), "feature/x", false), ("tree".into(), "other", true)]);
    }

    #[test]
    #[ignore = "timing"]
    fn speed() {
        for slow in [false, true] {
            if slow {
                step_back();
            }
            let start = Instant::now();
            let dirs = search(&home(), false, |_| ());
            let found = start.elapsed();
            println!("low priority: {slow}, {} folders in {found:?}, read in {:?}", dirs.len(), {
                arrange(dirs.clone());
                start.elapsed() - found
            });
        }
    }
}
