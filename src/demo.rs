//! The demo mode, for videos and screenshots: with `ABP_DEMO` set, AB+ shows nothing of the person whose computer it runs on. `demo/open.sh`
//! starts it with the home folder and the settings of somebody who doesn't exist, and this hides what comes from the system.

use std::env;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use crate::system::home;

pub fn is_on() -> bool {
    static ON: LazyLock<bool> = LazyLock::new(|| env::var_os("ABP_DEMO").is_some_and(|v| !v.is_empty()));
    *ON
}

/// Whether an app may be named: only those that come with macOS.
pub fn shows_app(id: &str) -> bool {
    !is_on() || !cfg!(target_os = "macos") || comes_with_macos(id)
}

fn comes_with_macos(id: &str) -> bool {
    id.to_lowercase().starts_with("com.apple.") && !id.to_lowercase().starts_with("com.apple.dt.")
}

/// Whether the name of a file may show that AB+ did not open itself, such as one on the clipboard.
pub fn shows_file(path: &Path) -> bool {
    !is_on() || path.starts_with(home())
}

/// The folder to show for `root`. The ones around the home folder name the person's own.
pub fn root(root: PathBuf) -> PathBuf {
    if shows_file(&root) { root } else { home() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_apps_of_macos_are_named() {
        assert!(comes_with_macos("com.apple.Preview") && comes_with_macos("com.apple.TextEdit"));
        assert!(!comes_with_macos("com.apple.dt.Xcode") && !comes_with_macos("com.microsoft.VSCode"));
        assert!(!is_on() && shows_app("com.microsoft.VSCode") && shows_file(Path::new("/")), "nothing is hidden without the variable");
    }
}
