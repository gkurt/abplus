//! The folder tree in the side panel. Folders are read by a worker when they are opened.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::{env, fs};

use rune::{PointerPress, TextEdit};
use rune_kit::headless::tree::TreeState;
use rune_kit::natural_cmp;

use crate::load::file_name;

/// More folders than this never share a row, so a link to its own folder can't go on forever.
const CHAIN: usize = 16;

pub struct Entry {
    pub path: PathBuf,
    /// What the row says: `a / b / c` when each folder holds only the next.
    pub name: String,
    pub dir: bool,
    /// Why the folder could not be read.
    pub error: Option<String>,
}

/// What a favorite is on disk.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    File,
    Folder,
    Missing,
}

/// The menu of a row.
pub struct RowMenu {
    pub path: PathBuf,
    pub kind: Kind,
    /// It was asked for in the favorites.
    pub favorite: bool,
    pub at: PointerPress,
}

pub struct Files {
    pub root: PathBuf,
    pub tree: TreeState,
    /// What each row of `tree` is, in the order they went in.
    pub entries: Vec<Entry>,
    /// What each folder that has been read holds.
    listed: BTreeMap<PathBuf, Vec<(String, bool)>>,
    /// Folders that could not be read, and why.
    failed: HashMap<PathBuf, String>,
    /// The folders that share a row, each with the last one, which names the row.
    joined: HashMap<PathBuf, PathBuf>,
    pub error: Option<String>,
    /// The open file, to show once its folders have been read.
    target: Option<PathBuf>,
    /// A row to scroll to.
    pub found: Option<String>,
    /// Shows only the names that hold this.
    pub filter: TextEdit,
    pub menu: Option<RowMenu>,
    /// The menu of enclosing folders is open.
    pub places: bool,
    /// The favorites are folded.
    pub folded: bool,
    /// Where a dragged file would go in the favorites.
    pub drop_at: Option<usize>,
    /// What each favorite is, as far as a worker has looked.
    pub kinds: HashMap<PathBuf, Kind>,
}

pub fn home() -> PathBuf {
    env::var_os("HOME").map_or_else(|| "/".into(), PathBuf::from)
}

/// The files and folders in `dir`, folders first. Bundles such as `.app` count as files.
pub fn list(dir: &Path, hidden: bool) -> Result<Vec<(String, bool)>, String> {
    let mut out: Vec<(String, bool)> = fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .filter_map(|e| {
            let path = e.ok()?.path();
            let name = file_name(&path);
            (hidden || !name.starts_with('.')).then(|| (name, path.is_dir()))
        })
        .collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| natural_cmp(&a.0, &b.0)));
    Ok(out)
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
        Files {
            root,
            tree,
            entries: Vec::new(),
            listed: BTreeMap::new(),
            failed: HashMap::new(),
            joined: HashMap::new(),
            error: None,
            target: None,
            found: None,
            filter: TextEdit::new(""),
            menu: None,
            places: false,
            folded: false,
            drop_at: None,
            kinds: HashMap::new(),
        }
    }

    /// Starts over at `root`. The caller reads it.
    pub fn set_root(&mut self, root: PathBuf) {
        *self = Files { folded: self.folded, kinds: std::mem::take(&mut self.kinds), ..Files::new(root) };
    }

    pub fn entry(&self, id: &str) -> Option<&Entry> {
        self.entries.get(self.tree.index_of(id)?)
    }

    /// The folder whose row stands for `dir`.
    fn row_of<'a>(&'a self, dir: &'a Path) -> &'a Path {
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
    pub fn arrived(&mut self, dir: PathBuf, result: Result<Vec<(String, bool)>, String>) -> Option<PathBuf> {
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
        self.tree.clear_selection();
        self.tree.select(&id(&target));
        self.found = Some(id(&target));
        self.target = None;
        None
    }

    fn rebuild(&mut self) {
        // While a filter is on, folders that lead to a match only look open.
        self.tree.clear_filter();
        let mut open: HashSet<PathBuf> =
            self.entries.iter().filter(|e| e.dir && self.tree.is_expanded(&id(&e.path))).map(|e| e.path.clone()).collect();
        open.extend(self.joined.iter().filter(|(_, row)| open.contains(*row)).map(|(d, _)| d.clone()).collect::<Vec<_>>());
        let chosen = self.tree.cursor().map(PathBuf::from);
        self.tree.clear();
        self.entries.clear();
        self.joined.clear();
        let mut todo = vec![self.root.clone()];
        // A parent has to go in before what it holds.
        while let Some(dir) = todo.pop() {
            let parent = (dir != self.root).then(|| id(&dir));
            for (name, is_dir) in self.listed.get(&dir).into_iter().flatten() {
                let (mut path, mut name) = (dir.join(name), name.clone());
                let mut shared = Vec::new();
                while let (true, Some([(only, true)]), true) = (*is_dir, self.listed.get(&path).map(Vec::as_slice), shared.len() < CHAIN) {
                    shared.push(path.clone());
                    path.push(only);
                    name += &format!(" / {only}");
                }
                let key = id(&path);
                self.tree.insert(parent.as_deref(), key.clone(), *is_dir);
                if *is_dir {
                    self.tree.set_expanded(&key, open.contains(&path) || shared.iter().any(|d| open.contains(d)));
                    if self.listed.contains_key(&path) {
                        todo.push(path.clone());
                    }
                }
                self.joined.extend(shared.into_iter().map(|d| (d, path.clone())));
                self.entries.push(Entry { error: self.failed.get(&path).cloned(), path, name, dir: *is_dir });
            }
        }
        if let Some(c) = chosen {
            let row = id(self.row_of(&c));
            self.tree.select(&row);
        }
        self.apply_filter();
    }

    /// Shows what the filter field asks for, among the names that have been read.
    pub fn apply_filter(&mut self) {
        let needle = self.filter.text.trim().to_lowercase();
        if needle.is_empty() {
            self.tree.clear_filter();
        } else {
            let entries = &self.entries;
            self.tree.filter(&|i| entries[i].name.to_lowercase().contains(&needle));
        }
    }
}

pub fn id(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(files: &Files) -> Vec<&str> {
        (0..files.tree.visible_len()).map(|i| files.entries[files.tree.row(i).unwrap().0].name.as_str()).collect()
    }

    /// Opens a folder's row and reads what that asks for.
    fn open(files: &mut Files, dir: &Path) -> usize {
        files.tree.set_expanded(&id(dir), true);
        let (mut next, mut read) = (Some(dir.to_owned()), 0);
        while let Some(d) = next {
            read += 1;
            next = files.arrived(d.clone(), list(&d, false));
        }
        read
    }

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

        // The open file is found through a shared row.
        files.tree.set_expanded(&id(&root.join("a/b/c")), false);
        assert_eq!(files.reveal(&root.join("a/b/c/x.txt")), None);
        assert_eq!(files.tree.cursor(), Some(&*id(&root.join("a/b/c/x.txt"))));
        assert_eq!(names(&files).len(), 4);

        // A second file splits the row, and what was open stays open.
        fs::write(root.join("a/y.txt"), "").unwrap();
        files.arrived(root.join("a"), list(&root.join("a"), false));
        assert_eq!(names(&files), ["a", "b / c", "d", "x.txt", "y.txt", "z"]);

        // A filter opens folders only while it is on.
        files.tree.set_expanded(&id(&root.join("a")), false);
        files.filter = TextEdit::new("X.T");
        files.apply_filter();
        assert_eq!(names(&files), ["a", "b / c", "x.txt"]);
        files.arrived(root.clone(), Ok(vec![("a".into(), true)]));
        files.filter = TextEdit::new("");
        files.apply_filter();
        assert_eq!(names(&files), ["a"]);

        // A link to its own folder ends.
        files.arrived(root.clone(), list(&root, false));
        assert!(open(&mut files, &root.join("z")) <= CHAIN + 1);
        fs::remove_dir_all(root).unwrap();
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
