//! Playing on macOS and Windows, where Rune asks AVFoundation and Media Foundation what is in a file and what it looks like.

use std::path::Path;
use std::sync::Arc;

use rune::{MediaInfo, MediaSource, MediaStream, Pixels, ThumbnailPrecision, Thumbnails, Waker};

use super::film::{self, OneSound};
use super::{ELSEWHERE, Found, Playable, Repacked, codec_name, container, kind_of, sound_shape, tracks, vorbis};
use crate::core::{Doc, Movie};
use crate::system::NAME;
use crate::web;

/// Works out whether the system can play the file. The error is a whole message for the panel.
pub fn examine(path: &Path, ext: &str, doc: &Arc<Doc>) -> Result<Playable, String> {
    let vorbis = vorbis();
    let file = doc.file();
    let kind = kind_of(ext);
    if file.starts_with(b"\x1a\x45\xdf\xa3") || file.starts_with(b"RIFF") && file.get(8..12) == Some(b"AVI ") {
        let movie = Movie::read(doc.clone(), vorbis, 0).map_err(|why| format!("This {kind} file can't play. {why} {ELSEWHERE}"))?;
        return match (&*movie.video, &*movie.sound) {
            ("VP8", _) if ext == "webm" && web::WORKS => Ok(Playable::InWebKit),
            ("", "Vorbis") if !vorbis => decoded_by_rune(path, &kind, file),
            _ => repacked(movie, &kind),
        };
    }
    if matches!(ext, "ogg" | "oga" | "opus") {
        return decoded_by_rune(path, &kind, file);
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
                whole: true,
                sound_only: info.natural_size.is_none(),
                seconds: info.duration,
                codecs: codecs.join(", "),
                info,
                heard: None,
                turned: 0,
            }))
        }
        _ if container(ext).is_some() => Err(format!("{NAME} can't play this {kind} file. {ELSEWHERE}")),
        _ => Err(format!("{NAME} can't play this {kind} file. It may be damaged or cut short, or use a codec that {NAME} doesn't have. {ELSEWHERE}")),
    }
}

fn decoded_by_rune(path: &Path, kind: &str, file: &[u8]) -> Result<Playable, String> {
    // From memory.
    if file.len() > 200 << 20 {
        return Err(format!("{NAME} can't play {kind} files, and this one is too large to decode here (the limit is 200 MB). {ELSEWHERE}"));
    }
    Ok(Playable::Here(Found {
        source: path.into(),
        whole: true,
        sound_only: true,
        seconds: None,
        codecs: String::new(),
        info: MediaInfo::default(),
        heard: None,
        turned: 0,
    }))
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
    Ok(Playable::Here(Found { source, whole: false, sound_only: video.is_empty(), seconds: info.duration, codecs, info, heard, turned: 0 }))
}

/// Small pictures of a film, which come one after the other.
pub struct Previews(Thumbnails);

impl Previews {
    pub fn start(source: &MediaSource, _: &Path, times: Vec<f64>, side: u32, exact: bool, waker: Waker) -> Previews {
        let precision = if exact { ThumbnailPrecision::Exact } else { ThumbnailPrecision::NearestKeyframe };
        Previews(Thumbnails::request(source.clone()).times(times).max_size(side).precision(precision).waker(waker).start())
    }

    /// The one nearest to `at`, from 0 to 1, that is drawn.
    pub fn nearest(&self, at: f32) -> Option<Pixels> {
        let want = (at * self.0.len() as f32) as usize;
        let ready = self.0.frames().iter().enumerate().filter(|(_, f)| f.is_ready());
        ready.min_by_key(|(i, _)| i.abs_diff(want)).map(|(_, f)| f.pixels().clone())
    }
}

/// The picture at a time in full size, as a PNG file.
pub fn picture_at(source: MediaSource, _: &Path, at: f64) -> Result<Vec<u8>, String> {
    let one = Thumbnails::request(source).at(at + 0.0005).max_size(16_384).precision(ThumbnailPrecision::Exact).start();
    one.wait();
    let shot = one.frame(0).ok_or("the film has none here")?;
    if !shot.is_ready() {
        return Err(shot.error().unwrap_or("the film has none here").into());
    }
    shot.pixels().to_png().map_err(|e| e.to_string())
}

/// The same film with another of its sounds.
pub fn with_sound(doc: Arc<Doc>, id: u64) -> Result<MediaSource, String> {
    let source = if film::is_matroska(doc.file()) || film::is_avi(doc.file()) {
        let movie = Movie::read(doc, vorbis(), id)?;
        if movie.rate == 0 {
            return Err(format!("{NAME} can't play {} sound.", movie.sound));
        }
        MediaStream::new(Arc::new(Repacked(movie)))
    } else {
        MediaStream::new(Arc::new(OneSound::new(doc, id).ok_or("This sound track can't be found.")?))
    };
    let source = MediaSource::Stream(source);
    match MediaInfo::probe(source.clone()) {
        Ok(_) => Ok(source),
        Err(why) => Err(format!("This sound track can't play: {why}")),
    }
}
