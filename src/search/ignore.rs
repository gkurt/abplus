//! What `.gitignore` files name, for folders that are searched. It follows Git's description of the format.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use regex::{RegexSet, RegexSetBuilder};

/// A longer list is read in part.
const LARGEST: u64 = 256 << 10;
const NAME: &str = ".gitignore";

/// The list of one folder, and those of the folders around it.
pub struct Rules {
    base: PathBuf,
    set: RegexSet,
    /// Of each line: it takes back what others name, and it is only for folders.
    lines: Vec<(bool, bool)>,
    outer: Option<Arc<Rules>>,
}

pub type Layer = Option<Arc<Rules>>;

impl Rules {
    fn new(text: &str, base: &Path, outer: Layer) -> Layer {
        let (mut patterns, mut lines) = (Vec::new(), Vec::new());
        for (pattern, back, folder) in text.lines().filter_map(line) {
            // One line that can't be read must not take the others with it.
            if regex_syntax::parse(&pattern).is_ok() {
                patterns.push(pattern);
                lines.push((back, folder));
            }
        }
        if patterns.is_empty() {
            return outer;
        }
        // Names of macOS and Windows are the same in capitals, and Git takes them so there.
        let set = RegexSetBuilder::new(&patterns).case_insensitive(cfg!(any(target_os = "macos", windows))).size_limit(32 << 20).build();
        let Ok(set) = set else { return outer };
        Some(Arc::new(Rules { base: base.to_owned(), set, lines, outer }))
    }

    fn names(&self, path: &Path, dir: bool) -> Option<bool> {
        let within = path.strip_prefix(&self.base).ok()?.to_string_lossy();
        let within = if cfg!(windows) { within.replace('\\', "/") } else { within.into_owned() };
        let last = self.set.matches(&within).into_iter().filter(|i| dir || !self.lines[*i].1).max()?;
        Some(!self.lines[last].0)
    }
}

/// Whether a file or folder is named by a list. The nearest list has the last word, and in it the last line.
pub fn names(mut layer: &Layer, path: &Path, dir: bool) -> bool {
    while let Some(rules) = layer {
        if let Some(said) = rules.names(path, dir) {
            return said;
        }
        layer = &rules.outer;
    }
    false
}

/// The lists for what is in `dir`. A repository in another one starts over.
pub fn enter(dir: &Path, outer: &Layer) -> Layer {
    let git = dir.join(".git");
    let mut layer = outer.clone();
    if git.symlink_metadata().is_ok() {
        layer = shared();
        if let Some(text) = read(&git.join("info/exclude")) {
            layer = Rules::new(&text, dir, layer);
        }
    }
    match read(&dir.join(NAME)) {
        Some(text) => Rules::new(&text, dir, layer),
        None => layer,
    }
}

/// The lists for `root` from the folders around it, up to the one with the repository.
pub fn around(root: &Path) -> Layer {
    let top = root.ancestors().skip(1).find(|d| d.join(".git").symlink_metadata().is_ok())?;
    let mut dirs: Vec<&Path> = root.ancestors().skip(1).take_while(|d| d.starts_with(top)).collect();
    dirs.reverse();
    dirs.into_iter().fold(None, |layer, d| enter(d, &layer))
}

/// The person's own list for all repositories, in the place where Git has it by default.
fn shared() -> Layer {
    let settings = std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| crate::system::home().join(".config"), PathBuf::from);
    Rules::new(&read(&settings.join("git/ignore"))?, Path::new("/"), None)
}

fn read(path: &Path) -> Option<String> {
    let mut out = Vec::new();
    crate::compare::folders::open_plain(path).ok()?.take(LARGEST).read_to_end(&mut out).ok()?;
    Some(String::from_utf8_lossy(&out).into_owned())
}

/// A line as a regular expression for a path within the folder, whether it takes back, and whether it is only for folders.
fn line(line: &str) -> Option<(String, bool, bool)> {
    let line = line.trim_start_matches('\u{feff}');
    if line.starts_with('#') {
        return None;
    }
    let mut line = line.trim_end_matches('\r');
    while let Some(less) = line.strip_suffix(' ').filter(|l| !l.ends_with('\\')) {
        line = less;
    }
    let (line, back) = line.strip_prefix('!').map_or((line, false), |l| (l, true));
    let (line, folder) = line.strip_suffix('/').map_or((line, false), |l| (l, true));
    if line.is_empty() {
        return None;
    }
    let anchored = line.contains('/');
    let line = line.strip_prefix('/').unwrap_or(line);
    Some((format!("^{}{}$", if anchored { "" } else { "(?:.*/)?" }, glob(line)), back, folder))
}

/// `*`, `**`, `?` and `[…]` as a regular expression.
pub fn glob(pattern: &str) -> String {
    let all: Vec<char> = pattern.chars().collect();
    let mut out = String::from("(?s:");
    let mut i = 0;
    while i < all.len() {
        let rest = &all[i..];
        let begins = i == 0 || all[i - 1] == '/';
        i += match rest {
            ['*', '*', '/', ..] if begins => {
                out += "(?:.*/)?";
                3
            }
            ['*', '*'] if begins => {
                out += ".+";
                2
            }
            ['*', ..] => {
                out += "[^/]*";
                rest.iter().take_while(|c| **c == '*').count()
            }
            ['?', ..] => {
                out += "[^/]";
                1
            }
            ['[', inside @ ..] => match class(inside) {
                Some((class, length)) => {
                    out += &class;
                    length + 1
                }
                None => {
                    out += "\\[";
                    1
                }
            },
            ['\\', c, ..] => {
                out += &regex::escape(&c.to_string());
                2
            }
            [c, ..] => {
                out += &regex::escape(&c.to_string());
                1
            }
            [] => 1,
        };
    }
    out + ")"
}

/// What is after a `[`, with how many characters that takes.
fn class(inside: &[char]) -> Option<(String, usize)> {
    let not = matches!(inside.first(), Some('!' | '^'));
    let from = usize::from(not);
    // A `]` in the first place is one of the characters.
    let end = from + 1 + inside.get(from + 1..)?.iter().position(|c| *c == ']')?;
    let mut out = String::from(if not { "[^/" } else { "[" });
    let mut escaped = false;
    for c in &inside[from..end] {
        match c {
            '\\' if !escaped => {
                escaped = true;
                continue;
            }
            '-' if !escaped => out.push('-'),
            c if c.is_alphanumeric() => out.push(*c),
            c => out.extend(['\\', *c]),
        }
        escaped = false;
    }
    out.push(']');
    regex_syntax::parse(&out).ok()?;
    Some((out, end + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(list: &str, path: &str, dir: bool) -> bool {
        names(&Rules::new(list, Path::new("/r"), None), &Path::new("/r").join(path), dir)
    }

    #[test]
    fn lines_mean_what_they_mean_to_git() {
        for (list, path, dir, want) in [
            ("*.log", "a.log", false, true),
            ("*.log", "deep/in/a.log", false, true),
            ("*.log\n!keep.log", "keep.log", false, false),
            ("!keep.log\n*.log", "keep.log", false, true),
            ("dist/", "dist", true, true),
            ("dist/", "dist", false, false),
            ("dist/", "web/dist", true, true),
            ("/dist", "web/dist", true, false),
            ("web/dist", "web/dist", true, true),
            ("web/dist", "a/web/dist", true, false),
            ("**/dist", "a/b/dist", true, true),
            ("a/**/z", "a/z", false, true),
            ("a/**/z", "a/b/c/z", false, true),
            ("a/**", "a/b/c", false, true),
            ("a/**", "a", true, false),
            ("a*c", "ab/c", false, false),
            ("a?c", "abc", false, true),
            ("a[0-9]c", "a5c", false, true),
            ("a[!0-9]c", "a5c", false, false),
            ("a[]x]c", "a]c", false, true),
            ("a[c", "a[c", false, true),
            ("# note", "# note", false, false),
            ("\\#note", "#note", false, true),
            ("trail  ", "trail", false, true),
            ("trail\\ ", "trail ", false, true),
            ("a.b", "aXb", false, false),
            ("[z-a]\n*.o", "a.o", false, true),
        ] {
            assert_eq!(named(list, path, dir), want, "{list:?} {path}");
        }
    }

    #[test]
    fn the_nearest_list_has_the_last_word() {
        let outer = Rules::new("*.txt\nbuild", Path::new("/r"), None);
        let inner = Rules::new("!a.txt", Path::new("/r/sub"), outer);
        let is = |p: &str| names(&inner, Path::new(p), false);
        assert!(!is("/r/sub/a.txt") && is("/r/sub/b.txt") && is("/r/sub/build"));
    }
}
