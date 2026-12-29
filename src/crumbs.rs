//! A path as a row of names with arrows between them. A click on one goes to its folder.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use rune::text::measure;
use rune::{El, TextStyle, Tx, icon, row, text};

use crate::files::{Part, home};
use crate::load::file_name;
use crate::side::Look;
use crate::{State, icons};

const PAD: f32 = 3.0;
const ARROW: f32 = 8.0;
const DOTS: f32 = 22.0;

pub type Go = Rc<dyn Fn(&mut State, &Path, &mut Tx)>;

pub fn place_name(dir: &Path) -> String {
    if dir.parent().is_none() { "Computer".into() } else { file_name(dir) }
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

/// What goes before the last of `parts`, as far as it fits in `room`. The rest becomes "…", and `dots` says what a click on that does.
pub fn before(parts: &[Part], room: f32, font: TextStyle, look: Look, go: &Go, dots: Option<Go>) -> Vec<El> {
    let Some((_, before)) = parts.split_last() else { return Vec::new() };
    let widths: Vec<f32> = before.iter().map(|p| wide(&p.name, font)).collect();
    let from = first(&widths, room);
    let mut out = Vec::new();
    if let Some(p) = from.checked_sub(1).map(|i| &before[i]) {
        let names = before[..from].iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(" / ");
        out.push(crumb("…", p.path.clone(), false, font, look, dots.unwrap_or_else(|| go.clone())).key("more").help(names));
        out.push(arrow(look).key("arrow-more"));
    }
    for (i, p) in before.iter().enumerate().skip(from) {
        out.push(crumb(&p.name, p.path.clone(), p.hidden, font, look, go.clone()).key(format!("crumb-{i}")).help(p.path.display().to_string()));
        out.push(arrow(look).key(format!("arrow-{i}")));
    }
    out
}

fn crumb(name: &str, path: PathBuf, hidden: bool, font: TextStyle, look: Look, go: Go) -> El {
    let ink = if hidden { look.muted.alpha(0.6) } else { look.muted };
    row()
        .h(20.0)
        .px(PAD)
        .shrink_by(0.0)
        .center_y()
        .radius(5.0)
        .hover(look.hover)
        .role("button")
        .focusable(false)
        .label(name)
        .child(text(name).font(font).color(ink).nowrap().a11y_hidden())
        .on_press(move |s: &mut State, tx: &mut Tx| go(s, &path, tx))
}

fn arrow(look: Look) -> El {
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
    fn a_path_starts_at_the_home_folder() {
        let names = |p: &Path| steps(p).into_iter().map(|p| p.name).collect::<Vec<_>>();
        assert_eq!(names(&home().join("a/b"))[1..], ["a", "b"]);
        assert_eq!(names(Path::new("/usr/lib")), ["Computer", "usr", "lib"]);
    }
}
