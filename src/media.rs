//! Video and sound. macOS decodes, Rune draws the picture, and the controls sit below it.
//!
//! A file opens paused on its first picture with the sound on: going through a folder with the next-file key should
//! not start noises, and one press of Space or a click on the picture plays it.

use std::cell::Cell;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use rune::{
    Align, ByteStream, Drag, El, Icon, Key, KeyEvent, MediaInfo, MediaSource, MediaStream, Phase, Player, PlayerState, PointerEvent, Shape,
    SurfaceFit, ThumbnailPrecision, Thumbnails, Tx, Waker, col, el, icon, row, text,
};
use rune_kit::{Button, ButtonVariant, IconButton, IconButtonVariant, Kit};

use crate::State;
use crate::core::{Doc, Movie};
use crate::load::{file_name, is_document};
use crate::pane::{Pane, PaneId};
use crate::system::{IS_MACOS, NAME, c_path};
use crate::viewer::{Body, Make, Source, extension};
use crate::web;

pub mod film;
mod more;
pub mod subtitles;

use film::Film;
use more::More;

const VIDEO: [&str; 21] = [
    "mp4", "m4v", "mov", "qt", "3gp", "3g2", "avi", "mkv", "webm", "ogv", "mpg", "mpeg", "m2v", "m2ts", "mts", "ts", "vob", "wmv", "asf", "flv",
    "mxf",
];
const SOUND: [&str; 21] = [
    "mp3", "m4a", "m4b", "m4r", "aac", "wav", "wave", "aif", "aiff", "aifc", "caf", "flac", "ac3", "au", "snd", "amr", "ogg", "oga", "opus", "mka",
    "wma",
];

/// Whether files that end in `ext` hold video or sound, playable or not.
pub fn plays(ext: &str) -> bool {
    VIDEO.contains(&ext) || SOUND.contains(&ext)
}

/// Whether a name is that of a video, for going from one to the next.
pub fn is_video(name: &str) -> bool {
    VIDEO.contains(&&*extension(name))
}

/// The same for sound.
pub fn is_sound(name: &str) -> bool {
    SOUND.contains(&&*extension(name))
}

/// Whether a file has sound and no picture. Its name doesn't always say.
pub fn sound_only(path: &Path, ext: &str) -> bool {
    let tracks = tracks(path);
    SOUND.contains(&ext) || (tracks.audio != 0 && tracks.video == 0)
}

/// The sound of a file whose container has no reader of ours.
pub fn sound_of(path: &Path) -> Option<film::Track> {
    let t = tracks(path);
    let mut out = film::Track::new(1, film::Kind::Sound);
    (out.codec, out.rate, out.channels) = (codec_name(t.audio), t.rate as u32, t.channels);
    (t.audio != 0).then_some(out)
}

fn tracks(path: &Path) -> Tracks {
    let mut tracks = Tracks::default();
    if let Ok(p) = c_path(path) {
        // SAFETY: the path ends with a zero byte, and `Tracks` has the layout of the struct in media.m.
        unsafe { media_tracks(p.as_ptr(), &mut tracks) };
    }
    tracks
}

/// Whether macOS can decode Vorbis.
pub fn vorbis() -> bool {
    static VORBIS: OnceLock<bool> = OnceLock::new();
    // SAFETY: takes nothing, and any thread may call it.
    *VORBIS.get_or_init(|| unsafe { media_decoders() })
}

/// Pieces of the waveform. More than a wide panel has room for.
const PEAKS: usize = 1200;
/// Pictures for the preview over the scrub bar.
const PREVIEWS: usize = 100;
const PREVIEW: (f32, f32) = (160.0, 90.0);
/// Reading the sound of anything longer takes too long for a decoration.
const LONGEST_WAVE: f64 = 4.0 * 3600.0;
const SPEEDS: [f32; 10] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];
const KNOB: f32 = 12.0;

#[repr(C)]
#[derive(Default)]
pub struct Tracks {
    playable: bool,
    video: u32,
    audio: u32,
    channels: u32,
    rate: f64,
}

#[cfg(target_os = "macos")]
pub const WORKS: bool = true;

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn media_decoders() -> bool;
    fn media_tracks(path: *const std::ffi::c_char, out: *mut Tracks);
    fn media_wave(path: *const std::ffi::c_char, peaks: *mut f32, count: usize, stop: *const AtomicBool) -> bool;
}

#[cfg(target_os = "linux")]
#[path = "media/linux.rs"]
pub mod native;
#[cfg(windows)]
#[path = "media/windows.rs"]
pub mod native;
#[cfg(not(target_os = "macos"))]
pub use native::*;

/// Mute carries over to the next file. `more::Kept` has the volume.
static MUTED_ALL: AtomicBool = AtomicBool::new(false);

pub fn prepare(source: Source) -> Result<Make, String> {
    let ext = crate::viewer::extension(&source.name);
    let name = source.name.clone();
    let found = if source.path.extension().is_some_and(|e| e.eq_ignore_ascii_case(&ext)) {
        examine(&source.path, &ext, &source.doc)
    } else {
        Err("A compressed video or sound has to be unpacked before it can play.".into())
    };
    let found = match found {
        Ok(Playable::Here(f)) => f,
        Ok(Playable::InWebKit) => return Ok(web::film(source.path)),
        // Shown in the panel rather than as an error, so that another viewer can still be picked.
        Err(why) => return Ok(Box::new(move |_| Box::new(Unplayable { why }))),
    };
    let film = Film::read(source.doc.file());
    let beside = if found.sound_only { Vec::new() } else { subtitles::beside(&source.path) };
    let (whole, doc) = (source.path.clone(), source.doc);
    let stop = Arc::new(AtomicBool::new(false));
    let (send, peaks) = channel();
    let wants_wave = found.sound_only && matches!(found.source, MediaSource::File(_)) && found.seconds.is_some_and(|s| s < LONGEST_WAVE);
    let waking = Arc::new(Mutex::new(None::<Waker>));
    if wants_wave {
        let (path, stop, waking) = (source.path, stop.clone(), waking.clone());
        let read = move || {
            if let Some(p) = wave(&path, &stop) {
                let _ = send.send(p);
                if let Some(w) = waking.lock().ok().and_then(|w| w.clone()) {
                    w();
                }
            }
        };
        // Headless runs draw before a thread would be done.
        if cfg!(feature = "tooling") { read() } else { drop(thread::spawn(read)) }
    }
    Ok(Box::new(move |waker| {
        if let Ok(mut w) = waking.lock() {
            *w = Some(waker.clone());
        }
        let clip = if found.sound_only { Player::audio(found.source.clone()) } else { Player::new(found.source.clone()) };
        clip.set_volume(more::kept().volume);
        clip.set_muted(MUTED_ALL.load(Ordering::Relaxed));
        clip.set_waker(waker.clone());
        clip.preload();
        let mut out = Playing {
            more: More::new(whole, doc, film, beside, found.heard, waker.clone()),
            clip,
            source: found.source,
            name,
            codecs: found.codecs,
            info: found.info,
            waker,
            stop,
            peaks,
            wave: None,
            previews: None,
            hover: None,
            scrub: None,
            ticking: None,
            precise: false,
            seen: (0.0, PlayerState::Loading, None),
            width: Cell::new(800.0),
        };
        out.begin();
        Box::new(out)
    }))
}

struct Found {
    /// The sound track that the core picked.
    heard: Option<u64>,
    source: MediaSource,
    sound_only: bool,
    seconds: Option<f64>,
    codecs: String,
    info: MediaInfo,
}

enum Playable {
    Here(Found),
    /// WebKit has a decoder that the rest of macOS doesn't.
    InWebKit,
}

const ELSEWHERE: &str = if IS_MACOS {
    "Open it in another player such as IINA or VLC, or view its bytes with Hex."
} else {
    "Open it in another player such as VLC, or view its bytes with Hex."
};

/// Works out whether macOS can play the file. The error is a whole message for the panel.
fn examine(path: &Path, ext: &str, doc: &Arc<Doc>) -> Result<Playable, String> {
    let vorbis = vorbis();
    let file = doc.file();
    let container = match ext {
        "mkv" | "mka" => Some("Matroska"),
        "webm" => Some("WebM"),
        "ogv" => Some("Ogg video"),
        "avi" => Some("AVI"),
        "wmv" | "wma" | "asf" => Some("Windows Media"),
        "flv" => Some("Flash video"),
        "mxf" => Some("MXF"),
        _ => None,
    };
    let kind = container.map_or(format!(".{ext}"), |c| format!("{c} (.{ext})"));
    if file.starts_with(b"\x1a\x45\xdf\xa3") || file.starts_with(b"RIFF") && file.get(8..12) == Some(b"AVI ") {
        let movie = Movie::read(doc.clone(), vorbis, 0).map_err(|why| format!("This {kind} file can't play. {why} {ELSEWHERE}"))?;
        return match (&*movie.video, &*movie.sound) {
            ("VP8", _) if ext == "webm" && cfg!(target_os = "macos") => Ok(Playable::InWebKit),
            ("", "Vorbis") if !vorbis => decoded_by_rune(path, &kind, file),
            _ if !WORKS => later(),
            _ => repacked(movie, &kind),
        };
    }
    if matches!(ext, "ogg" | "oga" | "opus") {
        return decoded_by_rune(path, &kind, file);
    }
    if !WORKS {
        return later();
    }
    let tracks = tracks(path);
    let source = MediaSource::from(path);
    match MediaInfo::probe(source.clone()) {
        Ok(info) if tracks.playable => {
            let mut codecs: Vec<String> = [tracks.video, tracks.audio].into_iter().filter(|c| *c != 0).map(codec_name).collect();
            if tracks.audio != 0 && tracks.video == 0 && tracks.rate > 0.0 {
                codecs.extend(sound_shape(tracks.rate, tracks.channels));
            }
            Ok(Playable::Here(Found {
                source,
                sound_only: info.natural_size.is_none(),
                seconds: info.duration,
                codecs: codecs.join(", "),
                info,
                heard: None,
            }))
        }
        _ if container.is_some() => Err(format!("{NAME} can't play this {kind} file. {ELSEWHERE}")),
        _ => Err(format!("{NAME} can't play this {kind} file. It may be damaged or cut short, or use a codec that {NAME} doesn't have. {ELSEWHERE}")),
    }
}

fn later() -> Result<Playable, String> {
    Err(format!("Videos and sound can't play on {NAME} yet. {ELSEWHERE}"))
}

fn decoded_by_rune(path: &Path, kind: &str, file: &[u8]) -> Result<Playable, String> {
    // From memory.
    if file.len() > 200 << 20 {
        return Err(format!("{NAME} can't play {kind} files, and this one is too large to decode here (the limit is 200 MB). {ELSEWHERE}"));
    }
    Ok(Playable::Here(Found { source: path.into(), sound_only: true, seconds: None, codecs: String::new(), info: MediaInfo::default(), heard: None }))
}

/// A file whose container macOS can't read, as one it can.
fn repacked(movie: Movie, kind: &str) -> Result<Playable, String> {
    let (video, sound) = (movie.video.clone(), movie.sound.clone());
    let what = if video.is_empty() { format!("{sound} sound") } else { format!("{video} video") };
    if !movie.plays() {
        return Err(format!("{NAME} has no decoder for the {what} in this {kind} file. {ELSEWHERE}"));
    }
    let mut codecs: Vec<String> = [video.clone(), sound].into_iter().filter(|c| !c.is_empty()).collect();
    if video.is_empty() {
        codecs.extend(sound_shape(f64::from(movie.rate), movie.channels));
    } else if movie.rate == 0 {
        codecs.truncate(1);
    }
    let mut codecs = codecs.join(", ");
    if !movie.note.is_empty() {
        codecs = format!("{codecs}  ·  {}", movie.note);
    }
    let heard = Some(movie.heard).filter(|h| *h > 0);
    let source = MediaSource::Stream(MediaStream::new(Arc::new(Repacked(movie))));
    let info = MediaInfo::probe(source.clone()).map_err(|why| format!("{NAME} can't play this {kind} file: {why}. {ELSEWHERE}"))?;
    // macOS lists codecs of which it can only decode a part, so this tries a few pictures.
    let long = info.duration.unwrap_or(0.0);
    let pictures =
        Thumbnails::request(source.clone()).times([0.0, long * 0.3, long * 0.7]).max_size(64).precision(ThumbnailPrecision::NearestKeyframe);
    let decodes = || {
        let tried = pictures.start();
        tried.wait();
        tried.frames().iter().any(|p| p.is_ready())
    };
    if !video.is_empty() && !decodes() {
        return Err(format!(
            "{NAME} can't decode the {what} in this {kind} file. It may be damaged, or use a part of {video} that {NAME} doesn't have. {ELSEWHERE}"
        ));
    }
    Ok(Playable::Here(Found { source, sound_only: video.is_empty(), seconds: info.duration, codecs, info, heard }))
}

struct Repacked(Movie);

impl ByteStream for Repacked {
    fn len(&self) -> u64 {
        self.0.size
    }

    fn mime(&self) -> &str {
        if self.0.quicktime { "video/quicktime" } else { "video/mp4" }
    }

    fn ext(&self) -> &str {
        if self.0.quicktime { "mov" } else { "mp4" }
    }

    fn read_at(&self, offset: u64, out: &mut [u8]) -> std::io::Result<usize> {
        Ok(self.0.copy(offset, out))
    }
}

fn sound_shape(rate: f64, channels: u32) -> [String; 2] {
    [format!("{} kHz", rate / 1000.0), speakers(channels)]
}

pub fn speakers(channels: u32) -> String {
    match channels {
        1 => "mono".into(),
        2 => "stereo".into(),
        6 => "5.1".into(),
        8 => "7.1".into(),
        n => format!("{n} channels"),
    }
}

fn codec_name(code: u32) -> String {
    let code = code.to_be_bytes();
    match &code {
        b"avc1" | b"avc3" => "H.264",
        b"hvc1" | b"hev1" => "HEVC",
        b"dvh1" | b"dvhe" => "Dolby Vision",
        b"av01" => "AV1",
        b"vp09" => "VP9",
        b"mp4v" => "MPEG-4",
        b"mp2v" | b"m2v1" => "MPEG-2",
        b"mp1v" => "MPEG-1",
        b"jpeg" | b"mjpg" | b"mjpa" => "Motion JPEG",
        b"apco" | b"apcs" | b"apcn" | b"apch" | b"ap4h" | b"ap4x" => "ProRes",
        b"aac " | b"mp4a" => "AAC",
        b"aach" | b"aacp" => "HE-AAC",
        b".mp3" => "MP3",
        b".mp2" => "MP2",
        b"lpcm" => "PCM",
        b"alac" => "Apple Lossless",
        b"flac" => "FLAC",
        b"opus" => "Opus",
        b"ac-3" => "Dolby Digital",
        b"ec-3" => "Dolby Digital Plus",
        b"ulaw" => "µ-law",
        b"alaw" => "A-law",
        b"samr" => "AMR",
        _ => return String::from_utf8_lossy(&code).trim().to_owned(),
    }
    .into()
}

/// The loudest sample of each piece of the file, scaled so that the loudest of all is 1.
fn wave(path: &Path, stop: &AtomicBool) -> Option<Vec<f32>> {
    let path = c_path(path).ok()?;
    let mut peaks = vec![0.0; PEAKS];
    // SAFETY: the path ends with a zero byte, `peaks` has room for `PEAKS`, and `stop` outlives the call.
    unsafe { media_wave(path.as_ptr(), peaks.as_mut_ptr(), PEAKS, stop) }.then_some(())?;
    let top = peaks.iter().copied().fold(0.0, f32::max);
    if top > 0.0 {
        peaks.iter_mut().for_each(|p| *p /= top);
    }
    Some(peaks)
}

/// Says why a file does not play.
struct Unplayable {
    why: String,
}

impl Body for Unplayable {
    fn view(&self, _: &State, _: &Pane, k: &Kit) -> El {
        trouble(&self.why, k)
    }

    fn tools(&self, pane: &Pane, _: f32, k: &Kit) -> Vec<El> {
        others(pane, k)
    }
}

fn trouble(why: &str, k: &Kit) -> El {
    col()
        .key("trouble")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .center()
        .px(24.0)
        .child(text(why).font(k.ty.body).color(k.c.text_muted).wrap().max_w(440.0).align(Align::Center).role("status"))
}

pub struct Playing {
    clip: Player,
    more: More,
    source: MediaSource,
    name: String,
    codecs: String,
    info: MediaInfo,
    waker: Waker,
    /// Ends the worker that reads the waveform.
    stop: Arc<AtomicBool>,
    peaks: Receiver<Vec<f32>>,
    wave: Option<Vec<f32>>,
    /// Asked for when the pointer first rests on the scrub bar.
    previews: Option<Thumbnails>,
    /// Where the pointer is on the scrub bar, from 0 to 1.
    hover: Option<f32>,
    /// The time being dragged to.
    scrub: Option<f64>,
    /// Wakes the window while the file plays, until this becomes false.
    ticking: Option<Arc<AtomicBool>>,
    /// It wakes the window often enough for subtitles.
    precise: bool,
    /// The time, the state and the time of the picture drawn last.
    seen: (f64, PlayerState, Option<f64>),
    /// The panel's. `tools` runs before `view`, which isn't told.
    width: Cell<f32>,
}

impl Drop for Playing {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.tick(false);
        self.keep_place(true);
        self.clip.pause();
    }
}

impl Playing {
    fn seconds(&self) -> f64 {
        self.clip.duration().or(self.info.duration).filter(|d| *d > 0.0).unwrap_or(self.more.seconds())
    }

    fn time(&self) -> f64 {
        self.scrub.unwrap_or_else(|| self.clip.time()).clamp(0.0, self.seconds().max(0.0))
    }

    fn toggle(&mut self) {
        if self.clip.is_playing() { self.clip.pause() } else { self.clip.play() }
    }

    fn skip(&mut self, by: f64) {
        self.clip.seek((self.clip.time() + by).clamp(0.0, self.seconds()));
    }

    fn step(&mut self, frames: i32) {
        self.clip.step(frames);
    }

    /// To the next slower or faster speed.
    fn change_speed(&mut self, by: isize) {
        let at = SPEEDS.iter().position(|s| *s >= self.clip.rate() - 0.01).unwrap_or(3);
        self.clip.set_rate(SPEEDS[at.saturating_add_signed(by).min(SPEEDS.len() - 1)]);
    }

    fn set_volume(&mut self, volume: f32) {
        self.clip.set_volume(volume);
        self.clip.set_muted(volume <= 0.0);
        self.keep_level();
    }

    fn mute(&mut self) {
        let silent = self.clip.muted() || self.clip.volume() <= 0.0;
        if silent && self.clip.volume() <= 0.0 {
            self.clip.set_volume(1.0);
        }
        self.clip.set_muted(!silent);
        self.keep_level();
    }

    fn keep_level(&self) {
        MUTED_ALL.store(self.clip.muted(), Ordering::Relaxed);
        let volume = self.clip.volume();
        if volume > 0.0 {
            more::keep(|k| k.volume = volume);
        }
    }

    /// Starts or ends the thread that moves the scrub bar along. A longer file needs fewer steps.
    fn tick(&mut self, on: bool) {
        let precise = self.more.needs_time();
        if on == self.ticking.is_some() && (!on || precise == self.precise) {
            return;
        }
        self.precise = precise;
        if let Some(t) = self.ticking.take() {
            t.store(false, Ordering::Relaxed);
        }
        if !on {
            return;
        }
        let (alive, waker) = (Arc::new(AtomicBool::new(true)), self.waker.clone());
        self.ticking = Some(alive.clone());
        // Subtitles have to be on time.
        let longest = if self.more.needs_time() { 0.04 } else { 0.2 };
        let pause = Duration::from_secs_f64((self.seconds() / 1500.0).clamp(1.0 / 30.0, longest));
        thread::spawn(move || {
            while alive.load(Ordering::Relaxed) {
                thread::sleep(pause);
                waker();
            }
        });
    }

    /// The waveform has a line where the scrub bar has a knob.
    fn knob(&self) -> f32 {
        if self.wave.is_some() { 0.0 } else { KNOB }
    }

    fn drag(&mut self, d: &Drag) {
        let long = self.seconds();
        if long <= 0.0 {
            return;
        }
        let to = f64::from(along(d.x, d.w, self.knob())) * long;
        self.hover = Some(along(d.x, d.w, self.knob()));
        match d.phase {
            Phase::Up => {
                self.scrub = None;
                self.clip.seek(if d.cancelled() { f64::from(d.data) } else { to });
            }
            _ => {
                self.scrub = Some(to);
                self.clip.seek_fast(to);
            }
        }
    }

    fn hover(&mut self, at: Option<f32>) {
        self.hover = at;
        let long = self.seconds();
        if at.is_none() || self.previews.is_some() || self.clip.is_audio() || long <= 0.0 {
            return;
        }
        let times = (0..PREVIEWS).map(|i| (i as f64 + 0.5) * long / PREVIEWS as f64);
        // A short video can have a single keyframe, and a long one has too much between them to decode.
        let precision = if long < 120.0 { ThumbnailPrecision::Exact } else { ThumbnailPrecision::NearestKeyframe };
        let asked = Thumbnails::request(self.source.clone()).times(times).max_size(PREVIEW.0 as u32 * 2).precision(precision);
        self.previews = Some(asked.waker(self.waker.clone()).start());
    }
}

impl Body for Playing {
    fn view(&self, _: &State, pane: &Pane, k: &Kit) -> El {
        if let PlayerState::Failed(e) = self.clip.state() {
            return trouble(&format!("This file can't play: {e}"), k);
        }
        let id = pane.id;
        let beside = pane.open.as_ref().map_or([false; 2], |o| o.beside);
        if self.clip.is_audio() { self.sound(id, beside, k) } else { self.video(id, beside, k) }
    }

    fn summary(&self) -> String {
        let mut out = Vec::new();
        if self.seconds() > 0.0 {
            out.push(clock(self.seconds()));
        }
        if let Some((w, h)) = self.clip.natural_size().or(self.info.natural_size) {
            out.push(format!("{w} × {h}"));
        }
        if let Some(f) = self.clip.frame_duration().or(self.info.frame_duration).filter(|f| *f > 0.0) {
            out.push(format!("{} fps", ((100.0 / f).round() / 100.0)));
        }
        if !self.codecs.is_empty() {
            out.push(self.codecs.clone());
        }
        out.join("  ·  ")
    }

    fn tools(&self, _: &Pane, width: f32, _: &Kit) -> Vec<El> {
        self.width.set(width);
        Vec::new()
    }

    fn over(&self, pane: &Pane, k: &Kit, layer: &mut Vec<El>) {
        self.menu(pane.id).build_overlay(k, layer);
    }

    fn frame(&mut self, now: f64, tx: &mut Tx) -> bool {
        self.tick_more(now, tx)
    }

    fn on_key(&mut self, ev: &KeyEvent, _: &mut Tx) -> bool {
        if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt {
            return false;
        }
        if self.more_keys(ev) {
            return true;
        }
        match &ev.key {
            Key::Text(t) => match t.as_str() {
                " " | "k" => self.toggle(),
                "," => self.step(-1),
                "." => self.step(1),
                "<" => self.change_speed(-1),
                ">" => self.change_speed(1),
                "m" => self.mute(),
                "l" => self.clip.set_looping(!self.clip.looping()),
                _ => return false,
            },
            Key::Left => self.skip(-5.0),
            Key::Right => self.skip(5.0),
            Key::Up => self.set_volume((self.level() + 0.1).min(1.0)),
            Key::Down => self.set_volume((self.level() - 0.1).max(0.0)),
            Key::Home => self.clip.seek(0.0),
            Key::End => self.clip.seek(self.seconds()),
            _ => return false,
        }
        true
    }

    fn poll(&mut self) -> bool {
        let mut changed = false;
        if let Ok(p) = self.peaks.try_recv() {
            self.wave = Some(p);
            changed = true;
        }
        changed |= self.absorb();
        let playing = self.clip.is_playing() && self.clip.state() == PlayerState::Playing;
        self.tick(playing);
        let now = (self.clip.time(), self.clip.state(), self.clip.presented_time());
        changed |= now != self.seen || self.hover.is_some();
        self.seen = now;
        changed
    }

    fn start(&mut self) {
        self.clip.play();
    }

    fn shown(&mut self, on: bool) {
        if !on {
            self.keep_place(true);
            self.clip.pause();
            self.tick(false);
            self.hover = None;
        }
    }
}

impl State {
    /// Goes to another video or sound of the folder, which plays when this one did.
    pub fn play_another(&mut self, id: PaneId, by: isize) {
        let playing = self.body::<Playing>(id).is_some_and(|p| p.clip.is_playing());
        let name = self.pane(id).and_then(Pane::path).map(|p| file_name(p)).unwrap_or_default();
        if self.step_among(id, by, if is_sound(&name) { is_sound } else { is_video })
            && let Some(p) = self.pane_mut(id)
        {
            p.start = playing;
        }
    }
}

/// The button for the video or sound before or after this one in its folder.
pub fn another(id: PaneId, name: &str, by: isize, there: bool, k: &Kit) -> El {
    let what = if is_sound(name) { "sound" } else { "video" };
    let (glyph, way, key) = if by < 0 { (&PREVIOUS, "Previous", "P") } else { (&NEXT, "Next", "N") };
    IconButton::new(glyph)
        .variant(IconButtonVariant::Ghost)
        .help(format!("{way} {what} in the folder"))
        .shortcut(key)
        .disabled(!there)
        .on_press(move |s: &mut State| s.play_another(id, by))
        .build(k)
        .key(format!("another{by}"))
}

/// Both of them, for a player without buttons of ours.
pub fn others(pane: &Pane, k: &Kit) -> Vec<El> {
    let name = pane.path().map(|p| file_name(p)).unwrap_or_default();
    let beside = pane.open.as_ref().map_or([false; 2], |o| o.beside);
    [-1, 1].map(|by| another(pane.id, &name, by, beside[usize::from(by > 0)], k)).into()
}

/// The same for a document, which has no player.
pub fn documents(pane: &Pane, k: &Kit) -> Vec<El> {
    let (id, name) = (pane.id, pane.path().map(|p| file_name(p)).unwrap_or_default());
    let Some(o) = pane.open.as_ref().filter(|o| pane.with.is_none() && is_document(&name) && !crate::edit::is_editor(o.viewer)) else {
        return Vec::new();
    };
    let one = |by: isize| {
        let (glyph, way) = if by < 0 { (&PREVIOUS, "Previous") } else { (&NEXT, "Next") };
        IconButton::new(glyph)
            .variant(IconButtonVariant::Ghost)
            .help(format!("{way} document in the folder"))
            .disabled(!o.beside[usize::from(by > 0)])
            .on_press(move |s: &mut State| _ = s.step_among(id, by, is_document))
            .build(k)
            .key(format!("document{by}"))
    };
    vec![one(-1), one(1)]
}

/// Runs `f` on the player of a panel.
fn with(id: PaneId, f: impl Fn(&mut Playing) + 'static) -> impl Fn(&mut State) + 'static {
    move |s| {
        if let Some(p) = s.body_mut::<Playing>(id) {
            f(p);
        }
    }
}

impl Playing {
    /// What the speaker plays, 0 when muted.
    fn level(&self) -> f32 {
        if self.clip.muted() { 0.0 } else { self.clip.volume() }
    }

    fn video(&self, id: PaneId, beside: [bool; 2], k: &Kit) -> El {
        let mut picture = el()
            .key("picture")
            .label(if self.clip.is_playing() { "Pause" } else { "Play" })
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .fill(rune::Color::BLACK)
            .center()
            .video(&self.clip, SurfaceFit::Fit)
            .on_layout(move |s: &mut State, r| {
                if let Some(p) = s.body_mut::<Playing>(id) {
                    p.picture_is(r[3]);
                }
            })
            .on_press(with(id, Playing::toggle));
        // Until it first plays, and at the end, a large button says what a click does.
        let still = !self.clip.is_playing() && self.scrub.is_none();
        if still && (self.clip.time() < 0.001 || self.clip.state() == PlayerState::Ended) {
            picture = picture.child(
                el().key("start")
                    .size(64.0, 64.0)
                    .radius(32.0)
                    .fill(rune::Color::srgba(0x0000_008c))
                    .center()
                    .a11y_hidden()
                    .child(icon(&PLAY, 28.0).color(rune::Color::WHITE)),
            );
        }
        picture = picture.children(self.over_picture(id, k));
        col().key("video").w_full().grow(1.0).min_h(0.0).child(picture).child(
            col()
                .key("controls")
                .w_full()
                .px(12.0)
                .pt(8.0)
                .pb(10.0)
                .gap(2.0)
                .fill(k.c.page)
                .child(self.scrub_bar(id, 22.0, k))
                .child(self.buttons(id, beside, k)),
        )
    }

    fn sound(&self, id: PaneId, beside: [bool; 2], k: &Kit) -> El {
        let tall = if self.wave.is_some() { 96.0 } else { 28.0 };
        col().key("sound").w_full().grow(1.0).min_h(0.0).center().px(24.0).fill(k.c.bg_base).child(
            col()
                .key("card")
                .w_full()
                .max_w(720.0)
                .gap(14.0)
                .child(
                    col()
                        .w_full()
                        .gap(3.0)
                        .child(text(&self.name).key("song").font(k.ty.body_medium).color(k.c.text_base).w_full().truncate_middle())
                        .child(
                            text(if self.codecs.is_empty() { "Sound" } else { &self.codecs })
                                .key("codecs")
                                .font(k.ty.text_small)
                                .color(k.c.text_muted),
                        ),
                )
                .child(self.scrub_bar(id, tall, k))
                .child(self.buttons(id, beside, k))
                .children(self.told(k)),
        )
    }

    fn buttons(&self, id: PaneId, [before, after]: [bool; 2], k: &Kit) -> El {
        let width = self.width.get();
        let button = |i: &'static Icon, help: &str| IconButton::new(i).variant(IconButtonVariant::Ghost).help(help);
        let playing = self.clip.is_playing();
        let mut out = row().key("buttons").w_full().h(32.0).gap(4.0).center_y();
        out = out.child(another(id, &self.name, -1, before, k)).child(
            button(if playing { &PAUSE } else { &PLAY }, if playing { "Pause" } else { "Play" })
                .shortcut("Space")
                .on_press(with(id, Playing::toggle))
                .build(k)
                .key("play"),
        );
        out = out.child(another(id, &self.name, 1, after, k));
        if !self.clip.is_audio() && width > 420.0 {
            out = out
                .child(button(&BACK, "Previous frame").shortcut(",").on_press(with(id, |p| p.step(-1))).build(k).key("frame-back"))
                .child(button(&FORWARD, "Next frame").shortcut(".").on_press(with(id, |p| p.step(1))).build(k).key("frame-forward"));
        }
        // The exact time matters when going frame by frame.
        let exact = !self.clip.is_audio() && !playing && self.time() > 0.0;
        let at = self.scrub.or(self.clip.presented_time()).unwrap_or_else(|| self.time());
        let now = if exact { format!("{}.{:02}", clock(at.floor()), (at.fract() * 100.0) as u32) } else { clock(self.time().floor()) };
        out = out.child(text(format!("{now} / {}", clock(self.seconds()))).key("time").font(k.ty.mono).color(k.c.text_muted).pl(6.0).shrink_by(0.0));
        let chapter = self.more.chapter(self.time()).filter(|_| width > 620.0).map(|c| self.more.chapters()[c].name.clone());
        let chapter = chapter.map(|c| text(c).key("chapter").font(k.ty.text_small).color(k.c.text_muted).pl(8.0).min_w(0.0).truncate());
        out = out.child(row().key("said").grow(1.0).min_w(0.0).children(chapter));
        if !self.clip.is_audio() && self.more.has_text() && width > 340.0 {
            let on = self.text_is_on();
            out = out.child(
                button(&more::SUBTITLES, if on { "Hide the subtitles" } else { "Show the subtitles" })
                    .shortcut("C")
                    .pressed(on)
                    .on_press(with(id, Playing::toggle_text))
                    .build(k)
                    .key("subtitles-button"),
            );
        }
        let rate = self.clip.rate();
        if (rate - 1.0).abs() > 0.01 {
            out = out.child(
                Button::new(format!("{rate}×"))
                    .variant(ButtonVariant::Ghost)
                    .help("Back to the usual speed")
                    .on_press(with(id, |p| p.clip.set_rate(1.0)))
                    .build(k)
                    .key("speed"),
            );
        }
        if self.clip.looping() {
            let stop = with(id, |p: &mut Playing| p.clip.set_looping(false));
            out = out.child(button(&LOOP, "Stop repeating").shortcut("L").pressed(true).on_press(stop).build(k).key("loop"));
        }
        if self.clip.has_sound() != Some(false) {
            let silent = self.level() <= 0.0;
            out = out.child(
                button(if silent { &MUTED } else { &SPEAKER }, if silent { "Unmute" } else { "Mute" })
                    .shortcut("M")
                    .on_press(with(id, Playing::mute))
                    .build(k)
                    .key("mute"),
            );
            if width > 480.0 {
                out = out.child(self.volume_bar(id, k));
            }
        }
        out.child(self.menu_button(id, k))
    }

    fn volume_bar(&self, id: PaneId, k: &Kit) -> El {
        let level = self.level();
        let (rest, done) = (k.c.layer_03, k.c.text_base);
        el().key("volume")
            .role("slider")
            .label("Volume")
            .range_value(f64::from(level), 0.0, 1.0)
            .size(76.0, 24.0)
            .on_step(move |s: &mut State, steps, _| {
                if let Some(p) = s.body_mut::<Playing>(id) {
                    p.set_volume((p.level() + steps as f32 * 0.1).clamp(0.0, 1.0));
                }
            })
            .on_drag(move |s: &mut State, d: &mut Drag, _| {
                if let Some(p) = s.body_mut::<Playing>(id) {
                    p.set_volume(along(d.x, d.w, KNOB));
                }
            })
            .shape_with(move |[w, h], _| slider(Shape::new(), w, h, level, rest, done))
    }

    /// The scrub bar, or the waveform when there is one, with a preview over it under the pointer.
    fn scrub_bar(&self, id: PaneId, tall: f32, k: &Kit) -> El {
        let long = self.seconds();
        let part = if long > 0.0 { (self.time() / long) as f32 } else { 0.0 };
        let (rest, done, faint) = (k.c.layer_03, k.c.text_base, k.c.text_faint);
        let hover = self.hover.filter(|_| long > 0.0);
        let knob = self.knob();
        let wave = self.wave.clone();
        let place = move |t: f64| if long > 0.0 { (t / long) as f32 } else { 0.0 };
        let marks: Vec<f32> = self.more.chapters().iter().filter(|c| c.at > 0.0 && c.at < long).map(|c| place(c.at)).collect();
        let repeats = self.more.part.map(|p| p.map(place));
        let (gap, accent) = (if wave.is_some() { k.c.text_faint } else { k.c.page }, k.c.text_accent);
        let bar =
            el().key("scrub")
                .role("slider")
                .label("Position")
                .w_full()
                .h(tall)
                .range_value(self.time(), 0.0, long.max(1e-6))
                .a11y_value(clock(self.time()))
                .on_step(move |s: &mut State, steps, _| {
                    if let Some(p) = s.body_mut::<Playing>(id) {
                        p.skip(steps as f64 * 5.0);
                    }
                })
                .on_pointer_move_local(move |s: &mut State, p: PointerEvent, _| {
                    if let Some(b) = s.body_mut::<Playing>(id) {
                        b.hover(Some(along(p.x, p.w, b.knob())));
                    }
                })
                .on_hover_change(move |s: &mut State, inside, _| {
                    if let Some(p) = s.body_mut::<Playing>(id).filter(|_| !inside) {
                        p.hover(None);
                    }
                })
                .on_drag(move |s: &mut State, d: &mut Drag, _| {
                    let Some(p) = s.body_mut::<Playing>(id) else { return };
                    if d.phase == Phase::Down {
                        d.data = p.clip.time() as f32;
                    }
                    p.drag(d);
                })
                .shape_with(move |[w, h], _| {
                    let mut out = Shape::new();
                    let x = |part: f32| knob / 2.0 + part * (w - knob);
                    if let Some(peaks) = &wave {
                        let bars = (w / 4.0).max(1.0) as usize;
                        for (i, loud) in bars_of(peaks, bars).into_iter().enumerate() {
                            let at = (i as f32 + 0.5) / bars as f32;
                            let tall = (loud * (h - 4.0)).max(2.0);
                            out = out.rect([x(at) - 1.0, (h - tall) / 2.0, 2.0, tall], if at <= part { done } else { faint });
                        }
                        out = out.rect([x(part) - 0.5, 0.0, 1.0, h], done);
                    } else {
                        out = slider(out, w, h, part, rest, done);
                    }
                    let (top, tall) = if wave.is_some() { (0.0, h) } else { (h / 2.0 - 2.0, 4.0) };
                    for at in marks.iter().filter(|m| wave.is_some() || (x(**m) - x(part)).abs() > KNOB / 2.0) {
                        out = out.rect([x(*at) - 1.0, top, if wave.is_some() { 1.0 } else { 2.0 }, tall], gap);
                    }
                    if let [Some(a), b] = repeats {
                        out = out.rect([x(a), 0.0, (x(b.unwrap_or(a)) - x(a)).max(2.0), 3.0], accent);
                    }
                    match hover {
                        Some(at) => out
                            .rect([x(at) - 0.5, if wave.is_some() { 0.0 } else { h / 2.0 - 5.0 }, 1.0, if wave.is_some() { h } else { 10.0 }], faint),
                        None => out,
                    }
                });
        let mut out = el().key("scrub-area").w_full().h(tall).child(bar);
        if let Some(at) = hover {
            out = out.child(self.preview(at, long, k));
        }
        out
    }

    /// The time under the pointer, with the picture there.
    fn preview(&self, at: f32, long: f64, k: &Kit) -> El {
        let ready = self.previews.as_ref().and_then(|p| nearest(p, at));
        let chapter = self.more.chapter(f64::from(at) * long).map(|c| self.more.chapters()[c].name.clone());
        let more = if chapter.is_some() { 18.0 } else { 0.0 };
        let (w, h) = if !self.clip.is_audio() {
            (PREVIEW.0 + 8.0, PREVIEW.1 + 30.0 + more)
        } else if chapter.is_some() {
            (180.0, 24.0 + more)
        } else {
            (56.0, 24.0)
        };
        let room = self.width.get() - if self.clip.is_audio() { 48.0 } else { 24.0 };
        let room = if self.clip.is_audio() { room.min(720.0) } else { room };
        let left = (KNOB / 2.0 + at * (room - KNOB) - w / 2.0).clamp(0.0, (room - w).max(0.0));
        let mut card = col()
            .key("preview")
            .absolute(left, -h - 6.0)
            .w(w)
            .h(h)
            .padding(4.0)
            .gap(2.0)
            .center()
            .radius(8.0)
            .fill(k.c.surface_raised)
            .border(1.0, k.c.border_base)
            .a11y_hidden();
        if !self.clip.is_audio() {
            let frame = el().key("frame").size(PREVIEW.0, PREVIEW.1).radius(5.0).fill(rune::Color::BLACK);
            card = card.child(if let Some(p) = ready { frame.pixels_fit(p.pixels(), SurfaceFit::Fit) } else { frame });
        }
        let chapter = chapter.map(|c| text(c).font(k.ty.text_xsmall).color(k.c.text_muted).max_w(w - 12.0).truncate());
        card.children(chapter).child(text(clock(f64::from(at) * long)).font(k.ty.mono).color(k.c.text_base))
    }
}

/// The preview nearest to `at` that is drawn.
fn nearest(all: &Thumbnails, at: f32) -> Option<&rune::Thumbnail> {
    let want = (at * all.len() as f32) as usize;
    all.frames().iter().enumerate().filter(|(_, f)| f.is_ready()).min_by_key(|(i, _)| i.abs_diff(want)).map(|(_, f)| f)
}

/// How far along a bar of `width` the point `x` is, from 0 to 1. A `knob` stays inside the bar.
fn along(x: f32, width: f32, knob: f32) -> f32 {
    ((x - knob / 2.0) / (width - knob).max(1.0)).clamp(0.0, 1.0)
}

fn slider(out: Shape, w: f32, h: f32, part: f32, rest: rune::Color, done: rune::Color) -> Shape {
    let (y, x) = (h / 2.0, KNOB / 2.0 + part * (w - KNOB));
    out.rounded_rect([0.0, y - 2.0, w, 4.0], 2.0, rest).rounded_rect([0.0, y - 2.0, x, 4.0], 2.0, done).rounded_rect(
        [x - KNOB / 2.0, y - KNOB / 2.0, KNOB, KNOB],
        KNOB / 2.0,
        done,
    )
}

/// The loudest of the peaks under each of `bars` bars.
fn bars_of(peaks: &[f32], bars: usize) -> Vec<f32> {
    (0..bars)
        .map(|i| {
            let from = i * peaks.len() / bars;
            let to = ((i + 1) * peaks.len() / bars).max(from + 1).min(peaks.len());
            peaks.get(from..to).map_or(0.0, |p| p.iter().copied().fold(0.0, f32::max))
        })
        .collect()
}

/// `1:02:03`, or `2:03` under an hour.
pub fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0).round() as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

static PLAY: Icon = Icon {
    name: "ab-play",
    view: 16.0,
    body: r#"<path d="M5 3.2v9.6a.6.6 0 0 0 .92.5l7.4-4.8a.6.6 0 0 0 0-1L5.92 2.7A.6.6 0 0 0 5 3.2z" fill="currentColor"/>"#,
};
static PAUSE: Icon = Icon {
    name: "ab-pause",
    view: 16.0,
    body: r#"<rect x="4" y="3" width="3" height="10" rx=".8" fill="currentColor"/><rect x="9" y="3" width="3" height="10" rx=".8" fill="currentColor"/>"#,
};
static PREVIOUS: Icon = Icon {
    name: "ab-previous-file",
    view: 16.0,
    body: r#"<path d="M8 4L3.5 8L8 12zM13 4L8.5 8L13 12z" fill="currentColor" stroke="currentColor" stroke-linejoin="round"/>"#,
};
static NEXT: Icon = Icon {
    name: "ab-next-file",
    view: 16.0,
    body: r#"<path d="M8 4L12.5 8L8 12zM3 4L7.5 8L3 12z" fill="currentColor" stroke="currentColor" stroke-linejoin="round"/>"#,
};
static BACK: Icon = Icon {
    name: "ab-frame-back",
    view: 16.0,
    body: r#"<path d="M10.5 4L5.5 8l5 4z" fill="currentColor" stroke="currentColor" stroke-width="1" stroke-linejoin="round"/><path d="M4 4v8" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#,
};
static FORWARD: Icon = Icon {
    name: "ab-frame-forward",
    view: 16.0,
    body: r#"<path d="M5.5 4l5 4-5 4z" fill="currentColor" stroke="currentColor" stroke-width="1" stroke-linejoin="round"/><path d="M12 4v8" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#,
};
static LOOP: Icon = Icon {
    name: "ab-loop",
    view: 16.0,
    body: r#"<path d="M3 7.5V7a2.5 2.5 0 0 1 2.5-2.5H13M11 2.5l2 2-2 2M13 8.5V9a2.5 2.5 0 0 1-2.5 2.5H3M5 13.5l-2-2 2-2" stroke="currentColor" stroke-width="1.2" fill="none" stroke-linecap="round" stroke-linejoin="round"/>"#,
};
static SPEAKER: Icon = Icon {
    name: "ab-speaker",
    view: 16.0,
    body: r#"<path d="M2.5 6.2v3.6h2.3L8 12.5v-9L4.8 6.2z" fill="currentColor" stroke="currentColor" stroke-width="1" stroke-linejoin="round"/><path d="M10.3 6a2.8 2.8 0 0 1 0 4M12 4.2a5.4 5.4 0 0 1 0 7.6" stroke="currentColor" stroke-width="1.2" fill="none" stroke-linecap="round"/>"#,
};
static MUTED: Icon = Icon {
    name: "ab-muted",
    view: 16.0,
    body: r#"<path d="M2.5 6.2v3.6h2.3L8 12.5v-9L4.8 6.2z" fill="currentColor" stroke="currentColor" stroke-width="1" stroke-linejoin="round"/><path d="M10.5 6.3l3.4 3.4M13.9 6.3l-3.4 3.4" stroke="currentColor" stroke-width="1.2" fill="none" stroke-linecap="round"/>"#,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Bytes, Mode};
    use std::path::PathBuf;

    fn sample(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("samples").join(name)
    }

    fn look_at(path: &Path) -> Result<Playable, String> {
        let name = path.file_name().unwrap().to_string_lossy();
        let doc = Doc::open(Bytes::read(path).unwrap(), &name, 0, Mode::Auto).unwrap();
        examine(path, &crate::viewer::extension(&name), &doc)
    }

    fn look(name: &str) -> Found {
        match look_at(&sample(name)) {
            Ok(Playable::Here(found)) => found,
            Ok(Playable::InWebKit) => panic!("{name} is for WebKit"),
            Err(why) => panic!("{name}: {why}"),
        }
    }

    fn look_at_bytes(name: &str, bytes: &[u8]) -> Result<Playable, String> {
        let path = std::env::temp_dir().join(format!("abplus-{}-{name}", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        let found = look_at(&path);
        let _ = std::fs::remove_file(&path);
        found
    }

    #[test]
    #[cfg_attr(not(target_os = "macos"), ignore = "later: videos and sound")]
    fn files_say_what_they_hold() {
        let film = look("clip.mp4");
        assert!(!film.sound_only);
        assert_eq!(film.info.natural_size, Some((320, 180)));
        assert_eq!(film.codecs, "H.264, AAC");
        let song = look("tone.m4a");
        assert!(song.sound_only);
        assert_eq!(song.codecs, "AAC, 44.1 kHz, mono");
        assert!(plays("mkv") && plays("mp3") && !plays("csv"));
    }

    #[test]
    #[cfg_attr(not(target_os = "macos"), ignore = "later: videos and sound")]
    fn other_containers_play_and_show_the_right_pictures() {
        for (name, codecs) in [("clip.mkv", "H.264, AAC"), ("clip-vp9.webm", "VP9, Opus"), ("clip.avi", "MPEG-4, MP3")] {
            let film = look(name);
            assert_eq!((film.codecs.as_str(), film.info.natural_size, film.info.has_sound), (codecs, Some((320, 180)), true), "{name}");
            assert!((film.seconds.unwrap() - 2.0).abs() < 0.06, "{name}: {:?}", film.seconds);
            assert!((film.info.frame_duration.unwrap() - 1.0 / 24.0).abs() < 0.001, "{name}: {:?}", film.info.frame_duration);
            let times = [1.52, 0.02, 0.52];
            let pictures = Thumbnails::request(film.source.clone()).times(times).precision(ThumbnailPrecision::Exact).start();
            pictures.wait();
            for (p, time) in pictures.frames().iter().zip(times) {
                let at = p.actual_time().unwrap_or(-1.0);
                assert!(p.is_ready() && at <= time + 0.001 && time < at + 1.0 / 24.0 + 0.001, "{name} at {time}: {at}");
            }
        }
        assert!(matches!(look_at(&sample("clip.webm")), Ok(Playable::InWebKit)));
    }

    #[test]
    fn a_repacked_file_reads_the_same_in_pieces() {
        let doc = Doc::open(Bytes::read(&sample("clip.mkv")).unwrap(), "clip.mkv", 0, Mode::Auto).unwrap();
        let movie = Movie::read(doc, false, 0).unwrap();
        let mut all = vec![0; movie.size as usize + 10];
        assert_eq!(movie.copy(0, &mut all), movie.size as usize);
        assert_eq!(&all[4..12], b"ftypisom");
        for at in (0..movie.size).step_by(997) {
            let mut part = [0; 300];
            let count = movie.copy(at, &mut part);
            assert_eq!(count, 300.min((movie.size - at) as usize));
            assert_eq!(part[..count], all[at as usize..at as usize + count]);
        }
        assert_eq!((movie.copy(movie.size, &mut all), movie.copy(u64::MAX, &mut all)), (0, 0));
    }

    #[test]
    #[cfg_attr(not(target_os = "macos"), ignore = "later: videos and sound")]
    fn a_file_that_cannot_play_says_why() {
        let mut avi = std::fs::read(sample("clip.avi")).unwrap();
        for i in 0..avi.len() - 4 {
            if &avi[i..i + 4] == b"XVID" {
                avi[i..i + 4].copy_from_slice(b"WMV3");
            }
        }
        let why = look_at_bytes("a.avi", &avi).err().unwrap();
        assert_eq!(
            why,
            "macOS has no decoder for the Windows Media video in this AVI (.avi) file. Open it in another player such as IINA or VLC, or view its bytes with Hex."
        );
        // Cut off, which must not crash or hang.
        let mp4 = std::fs::read(sample("clip.mp4")).unwrap();
        let why = look_at_bytes("cut.mp4", &mp4[..900]).err().unwrap();
        assert!(why.contains("damaged"), "{why}");
        let mkv = std::fs::read(sample("clip.mkv")).unwrap();
        let why = look_at_bytes("cut.mkv", &mkv[..60]).err().unwrap();
        assert!(why.starts_with("This Matroska (.mkv) file can't play. Its list of tracks is missing"), "{why}");
        let Ok(Playable::Here(half)) = look_at_bytes("half.mkv", &mkv[..mkv.len() / 2]) else { panic!("half a film plays") };
        assert!(half.codecs.ends_with("The file is damaged or cut short"), "{}", half.codecs);
    }

    #[test]
    #[cfg_attr(not(target_os = "macos"), ignore = "later: videos and sound")]
    fn the_waveform_follows_the_sound() {
        // Silent for the first half.
        let peaks = wave(&sample("tone.m4a"), &AtomicBool::new(false)).unwrap();
        let bars = bars_of(&peaks, 10);
        assert!(bars[1] < 0.05 && bars[8] > 0.8, "{bars:?}");
        assert!(wave(&sample("tone.m4a"), &AtomicBool::new(true)).is_none());
    }

    #[test]
    fn times_read_well() {
        assert_eq!(clock(5.0), "0:05");
        assert_eq!(clock(3725.0), "1:02:05");
        assert_eq!((along(0.0, 100.0, KNOB), along(50.0, 100.0, KNOB), along(200.0, 100.0, 0.0)), (0.0, 0.5, 1.0));
    }
}
