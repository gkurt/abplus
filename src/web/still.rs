//! Pictures that stand in for pages. On Linux and Windows a page is a window of its own in front of what Rune draws, and Rune takes it off the
//! screen while a menu or a dialog is open.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;

use rune::{El, Pixels, SurfaceFit};

thread_local! {
    static STILLS: RefCell<Vec<(*mut c_void, Pixels)>> = const { RefCell::new(Vec::new()) };
    /// The windows with something over their pages, and whether the one being drawn is among them.
    static COVERED: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
    static NOW: Cell<bool> = const { Cell::new(false) };
}

/// Draws the window `w`. `draw` also says whether there is something over the panels, and draws them once more when that has changed.
pub fn beneath(w: u64, mut draw: impl FnMut() -> (El, bool)) -> El {
    NOW.set(COVERED.with_borrow(|c| c.contains(&w)));
    let (tree, covered) = draw();
    if covered == NOW.get() {
        return tree;
    }
    COVERED.with_borrow_mut(|c| {
        c.retain(|x| *x != w);
        c.extend(covered.then_some(w));
    });
    NOW.set(covered);
    draw().0
}

/// The element that a page goes into, with what stands in for the page. `shot` makes a picture of how it looks now.
pub fn behind(place: El, page: *mut c_void, shot: impl FnOnce() -> Option<Pixels>) -> El {
    if page.is_null() || !NOW.get() {
        forget(page);
        return place;
    }
    STILLS.with_borrow_mut(|all| {
        if !all.iter().any(|(of, _)| *of == page) {
            all.extend(shot().map(|p| (page, p)));
        }
        match all.iter().find(|(of, _)| *of == page) {
            Some((_, still)) => place.pixels_fit(still, SurfaceFit::Fill),
            None => place,
        }
    })
}

pub fn forget(page: *mut c_void) {
    STILLS.with_borrow_mut(|all| all.retain(|(of, _)| *of != page));
}
