//! Turns files into other types. `kinds` says what a file can become, and `convert` makes it, on a worker.
//!
//! Every reader is the one that shows the file, so what is converted is what is seen: tables come as `Table`, data as `Value`,
//! and what has pages as HTML, which `page.rs` reads into blocks. New files never replace others. They are made in a hidden
//! folder beside their place, and move when they are whole.

pub mod dialog;
mod film;
pub mod native;
pub mod pack;
pub mod page;
pub mod paper;
mod table;
pub mod tree;
pub mod webp;

use std::ffi::{CStr, OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::{env, fs, io, process};

use crate::core::{Bytes, Doc, Info, Kind, Mode, Sort};
use crate::load::file_name;
use crate::viewer::{self, Viewer, extension, plain_name};
use crate::{font, html, logs, media, model, office, pdf, picture, system, web};
use table::Table;

pub use pack::crc;
pub use paper::{PRINTER, print};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Group {
    Pictures,
    Documents,
    Tables,
    Data,
    Film,
    Sound,
    Models,
    Fonts,
    Archives,
}

impl Group {
    pub fn name(self) -> &'static str {
        match self {
            Group::Pictures => "Pictures",
            Group::Documents => "Documents",
            Group::Tables => "Tables",
            Group::Data => "Data",
            Group::Film => "Video",
            Group::Sound => "Sound",
            Group::Models => "3D models",
            Group::Fonts => "Fonts",
            Group::Archives => "Archives",
        }
    }
}

/// A type of file that can be made.
#[derive(PartialEq, Debug)]
pub struct Format {
    /// Its ending, or a word when two types share one.
    pub id: &'static str,
    pub ending: &'static str,
    pub name: &'static str,
    pub group: Group,
}

const fn f(id: &'static str, name: &'static str, group: Group) -> Format {
    Format { id, ending: id, name, group }
}

pub static FORMATS: [Format; 64] = [
    f("png", "PNG", Group::Pictures),
    f("jpg", "JPEG", Group::Pictures),
    f("heic", "HEIC", Group::Pictures),
    f("avif", "AVIF", Group::Pictures),
    f("webp", "WebP", Group::Pictures),
    f("gif", "GIF", Group::Pictures),
    f("tiff", "TIFF", Group::Pictures),
    f("ppm", "Portable pixmap", Group::Pictures),
    f("pgm", "Portable graymap", Group::Pictures),
    f("bmp", "BMP", Group::Pictures),
    f("jp2", "JPEG 2000", Group::Pictures),
    f("psd", "Photoshop", Group::Pictures),
    f("exr", "OpenEXR", Group::Pictures),
    f("tga", "TGA", Group::Pictures),
    f("ico", "Windows icon", Group::Pictures),
    f("icns", "Mac icon", Group::Pictures),
    f("pdf", "PDF", Group::Documents),
    f("docx", "Word", Group::Documents),
    f("odt", "OpenDocument", Group::Documents),
    f("rtf", "Rich text", Group::Documents),
    f("html", "Web page", Group::Documents),
    f("md", "Markdown", Group::Documents),
    f("epub", "EPUB", Group::Documents),
    f("txt", "Plain text", Group::Documents),
    Format { id: "script", ending: "", name: "Script", group: Group::Documents },
    f("srt", "SubRip", Group::Documents),
    f("vtt", "WebVTT", Group::Documents),
    f("csv", "CSV", Group::Tables),
    f("psv", "Pipe-separated values", Group::Tables),
    f("tsv", "TSV", Group::Tables),
    f("xlsx", "Excel", Group::Tables),
    f("ods", "OpenDocument", Group::Tables),
    f("parquet", "Parquet", Group::Tables),
    f("sqlite", "SQLite", Group::Tables),
    f("sql", "SQL", Group::Tables),
    f("json", "JSON", Group::Data),
    f("jsonl", "JSON Lines", Group::Data),
    f("yaml", "YAML", Group::Data),
    f("toml", "TOML", Group::Data),
    f("xml", "XML", Group::Data),
    f("ini", "INI", Group::Data),
    f("env", "Environment", Group::Data),
    f("properties", "Java properties", Group::Data),
    f("plist", "Property list", Group::Data),
    f("mp4", "MP4", Group::Film),
    Format { id: "hevc", ending: "mp4", name: "MP4, HEVC", group: Group::Film },
    f("mov", "QuickTime", Group::Film),
    f("mkv", "Matroska", Group::Film),
    f("webm", "WebM", Group::Film),
    f("m4a", "AAC", Group::Sound),
    f("mp3", "MP3", Group::Sound),
    f("wav", "WAV", Group::Sound),
    f("flac", "FLAC", Group::Sound),
    Format { id: "alac", ending: "m4a", name: "Apple Lossless", group: Group::Sound },
    f("aiff", "AIFF", Group::Sound),
    f("opus", "Opus", Group::Sound),
    f("glb", "glTF", Group::Models),
    f("usdz", "USDZ", Group::Models),
    f("obj", "Wavefront", Group::Models),
    f("stl", "STL", Group::Models),
    f("3mf", "3MF", Group::Models),
    f("ply", "PLY", Group::Models),
    f("dae", "Collada", Group::Models),
    f("zip", "ZIP", Group::Archives),
];

/// These need no room of their own in the list above.
pub static MORE: [Format; 9] = [
    f("ttf", "TrueType or OpenType", Group::Fonts),
    f("woff2", "WOFF2", Group::Fonts),
    f("woff", "WOFF", Group::Fonts),
    f("7z", "7-Zip", Group::Archives),
    f("tar", "TAR", Group::Archives),
    f("tar.gz", "TAR, gzip", Group::Archives),
    f("tar.zst", "TAR, Zstandard", Group::Archives),
    f("tar.xz", "TAR, xz", Group::Archives),
    f("tar.bz2", "TAR, bzip2", Group::Archives),
];

pub fn format(id: &str) -> Option<&'static Format> {
    let id = match id {
        "jpeg" => "jpg",
        "tif" => "tiff",
        "yml" => "yaml",
        "htm" => "html",
        "markdown" => "md",
        "tzst" | "tar.zstd" => "tar.zst",
        "txz" => "tar.xz",
        "tbz" | "tbz2" => "tar.bz2",
        "tgz" => "tar.gz",
        "otf" => "ttf",
        "excel" => "xlsx",
        "db" => "sqlite",
        i => i,
    };
    FORMATS.iter().chain(&MORE).find(|f| f.id == id)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// From 1 to 100.
    pub quality: u8,
    /// The longest side of a picture or a film, in pixels.
    pub side: Option<u32>,
    /// Without the place and the camera of a photo.
    pub bare: bool,
    /// Only this sheet or table, where a file has more.
    pub sheet: Option<usize>,
    /// Only the rows that have this, in this order.
    pub rows: Option<(String, Sort)>,
    /// One PDF from all files.
    pub join: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { quality: 85, side: None, bare: false, sheet: None, rows: None, join: false }
    }
}

/// Goes along with a conversion, to stop it and to see how far it is.
#[derive(Clone, Default)]
pub struct Work {
    pub stop: Arc<AtomicBool>,
    /// In thousandths.
    pub done: Arc<AtomicU32>,
}

impl Work {
    pub fn check(&self) -> Result<(), String> {
        if self.stop.load(Ordering::Relaxed) { Err("Stopped".into()) } else { Ok(()) }
    }

    pub fn part(&self, done: f32) {
        self.done.store((done.clamp(0.0, 1.0) * 1000.0) as u32, Ordering::Relaxed);
    }
}

/// A hidden folder that is gone when this is.
pub struct Folder(PathBuf);

impl Folder {
    pub fn new(inside: &Path) -> Result<Folder, String> {
        Self::create(inside, |path| fs::create_dir(path))
    }

    pub fn private() -> Result<Folder, String> {
        Self::create(&env::temp_dir(), system::private_folder)
    }

    fn create(inside: &Path, make: impl FnOnce(&Path) -> std::io::Result<()>) -> Result<Folder, String> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let path = inside.join(format!(".abplus-{}-{}", process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        make(&path).map_err(|e| format!("Nothing can be written in {}: {e}", file_name(inside)))?;
        Ok(Folder(path))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// What a file is, for what it can become.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Class {
    Table,
    Data,
    /// Data that is a list of the same kind of thing.
    Records,
    Log,
    Picture,
    Svg,
    Pdf,
    Word,
    Slides,
    Book,
    Notebook,
    Web,
    Markdown,
    Text,
    Subtitles,
    Film,
    Sound,
    Model,
    Font,
    Archive,
}

pub struct Source {
    pub path: PathBuf,
    /// Without the ending of a compressed file.
    pub name: String,
    ending: String,
    pub class: Class,
    pub info: Info,
    pub doc: Arc<Doc>,
    /// What is converted, when it is only a part of the file.
    preview: Option<Vec<u8>>,
    configs: Vec<&'static str>,
    /// Where a compressed file was unpacked to.
    _unpacked: Option<Folder>,
}

impl Source {
    pub fn open(path: &Path) -> Result<Source, String> {
        if path.is_dir() {
            return Err("A folder can't be converted".into());
        }
        let bytes = Bytes::read(path).map_err(|e| e.to_string())?;
        let whole = file_name(path);
        let doc = Doc::open(bytes, &whole, 0, Mode::Auto)?;
        let info = doc.info()?;
        let name = plain_name(&whole).to_owned();
        let ending = extension(&whole);
        let mut s =
            Source { path: path.to_owned(), name, ending, class: Class::Text, info, doc, preview: None, configs: Vec::new(), _unpacked: None };
        if s.name != whole && s.info.kind != Kind::Table {
            // Readers of macOS need the file as it is inside.
            let folder = Folder::new(&env::temp_dir())?;
            let inside = folder.path().join(&s.name);
            fs::write(&inside, &*s.doc.text()?).map_err(|e| e.to_string())?;
            s.doc = Doc::open(Bytes::read(&inside).map_err(|e| e.to_string())?, &s.name, 0, Mode::Auto)?;
            s.info = s.doc.info()?;
            s.path = inside;
            s._unpacked = Some(folder);
        }
        s.class = s.find()?;
        Ok(s)
    }

    pub fn bytes(&self) -> &[u8] {
        self.preview.as_deref().unwrap_or(self.doc.file())
    }

    /// The text of the file in UTF-8.
    pub fn text(&self) -> Result<String, String> {
        Ok(crate::book::markup::text(&self.doc.text()?))
    }

    fn find(&mut self) -> Result<Class, String> {
        let choices = viewer::choices(&self.info, &self.name);
        if viewer::is_preview(&self.info) {
            self.preview = Some(self.doc.text()?.into_owned());
            return Ok(if self.info.kind == Kind::Pdf { Class::Pdf } else { Class::Picture });
        }
        let ending = &*self.ending;
        if media::subtitles::is_text(&self.name) {
            return Ok(Class::Subtitles);
        }
        Ok(match choices[0] {
            Viewer::Table => Class::Table,
            Viewer::Archive => Class::Archive,
            Viewer::Data if self.info.kind == Kind::Table => Class::Table,
            Viewer::Data => {
                let text = self.doc.text()?;
                match tree::read(&text, &self.name) {
                    Ok(v) if records(&v).is_some() => Class::Records,
                    Ok(v) => {
                        self.configs = ["ini", "env", "properties"].into_iter().filter(|id| v.fits_config(id)).collect();
                        Class::Data
                    }
                    Err(why) => return Err(why),
                }
            }
            Viewer::Reader => Class::Markdown,
            Viewer::Web => Class::Web,
            Viewer::Slides => Class::Slides,
            Viewer::Book => Class::Book,
            Viewer::Notebook => Class::Notebook,
            Viewer::Document => Class::Word,
            Viewer::Picture if ending == "svg" => Class::Svg,
            Viewer::Picture => Class::Picture,
            Viewer::Pages => Class::Pdf,
            Viewer::Model => Class::Model,
            Viewer::Font => Class::Font,
            Viewer::Media if media::sound_only(&self.path, ending) => Class::Sound,
            Viewer::Media => Class::Film,
            // `bsdtar` reads more archives than AB+ shows.
            Viewer::Hex if [&b"7z\xbc\xaf\x27\x1c"[..], b"Rar!\x1a\x07", b"MSCF\0\0\0\0"].iter().any(|m| self.doc.file().starts_with(m)) => {
                Class::Archive
            }
            Viewer::Hex => {
                // macOS reads more pictures than AB+ knows by name.
                if native::picture_size(self.doc.file()).is_none() {
                    return Err("Conversion is not supported for this type of file".into());
                }
                Class::Picture
            }
            _ => {
                let text = self.doc.text()?;
                if logs::suits(&self.name, &text[..text.len().min(32 << 10)]) {
                    Class::Log
                } else if html::is_markdown(&self.name, &text) {
                    Class::Markdown
                } else {
                    Class::Text
                }
            }
        })
    }

    fn formats(&self) -> Vec<&'static Format> {
        const TABLES: &str = "csv tsv psv xlsx ods parquet sqlite sql json jsonl yaml xml toml plist html md pdf docx epub";
        const PICTURES: &str = "png jpg heic avif webp gif tiff bmp ppm pgm jp2 psd exr tga ico icns pdf";
        const PAGES: &str = "pdf docx odt rtf html md epub txt";
        const SOUND: &str = "m4a wav flac alac aiff";
        let more = film::ffmpeg().is_some();
        let list = match self.class {
            Class::Table | Class::Records => TABLES.into(),
            Class::Data => format!("json yaml toml xml plist {}", self.configs.join(" ")),
            Class::Log => format!("{TABLES} txt"),
            Class::Picture | Class::Svg => PICTURES.into(),
            Class::Pdf => "png jpg heic webp tiff docx odt rtf txt".into(),
            Class::Slides => "pdf png jpg html md docx txt".into(),
            Class::Notebook => format!("{PAGES} script"),
            Class::Word | Class::Book | Class::Web | Class::Markdown | Class::Text => PAGES.into(),
            Class::Subtitles if matches!(self.ending.as_str(), "ass" | "ssa") => format!("{PAGES} srt vtt"),
            Class::Subtitles => "srt vtt txt".into(),
            Class::Film => format!("mp4 hevc mov gif {SOUND}{}", if more { " mkv webm mp3 opus" } else { "" }),
            Class::Sound => format!("{SOUND}{}", if more { " mp3 opus" } else { "" }),
            Class::Model => "glb usdz obj stl 3mf ply dae".into(),
            Class::Font => "ttf woff2 woff".into(),
            Class::Archive => "zip 7z tar tar.gz tar.xz tar.bz2 tar.zst".into(),
        };
        // A new picture or film of the same type can be smaller. Anything else would only be a copy.
        let again = matches!(self.class, Class::Picture | Class::Film | Class::Sound);
        let whole = file_name(&self.path).to_lowercase();
        let ending = if self.class == Class::Archive { whole.rsplit_once('.').map_or("", |(_, e)| e) } else { &self.ending };
        let mine = |f: &Format| !again && (whole.ends_with(&format!(".{}", f.ending)) || format(ending).is_some_and(|own| own.id == f.id));
        let listed = |f: &&Format| list.split(' ').any(|l| l == f.id) && (f.ending.is_empty() || !mine(f)) && self.can_become(f.id);
        FORMATS.iter().chain(&MORE).filter(listed).collect()
    }

    /// Whether what this conversion goes through works on this system.
    fn can_become(&self, id: &str) -> bool {
        let printed = matches!(id, "pdf" | "png" | "jpg");
        match self.class {
            Class::Picture | Class::Svg => picture::WORKS && (id == "pdf" || picture::writes(id)),
            Class::Pdf if matches!(id, "docx" | "odt") => office::WORKS,
            Class::Pdf => matches!(id, "png" | "rtf" | "txt") || picture::WORKS && picture::writes(id),
            Class::Film | Class::Sound => film::writes(id),
            Class::Model => model::WORKS && model::reads(&self.ending) && model::writes(id),
            Class::Font => font::WORKS,
            Class::Word if office::is_old(&self.ending) => office::WORKS && (web::WORKS || !printed),
            _ if printed => web::WORKS,
            _ => office::WORKS || !matches!(id, "odt" | "rtf"),
        }
    }
}

/// The rows, for data that is a list of maps, or a map with only such a list in it.
pub fn records(v: &tree::Value) -> Option<&tree::Value> {
    use tree::Value::{List, Map};
    match v {
        List(l) if !l.is_empty() && l.iter().all(|v| matches!(v, Map(_))) => Some(v),
        Map(m) if m.len() == 1 => records(&m[0].1),
        _ => None,
    }
}

/// What a file is, for the window.
pub struct About {
    pub formats: Vec<&'static Format>,
    /// What the file is itself.
    pub group: Group,
    pub sheets: Vec<String>,
}

pub fn about(path: &Path) -> Result<About, String> {
    let s = Source::open(path)?;
    let sheets = if s.class == Class::Table && s.info.sheets.len() > 1 { s.info.sheets.clone() } else { Vec::new() };
    let group = match s.class {
        Class::Picture | Class::Svg => Group::Pictures,
        Class::Film => Group::Film,
        Class::Sound => Group::Sound,
        Class::Model => Group::Models,
        Class::Font => Group::Fonts,
        Class::Archive => Group::Archives,
        Class::Table | Class::Records | Class::Log => Group::Tables,
        Class::Data => Group::Data,
        _ => Group::Documents,
    };
    Ok(About { formats: s.formats(), group, sheets })
}

#[derive(Debug)]
pub struct Made {
    pub path: PathBuf,
    /// What the new file lacks, or how it was made.
    pub note: String,
}

/// Where a conversion writes.
pub struct Place<'a> {
    folder: &'a Path,
    /// The new file's name without its ending.
    base: String,
    format: &'static Format,
}

impl Place<'_> {
    fn file(&self) -> PathBuf {
        self.with(self.format.ending)
    }

    fn with(&self, ending: &str) -> PathBuf {
        self.folder.join(format!("{}.{ending}", self.base))
    }

    /// Many files go in a folder of their own.
    fn many(&self) -> Result<PathBuf, String> {
        let f = self.folder.join(&self.base);
        fs::create_dir_all(&f).map_err(|e| e.to_string())?;
        Ok(f)
    }
}

/// The name of a file without its endings.
fn stem(name: &str) -> String {
    let plain = plain_name(name);
    let low = plain.to_lowercase();
    for e in [".tar.gz", ".tar.xz", ".tar.bz2", ".tar.zst"] {
        if low.ends_with(e) && low.len() > e.len() {
            return plain[..plain.len() - e.len()].to_owned();
        }
    }
    match plain.rsplit_once('.') {
        Some((s, _)) if !s.is_empty() => s.to_owned(),
        _ => plain.trim_start_matches('.').to_owned(),
    }
}

/// The names that conversions under way are going to use, in small letters.
static TAKEN: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Keeps a name for one conversion.
struct Name {
    base: String,
    place: PathBuf,
}

impl Name {
    fn new(folder: &Path, stem: &str, ending: &str) -> Name {
        let mut taken = TAKEN.lock().unwrap_or_else(|e| e.into_inner());
        let place = |base: &str| folder.join(format!("{base}.{ending}").to_lowercase());
        let base = free_but(folder, stem, ending, |b| taken.contains(&place(b)));
        let place = place(&base);
        taken.push(place.clone());
        Name { base, place }
    }
}

impl Drop for Name {
    fn drop(&mut self) {
        TAKEN.lock().unwrap_or_else(|e| e.into_inner()).retain(|t| *t != self.place);
    }
}

/// A name that nothing in `folder` has yet.
pub fn free(folder: &Path, stem: &str, ending: &str) -> String {
    free_but(folder, stem, ending, |_| false)
}

fn free_but(folder: &Path, stem: &str, ending: &str, taken: impl Fn(&str) -> bool) -> String {
    let there = |name: String| folder.join(name).symlink_metadata().is_ok();
    let mut base = stem.to_owned();
    for n in 2.. {
        // Several files go in a folder of the same name, and these two types have something beside them.
        let beside = match ending {
            "md" => there(format!("{base}-pictures")),
            "obj" => there(format!("{base}.mtl")),
            _ => false,
        };
        if !taken(&base) && !beside && !there(format!("{base}.{ending}")) && !there(base.clone()) {
            break;
        }
        base = format!("{stem} {n}");
    }
    base
}

/// Moves a file, but never over another one.
pub fn settle(from: &Path, to: &Path) -> Result<(), String> {
    system::move_new(from, to).map_err(|e| match e.kind() {
        io::ErrorKind::AlreadyExists => format!("{} is there already", file_name(to)),
        _ => format!("{} can't be written: {e}", file_name(to)),
    })
}

/// Makes `to` from the file at `path`, in `folder`.
pub fn convert(path: &Path, to: &'static Format, o: &Options, folder: &Path, work: &Work) -> Result<Made, String> {
    let source = Source::open(path)?;
    if !source.formats().iter().any(|f| f.id == to.id) {
        let more = if matches!(to.id, "mp3" | "opus" | "mkv" | "webm") && film::ffmpeg().is_none() {
            ". That needs ffmpeg, which isn't installed"
        } else {
            ""
        };
        return Err(format!("{} can't become {}{more}", file_name(path), to.name));
    }
    let hidden = Folder::new(folder)?;
    let ending = if to.id == "script" { "py" } else { to.ending };
    let name = Name::new(folder, &stem(&file_name(path)), ending);
    let place = Place { folder: hidden.path(), base: name.base.clone(), format: to };
    let note = make(&source, &place, o, work)?;
    work.check()?;
    // macOS leaves hidden files of its own when it fails.
    let own = |p: &PathBuf| !p.file_name().is_some_and(|n| n.as_encoded_bytes().starts_with(b"."));
    let mut made: Vec<PathBuf> = fs::read_dir(hidden.path()).map_err(|e| e.to_string())?.filter_map(|e| Some(e.ok()?.path())).filter(own).collect();
    // The file itself first, then what it needs beside it.
    made.sort_by_key(|p| (p.is_dir(), p.extension().is_some_and(|e| e == "mtl")));
    let first = made.first().map(|p| folder.join(p.file_name().unwrap_or_default())).ok_or("Nothing was made")?;
    for p in made.iter().rev() {
        settle(p, &folder.join(p.file_name().unwrap_or_default()))?;
    }
    Ok(Made { path: first, note })
}

/// Writes a new file in `folder`. It gets a number when its name is taken.
pub fn put_new(folder: &Path, stem: &str, ending: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let hidden = Folder::new(folder)?;
    let name = Name::new(folder, stem, ending);
    let from = hidden.path().join("new");
    put(&from, bytes)?;
    let to = folder.join(format!("{}.{ending}", name.base));
    settle(&from, &to)?;
    Ok(to)
}

/// Makes one PDF from many files.
pub fn join(paths: &[PathBuf], o: &Options, folder: &Path, work: &Work) -> Result<Made, String> {
    let pdf = format("pdf").ok_or("PDF is missing")?;
    let hidden = Folder::new(folder)?;
    let (mut parts, mut notes) = (Vec::new(), Vec::new());
    for (i, p) in paths.iter().enumerate() {
        work.check()?;
        if extension(&file_name(p)) == "pdf" {
            parts.push(p.clone());
            continue;
        }
        let place = Place { folder: hidden.path(), base: format!("{i}"), format: pdf };
        let note = Source::open(p)
            .and_then(|s| make(&s, &place, o, &Work { stop: work.stop.clone(), ..Work::default() }))
            .map_err(|e| format!("{}: {e}", file_name(p)))?;
        if !note.is_empty() && !notes.contains(&note) {
            notes.push(note);
        }
        parts.push(place.file());
        work.part(i as f32 / paths.len() as f32);
    }
    let first = paths.first().map(|p| stem(&file_name(p))).unwrap_or_default();
    let name = format!("{}.pdf", free(folder, &format!("{first} and {} more", paths.len() - 1), "pdf"));
    let out = hidden.path().join("all.pdf");
    pdf::make::join(&parts, &out)?;
    settle(&out, &folder.join(&name))?;
    Ok(Made { path: folder.join(name), note: notes.join(" ") })
}

fn put(path: &Path, bytes: impl AsRef<[u8]>) -> Result<(), String> {
    fs::write(path, bytes).map_err(table::no_room)
}

/// Writes the new file, and says what there is to say about it.
fn make(s: &Source, to: &Place, o: &Options, work: &Work) -> Result<String, String> {
    let id = to.format.id;
    match s.class {
        Class::Table => tables(s, to, o, work),
        Class::Data | Class::Records => {
            let value = tree::read(&s.doc.text()?, &s.name)?;
            if matches!(to.format.group, Group::Tables | Group::Documents) || id == "jsonl" {
                let rows = records(&value).ok_or("This data is not a table")?;
                return from_doc(Doc::open(Bytes::Owned(rows.json().into_bytes()), "a.json", 0, Mode::Auto)?, &stem(&s.name), to, work);
            }
            data(&value, to)
        }
        Class::Log => {
            if id == "txt" {
                return put(&to.file(), logs::plain(&s.text()?).0).map(|()| String::new());
            }
            write_tables(vec![log(&s.text()?, &stem(&s.name), work)?], to, work)
        }
        Class::Picture | Class::Svg => picture(s, to, o, work),
        Class::Pdf => pdf(s, to, o, work),
        Class::Film | Class::Sound => film::make(s, to, o, work),
        Class::Model => {
            if id != "3mf" {
                let note = if model::writes("usdz") { "Textures are left out. USDZ and Collada keep them." } else { "Textures are left out." };
                return model::write(&s.path, &s.ending, &to.file())
                    .map(|()| note.into())
                    .map(|n: String| if matches!(id, "usdz" | "dae") { String::new() } else { n });
            }
            let shapes = to.with("3mf");
            model::write(&s.path, &s.ending, &shapes)?;
            let mut zip = pack::Zip::default();
            zip.add("[Content_Types].xml", b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"model\" ContentType=\"application/vnd.ms-package.3dmanufacturing-3dmodel+xml\"/></Types>")?;
            zip.add("_rels/.rels", b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Target=\"/3D/3dmodel.model\" Id=\"rel0\" Type=\"http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel\"/></Relationships>")?;
            zip.add("3D/3dmodel.model", &fs::read(&shapes).map_err(|e| e.to_string())?)?;
            put(&shapes, zip.finish())?;
            Ok("Textures are left out.".into())
        }
        Class::Font => font(s, to),
        Class::Archive => repack(s, to),
        Class::Subtitles if matches!(id, "srt" | "vtt" | "txt") => {
            let styled = matches!(s.ending.as_str(), "ass" | "ssa");
            let blocks = if styled {
                media::subtitles::read_bytes(s.bytes(), &s.ending)?
                    .into_iter()
                    .map(|c| media::subtitles::Block {
                        from: (c.from * 1000.).round() as u64,
                        to: (c.to * 1000.).round() as u64,
                        how: String::new(),
                        said: html::escape(&c.text),
                    })
                    .collect()
            } else {
                media::subtitles::blocks(&s.text()?)
            };
            put(&to.file(), subtitles(&blocks, id)?)?;
            Ok(if styled { "Subtitle styles, drawings and positions are left out.".into() } else { String::new() })
        }
        _ => paper::make(s, to, o, work),
    }
}

fn data(value: &tree::Value, to: &Place) -> Result<String, String> {
    let text = match to.format.id {
        "ini" | "env" | "properties" => value.config(to.format.id)?,
        "yaml" => value.yaml(),
        "toml" => value.toml(),
        "xml" => value.xml(),
        "plist" => value.plist(),
        _ => value.json(),
    };
    put(&to.file(), text)?;
    Ok(String::new())
}

fn from_doc(doc: Arc<Doc>, name: &str, to: &Place, work: &Work) -> Result<String, String> {
    let total = doc.info()?.total;
    write_tables(vec![Table::of(doc, total, name, work)?], to, work)
}

fn tables(s: &Source, to: &Place, o: &Options, work: &Work) -> Result<String, String> {
    let name = stem(&s.name);
    // Data keeps its parts in parts, which rows would make flat.
    if to.format.group == Group::Data
        && to.format.id != "jsonl"
        && o.rows.is_none()
        && crate::data::reads_file(&s.name)
        && !matches!(&*s.ending, "jsonl" | "ndjson")
    {
        return data(&tree::read(&s.doc.text()?, &s.name)?, to);
    }
    if s.info.sheets.len() < 2 {
        let shown = match &o.rows {
            Some((needle, sort)) => s.doc.arrange(needle, *sort)?,
            None => s.info.total,
        };
        return write_tables(vec![Table::of(s.doc.clone(), shown, &name, work)?], to, work);
    }
    let mut all = Vec::new();
    for (i, sheet) in s.info.sheets.iter().enumerate().filter(|(i, _)| o.sheet.is_none_or(|s| s == *i)) {
        let doc = Doc::open(Bytes::read(&s.path).map_err(|e| e.to_string())?, &file_name(&s.path), i, Mode::Auto)?;
        let shown = match &o.rows {
            Some((needle, sort)) if o.sheet.is_some() => doc.arrange(needle, *sort)?,
            _ => doc.info()?.total,
        };
        all.push(Table::of(doc, shown, sheet, work)?);
    }
    write_tables(all, to, work)
}

fn write_tables(all: Vec<Table>, to: &Place, work: &Work) -> Result<String, String> {
    let id = to.format.id;
    match id {
        "xlsx" => {
            let cut = table::excel(&all, &to.file(), work)?;
            return Ok(if cut > 0 {
                format!("{} longer than Excel allows, so their ends are cut.", if cut == 1 { "1 text is".into() } else { format!("{cut} texts are") })
            } else {
                String::new()
            });
        }
        "ods" => return table::open_document(&all, &to.file(), work).map(|()| String::new()),
        "sqlite" => return table::sqlite(&all, &to.file(), work).map(|()| String::new()),
        "sql" => {
            let mut out = table::create(&to.file())?;
            all.iter().try_for_each(|t| t.sql(&mut out, work))?;
            return std::io::Write::flush(&mut out).map(|()| String::new()).map_err(table::no_room);
        }
        "html" | "pdf" | "docx" | "epub" => return paper::tables(&all, to, work).map(|()| String::new()),
        "json" | "yaml" | "xml" | "toml" | "plist" if all.len() > 1 || id != "json" => {
            let mut parts = Vec::new();
            for t in &all {
                parts.push((t.name.clone(), t.value(work)?));
            }
            let one = if parts.len() == 1 { parts.remove(0).1 } else { tree::Value::Map(parts) };
            return data(&one, to);
        }
        _ => {}
    }
    let write = |t: &Table, path: &Path| match id {
        "psv" => t.delimited(path, '|', work),
        "tsv" => t.delimited(path, '\t', work),
        "json" => t.json(path, false, work),
        "jsonl" => t.json(path, true, work),
        "parquet" => table::parquet(t, path, work),
        "md" => t.markdown(path, work),
        _ => t.delimited(path, ',', work),
    };
    if let [only] = &all[..] {
        return write(only, &to.file()).map(|()| String::new());
    }
    // These hold one table each.
    let folder = to.many()?;
    for (i, t) in all.iter().enumerate() {
        let name: String = t.name.chars().map(|c| if system::NOT_IN_NAMES.contains(&c) { '-' } else { c }).collect();
        let name = if name.trim().is_empty() || name.starts_with('.') || system::is_device(&name) { format!("Sheet {}", i + 1) } else { name };
        write(t, &folder.join(format!("{}.{}", free(&folder, &name, to.format.ending), to.format.ending)))?;
    }
    Ok(format!("{} files, one for each table.", all.len()))
}

/// The entries of a log as a table.
fn log(text: &str, name: &str, work: &Work) -> Result<Table, String> {
    use logs::parse::{Level, head};
    let mut rows: Vec<Vec<String>> = Vec::new();
    for line in text.lines() {
        let line = logs::plain(line).0;
        let h = head(line.as_bytes());
        if h.at.is_none() && h.level == Level::None && !rows.is_empty() {
            // Belongs to the entry before it, such as where an error came from.
            if let Some(last) = rows.last_mut().and_then(|r| r.last_mut()) {
                last.push('\n');
                last.push_str(&line);
            }
            continue;
        }
        let part = |r: &std::ops::Range<usize>| line.get(r.clone()).unwrap_or_default().trim().to_owned();
        let from = h.time.end.max(if h.word.start <= h.time.end + 40 { h.word.end } else { 0 });
        let between = line.get(h.time.end..h.word.start.max(h.time.end)).unwrap_or_default();
        let rest = line.get(from..).unwrap_or_default();
        let trim = |t: &str| t.trim_matches([' ', '\t', ']', '[', '|', ':', '-', '(', ')']).to_owned();
        let message = if from > h.time.end && !trim(between).is_empty() {
            format!("{} {}", trim(between), rest.trim_start_matches([' ', ']', ':', '|', '-']))
        } else {
            rest.trim_start_matches([' ', ']', ':', '|', '-', '\t']).to_owned()
        };
        let level = match h.level {
            Level::None => "",
            Level::Trace => "trace",
            Level::Debug => "debug",
            Level::Info => "info",
            Level::Warn => "warning",
            Level::Error => "error",
        };
        rows.push(vec![part(&h.time), level.into(), message]);
    }
    Table::new(name, ["time", "level", "message"].map(String::from).to_vec(), rows, work)
}

/// macOS's name for a type of picture.
fn picture_type(id: &str) -> &'static CStr {
    match id {
        "jpg" => c"public.jpeg",
        "heic" => c"public.heic",
        "avif" => c"public.avif",
        "gif" => c"com.compuserve.gif",
        "tiff" => c"public.tiff",
        "bmp" => c"com.microsoft.bmp",
        "jp2" => c"public.jpeg-2000",
        "psd" => c"com.adobe.photoshop-image",
        "exr" => c"com.ilm.openexr-image",
        "tga" => c"com.truevision.tga-image",
        "ico" => c"com.microsoft.ico",
        "icns" => c"com.apple.icns",
        _ => c"public.png",
    }
}

fn picture(s: &Source, to: &Place, o: &Options, work: &Work) -> Result<String, String> {
    let svg = s.class == Class::Svg;
    let note = if s.preview.is_some() { "Only the preview in the file is converted." } else { "" };
    match to.format.id {
        id @ ("ppm" | "pgm") => {
            use std::io::Write;
            let (w, h, pixels) = native::pixels(s.bytes(), svg, o.side).ok_or("Cannot read the picture")?;
            if w == 0 || h == 0 {
                return Err("This picture has no pixels".into());
            }
            let mut out = table::create(&to.file())?;
            let gray = id == "pgm";
            let magic = if gray { "P5" } else { "P6" };
            writeln!(out, "{magic}\n{w} {h}\n255").map_err(table::no_room)?;
            let mut row = Vec::with_capacity(w as usize * 3);
            for line in pixels.chunks_exact(w as usize * 4) {
                work.check()?;
                row.clear();
                for pixel in line.as_chunks::<4>().0 {
                    // Netpbm has no alpha channel. Put transparent pixels on white.
                    let white = |c: u8| 255 - (((255 - u32::from(c)) * u32::from(pixel[3]) + 127) / 255) as u8;
                    let rgb = [pixel[0], pixel[1], pixel[2]].map(white);
                    if gray {
                        let [r, g, b] = rgb.map(u32::from);
                        row.push(((299 * r + 587 * g + 114 * b + 500) / 1000) as u8);
                    } else {
                        row.extend(rgb);
                    }
                }
                out.write_all(&row).map_err(table::no_room)?;
            }
            out.flush().map_err(table::no_room)?;
            return Ok(format!("{note} Only the first frame is kept, with a white background and no metadata.").trim().into());
        }
        "webp" => web_picture(s.bytes(), svg, &to.file(), o)?,
        "pdf" => pdf::make::from_picture(s.bytes(), svg, &to.file(), o, work)?,
        id => native::picture(s.bytes(), svg, picture_type(id), &to.file(), o, work)?,
    }
    Ok(note.into())
}

/// Without loss at full quality, and else with Google's own tool when it is installed.
fn web_picture(bytes: &[u8], svg: bool, out: &Path, o: &Options) -> Result<(), String> {
    let (w, h, rgba) = native::pixels(bytes, svg, o.side).ok_or_else(|| format!("{} can't read this picture", system::NAME))?;
    if o.quality < 100
        && let Some(tool) = system::tool("cwebp")
    {
        let from = out.with_extension("png");
        native::picture(bytes, svg, c"public.png", &from, o, &Work::default())?;
        let done = Command::new(tool).args(["-quiet", "-q", &o.quality.to_string()]).arg(&from).arg("-o").arg(out).output();
        let _ = fs::remove_file(from);
        if done.is_ok_and(|d| d.status.success()) {
            return Ok(());
        }
    }
    put(out, webp::write(w, h, &rgba)?)
}

fn pdf(s: &Source, to: &Place, o: &Options, work: &Work) -> Result<String, String> {
    let note = if s.preview.is_some() { "Only the preview in the file is converted." } else { "" };
    match to.format.id {
        "txt" => pdf::make::text(s.bytes(), false, &to.file(), work)?,
        "rtf" => pdf::make::text(s.bytes(), true, &to.file(), work)?,
        id @ ("docx" | "odt") => {
            let rich = to.with("rtf");
            pdf::make::text(s.bytes(), true, &rich, work)?;
            office::native::rewrite(&rich, id, &to.file())?;
            let _ = fs::remove_file(rich);
        }
        id => {
            let folder = to.many()?;
            // A page is a picture, so WebP goes by way of another.
            let (kind, ending) = if id == "webp" { (c"public.png", "png") } else { (picture_type(id), to.format.ending) };
            let (count, wrong) = pdf::make::pictures(s.bytes(), kind, &folder.join(format!("{} %d.{ending}", to.base.replace("%d", "d"))), o, work)?;
            let wrong: String = wrong.iter().map(|w| format!("{w}. ")).collect();
            if id == "webp" {
                for p in fs::read_dir(&folder).map_err(|e| e.to_string())?.filter_map(|e| Some(e.ok()?.path())) {
                    work.check()?;
                    web_picture(&fs::read(&p).map_err(|e| e.to_string())?, false, &p.with_extension("webp"), o)?;
                    let _ = fs::remove_file(p);
                }
            }
            if count == 1 {
                // One page needs no folder.
                let only = fs::read_dir(&folder).map_err(|e| e.to_string())?.find_map(|e| Some(e.ok()?.path())).ok_or("Nothing was made")?;
                fs::rename(only, to.file()).map_err(|e| e.to_string())?;
                fs::remove_dir(&folder).map_err(|e| e.to_string())?;
                return Ok(format!("{note} {wrong}").trim().to_owned());
            }
            let pages = crate::view::count(count, "page");
            return Ok(if note.is_empty() { format!("{pages}, each a picture of its own. {wrong}") } else { format!("{pages} {note} {wrong}") }
                .trim_end()
                .to_owned());
        }
    }
    Ok(if note.is_empty() && to.format.id != "txt" { "The text with its fonts, without pictures and columns.".into() } else { note.into() })
}

fn font(s: &Source, to: &Place) -> Result<String, String> {
    let plain =
        native::plain_font(s.doc.file(), 0).ok_or_else(|| format!("{} can't read this font", if system::IS_MACOS { system::NAME } else { "AB+" }))?;
    let many = native::plain_font(s.doc.file(), 1).is_some();
    let note = if many { "Only the first font in the file is converted." } else { "" };
    match to.format.id {
        "woff" => put(&to.file(), woff(&plain).ok_or("The font can't be packed")?)?,
        "woff2" => put(&to.file(), woff2(&plain).ok_or("The font can't be packed")?)?,
        // The ending says how the shapes are drawn.
        _ => put(&to.with(if plain.starts_with(b"OTTO") { "otf" } else { "ttf" }), &plain)?,
    }
    Ok(note.into())
}

/// Name, sum and bytes.
type FontTable<'a> = ([u8; 4], u32, &'a [u8]);

fn font_tables(font: &[u8]) -> Option<Vec<FontTable<'_>>> {
    let n = |at: usize| Some(u32::from_be_bytes(font.get(at..at + 4)?.try_into().ok()?));
    let count = u16::from_be_bytes(font.get(4..6)?.try_into().ok()?) as usize;
    (0..count)
        .map(|i| {
            let e = 12 + i * 16;
            let (at, length) = (n(e + 8)? as usize, n(e + 12)? as usize);
            Some((font.get(e..e + 4)?.try_into().ok()?, n(e + 4)?, font.get(at..at + length)?))
        })
        .collect()
}

fn woff(font: &[u8]) -> Option<Vec<u8>> {
    let tables = font_tables(font)?;
    let mut body = Vec::new();
    let mut list = Vec::new();
    let from = 44 + 20 * tables.len();
    for (tag, sum, bytes) in &tables {
        let small = pack::zlib(bytes).filter(|s| s.len() < bytes.len());
        let packed = small.as_deref().unwrap_or(bytes);
        list.extend(tag);
        for n in [(from + body.len()) as u32, packed.len() as u32, bytes.len() as u32, *sum] {
            list.extend(n.to_be_bytes());
        }
        body.extend(packed);
        body.resize(body.len().next_multiple_of(4), 0);
    }
    let mut out = b"wOFF".to_vec();
    out.extend(&font[..4]);
    out.extend(((from + body.len()) as u32).to_be_bytes());
    out.extend((tables.len() as u16).to_be_bytes());
    out.extend([0, 0]);
    out.extend((font.len() as u32).to_be_bytes());
    out.extend([0, 1, 0, 0]);
    out.extend([0; 20]);
    out.extend(list);
    out.extend(body);
    Some(out)
}

fn woff2(font: &[u8]) -> Option<Vec<u8>> {
    const KNOWN: &str = "cmap head hhea hmtx maxp name OS/2 post cvt  fpgm glyf loca prep CFF  VORG EBDT EBLC gasp hdmx kern LTSH PCLT VDMX vhea vmtx BASE GDEF GPOS GSUB \
        EBSC JSTF MATH CBDT CBLC COLR CPAL SVG  sbix acnt avar bdat bloc bsln cvar fdsc feat fmtx fvar gvar hsty just lcar mort morx opbd prop trak Zapf Silf Glat Gloc Feat Sill";
    let known = |tag: &[u8; 4]| (0..63).find(|i| KNOWN.as_bytes().get(i * 5..i * 5 + 4) == Some(tag));
    let tables = font_tables(font)?;
    let (mut list, mut body) = (Vec::new(), Vec::new());
    let number = |out: &mut Vec<u8>, n: u32| {
        let bytes = (32 - n.leading_zeros()).div_ceil(7).max(1);
        (0..bytes).rev().for_each(|i| out.push((n >> (7 * i)) as u8 & 0x7f | if i > 0 { 0x80 } else { 0 }));
    };
    // `loca` has to follow `glyf`.
    let mut order: Vec<_> = tables.iter().collect();
    if let Some(l) = order.iter().position(|t| &t.0 == b"loca") {
        let loca = order.remove(l);
        let g = order.iter().position(|t| &t.0 == b"glyf").map_or(order.len(), |g| g + 1);
        order.insert(g, loca);
    }
    for (tag, _, bytes) in order {
        // The shapes stay as they are, which has a number of its own.
        let way = if matches!(tag, b"glyf" | b"loca") { 3 << 6 } else { 0 };
        match known(tag) {
            Some(i) => list.push(i as u8 | way),
            None => {
                list.push(63 | way);
                list.extend(tag);
            }
        }
        number(&mut list, bytes.len() as u32);
        body.extend(*bytes);
    }
    let packed = pack::brotli(&body)?;
    let whole = (48 + list.len() + packed.len()).next_multiple_of(4);
    let mut out = b"wOF2".to_vec();
    out.extend(&font[..4]);
    out.extend((whole as u32).to_be_bytes());
    out.extend((tables.len() as u16).to_be_bytes());
    out.extend([0, 0]);
    out.extend((font.len() as u32).to_be_bytes());
    out.extend((packed.len() as u32).to_be_bytes());
    out.extend([0, 1, 0, 0]);
    out.extend([0; 20]);
    out.extend(list);
    out.extend(packed);
    out.resize(whole, 0);
    Some(out)
}

/// Goes through `bsdtar`, which reads the files of one archive into another without putting them on the disk.
fn repack(s: &Source, to: &Place) -> Result<String, String> {
    let how: &[&str] = match to.format.id {
        "zip" => &["--format", "zip"],
        "7z" => &["--format", "7zip"],
        "tar.gz" => &["--format", "pax", "--gzip"],
        "tar.zst" => &["--format", "pax", "--zstd"],
        "tar.xz" => &["--format", "pax", "--xz"],
        "tar.bz2" => &["--format", "pax", "--bzip2"],
        _ => &["--format", "pax"],
    };
    let mut from = OsString::from("@");
    from.push(&s.path);
    let done = Command::new(system::own_tool("bsdtar"))
        .env("LC_ALL", system::UTF8)
        .arg("-c")
        .args(how)
        .arg("-f")
        .arg(to.file())
        .arg(from)
        .output()
        .map_err(|e| system::why_not_started("bsdtar", &e))?;
    if done.status.success() {
        return Ok(String::new());
    }
    let said = String::from_utf8_lossy(&done.stderr);
    Err(if said.contains("assphrase") || said.contains("ncrypt") {
        "The archive is locked with a password, so it can't be converted".into()
    } else {
        format!("The archive can't be read: {}", said.lines().next().unwrap_or("it is damaged").trim_start_matches("bsdtar: "))
    })
}

/// SubRip and WebVTT differ in little: a header, numbers and the sign before the thousandths.
fn subtitles(all: &[media::subtitles::Block], id: &str) -> Result<String, String> {
    let sign = if id == "srt" { ',' } else { '.' };
    let clock = |t: u64| format!("{:02}:{:02}:{:02}{sign}{:03}", t / 3_600_000, t / 60_000 % 60, t / 1000 % 60, t % 1000);
    let mut out = if id == "vtt" { "WEBVTT\n\n".to_owned() } else { String::new() };

    for (i, b) in all.iter().enumerate() {
        let times = format!("{} --> {}", clock(b.from), clock(b.to));
        match id {
            "srt" => out += &format!("{}\n{times}\n{}\n\n", i + 1, b.said),
            "vtt" => out += &format!("{times}\n{}\n\n", b.said),
            _ => out += &format!("{}\n", page::read(&b.said, &mut |_| None).text().trim()),
        }
    }
    if all.is_empty() { Err("There are no subtitles in this file".into()) } else { Ok(out) }
}

/// The first word of the command that converts files.
pub const COMMAND: &str = "--convert";

/// `abp --convert types FILE…` says what files can become, and
/// `abp --convert pdf [--to FOLDER] [--quality 80] [--size 1600] [--sheet NAME] [--strip] [--join] FILE…`
pub fn command(args: &[OsString]) -> i32 {
    match commanded(args) {
        Ok(failed) => i32::from(failed),
        Err(why) => {
            eprintln!("abp: {why}");
            2
        }
    }
}

fn commanded(args: &[OsString]) -> Result<bool, String> {
    const USAGE: &str = "abp --convert TYPE [--to FOLDER] [--quality 1-100] [--size PIXELS] [--sheet NAME] [--strip] [--join] FILE…";
    let mut args = args.iter();
    let id = args.next().ok_or(USAGE)?.to_string_lossy().to_lowercase();
    let mut o = Options::default();
    let (mut folder, mut sheet, mut files) = (None, None, Vec::new());
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or(format!("{} needs a value", a.to_string_lossy()));
        match &*a.to_string_lossy() {
            "--to" => folder = Some(PathBuf::from(value()?)),
            "--quality" => {
                o.quality = value()?.to_string_lossy().parse().ok().filter(|q| (1..=100).contains(q)).ok_or("Quality is a number from 1 to 100")?
            }
            "--size" => {
                o.side = Some(
                    value()?.to_string_lossy().parse().ok().filter(|s| (1..=30_000).contains(s)).ok_or("Size is a number of pixels, up to 30000")?,
                )
            }
            "--sheet" => sheet = Some(value()?.to_string_lossy().into_owned()),
            "--strip" => o.bare = true,
            "--join" => o.join = true,
            "--" => files.extend(args.by_ref().map(PathBuf::from)),
            a if a.starts_with("--") => return Err(format!("{a} is not known. {USAGE}")),
            _ => files.push(PathBuf::from(a)),
        }
    }
    if files.is_empty() {
        return Err(USAGE.into());
    }
    if id == "types" {
        for f in &files {
            let types: Vec<_> = about(f)?.formats.iter().map(|f| f.id).collect();
            println!("{}: {}", f.display(), types.join(" "));
        }
        return Ok(false);
    }
    let to = format(&id).ok_or_else(|| {
        format!("{id} is not a type that AB+ can make. It can make {}", FORMATS.iter().chain(&MORE).map(|f| f.id).collect::<Vec<_>>().join(", "))
    })?;
    let place = |f: &Path| folder.clone().unwrap_or_else(|| f.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")).to_owned());
    let tell = |r: Result<Made, String>, of: &OsStr| match r {
        Ok(m) => {
            println!("{}", m.path.display());
            if !m.note.is_empty() {
                eprintln!("{}: {}", of.to_string_lossy(), m.note);
            }
            false
        }
        Err(why) => {
            eprintln!("abp: {}: {why}", of.to_string_lossy());
            true
        }
    };
    if o.join {
        if to.id != "pdf" {
            return Err("Only PDF files can be joined".into());
        }
        return Ok(tell(join(&files, &o, &place(&files[0]), &Work::default()), files[0].as_os_str()));
    }
    let mut failed = false;
    for f in &files {
        let mut o = o.clone();
        if let Some(name) = &sheet {
            let sheets = about(f).map(|a| a.sheets).unwrap_or_default();
            o.sheet = Some(sheets.iter().position(|s| s.eq_ignore_ascii_case(name)).ok_or(format!(
                "{} has no table {name}. It has {}",
                file_name(f),
                sheets.join(", ")
            ))?);
        }
        failed |= tell(convert(f, to, &o, &place(f), &Work::default()), f.as_os_str());
    }
    Ok(failed)
}

#[cfg(test)]
mod tests {
    use super::tree::Value;
    use super::*;

    fn sample(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("samples").join(name)
    }

    fn folder() -> Folder {
        Folder::new(&env::temp_dir()).unwrap()
    }

    fn to(path: &Path, id: &str, o: &Options, folder: &Folder) -> Result<Made, String> {
        convert(path, format(id).unwrap(), o, folder.path(), &Work::default())
    }

    fn rows(path: &Path, sheet: usize) -> (Vec<String>, Vec<Vec<String>>) {
        let doc = Doc::open(Bytes::read(path).unwrap(), &file_name(path), sheet, Mode::Auto).unwrap();
        let info = doc.info().unwrap();
        let rows = doc.rows(0, info.total).unwrap();
        (info.columns.iter().map(|c| c.name.clone()).collect(), rows.into_iter().map(|r| r.cells).collect())
    }

    #[test]
    fn tables_come_back_as_they_were() {
        let f = folder();
        let odd = f.path().join("odd.csv");
        fs::write(&odd, "name,n,when,ok,note\n\"a,\"\"b\"\"\",1,2026-12-29,true,\"two\nlines\"\nÇay,-2.5,2024-02-29,false,=1+1\n,,,,\n007,1e3,1999-01-01,true,x\ty\n").unwrap();
        let was = rows(&odd, 0);
        assert_eq!(was.1.len(), 4);
        for id in ["tsv", "psv", "xlsx", "ods", "parquet", "sqlite", "json", "jsonl"] {
            let made = to(&odd, id, &Options::default(), &f).unwrap_or_else(|e| panic!("{id}: {e}"));
            let now = rows(&made.path, 0);
            assert_eq!(now.0, was.0, "{id}");
            for (a, b) in now.1.iter().zip(&was.1) {
                for (a, b) in a.iter().zip(b) {
                    // Types with real numbers write them in their own way, and tabs can't be in a TSV as they are.
                    let same = a == b || a.parse::<f64>().ok().zip(b.parse::<f64>().ok()).is_some_and(|(a, b)| a == b);
                    // SQLite has no type for these.
                    let same = same || (id == "sqlite" && matches!((&**a, &**b), ("1", "true") | ("0", "false")));
                    assert!(same || (a.eq_ignore_ascii_case(b)) || a.split_whitespace().eq(b.split_whitespace()), "{id}: {a:?} {b:?}");
                }
            }
            assert_eq!(now.1.len(), was.1.len(), "{id}");
            // What looks like a formula stays text, and zeros at the start stay.
            assert!(now.1[1][4] == "=1+1" && now.1[3][0] == "007", "{id}: {:?}", now.1);
        }
    }

    #[test]
    fn all_sheets_or_only_one() {
        let f = folder();
        let book = sample("book.xlsx");
        let db = to(&book, "sqlite", &Options::default(), &f).unwrap();
        assert_eq!(rows(&db.path, 1).1, rows(&book, 1).1);
        let many = to(&book, "csv", &Options::default(), &f).unwrap();
        assert!(many.path.is_dir() && many.path.join("People.csv").is_file() && many.path.join("Second.csv").is_file());
        let one = to(&book, "csv", &Options { sheet: Some(1), ..Options::default() }, &f).unwrap();
        assert_eq!((file_name(&one.path), rows(&one.path, 0).1), ("book 2.csv".into(), rows(&book, 1).1));
    }

    #[test]
    fn only_the_rows_that_are_shown() {
        let f = folder();
        let o = Options { rows: Some(("a".into(), Sort::Down(1))), ..Options::default() };
        let path = f.path().join("many.csv");
        fs::write(&path, "name,n\nada,1\nbob,2\ncara,3\n").unwrap();
        assert_eq!(rows(&to(&path, "json", &o, &f).unwrap().path, 0).1, [["cara", "3"], ["ada", "1"]]);
    }

    #[test]
    fn no_file_is_written_over() {
        let f = folder();
        let path = f.path().join("a.csv");
        fs::write(&path, "x\n1\n").unwrap();
        // Linux tells capitals apart in names.
        let mine = f.path().join(if cfg!(target_os = "linux") { "a.json" } else { "A.json" });
        fs::write(&mine, "mine").unwrap();
        let both = std::thread::scope(|s| {
            let work = [0; 6].map(|_| s.spawn(|| to(&path, "json", &Options::default(), &f).unwrap().path));
            work.map(|w| file_name(&w.join().unwrap()))
        });
        let mut names = both.to_vec();
        names.sort();
        assert_eq!(names, ["a 2.json", "a 3.json", "a 4.json", "a 5.json", "a 6.json", "a 7.json"]);
        assert_eq!(fs::read(mine).unwrap(), b"mine");
        // Nothing hidden is left.
        assert!(fs::read_dir(f.path()).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().starts_with('.')));
    }

    #[test]
    fn a_stopped_conversion_leaves_nothing() {
        let f = folder();
        let work = Work::default();
        work.stop.store(true, Ordering::Relaxed);
        for (name, id) in [("people.csv", "xlsx"), ("dot.png", "jpg"), ("clip.mp4", "gif"), ("tone.m4a", "wav"), ("notes.md", "docx")] {
            assert_eq!(convert(&sample(name), format(id).unwrap(), &Options::default(), f.path(), &work).unwrap_err(), "Stopped", "{name}");
        }
        assert_eq!(fs::read_dir(f.path()).unwrap().count(), 0);
    }

    #[test]
    fn pictures_get_smaller_and_lose_their_details() {
        let f = folder();
        let o = Options { side: Some(80), bare: true, ..Options::default() };
        for id in ["png", "jpg", "heic", "webp", "tiff", "ppm", "pgm"] {
            let made = to(&sample("dot.png"), id, &o, &f).unwrap();
            assert_eq!(native::picture_size(&fs::read(&made.path).unwrap()), Some((80, 50)), "{id}");
            if matches!(id, "ppm" | "pgm") {
                let loaded = crate::load::load(&made.path, 0, None, &std::collections::BTreeMap::new()).unwrap();
                assert_eq!(loaded.viewer, Viewer::Picture);
                assert_eq!(loaded.info.format, id.to_uppercase());
            }
        }
    }

    #[test]
    fn many_files_become_one_pdf() {
        let f = folder();
        let made = join(&[sample("page.pdf"), sample("dot.png"), sample("text.svg")], &Options::default(), f.path(), &Work::default()).unwrap();
        assert_eq!(file_name(&made.path), "page and 2 more.pdf");
        let pages = to(&made.path, "png", &Options::default(), &f).unwrap();
        assert_eq!(fs::read_dir(pages.path).unwrap().count(), 3);
    }

    #[test]
    fn logs_become_tables() {
        let text = "2026-12-29 14:00:01 ERROR it broke\n  at line 3\n2026-12-29 14:00:02 [main] INFO: fine\n";
        let Value::List(all) = log(text, "a", &Work::default()).unwrap().value(&Work::default()).unwrap() else { panic!() };
        let said: Vec<_> = all.iter().map(Value::json_line).collect();
        assert!(said[0].contains("\"error\"") && said[0].contains("it broke\\n  at line 3"), "{said:?}");
        assert!(said[1].contains("\"info\"") && said[1].contains("main fine"), "{said:?}");
        assert_eq!(said.len(), 2);
    }

    #[test]
    fn compressed_tar_can_become_a_plain_tar() {
        let f = folder();
        let packed = to(&sample("files.zip"), "tar.zst", &Options::default(), &f).unwrap();
        assert!(fs::read(&packed.path).unwrap().starts_with(&[0x28, 0xb5, 0x2f, 0xfd]));
        let formats = about(&packed.path).unwrap().formats;
        assert!(!formats.contains(&format("tar.zst").unwrap()));
        let plain = to(&packed.path, "tar", &Options::default(), &f).unwrap();
        assert_eq!(rows(&packed.path, 0), rows(&plain.path, 0));
    }

    #[test]
    fn tables_become_documents() {
        let f = folder();
        for (id, class) in [("docx", Class::Word), ("epub", Class::Book)] {
            let made = to(&sample("people.csv"), id, &Options::default(), &f).unwrap();
            let s = Source::open(&made.path).unwrap();
            assert_eq!(s.class, class);
            let text = to(&made.path, "txt", &Options::default(), &f).unwrap();
            let body = fs::read_to_string(text.path).unwrap();
            for part in ["name", "age", "Ada", "36", "Bob", "41"] {
                assert!(body.contains(part), "{id}: {body}");
            }
        }
    }

    #[test]
    fn settings_only_offer_formats_that_can_hold_them() {
        let f = folder();
        let path = f.path().join("settings.json");
        let check = |json: &str, expected: &[&str]| {
            fs::write(&path, json).unwrap();
            let formats = about(&path).unwrap().formats;
            for id in ["ini", "env", "properties"] {
                assert_eq!(formats.contains(&format(id).unwrap()), expected.contains(&id), "{id}: {json}");
                if expected.contains(&id) {
                    let out = to(&path, id, &Options::default(), &f).unwrap();
                    let actual = tree::read(&fs::read(&out.path).unwrap(), &file_name(&out.path)).unwrap();
                    assert_eq!(actual, tree::read(json.as_bytes(), "settings.json").unwrap(), "{id}");
                }
            }
        };
        check(r#"{"KEY":" hello # there ","NAME":"Zoë 🐈","PATH_VALUE":"a\\b"}"#, &["ini", "env", "properties"]);
        check(r#"{"KEY":"a\nb\"c","HOME_DIR":"$HOME"}"#, &["env", "properties"]);
        check(r#"{"!a b:=c":" trailing "}"#, &["properties"]);
        check(r#"{"CODE":"007","ANSWER":"yes"}"#, &["ini", "env", "properties"]);
        check(r#"{"PORT":42,"ENABLED":true}"#, &["ini", "env", "properties"]);
        check(r#"{"port":42,"server":{"secure":true}}"#, &["ini"]);
        check(r#"{"list":[1,2],"missing":null}"#, &[]);
    }

    #[test]
    fn styled_subtitles_export_dialogue_and_times() {
        let f = folder();
        let ass = sample("tracks.fr.ass");
        let ssa = f.path().join("old.ssa");
        fs::copy(&ass, &ssa).unwrap();
        for path in [&ass, &ssa] {
            for id in ["srt", "vtt"] {
                let out = to(path, id, &Options::default(), &f).unwrap();
                let cues = media::subtitles::read(&out.path).unwrap();
                assert_eq!(cues.len(), 2);
                assert_eq!((cues[0].from, cues[0].to), (0.2, 0.9));
                assert_eq!(cues[0].text, "Bonjour, le monde");
                assert_eq!(cues[1].text, "Une enseigne\nen haut");
            }
            let out = to(path, "txt", &Options::default(), &f).unwrap();
            assert!(fs::read_to_string(out.path).unwrap().starts_with("Bonjour, le monde\n"));
        }
    }

    #[test]
    fn subtitles_change_their_clock() {
        let subtitles = |text: &str, id: &str| subtitles(&media::subtitles::blocks(text), id);
        let srt = "1\r\n00:00:01,500 --> 00:00:02,000\r\n<i>Hi</i>\r\nyou\r\n\r\n";
        let vtt = subtitles(srt, "vtt").unwrap();
        assert_eq!(vtt, "WEBVTT\n\n00:00:01.500 --> 00:00:02.000\n<i>Hi</i>\nyou\n\n");
        assert_eq!(subtitles(&vtt.replace("00:00:", "00:"), "srt").unwrap(), srt.replace('\r', ""));
        assert!(subtitles("nothing", "srt").is_err());
    }

    #[test]
    fn addresses_name_files() {
        let path = sample("notes.md");
        let url = format!("abplus:convert?file={}&file=relative&file=/no/such/file", path.display().to_string().replace('/', "%2F"));
        assert_eq!(crate::launch::files_in(&url, "convert"), [path]);
        assert!(crate::launch::files_in("https://example.com/convert?file=/etc/hosts", "convert").is_empty());
    }
}
