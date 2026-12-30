//! "Go to File": finds a file by a few letters of its name or path.

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rune::{El, Key, KeyEvent, TextEdit, Tx, col, el, row, text};
use rune_kit::{Kit, TextInput};

use crate::load::file_name;
use crate::pane::{Pane, next_version};
use crate::system::home;
use crate::view::Fades;
use crate::window::{Win, WinId};
use crate::{Done, State, icons, side};

/// A folder with more files than this, or that takes longer to go through, is listed in part.
const MAX_FILES: usize = 300_000;
const MAX_TIME: Duration = Duration::from_secs(8);
const SHOWN: usize = 100;
const ROW: f32 = 40.0;

/// Folders full of files that nobody opens by name.
pub const SKIP: [&str; 6] = ["node_modules", "__pycache__", "DerivedData", "Pods", "bower_components", "venv"];

/// The files that can be found: those of `recent` first, then all under `root`.
#[derive(Default)]
pub struct Index {
    root: PathBuf,
    recent: usize,
    paths: Vec<PathBuf>,
    /// There are more.
    pub cut: bool,
}

pub struct Hit {
    pub path: PathBuf,
    pub name: String,
    /// The folder, as it is shown.
    pub place: String,
}

pub struct Finder {
    query: TextEdit,
    index: Option<Arc<Index>>,
    pub hits: Vec<Hit>,
    at: usize,
    /// The search under way.
    ticket: u64,
}

/// Lists the files under `root`, nearest folders first.
pub fn read(root: PathBuf, recent: Vec<PathBuf>, hidden: bool) -> Index {
    let start = Instant::now();
    let mut out = Index { recent: recent.len(), paths: recent, ..Default::default() };
    let library = home().join("Library");
    let mut todo = VecDeque::from([root.clone()]);
    while let Some(dir) = todo.pop_front() {
        // Rust's builds put a marker in the folders they make.
        if dir != root && dir.join("CACHEDIR.TAG").exists() {
            continue;
        }
        let mut entries: Vec<_> = fs::read_dir(&dir).into_iter().flatten().flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let (name, path) = (e.file_name(), e.path());
            let name = name.to_string_lossy();
            let Ok(kind) = e.file_type() else { continue };
            if name == ".DS_Store" || name == ".git" || (!hidden && name.starts_with('.')) {
                continue;
            }
            // Links to folders are left out, since they can go in circles. Bundles such as `.app` count as one file.
            let folder = kind.is_dir() && !is_bundle(&path);
            if folder {
                let built = name == "target" && dir.join("Cargo.toml").exists();
                if path != library && !built && !SKIP.contains(&&*name) {
                    todo.push_back(path);
                }
            } else if kind.is_file() || (kind.is_symlink() && path.is_file()) {
                out.paths.push(path);
            }
        }
        if out.paths.len() >= MAX_FILES || start.elapsed() > MAX_TIME {
            out.cut = !todo.is_empty();
            break;
        }
    }
    out.root = root;
    out
}

pub fn is_bundle(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| ["app", "framework", "photoslibrary", "bundle", "xcodeproj", "musiclibrary", "tvlibrary"].iter().any(|b| e == *b))
}

/// How well `word`, in small letters, fits a name. Higher is better, and `None` is not at all.
pub fn score(name: &str, word: &str) -> Option<i32> {
    let small = name.to_lowercase();
    if let Some(at) = small.find(word) {
        let start = at == 0 || !small[..at].ends_with(char::is_alphanumeric);
        let whole = small.split('.').next() == Some(word) || small == word;
        return Some(100 + if start { 40 } else { 0 } + if whole { 40 } else { 0 } - (small.len() - word.len()).min(60) as i32 / 2);
    }
    // The letters in order, best at the starts of words and next to each other.
    let mut letters = word.chars().peekable();
    let (mut out, mut before, mut run) = (0, ' ', false);
    for (c, original) in small.chars().zip(name.chars().chain(std::iter::repeat(' '))) {
        if letters.peek() == Some(&c) {
            letters.next();
            let start = !before.is_alphanumeric() || (original.is_uppercase() && before.is_lowercase());
            out += if start {
                10
            } else if run {
                6
            } else {
                1
            };
            run = true;
        } else {
            run = false;
        }
        before = original;
    }
    letters.peek().is_none().then(|| out - small.len().min(60) as i32 / 4)
}

/// The best matches for what was typed. Words can be in any order, and each is in the name or in the folders.
pub fn find(index: &Index, query: &str) -> Vec<Hit> {
    find_among(index, query, |_| true)
}

/// The same for the files that `takes` lets through.
pub fn find_among(index: &Index, query: &str, takes: impl Fn(&Path) -> bool) -> Vec<Hit> {
    let query = query.trim();
    let mut found: Vec<(i32, usize)> = Vec::new();
    // A whole path works too, for files outside the folder.
    let typed = query.strip_prefix("~/").map_or_else(|| PathBuf::from(query), |rest| home().join(rest));
    let typed = (typed.is_absolute() && typed.is_file()).then_some(typed);
    let words: Vec<String> = query.to_lowercase().split_whitespace().map(str::to_owned).collect();
    for (i, path) in index.paths.iter().enumerate() {
        let name = file_name(path);
        let recent = i < index.recent;
        let mut total = if recent { 15 } else { 0 };
        let mut folders = None;
        let fits = words.iter().all(|w| {
            let s = score(&name, w)
                .map(|s| s + 50)
                .or_else(|| score(folders.get_or_insert_with(|| path.strip_prefix(&index.root).unwrap_or(path).to_string_lossy()), w));
            total += s.unwrap_or(0);
            s.is_some()
        });
        if fits && takes(path) {
            found.push((-total, i));
        }
    }
    // Equal ones stay in order, the nearest first.
    let best = found.len().min(SHOWN * 2);
    if best < found.len() {
        found.select_nth_unstable(best);
        found.truncate(best);
    }
    found.sort_unstable();
    let mut out: Vec<Hit> = Vec::new();
    for path in typed.iter().chain(found.iter().map(|(_, i)| &index.paths[*i])) {
        // A recent file is in the folder's list as well.
        if out.len() < SHOWN && !out.iter().any(|h| h.path == *path) {
            let folder = path.parent().unwrap_or(path);
            let place = match folder.strip_prefix(&index.root) {
                Ok(p) => p.display().to_string(),
                Err(_) => folder.strip_prefix(home()).map_or_else(|_| folder.display().to_string(), |p| format!("~/{}", p.display())),
            };
            out.push(Hit { path: path.clone(), name: file_name(path), place });
        }
    }
    out
}

impl State {
    pub fn open_finder(&mut self, w: WinId) {
        let ticket = next_version();
        let root = self.win(w).files.root.clone();
        self.win_mut(w).palette = None;
        self.win_mut(w).finder = Some(Finder { query: TextEdit::new(""), index: None, hits: Vec::new(), at: 0, ticket });
        let (recent, hidden) = (self.recent.clone(), self.settings.hidden);
        self.finding += 1;
        self.work(move || Done::Indexed { win: w, index: Arc::new(read(root, recent, hidden)) });
    }

    pub fn indexed(&mut self, w: WinId, index: Arc<Index>) {
        self.finding -= 1;
        if let Some(f) = &mut self.win_mut(w).finder {
            f.index = Some(index);
            self.search_files(w);
        }
    }

    fn search_files(&mut self, w: WinId) {
        let Some(f) = &mut self.win_mut(w).finder else { return };
        f.ticket = next_version();
        let (Some(index), query, ticket) = (f.index.clone(), f.query.text.to_owned(), f.ticket) else { return };
        self.finding += 1;
        self.work(move || Done::FoundFiles { win: w, ticket, hits: find(&index, &query) });
    }

    pub fn found_files(&mut self, w: WinId, ticket: u64, hits: Vec<Hit>) {
        self.finding -= 1;
        if let Some(f) = self.win_mut(w).finder.as_mut().filter(|f| f.ticket == ticket) {
            (f.hits, f.at) = (hits, 0);
        }
    }

    /// Goes to the tab that has the file, or opens one.
    pub fn go_to(&mut self, w: WinId, path: &Path) {
        self.win_mut(w).finder = None;
        // A folder goes in the side panel, also when its repository is in a tab.
        if path.is_dir() || !self.show_open(w, path) {
            self.load_in_tab(w, path);
        }
    }

    /// Goes to the tab that has `path`, in any window. Returns whether there is one.
    pub fn show_open(&mut self, w: WinId, path: &Path) -> bool {
        self.show_pane_with(w, |p| p.with.is_none() && p.path().is_some_and(|x| x == path))
    }

    /// Goes to the first panel that `suits`, in any window. Returns whether there is one.
    pub fn show_pane_with(&mut self, w: WinId, suits: impl Fn(&Pane) -> bool) -> bool {
        let has = |id: &u64| self.pane(*id).is_some_and(&suits);
        // A window that chooses for another app is apart from the others.
        let apart = |x: &&Win| x.id == w || (x.picking.is_none() && self.win(w).picking.is_none());
        let open = self.windows.iter().filter(apart).flat_map(|x| x.tabs.iter().map(|t| (x.id, t))).find_map(|(x, t)| {
            let pane = t.layout.panes().into_iter().copied().find(has)?;
            Some((x, t.id, pane))
        });
        let Some((x, tab, pane)) = open else { return false };
        self.show_tab(x, tab);
        self.use_pane(x, pane);
        self.front = x;
        if x != w {
            self.raise(x);
        }
        true
    }

    fn finder_key(&mut self, w: WinId, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let Some(f) = &mut self.win_mut(w).finder else { return false };
        let last = f.hits.len().saturating_sub(1);
        match ev.key {
            Key::Escape => self.win_mut(w).finder = None,
            Key::Enter => {
                if let Some(path) = f.hits.get(f.at).map(|h| h.path.clone()) {
                    self.go_to(w, &path);
                }
            }
            Key::Down | Key::Up => {
                f.at = match ev.key {
                    Key::Down if f.at >= last => 0,
                    Key::Down => f.at + 1,
                    _ => f.at.checked_sub(1).unwrap_or(last),
                };
                tx.scroll_into_view_in("finder-list", format!("found-{}", f.at));
            }
            _ => return false,
        }
        true
    }
}

/// A field and what it finds, over the window. `say` is a line under them.
pub fn card(key: &str, input: El, list: El, say: &str, k: &Kit) -> El {
    let mut card = col()
        .key("card")
        .w_full()
        .max_w(560.0)
        .padding(8.0)
        .gap(6.0)
        .radius(12.0)
        .fill(k.c.page)
        .border(1.0, k.c.border_base)
        .shadow(12.0, 40.0, rune::Color::BLACK.alpha(0.35))
        .child(input)
        .child(list);
    if !say.is_empty() {
        card = card.child(text(say).font(k.ty.text_small).color(k.c.text_muted).px(8.0).py(4.0).wrap().w_full().role("status"));
    }
    el().key(key.to_owned()).absolute(0.0, 0.0).w_full().h_full().child(col().w_full().h_full().px(24.0).pt(64.0).items_center().child(card))
}

pub fn view(s: &State, w: WinId, k: &Kit) -> Option<El> {
    let f = s.win(w).finder.as_ref()?;
    let input = TextInput::new(&f.query)
        .placeholder("Go to file")
        .leading_icon(&rune_kit::glyphs::SEARCH)
        .leading_icon_size(14.0)
        .width(None)
        .on_edit_opt(move |s: &mut State| s.win_mut(w).finder.as_mut().map(|f| &mut f.query))
        .on_change(move |s: &mut State, _| s.search_files(w))
        .on_key_preview(move |s: &mut State, ev: &KeyEvent, tx| s.finder_key(w, ev, tx))
        .build(k)
        .key("finder-query")
        .autofocus();
    let mut list = col().key("finder-list").w_full().max_h(ROW * 9.0).scrolls();
    for (i, h) in f.hits.iter().enumerate() {
        let on = i == f.at;
        let mut names = col().grow(1.0).min_w(0.0).child(text(h.name.clone()).font(k.ty.text_small).color(k.c.text_base).w_full().truncate_middle());
        if !h.place.is_empty() {
            names = names.child(text(h.place.clone()).font(k.ty.text_xsmall).color(k.c.text_muted).w_full().truncate_middle());
        }
        let line = row()
            .key(format!("found-{i}"))
            .w_full()
            .h(ROW)
            .px(8.0)
            .gap(10.0)
            .center_y()
            .radius(6.0)
            .role("option")
            .label(h.name.clone())
            .child(side::file_icon(icons::of(&h.name), k))
            .child(names)
            .on_press(move |s: &mut State| {
                if let Some(path) = s.win(w).finder.as_ref().and_then(|f| f.hits.get(i)).map(|h| h.path.clone()) {
                    s.go_to(w, &path);
                }
            });
        list = list.child(if on { line.fill(side::chosen(k)) } else { line.hover_fill(k.c.bg_base) });
    }
    let say = match &f.index {
        None => "Searching for files…".to_owned(),
        Some(_) if f.hits.is_empty() => "No file has this name.".into(),
        Some(i) if i.cut => format!("This folder is very large. Only {} files are searched.", crate::view::thousands(i.paths.len() - i.recent)),
        Some(_) => String::new(),
    };
    Some(card("finder", input, list, &say, k).modal(true, move |s: &mut State| s.win_mut(w).finder = None))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(paths: &[&str], recent: usize) -> Index {
        Index { root: "/r".into(), recent, paths: paths.iter().map(PathBuf::from).collect(), cut: false }
    }

    fn names(i: &Index, query: &str) -> Vec<String> {
        find(i, query).into_iter().map(|h| h.path.strip_prefix("/r").unwrap_or(&h.path).display().to_string()).collect()
    }

    #[test]
    fn the_best_name_comes_first() {
        let i = index(&["/r/main.rs", "/r/src/domain.rs", "/r/src/main_test.rs", "/r/web/MapIndex.ts", "/r/docs/readme.md"], 0);
        assert_eq!(names(&i, "main")[..2], ["main.rs", "src/main_test.rs"]);
        assert_eq!(names(&i, "mi")[0], "web/MapIndex.ts", "the first letters of its words");
        assert_eq!(names(&i, "src main")[0], "src/main_test.rs");
        assert_eq!(names(&i, "readme docs"), ["docs/readme.md"]);
        assert!(names(&i, "zzz").is_empty());
        assert_eq!(names(&i, "").len(), 5);
    }

    #[test]
    fn recent_files_lead_and_show_once() {
        let i = index(&["/else/b.csv", "/r/b.csv", "/r/a.csv", "/r/b.csv"], 2);
        assert_eq!(names(&i, ""), ["/else/b.csv", "b.csv", "a.csv"]);
        assert_eq!(names(&i, "b.csv").len(), 2);
    }

    #[test]
    fn odd_names_do_not_break_it() {
        let i = index(&["/r/İstanbul.txt", "/r/ẞ.txt", "/r/日本語.md"], 0);
        assert_eq!(names(&i, "語"), ["日本語.md"]);
        for q in ["i̇st", "ß", "ſ", "\u{0}", "  "] {
            find(&i, q);
        }
    }

    #[test]
    fn build_folders_are_left_out() {
        let root = std::env::temp_dir().join(format!("abplus-find-{}", std::process::id()));
        for d in ["src", "node_modules/x", "target"] {
            fs::create_dir_all(root.join(d)).unwrap();
        }
        for f in ["a.txt", ".hidden", "src/b.txt", "node_modules/x/c.txt", "target/CACHEDIR.TAG", "target/d.txt"] {
            fs::write(root.join(f), "").unwrap();
        }
        let i = read(root.clone(), Vec::new(), false);
        fs::remove_dir_all(&root).unwrap();
        let mut found: Vec<_> = i.paths.iter().map(|p| file_name(p)).collect();
        found.sort();
        assert_eq!(found, ["a.txt", "b.txt"]);
    }
}
