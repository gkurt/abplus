//! The folder tree in the side panel. Folders are read by a worker when they are opened.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use rune_kit::headless::tree::TreeState;
use rune_kit::natural_cmp;

use crate::git;
use crate::load::file_name;
use crate::system::{HIDDEN, IS_MACOS, changed, empties, flags, home};

/// More folders than this never share a row, so a link to its own folder can't go on forever.
const CHAIN: usize = 16;
/// How far back one can go.
pub const REMEMBERED: usize = 50;

pub struct Entry {
    pub path: PathBuf,
    /// What the row says: `a / b / c` when each folder holds only the next.
    pub name: String,
    /// The folders that share the row, or the one file or folder that it is.
    pub parts: Vec<Part>,
    pub dir: bool,
    /// It shows nothing.
    pub empty: bool,
    /// It has no hidden files either.
    pub bare: bool,
    /// The repository in the row.
    pub repo: Option<PathBuf>,
    /// Why the folder could not be read.
    pub error: Option<String>,
}

#[derive(Clone)]
pub struct Part {
    pub path: PathBuf,
    pub name: String,
    pub hidden: bool,
}

/// What a folder holds, and what can be known about it without opening it.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Item {
    pub name: String,
    pub dir: bool,
    pub hidden: bool,
    /// A folder with nothing in it, hidden files included.
    pub empty: bool,
    /// A folder that is a Git repository.
    pub repo: bool,
    /// When it was changed, in seconds.
    pub changed: i64,
}

/// Rows that are being selected by dragging from an icon.
pub struct Sweep {
    from: String,
    /// What was selected already and stays, with Cmd or Shift.
    before: Vec<String>,
}

/// What a favorite is on disk.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    File,
    Folder,
    Missing,
}

/// Letters typed in a list to go to a name.
pub struct Typed {
    pub text: String,
    /// Which of the names that start with them is chosen, and how many there are. `None` when there are none.
    pub place: Option<(usize, usize)>,
    pub ticket: u64,
}

pub struct Files {
    pub root: PathBuf,
    pub tree: TreeState,
    /// What each row of `tree` is, in the order they went in.
    pub entries: Vec<Entry>,
    /// What each folder that has been read holds.
    listed: BTreeMap<PathBuf, Vec<Item>>,
    /// Folders that could not be read, and why.
    failed: HashMap<PathBuf, String>,
    /// The folders that share a row, each with the last one, which names the row.
    joined: HashMap<PathBuf, PathBuf>,
    /// Folders that were opened by themselves, so they have a row of their own while they are open.
    apart: HashSet<PathBuf>,
    pub error: Option<String>,
    /// The open file, to show once its folders have been read.
    target: Option<PathBuf>,
    /// A row to scroll to.
    pub found: Option<String>,
    /// The first name of the path above the tree, after a click on one of them.
    pub shown_from: Option<PathBuf>,
    /// The menu of enclosing folders is open.
    pub places: bool,
    /// The roots before this one, the last one at the end.
    pub before: Vec<PathBuf>,
    /// What is being typed to go to a name, for as long as it shows.
    pub typed: Option<Typed>,
    pub sweep: Option<Sweep>,
    /// The preview that the arrow keys have asked for.
    pub preview: Option<u64>,
    /// The favorites are folded.
    pub folded: bool,
    /// Where a dragged file would go in the favorites.
    pub drop_at: Option<usize>,
    /// What each favorite is, as far as a worker has looked.
    pub kinds: HashMap<PathBuf, Kind>,
}

/// The files and folders in `dir`, folders first. Bundles such as `.app` count as files.
pub fn list(dir: &Path, hidden: bool) -> Result<Vec<Item>, String> {
    let paths: Vec<PathBuf> = fs::read_dir(dir).map_err(|e| e.to_string())?.filter_map(|e| Some(e.ok()?.path())).collect();
    let is_empty = empties(dir, paths.len());
    let private = is_private(dir);
    let mut out: Vec<Item> = paths
        .into_iter()
        .filter_map(|path| {
            let name = file_name(&path);
            let dotted = name.starts_with('.');
            if dotted && !hidden {
                return None;
            }
            let about = fs::metadata(&path).ok();
            let is_dir = about.as_ref().is_some_and(fs::Metadata::is_dir);
            let flags = fs::symlink_metadata(&path).map_or(0, |m| flags(&m));
            let when = about.as_ref().map_or(0, changed);
            let empty = is_dir && about.is_some_and(|m| is_empty(&path, &m));
            let repo = is_dir && !empty && !private && git::is_root(&path);
            Some(Item { name, dir: is_dir, hidden: dotted || flags & HIDDEN != 0, empty, repo, changed: when })
        })
        .collect();
    out.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| natural_cmp(&a.name, &b.name)));
    Ok(out)
}

/// Whether macOS asks the person before an app may look into the folders in `dir`. Only opening one of them should bring that up.
fn is_private(dir: &Path) -> bool {
    IS_MACOS && (dir == home() || dir.starts_with(home().join("Library")) || dir == Path::new("/Volumes"))
}

/// What a path is now. Slow on a network volume, so a worker asks.
pub fn kind(path: &Path) -> Kind {
    match fs::metadata(path) {
        Ok(m) if m.is_dir() => Kind::Folder,
        Ok(_) => Kind::File,
        Err(_) => Kind::Missing,
    }
}

/// Puts `path` before favorite `at`, or moves it there.
pub fn place(favorites: &mut Vec<PathBuf>, path: &Path, at: usize) {
    let before = favorites.iter().take(at).filter(|f| *f == path).count();
    favorites.retain(|f| f != path);
    favorites.insert((at - before).min(favorites.len()), path.to_owned());
}

impl Files {
    pub fn new(root: PathBuf) -> Files {
        let mut tree = TreeState::new();
        tree.set_key("files".into());
        tree.set_multi(true);
        Files {
            root,
            tree,
            entries: Vec::new(),
            listed: BTreeMap::new(),
            failed: HashMap::new(),
            joined: HashMap::new(),
            apart: HashSet::new(),
            error: None,
            target: None,
            found: None,
            places: false,
            before: Vec::new(),
            typed: None,
            sweep: None,
            preview: None,
            shown_from: None,
            folded: false,
            drop_at: None,
            kinds: HashMap::new(),
        }
    }

    /// Starts over at `root`. The caller reads it.
    pub fn set_root(&mut self, root: PathBuf) {
        let mut before = std::mem::take(&mut self.before);
        if self.root != root {
            before.push(self.root.clone());
            let old = before.len().saturating_sub(REMEMBERED);
            before.drain(..old);
        }
        *self = Files { before, folded: self.folded, kinds: std::mem::take(&mut self.kinds), ..Files::new(root) };
    }

    pub fn entry(&self, id: &str) -> Option<&Entry> {
        self.entries.get(self.tree.index_of(id)?)
    }

    /// What is selected and shows, from top to bottom.
    pub fn picked(&self) -> Vec<PathBuf> {
        let shows = |id: &&str| self.tree.visible_row(id).is_some();
        self.tree.selected().filter(shows).map(PathBuf::from).collect()
    }

    /// Leaves one row selected, the one that the keys are at. Returns whether there were several.
    pub fn pick_one(&mut self) -> bool {
        let several = self.tree.selected().nth(1).is_some();
        if let Some(at) = self.tree.cursor().map(str::to_owned).filter(|_| several) {
            self.tree.select(&at);
        }
        several
    }

    /// Begins to select rows from one on.
    pub fn sweep_from(&mut self, row: usize, adds: bool) {
        let Some(from) = self.tree.visible_id(row).map(str::to_owned) else { return };
        let before = if adds { self.tree.selected().map(str::to_owned).collect() } else { Vec::new() };
        self.sweep = Some(Sweep { from, before });
        self.sweep_to(row);
    }

    /// Selects what is between the first row and this one. Returns the row, which can be the last one there is.
    pub fn sweep_to(&mut self, row: usize) -> Option<String> {
        let last = self.tree.visible_len().checked_sub(1)?;
        let sweep = self.sweep.as_ref()?;
        let (from, to) = (self.tree.visible_row(&sweep.from)?, row.min(last));
        let mut ids = sweep.before.clone();
        ids.extend((from.min(to)..=from.max(to)).filter_map(|i| self.tree.visible_id(i)).map(str::to_owned));
        self.tree.clear_selection();
        ids.iter().for_each(|i| self.tree.set_selected(i, true));
        // The keys go on from here.
        let to = self.tree.visible_id(to)?.to_owned();
        self.tree.set_selected(&to, true);
        Some(to)
    }

    /// The folders whose rows a row is in, from the nearest.
    pub fn above<'a>(&'a self, path: &'a Path) -> impl Iterator<Item = &'a Path> {
        path.ancestors().skip(1).take_while(|p| *p != self.root).filter(|p| self.entry(&id(p)).is_some())
    }

    /// The folder whose row stands for `dir`.
    pub fn row_of<'a>(&'a self, dir: &'a Path) -> &'a Path {
        self.joined.get(dir).map_or(dir, PathBuf::as_path)
    }

    fn is_open(&self, dir: &Path) -> bool {
        dir == self.root || self.tree.is_expanded(&id(self.row_of(dir)))
    }

    /// The root and every open folder, to read again.
    pub fn open_folders(&self) -> Vec<PathBuf> {
        let mut out: Vec<_> = self.listed.keys().filter(|d| self.is_open(d)).cloned().collect();
        if out.is_empty() {
            out.push(self.root.clone());
        }
        out
    }

    /// The folders that share the row of `dir`, `dir` included.
    pub fn joined(&self, dir: &Path) -> Vec<PathBuf> {
        let mut out: Vec<_> = self.joined.iter().filter(|(d, row)| *row == dir && *d != dir).map(|(d, _)| d.clone()).collect();
        out.push(dir.to_owned());
        out
    }

    pub fn is_listed(&self, dir: &Path) -> bool {
        self.listed.contains_key(dir)
    }

    /// Takes in what a worker read. Returns the next folder to read, for the target or for a row that folders share.
    pub fn arrived(&mut self, dir: PathBuf, result: Result<Vec<Item>, String>) -> Option<PathBuf> {
        if !dir.starts_with(&self.root) {
            return None;
        }
        let (entries, error) = match result {
            Ok(entries) => (entries, None),
            Err(e) => (Vec::new(), Some(e)),
        };
        if dir == self.root {
            self.error = error.clone();
        }
        // A root that went away keeps showing what it had, under the error.
        let keep = dir == self.root && error.is_some() && self.is_listed(&dir);
        let failed = self.failed.get(&dir) != error.as_ref();
        if !keep && (failed || self.listed.get(&dir) != Some(&entries)) {
            match error {
                Some(e) => self.failed.insert(dir.clone(), e),
                None => self.failed.remove(&dir),
            };
            self.listed.insert(dir.clone(), entries);
            self.rebuild();
        }
        let row = self.row_of(&dir);
        let shared = (self.is_open(&dir) && !self.is_listed(row)).then(|| row.to_owned());
        // The other folder that is wanted is being read already.
        if self.target.as_ref().is_some_and(|t| t.starts_with(&dir)) { self.advance().or(shared) } else { shared.or_else(|| self.advance()) }
    }

    /// Shows `file` in the tree. Returns a folder that has to be read first.
    pub fn reveal(&mut self, file: &Path) -> Option<PathBuf> {
        self.target = Some(file.to_owned());
        self.advance()
    }

    fn advance(&mut self) -> Option<PathBuf> {
        let target = self.target.clone()?;
        let Ok(inside) = target.strip_prefix(&self.root) else {
            self.target = None;
            return None;
        };
        let mut dir = self.root.clone();
        for part in inside.parent().into_iter().flat_map(Path::components) {
            if !self.is_listed(&dir) {
                return Some(dir);
            }
            dir.push(part);
            let row = id(self.row_of(&dir));
            self.tree.set_expanded(&row, true);
        }
        if !self.is_listed(&dir) {
            return Some(dir);
        }
        // A hidden file has no row.
        let row = id(self.row_of(&target));
        self.tree.clear_selection();
        self.tree.select(&row);
        self.found = Some(row);
        self.target = None;
        None
    }

    /// Opens one of the folders that share a row, which gives it a row of its own.
    pub fn open_apart(&mut self, dir: &Path) {
        self.apart.insert(dir.to_owned());
        self.rebuild();
        self.tree.set_expanded(&id(dir), true);
        self.tree.select(&id(dir));
    }

    /// A row was closed. Folders that were apart share a row again.
    pub fn closed(&mut self, dir: &Path) {
        if !self.apart.remove(dir) {
            return;
        }
        self.rebuild();
        let row = id(self.row_of(dir));
        self.tree.set_expanded(&row, false);
        self.tree.select(&row);
    }

    fn rebuild(&mut self) {
        let mut open: HashSet<PathBuf> =
            self.entries.iter().filter(|e| e.dir && self.tree.is_expanded(&id(&e.path))).map(|e| e.path.clone()).collect();
        open.extend(self.joined.iter().filter(|(_, row)| open.contains(*row)).map(|(d, _)| d.clone()).collect::<Vec<_>>());
        let chosen = self.tree.cursor().map(PathBuf::from);
        let picked: Vec<String> = self.tree.selected().map(str::to_owned).collect();
        self.tree.clear();
        self.entries.clear();
        self.joined.clear();
        let mut todo = vec![self.root.clone()];
        // A parent has to go in before what it holds.
        while let Some(dir) = todo.pop() {
            let parent = (dir != self.root).then(|| id(&dir));
            for item in self.listed.get(&dir).into_iter().flatten() {
                let part = |item: &Item, path: &Path| Part { path: path.to_owned(), name: item.name.clone(), hidden: item.hidden };
                let (mut path, mut last) = (dir.join(&item.name), item);
                let mut parts = vec![part(item, &path)];
                let mut repo = item.repo.then(|| path.clone());
                while let (true, Some([only]), true) = (item.dir, self.listed.get(&path).map(Vec::as_slice), parts.len() <= CHAIN) {
                    if !only.dir || self.apart.contains(&path) {
                        break;
                    }
                    path.push(&only.name);
                    parts.push(part(only, &path));
                    last = only;
                    repo = if only.repo { Some(path.clone()) } else { repo };
                }
                let key = id(&path);
                let shared: Vec<PathBuf> = parts[..parts.len() - 1].iter().map(|p| p.path.clone()).collect();
                self.tree.insert(parent.as_deref(), key.clone(), item.dir);
                let held = self.listed.get(&path);
                if item.dir {
                    self.tree.set_expanded(&key, open.contains(&path) || shared.iter().any(|d| open.contains(d)));
                    if held.is_some() {
                        todo.push(path.clone());
                    }
                }
                self.joined.extend(shared.into_iter().map(|d| (d, path.clone())));
                let error = self.failed.get(&path).cloned();
                self.entries.push(Entry {
                    name: parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(" / "),
                    empty: item.dir && error.is_none() && held.map_or(last.empty, Vec::is_empty),
                    bare: last.empty,
                    error,
                    parts,
                    path,
                    dir: item.dir,
                    repo,
                });
            }
        }
        if let Some(c) = chosen {
            let row = id(self.row_of(&c));
            self.tree.select(&row);
            if picked.len() > 1 {
                self.tree.clear_selection();
                picked.iter().chain([&row]).filter(|i| **i != row || picked.contains(&row)).for_each(|i| self.tree.set_selected(i, true));
            }
        }
    }
}

/// Without what is in one of the others, which goes where that goes.
pub fn outermost(paths: &[PathBuf]) -> Vec<PathBuf> {
    let all: HashSet<&Path> = paths.iter().map(PathBuf::as_path).collect();
    paths.iter().filter(|p| !p.ancestors().skip(1).any(|a| all.contains(a))).cloned().collect()
}

pub fn id(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use std::env;

    use super::*;

    fn names(files: &Files) -> Vec<&str> {
        (0..files.tree.visible_len()).map(|i| files.entries[files.tree.row(i).unwrap().0].name.as_str()).collect()
    }

    /// Opens a folder's row and reads what that asks for.
    #[cfg(unix)]
    fn open(files: &mut Files, dir: &Path) -> usize {
        files.tree.set_expanded(&id(dir), true);
        let (mut next, mut read) = (Some(dir.to_owned()), 0);
        while let Some(d) = next {
            read += 1;
            next = files.arrived(d.clone(), list(&d, false));
        }
        read
    }

    #[cfg(unix)]
    #[test]
    fn folders_that_hold_one_folder_share_a_row() {
        let root = env::temp_dir().join(format!("abplus-chain-{}", std::process::id()));
        fs::create_dir_all(root.join("a/b/c/d")).unwrap();
        fs::create_dir_all(root.join("z")).unwrap();
        fs::write(root.join("a/b/c/x.txt"), "").unwrap();
        std::os::unix::fs::symlink(root.join("z"), root.join("z/again")).unwrap();
        let mut files = Files::new(root.clone());
        files.arrived(root.clone(), list(&root, false));
        assert_eq!(names(&files), ["a", "z"]);

        assert_eq!(open(&mut files, &root.join("a")), 3);
        assert_eq!(names(&files), ["a / b / c", "d", "x.txt", "z"]);
        assert_eq!(files.open_folders().len(), 4);
        assert_eq!(files.joined(&root.join("a/b/c")).len(), 3);
        assert_eq!(files.above(&root.join("a/b/c/x.txt")).collect::<Vec<_>>(), [root.join("a/b/c")]);
        assert_eq!(files.above(&root.join("z")).count(), 0);

        // The open file is found through a shared row.
        files.tree.set_expanded(&id(&root.join("a/b/c")), false);
        assert_eq!(files.reveal(&root.join("a/b/c/x.txt")), None);
        assert_eq!(files.tree.cursor(), Some(&*id(&root.join("a/b/c/x.txt"))));
        assert_eq!(names(&files).len(), 4);

        // A second file splits the row, and what was open stays open.
        fs::write(root.join("a/y.txt"), "").unwrap();
        files.arrived(root.join("a"), list(&root.join("a"), false));
        assert_eq!(names(&files), ["a", "b / c", "d", "x.txt", "y.txt", "z"]);

        // Each folder of a shared row can be opened by itself, and closing it puts the row back.
        fs::remove_file(root.join("a/y.txt")).unwrap();
        files.arrived(root.join("a"), list(&root.join("a"), false));
        files.tree.set_expanded(&id(&root.join("a/b/c")), false);
        files.open_apart(&root.join("a"));
        assert_eq!(names(&files), ["a", "b / c", "z"]);
        files.open_apart(&root.join("a/b"));
        assert_eq!(names(&files), ["a", "b", "c", "z"]);
        assert_eq!(files.above(&root.join("a/b/c")).collect::<Vec<_>>(), [root.join("a/b"), root.join("a")]);
        files.closed(&root.join("a/b"));
        assert_eq!(names(&files), ["a", "b / c", "z"]);
        files.tree.set_expanded(&id(&root.join("a/b/c")), true);
        files.tree.set_expanded(&id(&root.join("a")), false);
        files.closed(&root.join("a"));
        assert_eq!(names(&files), ["a / b / c", "z"]);
        fs::write(root.join("a/y.txt"), "").unwrap();
        files.arrived(root.join("a"), list(&root.join("a"), false));

        files.arrived(root.clone(), Ok(vec![Item { name: "a".into(), dir: true, ..Default::default() }]));
        assert_eq!(names(&files), ["a"]);

        // A link to its own folder ends.
        files.arrived(root.clone(), list(&root, false));
        assert!(open(&mut files, &root.join("z")) <= CHAIN + 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_list_says_what_is_hidden_empty_or_a_repository() {
        let f = crate::convert::Folder::new(&env::temp_dir()).unwrap();
        for d in ["empty", "full", ".dots", "repo/.git", "fake/.git"] {
            fs::create_dir_all(f.path().join(d)).unwrap();
        }
        for name in ["full/.x", "repo/.git/HEAD", ".dots/a", "plain.txt"] {
            fs::write(f.path().join(name), "").unwrap();
        }
        let all = list(f.path(), true).unwrap();
        let which = |of: fn(&Item) -> bool| all.iter().filter(|i| of(i)).map(|i| i.name.as_str()).collect::<Vec<_>>();
        assert_eq!(which(|i| i.hidden), [".dots"]);
        assert_eq!(which(|i| i.empty), ["empty"]);
        assert_eq!(which(|i| i.repo), ["repo"]);
        assert_eq!(list(f.path(), false).unwrap().len(), 5);
        assert_eq!(list(&home(), false).unwrap().iter().filter(|i| i.repo).count(), 0, "macOS would ask");
    }

    #[test]
    fn a_drag_from_an_icon_selects_what_it_passes() {
        let dir = Path::new("/x");
        let mut f = Files::new(dir.into());
        let item = |name: &str| Item { name: name.into(), ..Item::default() };
        let names = |f: &Files| f.picked().iter().map(|p| file_name(p)).collect::<String>();
        f.arrived(dir.into(), Ok("abcde".chars().map(|c| item(&c.to_string())).collect()));
        f.sweep_from(1, false);
        assert_eq!(names(&f), "b");
        f.sweep_to(3);
        assert_eq!(names(&f), "bcd");
        // Going back takes rows out again, and past the first one it goes the other way.
        f.sweep_to(0);
        assert_eq!((names(&f), f.tree.cursor()), ("ab".into(), Some("/x/a")));
        f.sweep_from(3, true);
        assert_eq!(f.sweep_to(99).as_deref(), Some("/x/e"));
        assert_eq!(names(&f), "abde");
        // Reading the folder again keeps it, without what is gone.
        f.arrived(dir.into(), Ok("abcd".chars().map(|c| item(&c.to_string())).collect()));
        assert_eq!(names(&f), "abd");
        f.tree.select("/x/c");
        assert!(!f.pick_one() && names(&f) == "c");
        f.tree.select_range("/x/a");
        assert!(f.pick_one() && names(&f) == "a");
    }

    #[test]
    fn what_is_in_a_selected_folder_goes_with_it() {
        let all = ["/x/a", "/x/a/b/c", "/x/ab", "/x/d"].map(PathBuf::from);
        assert_eq!(outermost(&all), ["/x/a", "/x/ab", "/x/d"].map(PathBuf::from));
    }

    #[test]
    fn favorites_go_where_they_are_dropped() {
        let mut list: Vec<PathBuf> = ["a", "b", "c"].map(PathBuf::from).into();
        let mut go = |path: &str, at| {
            place(&mut list, Path::new(path), at);
            list.iter().map(|p| p.to_string_lossy().into_owned()).collect::<String>()
        };
        assert_eq!(go("a", 2), "bac");
        assert_eq!(go("c", 0), "cba");
        assert_eq!(go("b", 1), "cba");
        assert_eq!(go("b", 2), "cba");
        assert_eq!(go("d", 9), "cbad");
    }

    #[test]
    fn a_file_deep_in_the_tree_is_found_one_folder_at_a_time() {
        let root = env::temp_dir().join(format!("abplus-tree-{}", std::process::id()));
        fs::create_dir_all(root.join("a/b")).unwrap();
        for f in ["a/b/x.csv", "a/2.txt", "a/10.txt", ".hidden", "z.txt"] {
            fs::write(root.join(f), "").unwrap();
        }
        let mut files = Files::new(root.clone());
        let mut next = files.reveal(&root.join("a/b/x.csv"));
        let mut read = 0;
        while let Some(dir) = next {
            read += 1;
            assert!(read < 9);
            next = files.arrived(dir.clone(), list(&dir, false));
        }
        assert_eq!(read, 3);
        assert_eq!(files.tree.cursor(), Some(&*id(&root.join("a/b/x.csv"))));
        let names = names(&files);
        assert_eq!(names, ["a", "b", "x.csv", "2.txt", "10.txt", "z.txt"]);

        // Reading a changed folder again keeps what was open.
        fs::write(root.join("new.txt"), "").unwrap();
        files.arrived(root.clone(), list(&root, true));
        assert_eq!(files.tree.visible_len(), 8);
        fs::remove_dir_all(root).unwrap();
    }
}
