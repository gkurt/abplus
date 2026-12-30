//! Playing on Linux. Rune plays through GStreamer but asks it nothing before, so `gst.rs` does, and also takes the pictures.

use std::ffi::{CStr, c_char};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use rune::{ByteStream, MediaInfo, MediaSource, MediaStream, Pixels, Waker};

use super::film::{self, Film, Kind, OneSound};
use super::{ELSEWHERE, Found, Playable, Repacked, Tracks, gst, kind_of, sound_shape};
use crate::core::{Doc, Movie};
use crate::system::os_text;

/// Works out whether GStreamer can play the file. The error is a whole message for the panel.
pub(super) fn examine(path: &Path, ext: &str, doc: &Arc<Doc>) -> Result<Playable, String> {
    let kind = kind_of(ext);
    let boxed = film::is_matroska(doc.file()) || film::is_avi(doc.file());
    // The core says more about what is wrong with these.
    let movie = boxed.then(|| Movie::read(doc.clone(), true, 0));
    let about = gst::about(path).map_err(|why| match &movie {
        _ if why.contains(gst::SYSTEMS) => format!("This {kind} file can't play: {}. {ELSEWHERE}", why.trim_end_matches('.')),
        Some(Err(why)) => format!("This {kind} file can't play. {why} {ELSEWHERE}"),
        _ => format!(
            "This {kind} file can't play. It may be damaged or cut short. GStreamer says: {} {ELSEWHERE}",
            why.trim_end_matches('.').to_owned() + "."
        ),
    })?;
    let film = Film::read(doc.file());
    if let Some(why) = about.lacks.as_ref().filter(|_| about.video.is_none() && film.of(Kind::Video).next().is_some()) {
        return Err(format!("This {kind} file can't play: {why}. {ELSEWHERE}"));
    }
    let mut codecs = Vec::new();
    codecs.extend(about.video.as_ref().map(|v| v.codec.clone()));
    codecs.extend(about.sound.as_ref().map(|s| s.codec.clone()));
    if let (None, Some(s)) = (&about.video, &about.sound) {
        codecs.extend(sound_shape(s.rate.into(), s.channels));
    }
    let mut codecs = codecs.join(", ");
    if let Some(why) = &about.lacks {
        codecs = format!("{codecs}  ·  {why}");
    }
    if let Some(Ok(m)) = movie.filter(|m| m.as_ref().is_ok_and(|m| !m.note.is_empty())) {
        codecs = format!("{codecs}  ·  {}", m.note);
    }
    // GStreamer hears the first sound, and the file may prefer another one.
    let sounds: Vec<_> = film.of(Kind::Sound).collect();
    let heard = sounds.iter().find(|t| t.preferred).or(sounds.first()).map(|t| t.id).filter(|_| sounds.len() > 1);
    let source = heard.and_then(|id| with_sound(doc.clone(), id).ok()).unwrap_or_else(|| Whole::source(doc.clone()));
    let mut info = MediaInfo::default();
    info.duration = about.seconds.or(Some(film.seconds)).filter(|s| *s > 0.0);
    info.frame_duration = about.video.as_ref().and_then(|v| v.fps).map(|f| 1.0 / f);
    info.natural_size = about.video.as_ref().map(|v| v.size);
    info.has_sound = about.sound.is_some();
    let turned = about.video.as_ref().map_or(0, |v| v.turned);
    Ok(Playable::Here(Found { source, whole: true, sound_only: about.video.is_none(), seconds: info.duration, codecs, info, heard, turned }))
}

/// The file as it is. Rune hands bytes only to parts of GStreamer that can't open anything else, but a file by its name to all.
struct Whole(Arc<Doc>);

impl Whole {
    fn source(doc: Arc<Doc>) -> MediaSource {
        MediaSource::Stream(MediaStream::new(Arc::new(Whole(doc))))
    }
}

impl ByteStream for Whole {
    fn len(&self) -> u64 {
        self.0.file().len() as u64
    }

    fn mime(&self) -> &str {
        "application/octet-stream"
    }

    fn ext(&self) -> &str {
        ""
    }

    fn read_at(&self, offset: u64, out: &mut [u8]) -> std::io::Result<usize> {
        let from = usize::try_from(offset).unwrap_or(usize::MAX);
        let Some(rest) = self.0.file().get(from..) else { return Ok(0) };
        let count = rest.len().min(out.len());
        out[..count].copy_from_slice(&rest[..count]);
        Ok(count)
    }
}

/// The same film with another of its sounds.
pub fn with_sound(doc: Arc<Doc>, id: u64) -> Result<MediaSource, String> {
    const GONE: &str = "This sound track can't be found.";
    if !film::is_avi(doc.file()) {
        return Ok(MediaSource::Stream(MediaStream::new(Arc::new(OneSound::new(doc, id).ok_or(GONE)?))));
    }
    let movie = Movie::read(doc, true, id)?;
    if movie.rate == 0 {
        return Err(format!("{} sound can't play as another track.", movie.sound));
    }
    Ok(MediaSource::Stream(MediaStream::new(Arc::new(Repacked(movie)))))
}

/// Small pictures of a film, which come one after the other.
pub struct Previews {
    ready: Arc<Mutex<Vec<Option<Pixels>>>>,
    stop: Arc<AtomicBool>,
}

impl Previews {
    pub fn start(_: &MediaSource, path: &Path, times: Vec<f64>, side: u32, exact: bool, waker: Waker) -> Previews {
        let out = Previews { ready: Arc::new(Mutex::new(vec![None; times.len()])), stop: Arc::default() };
        let (ready, stop, path) = (out.ready.clone(), out.stop.clone(), path.to_owned());
        thread::spawn(move || {
            // Without them the time still shows.
            let _ = gst::pictures(&path, &times, side, exact, |i, p| {
                if let (Ok(p), Ok(mut all)) = (p, ready.lock()) {
                    all[i] = Some(Pixels::from_rgba(p.width, p.height, p.pixels));
                }
                waker();
                !stop.load(Ordering::Relaxed)
            });
        });
        out
    }

    /// The one nearest to `at`, from 0 to 1, that is drawn.
    pub fn nearest(&self, at: f32) -> Option<Pixels> {
        let all = self.ready.lock().ok()?;
        let want = (at * all.len() as f32) as usize;
        all.iter().enumerate().filter_map(|(i, p)| Some((i.abs_diff(want), p.as_ref()?))).min_by_key(|p| p.0).map(|p| p.1.clone())
    }
}

impl Drop for Previews {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The picture at a time in full size, as a PNG file.
pub fn picture_at(_: MediaSource, path: &Path, at: f64) -> Result<Vec<u8>, String> {
    let mut out = Err("the film has none here".to_owned());
    gst::pictures(path, &[at + 0.0005], 16_384, true, |_, p| {
        out = p;
        false
    })?;
    let p = out?;
    Pixels::from_rgba(p.width, p.height, p.pixels).to_png().map_err(|e| e.to_string())
}

/// Every plugin that is installed counts, so Vorbis is never a question.
pub unsafe fn media_decoders() -> bool {
    true
}

// SAFETY, for both: the callers pass a path that ends with a zero, and places that are theirs.

pub unsafe fn media_tracks(path: *const c_char, out: *mut Tracks) {
    let Ok(about) = gst::about(Path::new(os_text(unsafe { CStr::from_ptr(path) }))) else { return };
    let sound = about.sound.unwrap_or_default();
    let tracks =
        Tracks { playable: true, video: about.video.map_or(0, |v| v.code), audio: sound.code, channels: sound.channels, rate: sound.rate.into() };
    unsafe { out.write(tracks) };
}

pub unsafe fn media_wave(path: *const c_char, peaks: *mut f32, count: usize, stop: *const AtomicBool) -> bool {
    let (path, peaks, stop) = unsafe { (CStr::from_ptr(path), std::slice::from_raw_parts_mut(peaks, count), &*stop) };
    gst::wave(Path::new(os_text(path)), peaks, stop).is_ok()
}
