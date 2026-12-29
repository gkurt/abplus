//! The folder tree in the side panel. Folders are read by a worker when they are opened.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::{env, fs};

use rune_kit::{TreeModel, natural_cmp};

use crate::load::file_name;

pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub dir: bool,
}

pub struct Files {
    pub root: PathBuf,
    pub tree: TreeModel<Entry>,
    /// What each folder that has been read holds.
    listed: BTreeMap<PathBuf, Vec<(String, bool)>>,
    pub error: Option<String>,
    /// The open file, to show once its folders have been read.
    target: Option<PathBuf>,
    /// A row to scroll to.
    pub found: Option<String>,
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

impl Files {
    pub fn new(root: PathBuf) -> Files {
        Files { root, tree: TreeModel::new().key("files"), listed: BTreeMap::new(), error: None, target: None, found: None }
    }

    /// Starts over at `root`. The caller reads it.
    pub fn set_root(&mut self, root: PathBuf) {
        *self = Files::new(root);
    }

    /// The root and every open folder, to read again.
    pub fn open_folders(&self) -> Vec<PathBuf> {
        let open = self.listed.keys().filter(|d| **d == self.root || self.tree.is_expanded(&id(d)));
        let mut out: Vec<_> = open.cloned().collect();
        if out.is_empty() {
            out.push(self.root.clone());
        }
        out
    }

    pub fn is_listed(&self, dir: &Path) -> bool {
        self.listed.contains_key(dir)
    }

    /// Takes in what a worker read. Returns the next folder to read on the way to the target.
    pub fn arrived(&mut self, dir: PathBuf, result: Result<Vec<(String, bool)>, String>) -> Option<PathBuf> {
        if !dir.starts_with(&self.root) {
            return None;
        }
        match result {
            Ok(entries) => {
                self.error = None;
                if self.listed.get(&dir) != Some(&entries) {
                    self.listed.insert(dir, entries);
                    self.rebuild();
                }
            }
            Err(e) if dir == self.root => self.error = Some(e),
            Err(_) => {
                self.listed.insert(dir, Vec::new());
            }
        }
        self.advance()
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
            self.tree.set_expanded(&id(&dir), true);
        }
        if !self.is_listed(&dir) {
            return Some(dir);
        }
        self.tree.select(&id(&target));
        self.found = Some(id(&target));
        self.target = None;
        None
    }

    fn rebuild(&mut self) {
        let open: HashSet<PathBuf> = self.listed.keys().filter(|d| self.tree.is_expanded(&id(d))).cloned().collect();
        let chosen = self.tree.cursor().map(str::to_owned);
        self.tree.clear();
        let mut todo = vec![self.root.clone()];
        // A parent has to go in before what it holds.
        while let Some(dir) = todo.pop() {
            let parent = (dir != self.root).then(|| id(&dir));
            for (name, is_dir) in self.listed.get(&dir).into_iter().flatten() {
                let path = dir.join(name);
                let key = id(&path);
                let entry = Entry { path: path.clone(), name: name.clone(), dir: *is_dir };
                if *is_dir {
                    self.tree.insert_branch(parent.as_deref(), &key, entry);
                    if self.listed.contains_key(&path) {
                        todo.push(path.clone());
                    }
                    self.tree.set_expanded(&key, open.contains(&path));
                } else {
                    self.tree.insert(parent.as_deref(), &key, entry);
                }
            }
        }
        if let Some(c) = chosen {
            self.tree.select(&c);
        }
    }
}

pub fn id(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let names: Vec<_> = (0..files.tree.visible_len()).map(|i| files.tree.row(i).unwrap().0.name.clone()).collect();
        assert_eq!(names, ["a", "b", "x.csv", "2.txt", "10.txt", "z.txt"]);

        // Reading a changed folder again keeps what was open.
        fs::write(root.join("new.txt"), "").unwrap();
        files.arrived(root.clone(), list(&root, true));
        assert_eq!(files.tree.visible_len(), 8);
        fs::remove_dir_all(root).unwrap();
    }
}
