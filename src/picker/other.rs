//! Other systems keep their dialogs.

use std::path::Path;

pub const WORKS: bool = false;

pub fn allowed() -> bool {
    false
}

pub fn ask() {}

pub fn on_change() {}

pub fn watch(_: bool, _: &[&str]) {}

pub fn place(at: [f64; 4], _: (f32, f32)) -> [f64; 4] {
    at
}

pub fn give(_: u64, _: &Path, _: bool) -> Result<(), String> {
    Err("This system keeps its own dialogs".into())
}

pub fn come_to_front() {}

pub fn leave(_: u64) {}
