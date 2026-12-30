//! Folder icons: one shape, closed and open, with a mark for what a folder is for. The shape follows Pierre's folder in `icons.rs`.

use std::path::Path;

use rune::Icon;

use crate::icons::Art;
use crate::system::home;

pub struct Pair {
    closed: Art,
    open: Art,
}

/// Of folders without a meaning of their own, on a light page. A theme can put its colour in place of this one.
pub const BLUE: u32 = 0x5b9bd5;

/// The mark is a hole in the front of the folder, so it needs no colour of its own.
macro_rules! folder {
    ($id:ident, $name:literal, $light:expr, $dark:literal, $mark:literal) => {
        static $id: Pair = Pair {
            closed: Art {
                light: $light,
                dark: $dark,
                icon: Icon {
                    name: concat!("ab-folder-", $name),
                    view: 16.0,
                    body: concat!(
                        r#"<path fill="currentColor" fill-rule="evenodd" d="M15 12a2 2 0 0 1-2 2H3a2 2 0 0 1-2-2V6h14z"#,
                        $mark,
                        r#""/><path fill="currentColor" d="M5.59 2a2 2 0 0 1 1.02.28l1.8 1.08a1 1 0 0 0 .5.14H13A2 2 0 0 1 14.94 5H1V4a2 2 0 0 1 2-2z" opacity=".5"/>"#
                    ),
                },
            },
            open: Art {
                light: $light,
                dark: $dark,
                icon: Icon {
                    name: concat!("ab-folder-open-", $name),
                    view: 16.0,
                    body: concat!(
                        r#"<path fill="currentColor" fill-rule="evenodd" d="M2.9 6.6H15a.9.9 0 0 1 .87 1.13l-1.3 4.8A2 2 0 0 1 12.64 14H1.6a1 1 0 0 1-.96-1.27l1.3-5.4a1 1 0 0 1 .96-.73z"#,
                        $mark,
                        r#""/><path fill="currentColor" d="M.6 10.8V4a2 2 0 0 1 2-2h2.6a2 2 0 0 1 1.02.28l1.8 1.08a1 1 0 0 0 .5.14h3.7A2 2 0 0 1 14.1 5.6H2.7a1.8 1.8 0 0 0-1.75 1.38z" opacity=".5"/>"#
                    ),
                },
            },
        };
    };
}

folder!(PLAIN, "plain", BLUE, 0x6caee6, "");
folder!(CODE, "code", 0x1a85d4, 0x4fb0ff, "M6.6 7.7l.85.85L5.95 10l1.5 1.45-.85.85L4.25 10zM9.4 7.7l2.35 2.3-2.35 2.3-.85-.85L10.05 10l-1.5-1.45z");
folder!(TEST, "test", 0x199f43, 0x5ecc71, "M10.7 7.6l.95.95-4.25 4.2L4.6 9.95l.95-.95 1.85 1.85z");
folder!(TEXT, "text", 0x4b7bec, 0x86a8ff, "M4.8 7.6h6.4v1.1H4.8zM4.8 9.5h6.4v1.1H4.8zM4.8 11.4h4v1.1h-4z");
folder!(PICTURE, "picture", 0xa631be, 0xd568ea, "M4 12.5l2.7-3.7 1.7 2.2 1.1-1.3 2.4 2.8zM10.4 7.4a1 1 0 1 1 0 2 1 1 0 0 1 0-2z");
folder!(FILM, "film", 0x5b57d9, 0x8f8bff, "M6.4 7.4l4.3 2.6-4.3 2.6z");
folder!(SOUND, "sound", 0xd5325f, 0xff6f96, "M7 7.6l3.9-.8v4.3a1.4 1.4 0 1 1-1.1-1.37V8.3l-1.7.35v3.15A1.4 1.4 0 1 1 7 10.43z");
folder!(DOWN, "down", 0x199f43, 0x5ecc71, "M7.35 7.3h1.3v2.5h1.95L8 12.8 5.4 9.8h1.95z");
folder!(SET, "set", 0x7d7d85, 0xa5a5ad, "M8 7.2a2.8 2.8 0 1 1 0 5.6 2.8 2.8 0 0 1 0-5.6zM8 8.9a1.1 1.1 0 1 0 0 2.2 1.1 1.1 0 0 0 0-2.2z");
folder!(HOME, "home", BLUE, 0x6caee6, "M8 7l3.5 2.9H10.4v2.8H8.75v-1.8h-1.5v1.8H5.6V9.9H4.5z");
folder!(APPS, "apps", BLUE, 0x6caee6, "M7.35 7.2h1.3l2.2 5.5H9.5l-.4-1.1H6.9l-.4 1.1H5.15zM8 8.7l-.65 1.8h1.3z");
folder!(DESKTOP, "desktop", BLUE, 0x6caee6, "M4.6 7.3h6.8v3.9H8.7v.6h1.4v.9H5.9v-.9h1.4v-.6H4.6z");
folder!(BOX, "box", 0xa07a45, 0xc9a26b, "M8 7l3.3 1.6v2.9L8 13l-3.3-1.5V8.6zM8 8.1l-1.7.8L8 9.7l1.7-.8z");
folder!(SHELL, "shell", 0x199f43, 0x5ecc71, "M5.3 7.6L7.9 10l-2.6 2.4-.8-.85L6.15 10 4.5 8.45zM8.3 11.4h3.2v1.1H8.3z");
folder!(
    GIT,
    "git",
    0xd5512f,
    0xff855e,
    "M6 7a1 1 0 0 1 .55 1.83v1.6c.7-.5 2.1-.4 2.3-1.25a1 1 0 1 1 1.1.05c-.25 1.6-2.3 1.35-3.2 2.05A1 1 0 1 1 5.45 11.1V8.83A1 1 0 0 1 6 7z"
);
folder!(TRASH, "trash", 0x7d7d85, 0xa5a5ad, "M5 7.4h2.1V6.9h1.8v.5H11v1H5zM5.5 9h5l-.4 3.7H5.9z");

/// Names in small letters, in order.
const NAMES: &[(&str, &Pair)] = &[
    (".cargo", &BOX),
    (".circleci", &SET),
    (".claude", &SET),
    (".config", &SET),
    (".git", &GIT),
    (".githooks", &GIT),
    (".github", &GIT),
    (".gitlab", &GIT),
    (".husky", &GIT),
    (".idea", &SET),
    (".ssh", &SET),
    (".trash", &TRASH),
    (".venv", &BOX),
    (".vscode", &SET),
    (".zed", &SET),
    ("__pycache__", &BOX),
    ("__tests__", &TEST),
    ("api", &CODE),
    ("app", &CODE),
    ("assets", &PICTURE),
    ("audio", &SOUND),
    ("bin", &SHELL),
    ("build", &BOX),
    ("cmd", &CODE),
    ("components", &CODE),
    ("conf", &SET),
    ("config", &SET),
    ("configs", &SET),
    ("core", &CODE),
    ("crates", &BOX),
    ("dist", &BOX),
    ("doc", &TEXT),
    ("docs", &TEXT),
    ("e2e", &TEST),
    ("fixtures", &TEST),
    ("icons", &PICTURE),
    ("images", &PICTURE),
    ("img", &PICTURE),
    ("include", &CODE),
    ("internal", &CODE),
    ("lib", &CODE),
    ("media", &FILM),
    ("music", &SOUND),
    ("node_modules", &BOX),
    ("notes", &TEXT),
    ("out", &BOX),
    ("packages", &BOX),
    ("photos", &PICTURE),
    ("pictures", &PICTURE),
    ("pkg", &CODE),
    ("public", &PICTURE),
    ("screenshots", &PICTURE),
    ("scripts", &SHELL),
    ("settings", &SET),
    ("sounds", &SOUND),
    ("source", &CODE),
    ("spec", &TEST),
    ("specs", &TEST),
    ("src", &CODE),
    ("static", &PICTURE),
    ("target", &BOX),
    ("test", &TEST),
    ("testdata", &TEST),
    ("tests", &TEST),
    ("tools", &SHELL),
    ("vendor", &BOX),
    ("venv", &BOX),
    ("videos", &FILM),
];

/// The icon of a folder, from its name or its place.
pub fn of(path: &Path, open: bool) -> &'static Art {
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    // These are macOS's own only where macOS puts them.
    let own = || match (path.parent().is_some_and(|p| p == home()), &*name) {
        (true, "desktop") => Some(&DESKTOP),
        (true, "documents") => Some(&TEXT),
        (true, "downloads") => Some(&DOWN),
        (true, "movies") => Some(&FILM),
        (true, "library") => Some(&SET),
        (_, "applications") if path.parent().is_some_and(|p| p == home() || p.parent().is_none()) => Some(&APPS),
        _ => (path == home()).then_some(&HOME),
    };
    let named = || NAMES.binary_search_by_key(&&*name, |n| n.0).ok().map(|i| NAMES[i].1);
    let pair = own().or_else(named).unwrap_or(&PLAIN);
    if open { &pair.open } else { &pair.closed }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_are_known_by_name_and_place() {
        assert!(NAMES.is_sorted_by_key(|n| n.0));
        let icon = |p: &str, open| of(Path::new(p), open).icon.name;
        assert_eq!(icon("/x/SRC", false), "ab-folder-code");
        assert_eq!(icon("/x/src", true), "ab-folder-open-code");
        assert_eq!(icon("/x/downloads", false), "ab-folder-plain");
        assert_eq!(of(&home().join("Downloads"), false).icon.name, "ab-folder-down");
        assert_eq!(of(&home(), false).icon.name, "ab-folder-home");
        assert_eq!(icon("/", false), "ab-folder-plain");
    }
}
