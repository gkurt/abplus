//! Fonts on systems without a viewer of their own. `file.rs` reads what is in a file, `layout.rs` sets the sample's text, `names.rs` has names
//! for characters and features, `small.rs` makes small pictures, and `view.rs` is what the panel shows. Rune draws the letters.

mod file;
mod layout;
mod names;
pub mod small;
pub mod view;

pub use file::Read;
#[cfg(not(target_os = "macos"))]
pub use file::plain;

/// Whether fonts show here. `viewer::missing` takes the viewer out of the list otherwise.
pub const WORKS: bool = true;
