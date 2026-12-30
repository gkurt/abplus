//! What Rune and Media Foundation don't say about a video or sound on Windows. Nobody has run this yet.

use std::ffi::{CStr, c_char};
use std::path::Path;
use std::sync::atomic::AtomicBool;

use rune::MediaInfo;

use super::Tracks;
use super::film::{Film, Kind};
use crate::system::os_text;

/// Whether there is a decoder for Vorbis. Rune has one of its own for files with nothing else.
pub unsafe fn media_decoders() -> bool {
    false
}

/// The codecs of MP4 files. Of others only whether they play is known.
pub unsafe fn media_tracks(path: *const c_char, out: *mut Tracks) {
    // SAFETY: the path ends with a zero, and `out` is the caller's.
    let path = Path::new(os_text(unsafe { CStr::from_ptr(path) }));
    let playable = MediaInfo::probe(path).is_ok();
    let film = crate::core::Bytes::read(path).map(|b| Film::read(&b)).unwrap_or_default();
    let sound = film.of(Kind::Sound).next();
    let code = |kind| film.of(kind).next().map_or(0, |t| t.code);
    let tracks = Tracks {
        playable,
        video: code(Kind::Video),
        audio: code(Kind::Sound),
        channels: sound.map_or(0, |t| t.channels),
        rate: sound.map_or(0.0, |t| t.rate.into()),
    };
    unsafe { out.write(tracks) };
}

/// Sound shows without its waveform here.
pub unsafe fn media_wave(_: *const c_char, _: *mut f32, _: usize, _: *const AtomicBool) -> bool {
    false
}
