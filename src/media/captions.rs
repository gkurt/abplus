//! libass and the bitmap decoders live in a child process. Only a worker waits on it.
//! At most one picture is in flight, so a slow frame never builds up a queue during a seek.
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use rune::{El, Pixels, Waker, el};

use super::film::{self, Track, Words};
use super::subtitles::{self, Cue, Line};
use crate::viewer::extension;

const UNAVAILABLE: &str = "The subtitle renderer is unavailable or could not read this track.";
const LARGE: &str = "This subtitle track is too large.";
type Query = [u32; 4];

pub struct Captions {
    pub text: Vec<Cue>,
    pub layer: Option<Layer>,
    pub notice: Option<String>,
}

impl Captions {
    fn plain(text: Vec<Cue>) -> Self {
        Self { text, layer: None, notice: None }
    }

    pub fn file(path: &Path, wake: Waker) -> Result<Self, String> {
        let ext = extension(&path.to_string_lossy());
        if matches!(&*ext, "idx" | "sub") {
            let paired = |ending: &str| if ext == ending { path.to_owned() } else { path.with_extension(ending) };
            let index = read(&paired("idx"), 4 << 20)?;
            let data = read(&paired("sub"), 128 << 20)?;
            let lines = vobsub(&index, &data)?;
            return Self::open("dvdsub", &index, &[], lines, Vec::new(), wake);
        }
        if ext == "sup" {
            let lines = pgs(&read(path, 64 << 20)?)?;
            return Self::open("pgssub", &[], &[], lines, Vec::new(), wake);
        }
        if !matches!(&*ext, "ass" | "ssa") {
            return subtitles::read(path).map(Self::plain);
        }
        let data = read(path, 16 << 20)?;
        let script = subtitles::decode(&data);
        Self::open("ass", script.as_bytes(), &[], Vec::new(), subtitles::parse(&script, &ext), wake)
    }

    pub fn embedded(file: &[u8], track: &Track, fonts: &[Range<usize>], wake: Waker) -> Result<Self, String> {
        let mode = match track.words {
            Words::Ass => "chunks",
            Words::Pictures => match track.codec.as_str() {
                "PGS" => "pgssub",
                "VobSub" => "dvdsub",
                "DVB" => "dvbsub",
                _ => return Err("Unknown bitmap subtitle format.".into()),
            },
            _ => return film::cues(file, track).map(Self::plain),
        };
        let lines = film::packets(file, track)?;
        if lines.is_empty() {
            return Err("This subtitle track is empty.".into());
        }
        let mut attached = Vec::new();
        let mut remaining = 32 << 20;
        let text = if track.words == Words::Ass {
            for font in fonts.iter().filter_map(|r| file.get(r.clone())).take(64) {
                if !font.is_empty() && font.len() <= remaining {
                    remaining -= font.len();
                    attached.push(font);
                }
            }
            subtitles::ass_lines(&String::from_utf8_lossy(&track.setup), &lines)
        } else {
            Vec::new()
        };
        Self::open(mode, &track.setup, &attached, lines, text, wake)
    }

    fn open(mode: &str, setup: &[u8], fonts: &[&[u8]], mut lines: Vec<Line>, text: Vec<Cue>, wake: Waker) -> Result<Self, String> {
        if lines.len() > 500_000 || lines.iter().map(|l| l.said.len()).sum::<usize>() > 80 << 20 {
            return Err(LARGE.into());
        }
        lines.sort_by_key(|l| l.from);
        match Engine::start(mode, setup, fonts, &lines) {
            Ok(engine) => Ok(Self { text, layer: Some(Layer::new(engine, wake, !matches!(mode, "ass" | "chunks"))), notice: None }),
            Err(_) if !text.is_empty() => Ok(Self { text, layer: None, notice: Some("ASS rendering is unavailable. Showing basic text.".into()) }),
            Err(_) => Err(UNAVAILABLE.into()),
        }
    }
}

fn read(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    let mut data = Vec::new();
    if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Err("This subtitle file is missing or isn't a regular file.".into());
    }
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let info = file.metadata().map_err(|e| e.to_string())?;
    if !info.is_file() || info.len() > limit {
        return Err(LARGE.into());
    }
    file.take(limit + 1).read_to_end(&mut data).map_err(|e| e.to_string())?;
    if data.len() as u64 > limit {
        return Err(LARGE.into());
    }
    Ok(data)
}

/// A Blu-ray SUP file wraps each segment in a signature and two 90 kHz timestamps.
fn pgs(mut bytes: &[u8]) -> Result<Vec<Line>, String> {
    let mut lines = Vec::new();
    let bad = "Damaged PGS subtitle file.";
    let mut start = None;
    let mut display = Vec::new();
    while !bytes.is_empty() {
        let header = bytes.first_chunk::<13>().ok_or(bad)?;
        if &header[..2] != b"PG" {
            return Err(bad.into());
        }
        let from = u64::from(u32::from_be_bytes(header[2..6].try_into().unwrap())) / 90;
        let end = 13 + usize::from(u16::from_be_bytes([header[11], header[12]]));
        // A display set has a single presentation time. Palette and object
        // segments can carry earlier timestamps and must stay in file order.
        display.extend_from_slice(bytes.get(10..end).ok_or(bad)?);
        if header[10] == 0x16 {
            start = Some(from);
        }
        if header[10] == 0x80 {
            if lines.len() >= 500_000 {
                return Err(LARGE.into());
            }
            lines.push(Line { from: start.take().ok_or(bad)?, lasts: None, said: std::mem::take(&mut display) });
        }
        bytes = &bytes[end..];
    }
    if !display.is_empty() || lines.is_empty() {
        return Err(bad.into());
    }
    Ok(lines)
}

/// VobSub's index points into a companion MPEG program stream. Only the first
/// language is used. Never take a filename from the index.
fn vobsub(index: &[u8], data: &[u8]) -> Result<Vec<Line>, String> {
    let mut lines = Vec::new();
    let bad = "Damaged VobSub subtitles.";
    let mut stream = None;
    let mut previous = None;
    let mut total = 0;
    for line in String::from_utf8_lossy(index).lines().map(str::trim) {
        if let Some((_, id)) = line.strip_prefix("id:").and_then(|s| s.split_once("index:")) {
            if !lines.is_empty() {
                break;
            }
            stream = Some(id.trim().parse::<u8>().ok().filter(|i| *i < 32).ok_or(bad)? + 0x20);
        }
        let Some(t) = line.strip_prefix("timestamp:") else { continue };
        let (time, pos) = t.split_once(", filepos:").ok_or(bad)?;
        let mut digits = time.trim().split(':').map(|s| s.parse::<u32>().map(u64::from).map_err(|_| bad));
        let mut part = || digits.next().ok_or(bad)?;
        let from = ((part()? * 60 + part()?) * 60 + part()?) * 1000 + part()?;
        let at = usize::from_str_radix(pos.trim(), 16).map_err(|_| bad)?;
        if previous.is_some_and(|last| last >= at) || lines.len() >= 100_000 {
            return Err(bad.into());
        }
        previous = Some(at);
        let mut said = Vec::new();
        for sector in data.get(at..).ok_or(bad)?.chunks(2048).take(128) {
            if !sector.starts_with(&[0, 0, 1, 0xba]) {
                return Err(bad.into());
            }
            let offset = 14 + usize::from(sector.get(13).ok_or(bad)? & 7);
            let packet = sector.get(offset..).ok_or(bad)?;
            if !packet.starts_with(&[0, 0, 1, 0xbd]) {
                continue;
            }
            let header = packet.first_chunk::<9>().ok_or(bad)?;
            let end = 6 + usize::from(u16::from_be_bytes([header[4], header[5]]));
            let (&id, bytes) = packet.get(9 + usize::from(header[8])..end).and_then(|p| p.split_first()).ok_or(bad)?;
            if stream.is_some_and(|s| s != id) {
                continue;
            }
            said.extend_from_slice(bytes);
            if let Some(&n) = said.first_chunk::<2>()
                && said.len() >= usize::from(u16::from_be_bytes(n))
            {
                break;
            }
        }
        if said.len() < 4 || usize::from(u16::from_be_bytes([said[0], said[1]])) != said.len() {
            return Err(bad.into());
        }
        total += said.len();
        if total > 64 << 20 {
            return Err(LARGE.into());
        }
        lines.push(Line { from, lasts: None, said });
    }
    if lines.is_empty() {
        return Err(bad.into());
    }
    Ok(lines)
}

fn program() -> Option<PathBuf> {
    let me = std::env::current_exe().ok()?;
    let dir = me.parent()?;
    if cfg!(target_os = "macos") && dir.ends_with("Contents/MacOS") || cfg!(target_os = "linux") && dir.ends_with("bin") {
        return Some(dir.join("abp-subtitles"));
    }
    option_env!("ABP_CAPTIONS").map(PathBuf::from)
}

struct Engine {
    child: Child,
    send: BufWriter<ChildStdin>,
    read: BufReader<ChildStdout>,
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Engine {
    fn start(mode: &str, setup: &[u8], fonts: &[&[u8]], lines: &[Line]) -> io::Result<Self> {
        let path = program().ok_or(io::ErrorKind::NotFound)?;
        #[cfg(target_os = "macos")]
        let mut command = {
            let mut c = Command::new("/usr/bin/sandbox-exec");
            c.args(["-p", "(version 1)(allow default)(deny network*)(deny file-write* (subpath \"/\"))"]).arg(path);
            c
        };
        #[cfg(not(target_os = "macos"))]
        let mut command = Command::new(path);
        let mut child = command.arg(mode).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
        let send = BufWriter::new(child.stdin.take().unwrap());
        let read = BufReader::new(child.stdout.take().unwrap());
        let block = |out: &mut BufWriter<ChildStdin>, b: &[u8]| -> io::Result<()> {
            out.write_all(&(b.len() as u32).to_ne_bytes())?;
            out.write_all(b)
        };
        let mut engine = Self { child, send, read };
        let send = &mut engine.send;
        block(send, setup)?;
        send.write_all(&(fonts.len() as u32).to_ne_bytes())?;
        for font in fonts {
            block(send, font)?;
        }
        send.write_all(&(lines.len() as u32).to_ne_bytes())?;
        for (i, line) in lines.iter().enumerate() {
            let duration = line.lasts.unwrap_or_else(|| {
                if mode == "chunks" {
                    lines.get(i + 1).and_then(|l| l.from.checked_sub(line.from)).filter(|n| *n > 0).unwrap_or(5000).min(10000)
                } else {
                    0
                }
            });
            for n in [line.from, duration] {
                send.write_all(&(n.min(u64::from(u32::MAX)) as u32).to_ne_bytes())?;
            }
            block(send, &line.said)?;
        }
        send.flush()?;
        if engine.byte()? != 1 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(engine)
    }

    fn byte(&mut self) -> io::Result<u8> {
        let mut byte = [0];
        self.read.read_exact(&mut byte)?;
        Ok(byte[0])
    }

    fn render(&mut self, q: Query) -> io::Result<Change> {
        for n in q {
            self.send.write_all(&n.to_ne_bytes())?;
        }
        self.send.flush()?;
        match self.byte()? {
            0 => return Ok(Change::Same),
            2 => return Ok(Change::Clear),
            1 => {}
            _ => return Err(io::ErrorKind::InvalidData.into()),
        }
        let mut fields = [0u32; 6];
        for f in &mut fields {
            let mut n = [0; 4];
            self.read.read_exact(&mut n)?;
            *f = u32::from_ne_bytes(n);
        }
        let [wide, tall, x, y, w, h] = fields;
        if !(1..=16384).contains(&wide)
            || !(1..=16384).contains(&tall)
            || w == 0
            || h == 0
            || x.saturating_add(w) > wide
            || y.saturating_add(h) > tall
            || w * h > 4096 * 2160
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut bytes = vec![0; (w * h * 4) as usize];
        self.read.read_exact(&mut bytes)?;
        let rect = [x as f32 / wide as f32, y as f32 / tall as f32, w as f32 / wide as f32, h as f32 / tall as f32];
        Ok(Change::Show(Picture { rect, pixels: (w, h, bytes) }))
    }
}

struct Picture<T> {
    rect: [f32; 4],
    pixels: T,
}
enum Change {
    Same,
    Clear,
    Show(Picture<(u32, u32, Vec<u8>)>),
}

pub struct Layer {
    send: Sender<Query>,
    replies: Receiver<io::Result<Change>>,
    last: Option<Query>,
    busy: bool,
    bitmap: bool,
    picture: Option<Picture<Pixels>>,
}

impl Layer {
    fn new(mut engine: Engine, wake: Waker, bitmap: bool) -> Self {
        let (send, requests) = mpsc::channel();
        let (done, replies) = mpsc::channel();
        thread::spawn(move || {
            while let Ok(q) = requests.recv() {
                let result = engine.render(q);
                let failed = result.is_err();
                if done.send(result).is_err() {
                    break;
                }
                wake();
                if failed {
                    break;
                }
            }
        });
        Self { send, replies, last: None, busy: false, picture: None, bitmap }
    }

    pub fn update(&mut self, time: f64, frame: [f32; 4], size: f32) -> Result<bool, String> {
        let mut changed = false;
        if self.busy
            && let Ok(result) = self.replies.try_recv()
        {
            self.busy = false;
            match result.map_err(|_| UNAVAILABLE)? {
                Change::Same => {}
                Change::Show(p) => {
                    let (w, h, rgba) = p.pixels;
                    self.picture = Some(Picture { rect: p.rect, pixels: Pixels::from_rgba(w, h, rgba) });
                    changed = true;
                }
                Change::Clear => {
                    self.picture = None;
                    changed = true;
                }
            }
        }
        let [_, _, w, h] = frame;
        if w <= 0. || h <= 0. {
            return Ok(changed);
        }
        let scale = 2.0f32.min(3840. / w.max(h)).min((8294400. / (w * h)).sqrt());
        let q = [(time * 1000.) as u32, (w * scale).round().max(1.) as u32, (h * scale).round().max(1.) as u32, (size * 1000.) as u32];
        if !self.busy && Some(q) != self.last {
            self.send.send(q).map_err(|_| UNAVAILABLE)?;
            self.busy = true;
            self.last = Some(q);
        }
        Ok(changed)
    }

    pub fn view(&self, frame: [f32; 4], size: f32) -> Option<El> {
        let p = self.picture.as_ref()?;
        let [mut x, mut y, mut w, mut h] = p.rect;
        // Scale a bitmap around its centre but keep all edges inside the picture.
        if self.bitmap && size != 1. {
            let factor = size.min(1. / w).min(1. / h);
            x = (x + w * (1. - factor) / 2.).clamp(0., (1. - w * factor).max(0.));
            y = (y + h * (1. - factor) / 2.).clamp(0., (1. - h * factor).max(0.));
            w *= factor;
            h *= factor;
        }
        let [left, top, wide, tall] = frame;
        Some(el().key("subtitle-image").absolute(left + x * wide, top + y * tall).size(w * wide, h * tall).pixels(&p.pixels).inert())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(engine: &mut Engine, at: u32) -> Picture<(u32, u32, Vec<u8>)> {
        let Change::Show(frame) = engine.render([at, 640, 360, 1000]).unwrap() else { panic!("Missing picture at {at}") };
        assert!(frame.pixels.2.as_chunks::<4>().0.iter().any(|p| p[3] > 0));
        frame
    }

    #[test]
    fn ass_positions_change_with_time() {
        if program().is_none() {
            return;
        }
        let script = include_str!("../../samples/tracks.fr.ass").replace(r"\pos(10,10)", r"\move(60,70,260,70)\c&H00FFFF&");
        let mut engine = Engine::start("ass", script.as_bytes(), &[], &[]).unwrap();
        let a = picture(&mut engine, 1050);
        let b = picture(&mut engine, 1550);
        assert!(b.rect[0] > a.rect[0] + 0.25);
        assert!(b.pixels.2.as_chunks::<4>().0.iter().any(|p| p[0] > 220 && p[1] > 220 && p[2] < 30 && p[3] > 220));
        assert!(matches!(engine.render([1900, 640, 360, 1000]).unwrap(), Change::Clear));
        let file = include_bytes!("../../samples/tracks.mkv");
        let film = film::Film::read(file);
        let track = film.tracks.iter().find(|t| t.words == Words::Ass).unwrap();
        let lines = film::packets(file, track).unwrap();
        let mut embedded = Engine::start("chunks", &track.setup, &[], &lines).unwrap();
        assert!(picture(&mut embedded, 500).rect[1] > 0.5);
        assert!(picture(&mut embedded, 1200).rect[1] < 0.2);
    }

    // Tiny synthetic rectangles, encoded with FFmpeg's DVD and DVB subtitle encoders.
    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn dvd_and_dvb_rectangles() {
        let dvd = hex("00320014041004100410041004100410041004100000002c0300700400f00506407306406b060004000c01ff004f002c02ff");
        let mut sector = vec![0; 2048];
        sector[..4].copy_from_slice(&[0, 0, 1, 0xba]);
        sector[14..24].copy_from_slice(&[0, 0, 1, 0xbd, 0, 54, 0x80, 0, 0, 0x20]);
        sector[24..74].copy_from_slice(&dvd);
        let idx = b"size: 720x576\nid: en, index: 0\ntimestamp: 00:00:00:200, filepos: 000000000\n";
        let packets = vobsub(idx, &sector).unwrap();
        assert_eq!(packets[0].said, dvd);
        assert!(vobsub(idx, &sector[..40]).is_err());
        if program().is_none() {
            return;
        }
        let mut engine = Engine::start("dvdsub", idx, &[], &packets).unwrap();
        let (w, h, _) = picture(&mut engine, 500).pixels;
        assert_eq!((w, h), (16, 8));
        assert!(matches!(engine.render([1400, 640, 360, 1000]).unwrap(), Change::Clear));
        let dvb = hex(
            "0f14000100050002cf023f0f10000100081e0b00ff006400640f120001000e000f005f108080ff015feb8080000f11000100100007001000084b00000300000000f0000f130001002f00000100140014110e7100f0110e7100f0110e7100f0110e7100f0110e7100f0110e7100f0110e7100f0110e7100f00f8000010000",
        );
        let mut engine = Engine::start("dvbsub", &[], &[], &[Line { from: 200, lasts: Some(900), said: dvb }]).unwrap();
        let (w, h, _) = picture(&mut engine, 500).pixels;
        assert_eq!((w, h), (16, 8));
        assert!(matches!(engine.render([1400, 640, 360, 1000]).unwrap(), Change::Clear));
    }

    #[test]
    fn pgs_clears_and_seeks_back() {
        let mut sup = Vec::new();
        for (time, segment) in [
            (200u32, "160013014000b4100000800000010000000000500086"),
            (100, "140007000001eb8080ff"),
            (200, "150015000000c000000e0010000200900100000090010000"),
            (200, "800000"),
            (1500, "16000b014000b410000080000000"),
            (1500, "800000"),
        ] {
            sup.extend(b"PG");
            sup.extend((time * 90).to_be_bytes());
            sup.extend([0; 4]);
            sup.extend(hex(segment));
        }
        assert!(pgs(&sup[..14]).is_err());
        let parts = pgs(&sup).unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].from, 200);
        if program().is_none() {
            return;
        }
        let mut engine = Engine::start("pgssub", &[], &[], &parts).unwrap();
        let a = picture(&mut engine, 500);
        assert_eq!(a.rect[0], 0.25);
        assert!(matches!(engine.render([1550, 640, 360, 1000]).unwrap(), Change::Clear));
        assert_eq!(picture(&mut engine, 350).rect, a.rect);
    }
}
