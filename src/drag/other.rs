//! A tab dragged out of the app on Linux and Windows. It gets a window of its own, which needs nothing from here. Nothing tells whether
//! another app is under the pointer (Wayland never does), so other apps don't get the files of a tab there.

pub fn ab_over_other_app() -> bool {
    false
}

pub fn ab_escape_down() -> bool {
    false
}

pub fn ab_watch_mouse() {}

pub fn ab_drag_refused() -> bool {
    false
}

pub fn ab_pressed_with() -> i32 {
    0
}

pub unsafe fn ab_pointer(_x: *mut f64, _y: *mut f64) {}
