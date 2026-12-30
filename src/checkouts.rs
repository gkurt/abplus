//! The Git repositories on this Mac, as a list in the side panel. Looking for them goes through many folders, so a worker does it at a low
//! priority, only once the list is asked for, and what it finds is kept for the next time.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rune::{El, Icon, Key, KeyEvent, SurfaceFit, Tx, col, el, row, text};
use rune_kit::headless::list_nav::type_select;
use rune_kit::{IconButton, IconButtonVariant, Kit, ScrollBar};

use crate::fileops::{From, grips};
use crate::files::{Kind, id};
use crate::finder::{SKIP, is_bundle, score};
use crate::git::{ago, is_root, origin};
use crate::load::file_name;
use crate::search::Part;
use crate::settings::side_file;
use crate::side::{GAP, Look, PAD, chevron, head, search_button, starts, typed};
use crate::system::{changed, disk, home, own_tool, step_back};
use crate::view::{Fades, count, notice, thousands};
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
pub const PRIVATE: [&str; 6] = ["Desktop", "Documents", "Downloads", "Movies", "Music", "Pictures"];

#[derive(Clone, PartialEq, Debug)]
pub struct Checkout {
    pub path: PathBuf,
    /// The branch, or the start of a commit's hash.
    pub branch: String,
    /// The owner on the website of its origin, such as `github.com/rust-lang`.
    owner: Option<String>,
    /// The repository that this is another worktree of.
    of: Option<PathBuf>,
    /// When Git last did something here, in seconds.
    pub used: i64,
}

#[derive(Default)]
pub struct Checkouts {
    list: Arc<Vec<Checkout>>,
    pub looking: bool,
    looked: Option<Instant>,
    /// The repositories whose other worktrees show.
    unfolded: HashSet<PathBuf>,
}

/// The list for the search page, which can't reach the state.
static KNOWN: Mutex<Vec<Checkout>> = Mutex::new(Vec::new());

/// The repositories whose name, folders, branch or owner have each word of `query`, best first. All of them without one.
pub fn matching(query: &str) -> Vec<Checkout> {
    let list = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    fitting(&list, query)
}

fn fitting(list: &[Checkout], query: &str) -> Vec<Checkout> {
    let words: Vec<String> = query.to_lowercase().split_whitespace().map(str::to_owned).collect();
    let own = home();
    let rank = |c: &Checkout| {
        let folder = c.path.parent().map(|p| id(p.strip_prefix(&own).unwrap_or(p)).to_lowercase()).unwrap_or_default();
        words.iter().try_fold(0, |sum, w| {
            let about = [&folder, &c.branch.to_lowercase(), c.owner.as_deref().unwrap_or_default()].iter().any(|t| t.contains(w.as_str()));
            Some(sum + score(&file_name(&c.path), w).map(|s| s + 50).or(about.then_some(0))?)
        })
    };
    let mut found: Vec<(i32, &Checkout)> = list.iter().filter_map(|c| Some((-rank(c)?, c))).collect();
    // Equal ones stay in the order of the list, which starts with what was used last.
    found.sort_by_key(|f| f.0);
    found.into_iter().map(|f| f.1.clone()).collect()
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
    let used = ["index", "HEAD", "logs/HEAD"].iter().filter_map(|f| fs::metadata(git.join(f)).ok()).map(|m| changed(&m)).max()?;
    let owner = origin(dir).and_then(|page| Some(page.strip_prefix("https://")?.rsplit_once('/')?.0.to_lowercase())).filter(|o| o.contains('/'));
    Some(Checkout { path: dir.to_owned(), branch, owner, of: all.map(Path::to_owned), used })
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
    let here = disk(&root.canonicalize().unwrap_or_else(|_| root.to_owned()));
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
        if disk(&dir) != here {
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

/// Repositories of one owner. The ones whose owner has no other repository here are together, last.
struct Group<'a> {
    /// `None` for those.
    owner: Option<&'a str>,
    repos: Vec<&'a Checkout>,
}

const OTHER: &str = "other";

impl Group<'_> {
    fn key(&self) -> &str {
        self.owner.unwrap_or(OTHER)
    }

    fn name(&self) -> &str {
        self.owner.map_or("Other", |o| o.split_once('/').map_or(o, |x| x.1))
    }
}

/// The groups in the order of the list, which starts with what was used last.
fn groups(list: &[Checkout]) -> Vec<Group<'_>> {
    let mut out: Vec<Group> = Vec::new();
    let mut other = Group { owner: None, repos: Vec::new() };
    let several = |o: &str| list.iter().filter(|c| c.of.is_none() && c.owner.as_deref() == Some(o)).count() > 1;
    for c in list.iter().filter(|c| c.of.is_none()) {
        let owner = c.owner.as_deref().filter(|o| several(o));
        match out.iter_mut().find(|g| owner.is_some() && g.owner == owner) {
            Some(g) => g.repos.push(c),
            None if owner.is_some() => out.push(Group { owner, repos: vec![c] }),
            None => other.repos.push(c),
        }
    }
    if !other.repos.is_empty() {
        out.push(other);
    }
    out
}

/// The picture of an owner on GitHub. It is kept beside the settings for a month.
fn avatar(owner: &str) -> Option<Vec<u8>> {
    const MOST: &str = "1000000";
    let file = side_file("owners")?.join(format!("{owner}.png"));
    let changed = fs::metadata(&file).and_then(|m| m.modified()).ok();
    let fresh = changed.and_then(|t| t.elapsed().ok()).is_some_and(|age| age < Duration::from_secs(30 * 86400));
    if fresh {
        return fs::read(&file).ok();
    }
    let _ = fs::create_dir_all(file.parent()?);
    let new = file.with_extension("new");
    let args = ["-sfL", "--proto", "=https", "--proto-redir", "=https", "--max-redirs", "3", "--max-time", "10", "--max-filesize", MOST, "-o"];
    let got = Command::new(own_tool("curl")).args(args).arg(&new).arg(format!("https://github.com/{owner}.png?size=64")).status();
    if got.is_ok_and(|s| s.success()) {
        let _ = fs::rename(&new, &file);
    }
    fs::read(&file).ok()
}

impl State {
    /// Fetches the pictures that the list needs.
    fn find_avatars(&mut self) {
        let list = self.checkouts.list.clone();
        for owner in groups(&list).iter().filter_map(|g| g.owner?.strip_prefix("github.com/")) {
            let plain = owner.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
            if !plain || self.avatars.contains_key(owner) || side_file("").is_none() {
                continue;
            }
            self.avatars.insert(owner.into(), None);
            let owner = owner.to_owned();
            self.work(move || Done::Avatar { bytes: avatar(&owner).unwrap_or_default(), owner });
        }
    }

    pub fn avatar_arrived(&mut self, owner: String, bytes: &[u8]) {
        if !bytes.is_empty() {
            let image = self.images.load(Arc::<[u8]>::from(bytes));
            self.avatars.insert(owner, Some(image));
        }
    }

    /// Reads the repositories of the list again, without a search. The ones that are gone leave it.
    pub fn check_checkouts(&mut self) {
        if self.checkouts.looking || self.checkouts.list.is_empty() {
            return;
        }
        let known: Vec<PathBuf> = self.checkouts.list.iter().map(|c| c.path.clone()).collect();
        self.work(move || {
            let list = arrange(known);
            store(&list);
            Done::Checkouts { list, whole: false }
        });
    }

    /// Shows the repositories in the side panel, or the files again.
    pub fn show_checkouts(&mut self, w: WinId, on: bool) {
        self.win_mut(w).checkouts = on;
        self.win_mut(w).files.typed = None;
        if on {
            self.look_for_checkouts();
        }
    }

    /// Searches for repositories, unless that was done a short time ago.
    pub fn look_for_checkouts(&mut self) {
        if self.checkouts.looked.is_none_or(|t| t.elapsed() > FRESH) {
            self.find_checkouts();
        } else {
            self.check_checkouts();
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
        KNOWN.lock().unwrap_or_else(|e| e.into_inner()).clone_from(&list);
        self.checkouts.list = Arc::new(list);
        self.find_avatars();
        self.repos_changed();
    }
}

pub fn place(path: &Path) -> String {
    let folder = path.parent().unwrap_or(path);
    folder.strip_prefix(home()).map_or_else(|_| id(folder), |p| if p.as_os_str().is_empty() { "~".into() } else { format!("~/{}", p.display()) })
}

pub fn view(s: &State, w: WinId, look: Look, k: &Kit) -> El {
    let c = &s.checkouts;
    let shown: Vec<Group> = groups(&c.list);
    let mains = c.list.iter().filter(|c| c.of.is_none()).count();
    let say = match (c.looking, mains) {
        (true, _) => "Searching…".into(),
        (_, 1) => "1 repository".into(),
        (_, n) => format!("{} repositories", thousands(n)),
    };
    let line = row()
        .key("line")
        .w_full()
        .h(34.0)
        .pl(PAD * 2.0)
        .pr(PAD)
        .center_y()
        .child(text(say).key("found").font(k.ty.text_xsmall).color(look.muted).grow(1.0).role("status"))
        .child(
            IconButton::new(&AGAIN)
                .variant(IconButtonVariant::Ghost)
                .help("Search again")
                .disabled(c.looking)
                .on_press(|s: &mut State| s.find_checkouts())
                .build(k)
                .key("search-again"),
        )
        .child(search_button(s, w, Part::Repos, k));
    let mut out = col()
        .key("checkouts")
        .label("Repositories")
        .w_full()
        .grow(1.0)
        .min_h(60.0)
        .focusable(true)
        .on_key(move |s: &mut State, ev: &KeyEvent, tx| s.checkouts_key(w, ev, tx))
        .child(head(k).key("checkouts-head").child(line));
    if mains == 0 && !c.looking {
        out = out.child(notice("There are no Git repositories in your home folder.", k));
    }
    let open = s.pane(s.focused(w)).filter(|p| p.viewer() == Some(Viewer::Repo)).and_then(|p| p.path());
    let at = s.win(w).repo_at.as_ref();
    let mark = |c: &Checkout| if at.is_some() { at == Some(&c.path) } else { open == Some(&c.path) };
    let mut rows = Vec::new();
    for g in &shown {
        let closed = s.owner_is_closed(g);
        rows.push(head_of(s, g, g.repos.len(), closed, look, k));
        for x in g.repos.iter().filter(|_| !closed) {
            let all: Vec<_> = trees(&c.list, x).collect();
            let unfolded = c.unfolded.contains(&x.path);
            rows.push(self::line(w, x, mark(x), all.len(), unfolded, look, k));
            rows.extend(all.iter().filter(|_| unfolded).map(|t| self::line(w, t, mark(t), 0, false, look, k)));
        }
    }
    let list = col().key("rows").w_full().px(PAD).pb(PAD).children(rows);
    out = out.child(col().key("checkouts-list").w_full().grow(1.0).min_h(0.0).scrolls().child(list).scroll_bar(k));
    out = out.children(typed(s, w, 40.0, k));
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

/// The other worktrees of a repository.
fn trees<'a>(list: &'a [Checkout], of: &'a Checkout) -> impl Iterator<Item = &'a Checkout> {
    list.iter().filter(|c| c.of.as_ref() == Some(&of.path))
}

impl State {
    fn owner_is_closed(&self, g: &Group) -> bool {
        self.settings.closed_owners.iter().any(|o| o == g.key())
    }

    /// The keys that move through the list. Letters go to the name that starts with them.
    fn checkouts_key(&mut self, w: WinId, ev: &KeyEvent, tx: &mut Tx) -> bool {
        if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt {
            return false;
        }
        let list = self.checkouts.list.clone();
        let mut rows: Vec<&Checkout> = Vec::new();
        for g in groups(&list).iter().filter(|g| !self.owner_is_closed(g)) {
            for c in &g.repos {
                rows.push(c);
                rows.extend(trees(&list, c).filter(|_| self.checkouts.unfolded.contains(&c.path)));
            }
        }
        let names: Vec<String> = rows.iter().map(|c| file_name(&c.path)).collect();
        let open = self.pane(self.focused(w)).filter(|p| p.viewer() == Some(Viewer::Repo)).and_then(|p| p.path()).cloned();
        let at = self.win(w).repo_at.clone().or(open);
        let at = at.and_then(|p| rows.iter().position(|c| c.path == p));
        let last = rows.len().saturating_sub(1);
        let to = match &ev.key {
            Key::Down => at.map_or(0, |i| (i + 1).min(last)),
            Key::Up => at.map_or(last, |i| i.saturating_sub(1)),
            Key::Home => 0,
            Key::End => last,
            Key::Enter => {
                if let Some(c) = at.and_then(|i| rows.get(i)) {
                    self.peek_repo(w, &c.path);
                }
                return at.is_some();
            }
            Key::Escape => return self.win_mut(w).files.typed.take().is_some(),
            Key::Text(t) => {
                let before = self.win(w).files.typed.as_ref().map_or("", |t| &t.text);
                let all = format!("{before}{}", t.to_lowercase());
                self.show_typed(w, all.clone(), starts(names.iter().map(String::as_str), &all));
                match type_select(&all, at, names.len(), |i| &names[i]) {
                    Some(i) => i,
                    None => return true,
                }
            }
            _ => return false,
        };
        let Some(c) = rows.get(to) else { return true };
        tx.scroll_into_view_in("checkouts-list", format!("checkout:{}", c.path.display()));
        self.win_mut(w).repo_at = Some(c.path.clone());
        true
    }
}

/// The row above the repositories of an owner, which folds them.
fn head_of(s: &State, g: &Group, count: usize, closed: bool, look: Look, k: &Kit) -> El {
    let image = g.owner.and_then(|o| s.avatars.get(o.strip_prefix("github.com/")?)?.as_ref()).filter(|i| i.size().is_some());
    let art = match image {
        Some(i) => el().size(18.0, 18.0).clip_rounded(4.0).pixels_fit(i.pixels(), SurfaceFit::Fill),
        None => {
            let letter = if g.owner.is_some() { g.name().chars().next().map_or(String::new(), |c| c.to_uppercase().collect()) } else { "…".into() };
            row().size(18.0, 18.0).center().radius(4.0).fill(look.hover).child(text(letter).font(k.ty.text_xsmall_medium).color(look.muted))
        }
    };
    let key = g.key().to_owned();
    row()
        .key(format!("owner:{key}"))
        .w_full()
        .h(28.0)
        .mt(8.0)
        .mb(2.0)
        .fill(k.c.page)
        .border(1.0, k.c.border_muted)
        .px(PAD)
        .gap(GAP + 2.0)
        .center_y()
        .radius(6.0)
        .hover(look.hover)
        .role("button")
        .label(g.name().to_owned())
        .expanded(!closed)
        .help(g.owner.unwrap_or("One repository from each owner, or without a remote").to_owned())
        .child(art.shrink_by(0.0).a11y_hidden())
        .child(text(g.name().to_owned()).font(k.ty.text_small_medium).color(k.c.text_base).min_w(0.0).truncate_middle())
        .child(text(count.to_string()).font(k.ty.text_xsmall).color(look.muted).shrink_by(0.0))
        .child(el().grow(1.0))
        .child(chevron(!closed, 10.0, look))
        .on_press(move |s: &mut State| {
            let closed = &mut s.settings.closed_owners;
            match closed.iter().position(|o| *o == key) {
                Some(at) => _ = closed.remove(at),
                None => closed.push(key.clone()),
            }
            s.save_settings();
        })
}

/// `more` is how many other worktrees it has.
fn line(w: WinId, c: &Checkout, chosen: bool, more: usize, unfolded: bool, look: Look, k: &Kit) -> El {
    let name = file_name(&c.path);
    let art = if c.of.is_some() { rune::icon(&repo::BRANCH, 16.0).color(look.muted) } else { look.art(icons::of(".gitignore")) };
    let small = |words: String| text(words).font(k.ty.text_xsmall).color(look.muted);
    let (to, root, twice) = (c.path.clone(), c.path.clone(), c.path.clone());
    let files =
        IconButton::new(&FILES).variant(IconButtonVariant::Ghost).help("Show its files").on_press(move |s: &mut State| s.set_root(w, root.clone()));
    let main = c.path.clone();
    let fold = (more > 0).then(|| {
        row()
            .key("worktrees")
            .h(16.0)
            .px(5.0)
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
    let title = row()
        .w_full()
        .gap(6.0)
        .center_y()
        .child(text(name.clone()).key("name").font(k.ty.text_small).color(k.c.text_base).min_w(0.0).truncate_middle())
        .children(fold);
    let about = row()
        .key("about")
        .w_full()
        .gap(8.0)
        .child(small(c.branch.clone()).grow(1.0).min_w(0.0).truncate_middle())
        .child(small(ago(c.used)).nowrap().shrink_by(0.0));
    let words = col().grow(1.0).min_w(0.0).child(title).child(about);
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
        .help(format!("{}/{name}  ·  {}", place(&c.path), c.branch))
        .child(art.shrink_by(0.0))
        .child(words)
        .child(el().shrink_by(0.0).group_opacity(0.0, 1.0).child(files.build(k).key("files")))
        .on_press(move |s: &mut State, tx: &mut Tx| {
            tx.focus("checkouts", false);
            s.win_mut(w).repo_at = None;
            if tx.mods().cmd || tx.mods().alt {
                return s.open_repo(w, &to);
            }
            s.peek_repo(w, &to);
        })
        .on_double_press(move |s: &mut State| {
            s.keep_tab(w);
            s.set_root(w, twice.clone());
        });
    let out = if chosen { out.fill(look.chosen()) } else { out.hover(look.hover) };
    grips(out, w, &c.path, &name, Kind::Folder, From::Checkouts)
}

static AGAIN: Icon = Icon {
    name: "ab-search-again",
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
    fn repositories_are_found_by_name_folder_branch_and_owner() {
        let one = |path: &str, branch: &str, owner: Option<&str>| Checkout {
            path: path.into(),
            branch: branch.into(),
            owner: owner.map(str::to_owned),
            of: None,
            used: 0,
        };
        let list = [
            one("/w/tools/other", "main", Some("github.com/rust-lang")),
            one("/w/rusty", "fix/tools", None),
            one("/w/rust", "main", None),
            one("/x/plain", "main", None),
        ];
        let names = |q: &str| fitting(&list, q).iter().map(|c| file_name(&c.path)).collect::<Vec<_>>();
        assert_eq!(names("rust"), ["rust", "rusty", "other"], "names come before owners");
        assert_eq!(names("tools"), ["other", "rusty"]);
        assert_eq!(names("RUST fix"), ["rusty"]);
        assert_eq!(names("").len(), 4);
        assert!(names("nothing").is_empty());
    }

    #[test]
    fn repositories_are_grouped_by_owner() {
        let one = |name: &str, owner: Option<&str>, of: Option<&str>| Checkout {
            path: name.into(),
            branch: "main".into(),
            owner: owner.map(str::to_owned),
            of: of.map(PathBuf::from),
            used: 0,
        };
        let list = [
            one("a", Some("github.com/x"), None),
            one("a2", Some("github.com/x"), Some("a")),
            one("b", None, None),
            one("c", Some("github.com/y"), None),
            one("d", Some("gitlab.com/z/sub"), None),
            one("e", Some("github.com/y"), None),
        ];
        let all: Vec<_> = groups(&list).iter().map(|g| (g.name().to_owned(), g.repos.iter().map(|c| id(&c.path)).collect::<Vec<_>>())).collect();
        // Worktrees don't count, so x has only one repository.
        assert_eq!(all, [("y".into(), vec!["c".to_owned(), "e".into()]), ("Other".into(), vec!["a".into(), "b".into(), "d".into()])]);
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
