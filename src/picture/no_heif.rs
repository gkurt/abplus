//! HEIC and AVIF where nothing here can read them.

use super::decode::{Head, Image, Kind};
use super::facts::Facts;
use crate::system::NAME;

fn no<T>() -> Result<T, String> {
    Err(format!("HEIC and AVIF pictures can't be read on {NAME} yet"))
}

pub fn head(_: &[u8], _: Kind) -> Result<Head, String> {
    no()
}

pub fn facts(_: &[u8]) -> Facts {
    Facts::default()
}

pub fn read(_: &[u8]) -> Result<Image, String> {
    no()
}

pub fn writes(_: Kind) -> bool {
    false
}

pub fn write(_: &Image, _: Kind, _: f64, _: &Facts) -> Result<Vec<u8>, String> {
    no()
}
