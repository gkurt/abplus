//! The web view with the page of the picture editor. It is one of those in `web/windows.rs`.

pub use crate::web::native::{
    attach, behind, draw_focus, open_editor as open, web_close as draw_close, web_run as draw_run, web_shown as draw_shown,
};

/// Whether these files show here. `viewer::missing` takes the viewer out of the list otherwise.
pub const WORKS: bool = true;
