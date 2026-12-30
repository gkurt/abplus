//! Reading a file off the window's thread.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Once};
use std::{env, fs, process};

use rune::{Image, ImageCache, SvgRasterOptions};

use crate::core::{Bytes, Doc, Info, Kind, Mode};
use crate::viewer::{self, Make, Source, Viewer};
use crate::{archive, edit, folder, git, html, logs, media, model, picture, search};

pub struct Loaded {
    pub doc: Arc<Doc>,
    pub info: Info,
    /// A PNG of a picture in a format that Rune can't decode itself.
    converted: Option<Vec<u8>>,
    /// The file's size on disk. The document can hold a converted copy.
    pub size: usize,
    pub viewer: Viewer,
    pub choices: Vec<Viewer>,
    pub make: Option<Make>,
    /// See `beside`.
    pub beside: [bool; 2],
    /// How the lines of a text file end.
    pub endings: Option<&'static str>,
}

/// How the lines at the start of a file end. Nothing when it is not plain text, or has one line.
fn endings(path: &Path, viewer: Viewer, info: &Info) -> Option<&'static str> {
    let text = match viewer {
        Viewer::Text | Viewer::Reader | Viewer::Code | Viewer::Edit | Viewer::Data | Viewer::Log => info.kind != Kind::ForeignText,
        Viewer::Cells => true,
        Viewer::Table => edit::grid::delimiter(info).is_some(),
        _ => false,
    };
    let name = file_name(path);
    if !text || viewer::plain_name(&name) != name {
        return None;
    }
    let mut start = Vec::new();
    fs::File::open(path).ok()?.take(1 << 20).read_to_end(&mut start).ok()?;
    ending_of(&start)
}

fn ending_of(text: &[u8]) -> Option<&'static str> {
    // UTF-16 has zeros too, and an ending of its own.
    if text.contains(&0) {
        return None;
    }
    let count = |b: u8| text.iter().filter(|c| **c == b).count();
    let both = text.windows(2).filter(|w| w == b"\r\n").count();
    // The part that was read can end between the two.
    let cut = usize::from(text.last() == Some(&b'\r'));
    match (both, count(b'\n') - both, (count(b'\r') - both).saturating_sub(cut)) {
        (0, 0, 0) => None,
        (_, 0, 0) => Some("CRLF"),
        (0, _, 0) => Some("LF"),
        (0, 0, _) => Some("CR"),
        _ => Some("Mixed line endings"),
    }
}

impl Loaded {
    /// What draws itself and has no other viewers.
    pub fn made(doc: Arc<Doc>, info: Info, viewer: Viewer, make: Make) -> Loaded {
        Loaded { doc, info, converted: None, size: 0, viewer, choices: vec![viewer], make: Some(make), beside: [false; 2], endings: None }
    }
}

/// Reads `path` for the viewer `want`, or for the one in `saved` for its type, or for the best one.
pub fn load(path: &Path, sheet: usize, want: Option<Viewer>, saved: &BTreeMap<String, Viewer>) -> Result<Loaded, String> {
    if path.is_dir() {
        if want == Some(Viewer::Search) {
            return search::load(path);
        }
        if want != Some(Viewer::Repo) {
            return folder::load(path);
        }
        let name = file_name(path);
        if git::root(path).as_deref() != Some(path) {
            return Err("it is a folder without a Git repository".into());
        }
        let doc = Doc::open(Bytes::Owned(Vec::new()), &name, 0, Mode::Hex)?;
        let info = Info { format: "Git repository".into(), ..doc.info()? };
        let make = viewer::prepare(Viewer::Repo, Source { path: path.to_owned(), name, doc: doc.clone() })?;
        return Ok(Loaded {
            doc,
            info,
            converted: None,
            size: 0,
            viewer: Viewer::Repo,
            choices: folder::choices(path),
            make,
            beside: [false; 2],
            endings: None,
        });
    }
    let bytes = Bytes::read(path).map_err(|e| e.to_string())?;
    let size = fs::metadata(path).map_or(bytes.len(), |m| m.len() as usize);
    let name = file_name(path);
    let as_tar = archive::through_macos(path, &bytes);
    let mut doc = Doc::open(bytes, &name, sheet, Mode::Auto)?;
    let mut info = doc.info()?;
    match as_tar {
        Some(Ok(a)) => {
            doc = Doc::open(Bytes::Owned(a.tar), "files.tar", 0, Mode::Auto)?;
            info = doc.info()?;
            info.format = a.format.into();
            if !a.note.is_empty() {
                info.note = a.note;
            }
        }
        Some(Err(why)) => info.note = why,
        None => {}
    }
    let mut choices = viewer::choices(&info, &name);
    if matches!(info.kind, Kind::Text | Kind::Table) && !choices.contains(&Viewer::Archive) {
        let text = doc.text()?;
        if logs::suits(viewer::plain_name(&name), &text[..text.len().min(32 << 10)]) {
            choices.insert(0, Viewer::Log);
        } else if info.kind == Kind::Text && html::is_markdown(viewer::plain_name(&name), &text) {
            choices.insert(0, Viewer::Reader);
        }
        // The name says what it is, but the lines may have no times or levels that AB+ knows.
        if !choices.contains(&Viewer::Log) && logs::is_named_log(&name) && choices.contains(&Viewer::Text) {
            choices.insert(choices.len() - 1, Viewer::Log);
        }
    }
    choices.extend(edit::editors(path, &info, &choices));
    let want = want.or_else(|| saved.get(&viewer::extension(&name)).copied());
    let viewer = want.filter(|v| choices.contains(v)).unwrap_or(choices[0]);
    if viewer == Viewer::Reader {
        info.format = "Markdown".into();
    }
    let endings = endings(path, viewer, &info);
    let mut out = Loaded { doc, info, converted: None, size, viewer, choices, make: None, beside: beside(path, viewer), endings };
    if matches!(viewer, Viewer::Pages | Viewer::Picture) && viewer::is_preview(&out.info) {
        let own = out.doc.text()?.into_owned();
        out.doc = Doc::open(Bytes::Owned(own), "preview", 0, Mode::Hex)?;
        out.make = match viewer {
            Viewer::Picture => Some(picture::make(None)),
            _ => viewer::prepare(viewer, Source { path: path.to_owned(), name, doc: out.doc.clone() })?,
        };
        return Ok(out);
    }
    if viewer == Viewer::Archive {
        if viewer::is_preview(&out.info) {
            out.doc = Doc::open(Bytes::read(path).map_err(|e| e.to_string())?, &name, 0, Mode::Hex)?;
            out.info.note.clear();
        }
        let own = match out.doc.text()? {
            Cow::Owned(own) => Some(own),
            Cow::Borrowed(_) => None,
        };
        // Files are taken from the unpacked bytes, which then stay instead of the table.
        if let Some(own) = own {
            out.doc = Doc::open(Bytes::Owned(own), &name, 0, Mode::Hex)?;
        }
        out.info.kind = Kind::Text;
        out.make = viewer::prepare(viewer, Source { path: path.to_owned(), name, doc: out.doc.clone() })?;
        return Ok(out);
    }
    let mode = match viewer {
        Viewer::Text if out.info.kind != Kind::ForeignText => Mode::Text,
        Viewer::Code | Viewer::Data | Viewer::Web | Viewer::Book | Viewer::Notebook | Viewer::Slides | Viewer::Document => Mode::Text,
        // macOS reads these itself, so their bytes need no list of lines.
        Viewer::Edit
        | Viewer::Cells
        | Viewer::Bytes
        | Viewer::Draw
        | Viewer::Hex
        | Viewer::Media
        | Viewer::Pages
        | Viewer::Model
        | Viewer::Font
        | Viewer::Log => Mode::Hex,
        _ => Mode::Auto,
    };
    if mode != Mode::Auto {
        let mut format = std::mem::take(&mut out.info.format);
        if viewer == Viewer::Media {
            format = if format == "Binary" { viewer::extension(&name).to_uppercase() } else { format.trim_end_matches(", as binary").to_owned() };
        } else if viewer == Viewer::Web && format.ends_with("as binary") {
            format = "Web archive".into();
        } else if viewer == Viewer::Slides {
            format = format.trim_end_matches(", as binary").to_owned();
        } else if viewer == Viewer::Model {
            format = model::format(&viewer::extension(&name)).into();
        } else if viewer == Viewer::Book {
            format = "EPUB".into();
        } else if viewer == Viewer::Notebook {
            format = "Jupyter notebook".into();
        } else if viewer == Viewer::Font {
            format = "Font".into();
        } else if viewer == Viewer::Log && !format.starts_with("JSON") {
            format = "Log".into();
        }
        let bytes = if viewer == Viewer::Hex { Bytes::as_is(path) } else { Bytes::read(path) };
        out.doc = Doc::open(bytes.map_err(|e| e.to_string())?, &name, 0, mode)?;
        // A file with no other viewer says why.
        let note = if out.choices[0] == Viewer::Hex { out.info.note } else { String::new() };
        // The format stays what the file is, not how it is shown.
        out.info = Info { format, note, ..out.doc.info()? };
        let source = Source { path: path.to_owned(), name: viewer::plain_name(&name).to_owned(), doc: out.doc.clone() };
        out.make = viewer::prepare(viewer, source)?;
        return Ok(out);
    }
    match out.info.kind {
        Kind::ForeignImage => {
            out.converted = Some(sips(path)?);
            out.info.kind = Kind::Image;
        }
        Kind::ForeignText => {
            let plain = run("/usr/bin/textutil", ["-convert".as_ref(), "txt".as_ref(), "-stdout".as_ref(), path.as_os_str()])?;
            out.doc = Doc::open(Bytes::Owned(plain), "converted.txt", 0, Mode::Auto)?;
            let format = out.info.format;
            out.info = Info { format, note: "Only the text is shown, without its layout.".into(), ..out.doc.info()? };
        }
        Kind::Image if out.info.format == "SVG" => svg_fonts(),
        _ => {}
    }
    if viewer == Viewer::Picture {
        out.make = Some(picture::make((out.info.format == "SVG").then(|| out.doc.file().to_vec())));
    }
    Ok(out)
}

/// Rune draws text in an SVG only with fonts that the app gives it. Read for the first SVG.
fn svg_fonts() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let mut fonts = SvgRasterOptions::new(0).fallback_family("Helvetica");
        for name in [
            "Helvetica.ttc",
            "Times.ttc",
            "Courier.ttc",
            "Menlo.ttc",
            "Supplemental/Arial.ttf",
            "Supplemental/Arial Bold.ttf",
            "Supplemental/Georgia.ttf",
            "Supplemental/Verdana.ttf",
            "Supplemental/Times New Roman.ttf",
            "Supplemental/Courier New.ttf",
        ] {
            if let Ok(bytes) = fs::read(Path::new("/System/Library/Fonts").join(name)) {
                fonts = fonts.font_bytes(bytes);
            }
        }
        if let Err(e) = ImageCache::set_default_svg_fonts(&fonts) {
            eprintln!("abp: text in SVG files won't show: {e}");
        }
    });
}

/// A PNG of the picture at `path`, made by macOS.
fn sips(path: &Path) -> Result<Vec<u8>, String> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let out = env::temp_dir().join(format!("abplus-{}-{}.png", process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let args = ["-s".as_ref(), "format".as_ref(), "png".as_ref(), path.as_os_str(), "--out".as_ref(), out.as_os_str()];
    let png = run("/usr/bin/sips", args).and_then(|_| fs::read(&out).map_err(|_| "macOS can't read this picture".into()));
    let _ = fs::remove_file(&out);
    png
}

fn run<const N: usize>(program: &str, args: [&OsStr; N]) -> Result<Vec<u8>, String> {
    let done = Command::new(program).args(args).output().map_err(|e| format!("{program}: {e}"))?;
    if done.status.success() { Ok(done.stdout) } else { Err(String::from_utf8_lossy(&done.stderr).trim().to_owned()) }
}

impl Loaded {
    /// Starts decoding, for a picture.
    pub fn image(&self, images: &ImageCache) -> Option<Image> {
        if self.info.kind != Kind::Image {
            return None;
        }
        let bytes: Arc<[u8]> = self.converted.as_deref().unwrap_or(self.doc.file()).into();
        Some(if self.info.format == "SVG" { images.svg(bytes, 1024.0, 2.0) } else { images.load(bytes) })
    }
}

pub fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

/// The files that the previous and next buttons go through. Other viewers have no such buttons.
fn series(viewer: Viewer, name: &str) -> Option<fn(&str) -> bool> {
    match viewer {
        Viewer::Picture => Some(picture::shows),
        Viewer::Media if media::is_sound(name) => Some(media::is_sound),
        Viewer::Media => Some(media::is_video),
        _ if is_document(name) => Some(is_document),
        _ => None,
    }
}

/// Whether a name is that of a document, for going from one to the next.
pub fn is_document(name: &str) -> bool {
    const ENDINGS: [&str; 25] = [
        "pdf", "docx", "docm", "dotx", "doc", "rtf", "rtfd", "odt", "pages", "pptx", "pptm", "ppsx", "ppt", "odp", "key", "epub", "xlsx", "xlsm",
        "xlsb", "xls", "ods", "numbers", "ipynb", "md", "markdown",
    ];
    ENDINGS.contains(&&*viewer::extension(name))
}

/// Whether there is a file before and after this one, for those buttons.
pub fn beside(path: &Path, viewer: Viewer) -> [bool; 2] {
    let Some(suits) = series(viewer, &file_name(path)) else { return [false; 2] };
    [-1, 1].map(|by| neighbour(path, by, suits).is_some())
}

/// The visible file `by` places from `path` in its folder, by name, among those that `suits` takes.
pub fn neighbour(path: &Path, by: isize, suits: fn(&str) -> bool) -> Option<PathBuf> {
    let mut files: Vec<PathBuf> = path
        .parent()?
        .read_dir()
        .ok()?
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| !file_name(p).starts_with('.') && suits(&file_name(p)) && p.is_file())
        .collect();
    files.sort_by(|a, b| rune_kit::natural_cmp(&file_name(a), &file_name(b)));
    let at = files.iter().position(|p| p == path)?;
    files.into_iter().nth(at.checked_add_signed(by)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_endings_are_named() {
        let all = [("a\r\nb\r\n", Some("CRLF")), ("a\nb", Some("LF")), ("a\rb", Some("CR")), ("a\r\nb\nc", Some("Mixed line endings")), ("a", None)];
        for (text, want) in all {
            assert_eq!(ending_of(text.as_bytes()), want, "{text:?}");
        }
        assert_eq!(ending_of(b"a\r\nb\r"), Some("CRLF"), "cut between the two");
        assert_eq!(ending_of(b"a\0\n\0"), None);
    }
}
