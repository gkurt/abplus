//! Not written yet.

use crate::viewer::{Make, Source};

pub fn shows(_: &str) -> bool {
    false
}

pub fn prepare(_: Source) -> Result<Make, String> {
    Err("this viewer is not built yet".into())
}
