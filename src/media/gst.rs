//! GStreamer, for what Rune's player doesn't do on Linux: what is in a file, its pictures, and how loud it is.
//!
//! It is loaded when the first film or sound is opened, so AB+ also starts without it. Files are untrusted: `allowed` keeps out everything
//! that could read another file or an address, such as playlists, and every wait has an end.

use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::core::Bytes;
use crate::system::library;

type Ptr = *mut c_void;
type Text = *const c_char;

const SECOND: u64 = 1_000_000_000;
/// A file that has said nothing after this long is given up.
const PATIENCE: Duration = Duration::from_secs(15);

const NULL: c_int = 1;
const PAUSED: c_int = 3;
const PLAYING: c_int = 4;
const FAILED: c_int = 0;
const ASYNC: c_int = 2;

const ERROR: c_uint = 1 << 1;
const TAG: c_uint = 1 << 4;
const ELEMENT: c_uint = 1 << 15;

const TIME: c_int = 3;
const FLUSH: c_int = 1;
const EXACT: c_int = 2;
const KEYFRAME: c_int = 4;

type Select = unsafe extern "C" fn(Ptr, Ptr, Ptr, Ptr, Ptr) -> c_int;

library! {
    "libglib-2.0.so.0" {
        g_free: fn(Ptr);
        g_error_free: fn(Ptr);
    }
    "libgobject-2.0.so.0" {
        g_object_set_property: fn(Ptr, Text, *const Value);
        g_value_init: fn(*mut Value, usize) -> *mut Value;
        g_value_set_string: fn(*mut Value, Text);
        g_value_unset: fn(*mut Value);
        g_value_get_boxed: fn(*const Value) -> Ptr;
        g_signal_connect_data: fn(Ptr, Text, Select, Ptr, Ptr, c_int) -> usize;
    }
    "libgstreamer-1.0.so.0" {
        gst_init_check: fn(Ptr, Ptr, *mut Ptr) -> c_int;
        gst_parse_launch: fn(Text, *mut *mut Trouble) -> Ptr;
        gst_bin_get_by_name: fn(Ptr, Text) -> Ptr;
        gst_object_unref: fn(Ptr);
        gst_object_get_name: fn(Ptr) -> *mut c_char;
        gst_mini_object_unref: fn(Ptr);
        gst_element_set_state: fn(Ptr, c_int) -> c_int;
        gst_element_get_state: fn(Ptr, *mut c_int, *mut c_int, u64) -> c_int;
        gst_element_get_bus: fn(Ptr) -> Ptr;
        gst_element_get_static_pad: fn(Ptr, Text) -> Ptr;
        gst_element_query_duration: fn(Ptr, c_int, *mut i64) -> c_int;
        gst_element_seek_simple: fn(Ptr, c_int, c_int, i64) -> c_int;
        gst_element_factory_get_metadata: fn(Ptr, Text) -> Text;
        gst_pad_get_current_caps: fn(Ptr) -> Ptr;
        gst_bus_timed_pop_filtered: fn(Ptr, u64, c_uint) -> *mut Message;
        gst_message_parse_error: fn(*mut Message, *mut *mut Trouble, *mut *mut c_char);
        gst_message_parse_tag: fn(*mut Message, *mut Ptr);
        gst_message_get_structure: fn(*mut Message) -> Ptr;
        gst_tag_list_get_string: fn(Ptr, Text, *mut *mut c_char) -> c_int;
        gst_structure_get_name: fn(Ptr) -> Text;
        gst_structure_get_value: fn(Ptr, Text) -> *const Value;
        gst_structure_get_int: fn(Ptr, Text, *mut c_int) -> c_int;
        gst_structure_get_fraction: fn(Ptr, Text, *mut c_int, *mut c_int) -> c_int;
        gst_caps_get_structure: fn(Ptr, c_uint) -> Ptr;
        gst_caps_to_string: fn(Ptr) -> *mut c_char;
        gst_sample_get_buffer: fn(Ptr) -> *mut Buffer;
        gst_sample_get_caps: fn(Ptr) -> Ptr;
        gst_sample_get_segment: fn(Ptr) -> Ptr;
        gst_segment_to_stream_time: fn(Ptr, c_int, u64) -> u64;
        gst_buffer_get_size: fn(*mut Buffer) -> usize;
        gst_buffer_extract: fn(*mut Buffer, usize, Ptr, usize) -> usize;
    }
    "libgstapp-1.0.so.0" {
        gst_app_sink_try_pull_preroll: fn(Ptr, u64) -> Ptr;
        gst_app_sink_try_pull_sample: fn(Ptr, u64) -> Ptr;
        gst_app_sink_is_eos: fn(Ptr) -> c_int;
    }
}

#[repr(C)]
struct Value {
    kind: usize,
    data: [u64; 2],
}

#[repr(C)]
struct Trouble {
    domain: u32,
    code: c_int,
    message: Text,
}

/// The start of a message and of a buffer.
#[repr(C)]
struct MiniObject {
    kind: usize,
    numbers: [c_int; 3],
    calls: [Ptr; 3],
    more: c_uint,
    data: Ptr,
}

#[repr(C)]
struct Message {
    head: MiniObject,
    kind: c_uint,
}

#[repr(C)]
struct Buffer {
    head: MiniObject,
    pool: Ptr,
    at: u64,
    decoded_at: u64,
    lasts: u64,
}

fn api() -> Result<&'static Api, String> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    let open = || {
        let api = Api::open()?;
        // SAFETY: it takes no arguments of the program, and may say nothing about why it failed.
        (unsafe { (api.gst_init_check)(null_mut(), null_mut(), null_mut()) } != 0).then_some(api)
    };
    API.get_or_init(open).as_ref().ok_or_else(|| {
        "Videos and sound play through GStreamer, which isn't installed. It is in the packages gstreamer1.0-plugins-base, \
         gstreamer1.0-plugins-good and gstreamer1.0-libav on Debian and Ubuntu."
            .into()
    })
}

/// A type of data, as GStreamer names it: its name for people, its four-character code, and the Debian package that decodes it.
struct Known(&'static str, &'static str, &'static [u8; 4], &'static str);

/// Where the names of packages are from.
pub const SYSTEMS: &str = "on Debian and Ubuntu";
const LIBAV: &str = "gstreamer1.0-libav";
const BASE: &str = "gstreamer1.0-plugins-base";
const GOOD: &str = "gstreamer1.0-plugins-good";
const BAD: &str = "gstreamer1.0-plugins-bad";
const UGLY: &str = "gstreamer1.0-plugins-ugly";

/// The first one that a description starts with, and whose second part it also has, counts.
const KNOWN: [(Known, &str); 47] = [
    (Known("video/x-h264", "H.264", b"avc1", LIBAV), ""),
    (Known("video/x-h265", "HEVC", b"hvc1", LIBAV), ""),
    (Known("video/x-h263", "H.263", b"h263", LIBAV), ""),
    (Known("video/x-vp8", "VP8", b"vp08", GOOD), ""),
    (Known("video/x-vp9", "VP9", b"vp09", GOOD), ""),
    (Known("video/x-av1", "AV1", b"av01", BAD), ""),
    (Known("video/x-theora", "Theora", b"theo", BASE), ""),
    (Known("video/mpeg", "MPEG-4", b"mp4v", LIBAV), "mpegversion=(int)4"),
    (Known("video/mpeg", "MPEG-2", b"mp2v", LIBAV), "mpegversion=(int)2"),
    (Known("video/mpeg", "MPEG-1", b"mp1v", LIBAV), "mpegversion=(int)1"),
    (Known("video/mpeg", "MPEG", b"mpeg", LIBAV), "systemstream=(boolean)true"),
    (Known("video/x-divx", "DivX", b"divx", LIBAV), ""),
    (Known("video/x-xvid", "MPEG-4", b"mp4v", LIBAV), ""),
    (Known("video/x-msmpeg", "MPEG-4 of Microsoft", b"DIV3", LIBAV), ""),
    (Known("video/x-wmv", "Windows Media", b"wmv ", LIBAV), ""),
    (Known("video/x-flash", "Flash", b"flv ", LIBAV), ""),
    (Known("video/x-prores", "ProRes", b"apcn", LIBAV), ""),
    (Known("video/x-dnxhd", "DNxHD", b"dnxh", LIBAV), ""),
    (Known("video/x-dv", "DV", b"dv  ", GOOD), ""),
    (Known("video/x-flv", "Flash video", b"flv ", GOOD), ""),
    (Known("video/x-ms-asf", "Windows Media", b"asf ", UGLY), ""),
    (Known("video/x-matroska", "Matroska", b"mkv ", GOOD), ""),
    (Known("video/quicktime", "MP4", b"mp4 ", GOOD), ""),
    (Known("image/jpeg", "Motion JPEG", b"jpeg", GOOD), ""),
    (Known("image/x-j2c", "JPEG 2000", b"mjp2", BAD), ""),
    (Known("image/x-jpc", "JPEG 2000", b"mjp2", BAD), ""),
    (Known("audio/mpeg", "AAC", b"aac ", LIBAV), "mpegversion=(int)4"),
    (Known("audio/mpeg", "AAC", b"aac ", LIBAV), "mpegversion=(int)2"),
    (Known("audio/mpeg", "MP3", b".mp3", GOOD), "layer=(int)3"),
    (Known("audio/mpeg", "MP2", b".mp2", GOOD), ""),
    (Known("audio/x-vorbis", "Vorbis", b"vorb", BASE), ""),
    (Known("audio/x-opus", "Opus", b"opus", BASE), ""),
    (Known("audio/x-flac", "FLAC", b"flac", GOOD), ""),
    (Known("audio/x-alac", "Apple Lossless", b"alac", LIBAV), ""),
    (Known("audio/x-ac3", "Dolby Digital", b"ac-3", LIBAV), ""),
    (Known("audio/ac3", "Dolby Digital", b"ac-3", LIBAV), ""),
    (Known("audio/x-eac3", "Dolby Digital Plus", b"ec-3", LIBAV), ""),
    (Known("audio/x-true-hd", "Dolby TrueHD", b"mlpa", LIBAV), ""),
    (Known("audio/x-dts", "DTS", b"dts ", LIBAV), ""),
    (Known("audio/AMR", "AMR", b"samr", LIBAV), ""),
    (Known("audio/x-wma", "Windows Media", b"wma ", LIBAV), ""),
    (Known("audio/x-alaw", "A-law", b"alaw", GOOD), ""),
    (Known("audio/x-mulaw", "µ-law", b"ulaw", GOOD), ""),
    (Known("audio/x-adpcm", "ADPCM", b"adpc", LIBAV), ""),
    (Known("audio/x-speex", "Speex", b"spex", GOOD), ""),
    (Known("audio/x-raw", "PCM", b"lpcm", BASE), ""),
    (Known("audio/x-wavpack", "WavPack", b"wvpk", GOOD), ""),
];

fn known(caps: &str) -> Option<&'static Known> {
    KNOWN.iter().find(|(k, also)| caps.starts_with(k.0) && caps.contains(also)).map(|(k, _)| k)
}

/// The name and the code of a codec.
fn named(caps: &str) -> (String, u32) {
    let plain = || caps.split([',', ';']).next().unwrap_or_default().rsplit('/').next().unwrap_or_default().trim_start_matches("x-").to_owned();
    known(caps).map_or_else(|| (plain(), 0), |k| (k.1.into(), u32::from_be_bytes(*k.2)))
}

/// What to install for data that nothing here can read.
fn wanted(caps: &str) -> String {
    match known(caps) {
        Some(k) => format!("{} needs the package {} {SYSTEMS}", k.1, k.3),
        None => format!("{} needs a plugin of GStreamer that isn't installed. Most are in {BAD}, {UGLY} and {LIBAV} {SYSTEMS}", named(caps).0),
    }
}

/// Text of GStreamer's own, which stays its.
unsafe fn read(text: Text) -> String {
    if text.is_null() { String::new() } else { unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned() }
}

/// Text that it gave away.
unsafe fn take(api: &Api, text: *mut c_char) -> String {
    unsafe {
        let out = read(text);
        (api.g_free)(text.cast());
        out
    }
}

/// Decides about each part that GStreamer would add for a file, and notes what the decoders among them read.
unsafe extern "C" fn allowed(_: Ptr, _: Ptr, caps: Ptr, factory: Ptr, seen: Ptr) -> c_int {
    const TRY: c_int = 0;
    const SKIP: c_int = 2;
    let Ok(api) = api() else { return SKIP };
    // SAFETY: GStreamer hands over a description and a factory, and `seen` lives as long as the pipeline.
    unsafe {
        let class = read((api.gst_element_factory_get_metadata)(factory, c"klass".as_ptr()));
        let name = take(api, (api.gst_object_get_name)(factory));
        let caps = take(api, (api.gst_caps_to_string)(caps));
        if !is_local(&name, &class, &caps) {
            return SKIP;
        }
        if class.contains("Decoder")
            && let Ok(mut all) = (*seen.cast::<Mutex<Vec<String>>>()).lock()
            && !all.contains(&caps)
        {
            all.push(caps);
        }
    }
    TRY
}

/// Whether a part only works on the bytes that it gets.
fn is_local(name: &str, class: &str, caps: &str) -> bool {
    const PARTS: [&str; 5] = ["Adaptive", "Network", "Source", "Playlist", "File"];
    const NAMES: [&str; 19] = [
        "hls",
        "dash",
        "mss",
        "sdp",
        "rtsp",
        "rtp",
        "uridecodebin",
        "urisourcebin",
        "playbin",
        "avdemux_hls",
        "avdemux_applehttp",
        "avdemux_dash",
        "avdemux_sdp",
        "avdemux_rtsp",
        "avdemux_rtp",
        "avdemux_sap",
        "avdemux_concat",
        "avdemux_image2",
        "avdemux_imf",
    ];
    const TYPES: [&str; 13] = [
        "application/x-hls",
        "application/vnd.apple.mpegurl",
        "audio/mpegurl",
        "audio/x-mpegurl",
        "application/dash+xml",
        "application/vnd.ms-sstr+xml",
        "application/sdp",
        "application/x-rt",
        "application/x-srt",
        "application/xspf+xml",
        "application/smil",
        "audio/x-scpls",
        "text/uri-list",
    ];
    !class.is_empty()
        && !class.split('/').any(|p| PARTS.contains(&p))
        && !NAMES.iter().any(|n| name.starts_with(n))
        && !TYPES.iter().any(|t| caps.starts_with(t))
}

/// Things that GStreamer counts the users of.
struct Held(&'static Api, Ptr);

impl Drop for Held {
    fn drop(&mut self) {
        // SAFETY: this is the one use that was ours.
        unsafe { (self.0.gst_mini_object_unref)(self.1) };
    }
}

struct Pipeline {
    api: &'static Api,
    all: Ptr,
    bus: Ptr,
    /// What the decoders read.
    seen: Box<Mutex<Vec<String>>>,
    /// Data without a decoder, or a container that nothing here reads.
    lacks: Vec<String>,
    way: Option<String>,
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        // SAFETY: after `NULL` none of its threads run, and nothing uses `seen`.
        unsafe {
            (self.api.gst_element_set_state)(self.all, NULL);
            (self.api.gst_element_get_state)(self.all, null_mut(), null_mut(), u64::MAX);
            (self.api.gst_object_unref)(self.bus);
            (self.api.gst_object_unref)(self.all);
        }
    }
}

// SAFETY, for all that follows: the texts end with a zero, and what GStreamer hands over is checked for null and given back.
impl Pipeline {
    /// `rest` starts with the options of the part that decodes, which is named `d`.
    fn new(path: &Path, rest: &str) -> Result<Pipeline, String> {
        let api = api()?;
        let what = CString::new(format!("filesrc name=f ! decodebin name=d {rest}")).map_err(|e| e.to_string())?;
        let place = CString::new(path.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
        unsafe {
            let mut why: *mut Trouble = null_mut();
            let all = (api.gst_parse_launch)(what.as_ptr(), &mut why);
            let said = (!why.is_null()).then(|| {
                let said = read((*why).message);
                (api.g_error_free)(why.cast());
                said
            });
            if all.is_null() || said.is_some() {
                if !all.is_null() {
                    (api.gst_object_unref)(all);
                }
                return Err(format!("A part of GStreamer is missing: {}. It is in {BASE} {SYSTEMS}.", said.unwrap_or_default()));
            }
            let out = Pipeline { api, all, bus: (api.gst_element_get_bus)(all), seen: Box::default(), lacks: Vec::new(), way: None };
            let file = out.part(c"f");
            const STRING: usize = 16 << 2;
            let mut value = Value { kind: 0, data: [0; 2] };
            (api.g_value_init)(&mut value, STRING);
            (api.g_value_set_string)(&mut value, place.as_ptr());
            (api.g_object_set_property)(file, c"location".as_ptr(), &value);
            (api.g_value_unset)(&mut value);
            (api.gst_object_unref)(file);
            let decoder = out.part(c"d");
            let seen: *const Mutex<Vec<String>> = &*out.seen;
            (api.g_signal_connect_data)(decoder, c"autoplug-select".as_ptr(), allowed, seen.cast_mut().cast(), null_mut(), 0);
            (api.gst_object_unref)(decoder);
            Ok(out)
        }
    }

    fn part(&self, name: &CStr) -> Ptr {
        unsafe { (self.api.gst_bin_get_by_name)(self.all, name.as_ptr()) }
    }

    /// Takes in what is on the bus. An error is for people.
    fn hear(&mut self) -> Result<(), String> {
        let api = self.api;
        loop {
            unsafe {
                let m = (api.gst_bus_timed_pop_filtered)(self.bus, 0, ERROR | TAG | ELEMENT);
                if m.is_null() {
                    return Ok(());
                }
                let _held = Held(api, m.cast());
                match (*m).kind {
                    ERROR => {
                        let (mut why, mut more) = (null_mut::<Trouble>(), null_mut());
                        (api.gst_message_parse_error)(m, &mut why, &mut more);
                        (api.g_free)(more.cast());
                        let said = if why.is_null() { String::new() } else { read((*why).message) };
                        if !why.is_null() {
                            (api.g_error_free)(why.cast());
                        }
                        // What is missing comes before the error that it leads to.
                        return Err(self.missing().unwrap_or(said));
                    }
                    TAG => {
                        let (mut tags, mut way) = (null_mut(), null_mut());
                        (api.gst_message_parse_tag)(m, &mut tags);
                        if tags.is_null() {
                            continue;
                        }
                        let _held = Held(api, tags);
                        if (api.gst_tag_list_get_string)(tags, c"image-orientation".as_ptr(), &mut way) != 0 {
                            self.way = Some(take(api, way));
                        }
                    }
                    _ => {
                        let about = (api.gst_message_get_structure)(m);
                        if about.is_null() || read((api.gst_structure_get_name)(about)) != "missing-plugin" {
                            continue;
                        }
                        let value = (api.gst_structure_get_value)(about, c"detail".as_ptr());
                        // Of a missing part, instead of a missing format, only the name is known.
                        const BOXED: usize = 18 << 2;
                        if value.is_null() || (*value).kind == 16 << 2 || (*value).kind < BOXED {
                            continue;
                        }
                        let caps = (api.g_value_get_boxed)(value);
                        if !caps.is_null() {
                            self.lacks.push(take(api, (api.gst_caps_to_string)(caps)));
                        }
                    }
                }
            }
        }
    }

    fn missing(&self) -> Option<String> {
        self.lacks.iter().find(|c| !c.starts_with("text/") && !c.starts_with("subpicture/")).map(|c| wanted(c))
    }

    /// Goes to `PAUSED` or `PLAYING`, and waits until everything in the file is known.
    fn start(&mut self, state: c_int) -> Result<(), String> {
        let ends = Instant::now() + PATIENCE;
        let mut now = unsafe { (self.api.gst_element_set_state)(self.all, state) };
        while now == ASYNC {
            self.hear()?;
            if Instant::now() > ends {
                return Err("it takes too long to read".into());
            }
            now = unsafe { (self.api.gst_element_get_state)(self.all, null_mut(), null_mut(), SECOND / 20) };
        }
        self.hear()?;
        if now == FAILED { Err(self.missing().unwrap_or_else(|| "GStreamer can't read it".into())) } else { Ok(()) }
    }

    fn seconds(&self) -> Option<f64> {
        let mut out = 0;
        let good = unsafe { (self.api.gst_element_query_duration)(self.all, TIME, &mut out) } != 0;
        (good && out > 0).then_some(out as f64 / SECOND as f64)
    }

    /// Reads numbers from the description of the data that arrives at the part `name`.
    fn arrives<T>(&self, name: &CStr, f: impl Fn(&Shape) -> Option<T>) -> Option<T> {
        unsafe {
            let part = self.part(name);
            let pad = (self.api.gst_element_get_static_pad)(part, c"sink".as_ptr());
            (self.api.gst_object_unref)(part);
            if pad.is_null() {
                return None;
            }
            let caps = (self.api.gst_pad_get_current_caps)(pad);
            (self.api.gst_object_unref)(pad);
            if caps.is_null() {
                return None;
            }
            let _held = Held(self.api, caps);
            f(&Shape(self.api, (self.api.gst_caps_get_structure)(caps, 0)))
        }
    }
}

/// The description of decoded data.
struct Shape(&'static Api, Ptr);

impl Shape {
    fn number(&self, name: &CStr) -> Option<u32> {
        let mut out = 0;
        let good = !self.1.is_null() && unsafe { (self.0.gst_structure_get_int)(self.1, name.as_ptr(), &mut out) } != 0;
        good.then_some(out).and_then(|n| u32::try_from(n).ok())
    }

    fn part(&self, name: &CStr) -> Option<f64> {
        let (mut a, mut b) = (0, 0);
        let good = !self.1.is_null() && unsafe { (self.0.gst_structure_get_fraction)(self.1, name.as_ptr(), &mut a, &mut b) } != 0;
        (good && a > 0 && b > 0).then(|| f64::from(a) / f64::from(b))
    }
}

#[derive(Debug, Default)]
pub struct Video {
    pub codec: String,
    pub code: u32,
    /// Upright, and with square pixels.
    pub size: (u32, u32),
    pub fps: Option<f64>,
    /// Quarters that the picture has to be turned clockwise.
    pub turned: u8,
}

#[derive(Debug, Default)]
pub struct Sound {
    pub codec: String,
    pub code: u32,
    pub rate: u32,
    pub channels: u32,
}

/// What a file holds that plays here.
#[derive(Debug, Default)]
pub struct About {
    pub seconds: Option<f64>,
    pub video: Option<Video>,
    pub sound: Option<Sound>,
    /// Why a part of it doesn't play.
    pub lacks: Option<String>,
}

pub fn about(path: &Path) -> Result<About, String> {
    let sinks = "d. ! queue ! video/x-raw(ANY) ! fakesink name=v async=false d. ! queue ! audio/x-raw(ANY) ! fakesink name=a async=false";
    let mut p = Pipeline::new(path, sinks)?;
    p.start(PAUSED)?;
    // The descriptions come with the first pieces, a moment after the parts are there.
    let ends = Instant::now() + Duration::from_secs(3);
    let (video, sound) = loop {
        p.hear()?;
        let video = p.arrives(c"v", |s| {
            let (w, h) = (s.number(c"width")?, s.number(c"height")?);
            let wide = s.part(c"pixel-aspect-ratio").unwrap_or(1.0);
            Some(Video { size: ((f64::from(w) * wide).round() as u32, h), fps: s.part(c"framerate"), ..Video::default() })
        });
        let sound = p.arrives(c"a", |s| Some(Sound { rate: s.number(c"rate")?, channels: s.number(c"channels")?, ..Sound::default() }));
        let seen = p.seen.lock().map(|s| s.clone()).unwrap_or_default();
        let is = |c: &String, kind: &str| c.starts_with(kind) || kind == "video/" && c.starts_with("image/");
        let expects = |kind: &str| seen.iter().any(|c| is(c, kind));
        if (video.is_some() || !expects("video/")) && (sound.is_some() || !expects("audio/")) && (video.is_some() || sound.is_some())
            || Instant::now() > ends
        {
            let of = |kind: &str| seen.iter().find(|c| is(c, kind)).map_or_else(|| ("PCM".into(), u32::from_be_bytes(*b"lpcm")), |c| named(c));
            break (
                video.map(|v| {
                    let (codec, code) = of("video/");
                    Video { codec: if codec == "PCM" { "Raw".into() } else { codec }, code, ..v }
                }),
                sound.map(|s| {
                    let (codec, code) = of("audio/");
                    Sound { codec, code, ..s }
                }),
            );
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    if video.is_none() && sound.is_none() {
        return Err(p.missing().unwrap_or_else(|| "there is no video or sound in it".into()));
    }
    let turned = p.way.as_deref().and_then(|w| w.rsplit('-').next()?.parse::<u32>().ok()).map_or(0, |d| (d / 90 % 4) as u8);
    let video = video.map(|v| Video { turned, size: if turned % 2 == 1 { (v.size.1, v.size.0) } else { v.size }, ..v });
    Ok(About { seconds: p.seconds().or_else(|| loose_aac(path)), video, sound, lacks: p.missing() })
}

pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Red, green, blue and alpha.
    pub pixels: Vec<u8>,
    /// Its time in the film.
    #[cfg(test)]
    pub at: f64,
}

/// The pictures at `times`, with sides of up to `side`, one after the other until `each` says no. Without `exact` they are the nearest ones that
/// don't need others.
pub fn pictures(
    path: &Path,
    times: &[f64],
    side: u32,
    exact: bool,
    mut each: impl FnMut(usize, Result<Picture, String>) -> bool,
) -> Result<(), String> {
    let rest = format!(
        "expose-all-streams=false caps=video/x-raw(ANY) d. ! videoconvert ! videoscale ! \
         video/x-raw,format=RGBA,width=[1,{side}],height=[1,{side}],pixel-aspect-ratio=1/1 ! videoflip video-direction=auto ! \
         appsink name=s sync=false max-buffers=1"
    );
    let mut p = Pipeline::new(path, &rest)?;
    p.start(PAUSED)?;
    let sink = p.part(c"s");
    let mut one = |time: f64| {
        let how = FLUSH | if exact { EXACT } else { KEYFRAME };
        // SAFETY: as above.
        unsafe {
            if (p.api.gst_element_seek_simple)(p.all, TIME, how, (time.max(0.0) * SECOND as f64) as i64) == 0 && time > 0.0 {
                return Err("GStreamer can't go to this place in the film".to_owned());
            }
            let ends = Instant::now() + PATIENCE;
            loop {
                let sample = (p.api.gst_app_sink_try_pull_preroll)(sink, SECOND / 10);
                if !sample.is_null() {
                    return picture(&Held(p.api, sample));
                }
                p.hear()?;
                if (p.api.gst_app_sink_is_eos)(sink) != 0 {
                    return Err("the film has none here".to_owned());
                }
                if Instant::now() > ends {
                    return Err("it takes too long to read".to_owned());
                }
            }
        }
    };
    for (i, time) in times.iter().enumerate() {
        if !each(i, one(*time)) {
            break;
        }
    }
    unsafe { (p.api.gst_object_unref)(sink) };
    Ok(())
}

/// The time in the film, which need not start with its first frame.
unsafe fn time_of(api: &Api, sample: Ptr, at: u64) -> f64 {
    let time = unsafe { (api.gst_segment_to_stream_time)((api.gst_sample_get_segment)(sample), TIME, at) };
    (if time == u64::MAX { 0 } else { time }) as f64 / SECOND as f64
}

unsafe fn picture(sample: &Held) -> Result<Picture, String> {
    let Held(api, sample) = *sample;
    unsafe {
        let (buffer, caps) = ((api.gst_sample_get_buffer)(sample), (api.gst_sample_get_caps)(sample));
        if buffer.is_null() || caps.is_null() {
            return Err("the film has none here".into());
        }
        let shape = Shape(api, (api.gst_caps_get_structure)(caps, 0));
        let (width, height) = shape.number(c"width").zip(shape.number(c"height")).ok_or("the film has none here")?;
        let size = width as usize * height as usize * 4;
        if (api.gst_buffer_get_size)(buffer) < size {
            return Err("the film has none here".into());
        }
        let mut pixels = vec![0u8; size];
        (api.gst_buffer_extract)(buffer, 0, pixels.as_mut_ptr().cast(), size);
        Ok(Picture {
            width,
            height,
            pixels,
            #[cfg(test)]
            at: time_of(api, sample, (*buffer).at),
        })
    }
}

/// How long the frames of AAC without a container are, which GStreamer only knows after it has played some of them.
fn loose_aac(path: &Path) -> Option<f64> {
    const RATES: [f64; 13] = [96000.0, 88200.0, 64000.0, 48000.0, 44100.0, 32000.0, 24000.0, 22050.0, 16000.0, 12000.0, 11025.0, 8000.0, 7350.0];
    let file = Bytes::as_is(path).ok()?;
    let mut rest = &file[..];
    let mut seconds = 0.0;
    while let [0xff, b, c, d, e, f, _, ..] = rest
        && b & 0xf6 == 0xf0
    {
        let size = usize::from(d & 3) << 11 | usize::from(*e) << 3 | usize::from(f >> 5);
        seconds += 1024.0 / RATES.get(usize::from(c >> 2 & 15))?;
        rest = rest.get(size.max(7)..).unwrap_or_default();
    }
    (seconds > 0.0).then_some(seconds)
}

/// Fills `peaks` with the loudest sample of each equal stretch of the sound. Gives up when `stop` becomes true.
pub fn wave(path: &Path, peaks: &mut [f32], stop: &AtomicBool) -> Result<(), String> {
    let rest = "expose-all-streams=false caps=audio/x-raw(ANY) d. ! audioconvert ! audio/x-raw,format=F32LE,layout=interleaved ! \
                appsink name=s sync=false max-buffers=8";
    let mut p = Pipeline::new(path, rest)?;
    p.start(PAUSED)?;
    let seconds = p.seconds().or_else(|| loose_aac(path)).ok_or("its length is not known")?;
    p.start(PLAYING)?;
    let sink = p.part(c"s");
    let mut heard = Instant::now();
    let count = peaks.len() as f64;
    let done = loop {
        if stop.load(Ordering::Relaxed) {
            break Err("Stopped".into());
        }
        // SAFETY: as above.
        unsafe {
            let sample = (p.api.gst_app_sink_try_pull_sample)(sink, SECOND / 10);
            if sample.is_null() {
                if let Err(why) = p.hear() {
                    break Err(why);
                }
                if (p.api.gst_app_sink_is_eos)(sink) != 0 {
                    break Ok(());
                }
                if heard.elapsed() > PATIENCE {
                    break Err("it takes too long to read".into());
                }
                continue;
            }
            heard = Instant::now();
            let sample = Held(p.api, sample);
            let buffer = (p.api.gst_sample_get_buffer)(sample.1);
            if buffer.is_null() || (*buffer).at == u64::MAX || (*buffer).lasts == u64::MAX {
                continue;
            }
            let mut loud = vec![0f32; (p.api.gst_buffer_get_size)(buffer) / 4];
            (p.api.gst_buffer_extract)(buffer, 0, loud.as_mut_ptr().cast(), loud.len() * 4);
            let from = time_of(p.api, sample.1, (*buffer).at) / seconds * count;
            let lasts = (*buffer).lasts as f64 / SECOND as f64 / seconds * count;
            for (i, v) in loud.iter().enumerate() {
                if let Some(peak) = peaks.get_mut((from + lasts * i as f64 / loud.len() as f64) as usize) {
                    *peak = peak.max(v.abs());
                }
            }
        }
    };
    unsafe { (p.api.gst_object_unref)(sink) };
    done
}
