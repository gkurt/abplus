//! A path as a row of names with arrows between them. A click on one goes to its folder.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use rune::text::measure;
use rune::{El, TextStyle, Tx, icon, row, text};

use crate::files::Part;
use crate::load::file_name;
use crate::side::Look;
use crate::system::home;
use crate::{State, icons};

pub const PAD: f32 = 3.0;
pub const HEIGHT: f32 = 20.0;
const ARROW: f32 = 8.0;
const DOTS: f32 = 22.0;

/// Goes to a folder. The second path is the first that shows, to give to `before` as `kept`.
pub type Go = Rc<dyn Fn(&mut State, &Path, &Path, &mut Tx)>;

pub fn place_name(dir: &Path) -> String {
    if dir.parent().is_none() { "Computer".into() } else { file_name(dir) }
}

/// The key of a folder's name in a path, also when it is the last one. Rune moves elements with the same key, so a name stays where it is
/// when it becomes the last.
pub fn key(path: &Path) -> String {
    format!("crumb:{}", path.display())
}

/// The folders on the way to `path`, `path` included. Those around the home folder are left out.
pub fn steps(path: &Path) -> Vec<Part> {
    let own = home();
    let mut out = Vec::new();
    for dir in path.ancestors() {
        out.push(Part { path: dir.to_owned(), name: place_name(dir), hidden: false });
        if dir == own {
            break;
        }
    }
    out.reverse();
    out
}

/// How wide a name is with the space around it.
pub fn wide(name: &str, font: TextStyle) -> f32 {
    measure(name, &[], font, None).0 + 2.0 * PAD
}

/// The first of the folders to show, when the ones nearest to the end matter most. `widths` leaves out the last name.
fn first(widths: &[f32], room: f32) -> usize {
    let mut left = room;
    for (i, w) in widths.iter().enumerate().rev() {
        left -= w + ARROW;
        if left < if i == 0 { 0.0 } else { DOTS + ARROW } {
            return i + 1;
        }
    }
    0
}

/// The number of the first part to show: `kept`, unless it is not in the path or there is no room for it.
fn start(parts: &[Part], fits: usize, kept: Option<&Path>) -> usize {
    let kept = kept.and_then(|k| parts.iter().position(|p| p.path == k));
    kept.map_or(fits, |k| k.max(fits))
}

/// What goes before the last of `parts`, as far as it fits in `room`. The rest becomes "…", and `dots` says what a click on that does.
/// After a click on a name, `kept` holds back the names that there is room for now, which would push it away.
pub fn before(parts: &[Part], room: f32, font: TextStyle, look: Look, go: &Go, dots: Option<Go>, kept: Option<&Path>) -> Vec<El> {
    let Some((_, before)) = parts.split_last() else { return Vec::new() };
    let widths: Vec<f32> = before.iter().map(|p| wide(&p.name, font)).collect();
    let from = start(parts, first(&widths, room), kept);
    let head = parts[from].path.clone();
    let mut out = Vec::new();
    if let Some(p) = from.checked_sub(1).map(|i| &before[i]) {
        let names = before[..from].iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(" / ");
        out.push(crumb("…", p.path.clone(), false, font, look, dots.unwrap_or_else(|| go.clone()), head.clone()).key("more").help(names));
        out.push(arrow(look).key("arrow-more"));
    }
    for p in &before[from..] {
        out.push(crumb(&p.name, p.path.clone(), p.hidden, font, look, go.clone(), head.clone()).key(key(&p.path)).help(p.path.display().to_string()));
        out.push(arrow(look).key(format!("arrow:{}", p.path.display())));
    }
    out
}

pub fn crumb(name: &str, path: PathBuf, hidden: bool, font: TextStyle, look: Look, go: Go, head: PathBuf) -> El {
    let ink = if hidden { look.muted.alpha(0.6) } else { look.muted };
    row()
        .h(HEIGHT)
        .px(PAD)
        .shrink_by(0.0)
        .center_y()
        .radius(5.0)
        .hover(look.hover)
        .role("button")
        .focusable(false)
        .label(name)
        .child(text(name).font(font).color(ink).nowrap().a11y_hidden())
        .on_press(move |s: &mut State, tx: &mut Tx| go(s, &path, &head, tx))
}

pub fn arrow(look: Look) -> El {
    icon(&icons::CHEVRON, ARROW).color(look.muted.alpha(0.7)).icon_rotation(-std::f32::consts::FRAC_PI_2).shrink_by(0.0).a11y_hidden()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_folders_stay() {
        assert_eq!(first(&[40.0, 40.0, 40.0], 200.0), 0);
        assert_eq!(first(&[40.0, 40.0, 40.0], 144.0), 0);
        assert_eq!(first(&[40.0, 40.0, 40.0], 130.0), 1, "the dots need room too");
        assert_eq!(first(&[40.0, 40.0, 40.0], 80.0), 2);
        assert_eq!(first(&[40.0], 10.0), 1);
        assert_eq!(first(&[], 10.0), 0);
    }

    #[test]
    fn a_clicked_name_stays_where_it_is() {
        let parts = steps(Path::new("/a/b/c"));
        assert_eq!(start(&parts, 1, None), 1);
        // "… > b > c" becomes "… > b", though "a" would fit then.
        assert_eq!(start(&parts[..3], 0, Some(Path::new("/a/b"))), 2);
        assert_eq!(start(&parts, 3, Some(Path::new("/a/b"))), 3, "the room counts first");
        assert_eq!(start(&parts, 1, Some(Path::new("/x"))), 1);
    }

    #[test]
    fn a_path_starts_at_the_home_folder() {
        let names = |p: &Path| steps(p).into_iter().map(|p| p.name).collect::<Vec<_>>();
        assert_eq!(names(&home().join("a/b"))[1..], ["a", "b"]);
        assert_eq!(names(Path::new("/usr/lib")), ["Computer", "usr", "lib"]);
    }
}
