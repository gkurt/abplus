//! Sound and film, through macOS, and through `ffmpeg` for what macOS can't read or write.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use super::{Class, Options, Place, Source, Work, native};
use crate::core::Movie;
use crate::media;
use crate::system::{self, IS_MACOS, NAME};

pub fn ffmpeg() -> Option<&'static Path> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    FOUND.get_or_init(|| system::tool("ffmpeg")).as_deref()
}

/// Whether this type can be made from a film or sound here. Outside macOS all of it goes through ffmpeg, which can lack an encoder.
pub fn writes(id: &str) -> bool {
    static ENCODERS: OnceLock<String> = OnceLock::new();
    if IS_MACOS {
        return true;
    }
    let Some(ffmpeg) = ffmpeg() else { return false };
    let all = ENCODERS.get_or_init(|| {
        let done = Command::new(ffmpeg).args(["-hide_banner", "-encoders"]).stdin(Stdio::null()).output();
        done.map(|d| String::from_utf8_lossy(&d.stdout).into_owned()).unwrap_or_default()
    });
    let has = |name: &str| all.split_whitespace().any(|w| w == name);
    match id {
        "mp4" | "mov" => has("libx264") && has("aac"),
        "hevc" => has("libx265") && has("aac"),
        "webm" => has("libvpx-vp9") && has("libopus"),
        "opus" => has("libopus"),
        "mp3" => has("libmp3lame"),
        _ => true,
    }
}

/// Writes the frames of a Matroska or AVI file as an MP4 file, untouched.
fn repacked(s: &Source, folder: &Path, work: &Work) -> Result<Option<PathBuf>, String> {
    let file = s.doc.file();
    if !file.starts_with(b"\x1a\x45\xdf\xa3") && !(file.starts_with(b"RIFF") && file.get(8..12) == Some(b"AVI ")) {
        return Ok(None);
    }
    let movie = Movie::read(s.doc.clone(), media::vorbis(), 0)?;
    if !movie.plays() {
        return Err(format!("{NAME} has no decoder for the {} in this file", if movie.video.is_empty() { &movie.sound } else { &movie.video }));
    }
    let path = folder.join(if movie.quicktime { ".film.mov" } else { ".film.mp4" });
    let mut out = super::table::create(&path)?;
    let (mut at, mut room) = (0, vec![0; 1 << 20]);
    while at < movie.size {
        work.check()?;
        let n = movie.copy(at, &mut room);
        if n == 0 {
            return Err("This film is cut short".into());
        }
        out.write_all(&room[..n]).map_err(super::table::no_room)?;
        at += n as u64;
    }
    out.flush().map_err(super::table::no_room)?;
    Ok(Some(path))
}

pub fn make(s: &Source, to: &Place, o: &Options, work: &Work) -> Result<String, String> {
    let id = to.format.id;
    if !IS_MACOS || matches!(id, "mp3" | "opus" | "mkv" | "webm") {
        return with_ffmpeg(s, to, o, work);
    }
    let here = || -> Result<String, String> {
        let film = repacked(s, to.folder, work)?;
        let path = film.as_deref().unwrap_or(&s.path);
        let out = to.file();
        let done = match id {
            "mp4" | "hevc" | "mov" => native::film(path, id == "mov", id == "hevc", &out, o, work)
                .map(|copied| if copied { "The video was copied without a loss of quality.".into() } else { String::new() }),
            "gif" => native::gif(path, &out, o, work).map(|cut| {
                if cut { "Only the first minute was converted, because files of this type are very large.".into() } else { String::new() }
            }),
            _ => {
                let kind = match id {
                    "wav" => b'w',
                    "aiff" => b'a',
                    "flac" => b'f',
                    "alac" => b'l',
                    _ => b'm',
                };
                native::sound(path, kind, &out, o, work).map(|()| String::new())
            }
        };
        if let Some(f) = film {
            let _ = fs::remove_file(f);
        }
        done
    };
    here().or_else(|why| {
        work.check()?;
        for left in [to.file(), to.with(".film.mp4"), to.folder.join(".film.mp4"), to.folder.join(".film.mov")] {
            let _ = fs::remove_file(left);
        }
        if ffmpeg().is_none() {
            return Err(format!("{}. With ffmpeg installed, AB+ can convert it", why.trim_end_matches('.')));
        }
        with_ffmpeg(s, to, o, work)
    })
}

/// How ffmpeg is told to encode video, with the encoder in the Mac's own hardware or with the usual ones.
fn encoder(hevc: bool, quality: f64) -> Vec<String> {
    let all: &[&str] = match (IS_MACOS, hevc) {
        (true, false) => &["-c:v", "h264_videotoolbox", "-q:v", &format!("{}", (quality * 0.75) as u32 + 1), "-pix_fmt", "yuv420p"],
        (true, true) => &["-c:v", "hevc_videotoolbox", "-q:v", &format!("{}", (quality * 0.7) as u32 + 1), "-tag:v", "hvc1"],
        (false, false) => &["-c:v", "libx264", "-crf", &format!("{}", 38 - (quality * 0.22) as u32), "-pix_fmt", "yuv420p"],
        (false, true) => &["-c:v", "libx265", "-crf", &format!("{}", 42 - (quality * 0.22) as u32), "-tag:v", "hvc1"],
    };
    all.iter().map(|a| (*a).to_owned()).collect()
}

fn with_ffmpeg(s: &Source, to: &Place, o: &Options, work: &Work) -> Result<String, String> {
    work.check()?;
    let id = to.format.id;
    let path = |p: &Path| {
        let mut out = std::ffi::OsString::from("file:");
        out.push(p);
        out
    };
    let film = matches!(id, "mp4" | "hevc" | "mov" | "mkv" | "webm");
    let q = f64::from(o.quality);
    let speed = format!("{}k", 64 + (q * 1.92) as u32);
    let mut how: Vec<String> = Vec::new();
    let say = |how: &mut Vec<String>, all: &[&str]| how.extend(all.iter().map(|a| (*a).to_owned()));
    match id {
        "mp4" | "hevc" | "mov" => {
            how.extend(encoder(id == "hevc", q));
            say(&mut how, &["-c:a", "aac", "-b:a", &speed, "-movflags", "+faststart"]);
        }
        // Matroska holds everything as it is.
        "mkv" if o.side.is_none() => say(&mut how, &["-c", "copy"]),
        "mkv" => {
            how.extend(encoder(false, q));
            say(&mut how, &["-c:a", "copy"]);
        }
        "webm" => say(
            &mut how,
            &[
                "-c:v",
                "libvpx-vp9",
                "-crf",
                &format!("{}", 52 - (q * 0.32) as u32),
                "-b:v",
                "0",
                "-row-mt",
                "1",
                "-deadline",
                "good",
                "-cpu-used",
                "4",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "libopus",
                "-b:a",
                "128k",
            ],
        ),
        "gif" => {}
        "mp3" => say(&mut how, &["-c:a", "libmp3lame", "-q:a", &format!("{}", ((100.0 - q) / 11.0) as u32)]),
        "opus" => say(&mut how, &["-c:a", "libopus", "-b:a", &format!("{}k", 32 + (q * 1.3) as u32)]),
        "wav" => say(&mut how, &["-c:a", "pcm_s16le"]),
        "aiff" => say(&mut how, &["-c:a", "pcm_s16be"]),
        "flac" => say(&mut how, &["-c:a", "flac"]),
        "alac" => say(&mut how, &["-c:a", "alac"]),
        _ => say(&mut how, &["-c:a", "aac", "-b:a", &speed]),
    }
    let size = |side: u32| format!("scale='if(gte(iw,ih),trunc(min(iw,{side})/2)*2,-2)':'if(gte(iw,ih),-2,trunc(min(ih,{side})/2)*2)'");
    if id == "gif" {
        say(
            &mut how,
            &[
                "-t",
                "60",
                "-filter_complex",
                &format!("[0:v:0]fps=12.5,{},split[a][b];[a]palettegen[p];[b][p]paletteuse", size(o.side.unwrap_or(480))),
            ],
        );
    } else if film {
        say(&mut how, &["-map", "0:v:0", "-map", "0:a:0?"]);
        if let Some(side) = o.side {
            say(&mut how, &["-vf", &size(side)]);
        }
    } else {
        say(&mut how, &["-map", "0:a:0", "-vn"]);
    }
    if o.bare {
        say(&mut how, &["-map_metadata", "-1"]);
    }
    let mut child = Command::new(ffmpeg().ok_or("ffmpeg isn't installed")?)
        // A playlist can name addresses, and must not reach them.
        .args(["-nostdin", "-hide_banner", "-n", "-protocol_whitelist", "file", "-i"])
        .arg(path(&s.path))
        .args(how)
        .arg(path(&to.file()))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("ffmpeg: {e}"))?;
    let mut told = child.stderr.take().ok_or("ffmpeg says nothing")?;
    let (mut said, mut room, mut whole) = (String::new(), [0; 4096], None);
    while let Ok(n @ 1..) = told.read(&mut room) {
        if let Err(why) = work.check() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(why);
        }
        said += &String::from_utf8_lossy(&room[..n]);
        whole = whole.or_else(|| clock(&said, "Duration: "));
        if let (Some(all), Some(at)) = (whole, clock(&said, "time=")) {
            work.part((at / f64::max(all, 0.1)) as f32);
        }
        if said.len() > 64 << 10 {
            said = said.chars().skip(said.chars().count() / 2).collect();
        }
    }
    if child.wait().is_ok_and(|s| s.success()) {
        return Ok("Made with ffmpeg.".into());
    }
    let why = said.lines().rev().map(str::trim).find(|l| !l.is_empty() && !l.contains("Conversion failed")).unwrap_or("it can't read this file");
    let what = if s.class == Class::Film { "film" } else { "sound" };
    Err(format!("ffmpeg can't convert this {what}: {why}"))
}

/// The seconds of the last time after `mark`, as ffmpeg writes them.
fn clock(said: &str, mark: &str) -> Option<f64> {
    let at = said.rfind(mark)? + mark.len();
    let text = said[at..].split([',', ' ', '\r', '\n']).next()?;
    text.split(':').try_fold(0.0, |all, part| Some(all * 60.0 + part.parse::<f64>().ok()?))
}

#[cfg(test)]
mod tests {
    use super::clock;

    #[test]
    fn times_of_ffmpeg() {
        assert_eq!(clock("x Duration: 00:01:02.50, start", "Duration: "), Some(62.5));
        assert_eq!(clock("time=00:00:01.00 a\rtime=00:00:03.00 b", "time="), Some(3.0));
        assert_eq!(clock("Duration: N/A,", "Duration: "), None);
    }
}
