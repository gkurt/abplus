//! "Open in": the other apps that can open a file.

use rune::El;
use rune_kit::Kit;

use crate::pane::PaneId;
use crate::State;

/// The toolbar button and its menu. What floats goes in `layer`.
pub fn button(_s: &State, _pane: PaneId, _k: &Kit, _layer: &mut Vec<El>) -> Option<El> {
    None
}
