//! The ways to show a file, and which of them suit it.

use std::any::Any;
use std::path::PathBuf;
use std::sync::Arc;

use rune::{El, KeyEvent, Tx, Waker};
use rune_kit::Kit;

use crate::core::{Doc, Info, Kind};
use crate::edit::{Job, Saved};
use crate::pane::Pane;
use crate::search::Seek;
use crate::{State, archive, book, code, data, edit, font, logs, media, model, notebook, office, pdf, picture, repo, web};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Viewer {
    Table,
    /// The files in an archive.
    Archive,
    /// Keys and values that fold: JSON, YAML and the like.
    Data,
    /// Entries with their times and levels.
    Log,
    /// Source code with colours and folding.
    Code,
    /// Formatted Markdown.
    Reader,
    Web,
    /// A presentation.
    Slides,
    /// An e-book.
    Book,
    /// A Jupyter notebook.
    Notebook,
    /// Word and the like, with their formatting.
    Document,
    Picture,
    Pages,
    /// Shapes in three dimensions.
    Model,
    Font,
    /// Video and sound.
    Media,
    Text,
    Hex,
    /// A Git repository.
    Repo,
    /// What a folder holds.
    Folder,
    /// Two files, with what differs.
    Compare,
    /// What a search in the files of a folder found.
    Search,
    /// Text that can be changed.
    Edit,
    /// The cells of delimited text, which can be changed.
    Cells,
    /// The bytes of any file, which can be changed.
    Bytes,
    /// A picture that can be drawn on, cropped and turned.
    Draw,
    /// A PDF whose pages, marks and fields can be changed.
    Paper,
    /// Markdown that is edited as it looks.
    Rich,
}

pub const ALL: [Viewer; 28] = [
    Viewer::Table,
    Viewer::Archive,
    Viewer::Data,
    Viewer::Log,
    Viewer::Code,
    Viewer::Reader,
    Viewer::Web,
    Viewer::Slides,
    Viewer::Book,
    Viewer::Notebook,
    Viewer::Document,
    Viewer::Picture,
    Viewer::Pages,
    Viewer::Model,
    Viewer::Font,
    Viewer::Media,
    Viewer::Text,
    Viewer::Hex,
    Viewer::Repo,
    Viewer::Folder,
    Viewer::Compare,
    Viewer::Search,
    Viewer::Edit,
    Viewer::Cells,
    Viewer::Bytes,
    Viewer::Draw,
    Viewer::Paper,
    Viewer::Rich,
];

impl Viewer {
    pub fn name(self) -> &'static str {
        match self {
            Viewer::Table => "Table",
            Viewer::Archive => "Files",
            Viewer::Data => "Tree",
            Viewer::Log => "Log",
            Viewer::Code => "Code",
            Viewer::Reader => "Formatted",
            Viewer::Web => "Web page",
            Viewer::Slides => "Slides",
            Viewer::Book => "Book",
            Viewer::Notebook => "Notebook",
            Viewer::Document => "Document",
            Viewer::Picture => "Picture",
            Viewer::Pages => "Pages",
            Viewer::Model => "3D",
            Viewer::Font => "Font",
            Viewer::Media => "Player",
            Viewer::Text => "Plain text",
            Viewer::Hex => "Hex",
            Viewer::Repo => "Repository",
            Viewer::Folder => "Folder",
            Viewer::Compare => "Comparison",
            Viewer::Search => "Search",
            Viewer::Edit => "Edit text",
            Viewer::Cells => "Edit cells",
            Viewer::Bytes => "Edit bytes",
            Viewer::Draw => "Edit picture",
            Viewer::Paper => "Edit PDF",
            Viewer::Rich => "Edit formatted",
        }
    }

    /// A file name whose icon stands for this viewer. The editors have a pencil.
    pub fn like(self) -> Option<&'static str> {
        Some(match self {
            Viewer::Table => "a.csv",
            Viewer::Archive => "a.zip",
            Viewer::Data => "a.json",
            Viewer::Log => "a.log",
            Viewer::Code => "a.xml",
            Viewer::Reader => "a.md",
            Viewer::Web => "a.html",
            Viewer::Slides => "a.pptx",
            Viewer::Book => "a.epub",
            Viewer::Notebook => "a.ipynb",
            Viewer::Document => "a.docx",
            Viewer::Picture => "a.png",
            Viewer::Pages => "a.pdf",
            Viewer::Model => "a.glb",
            Viewer::Font => "a.ttf",
            Viewer::Media => "a.mp4",
            Viewer::Text => "a.txt",
            Viewer::Hex => "a.bin",
            Viewer::Repo => ".gitignore",
            Viewer::Folder | Viewer::Compare | Viewer::Search => "a",
            Viewer::Edit | Viewer::Cells | Viewer::Bytes | Viewer::Draw | Viewer::Paper | Viewer::Rich => return None,
        })
    }

    /// Whether this shows a file only as what every file is, text or bytes, while another of `choices` is made for its type.
    pub fn is_for_any(self, choices: &[Viewer]) -> bool {
        match self {
            Viewer::Hex | Viewer::Bytes => true,
            Viewer::Text => choices.first() != Some(&Viewer::Text),
            Viewer::Edit => choices.contains(&Viewer::Cells),
            _ => false,
        }
    }

    /// For the settings file.
    pub fn parse(name: &str) -> Option<Viewer> {
        ALL.into_iter().find(|v| v.name() == name)
    }
}

/// The part of `name` after its last dot, in lower case. Looks through compression: `a.csv.gz` is `csv`.
pub fn extension(name: &str) -> String {
    let inner = plain_name(name);
    inner.rsplit_once('.').map_or(String::new(), |(_, e)| e.to_lowercase())
}

/// `name` without the ending of a compressed file.
pub fn plain_name(name: &str) -> &str {
    [".gz", ".zst", ".xz"].iter().find_map(|e| name.strip_suffix(e)).filter(|n| n.contains('.')).unwrap_or(name)
}

/// The viewers for a file, best first.
pub fn choices(info: &Info, name: &str) -> Vec<Viewer> {
    let ext = extension(name);
    let hex = info.format == "Hex" || (info.kind == Kind::Text && info.columns.is_empty() && is_binary(info));
    let tree = data::reads_file(plain_name(name));
    let mut out = Vec::new();
    if media::plays(&ext) && hex {
        out.push(Viewer::Media);
    }
    if ext == "epub" {
        out.push(Viewer::Book);
    }
    if ext == "ipynb" {
        out.push(Viewer::Notebook);
    }
    // Compilers write files of this name too.
    if model::shows(&ext) && !(ext == "obj" && hex) {
        out.push(Viewer::Model);
    }
    if font::shows(&ext) && hex {
        out.push(Viewer::Font);
    }
    if web::shows(&ext) {
        out.push(Viewer::Web);
    }
    out.extend(office::viewer(&ext).filter(|_| office::is_whole(info)));
    match info.kind {
        Kind::Table if info.format.contains(" archive") || info.format == "PowerPoint" || info.format == "OpenDocument slides" => {
            out.extend([Viewer::Archive, Viewer::Table])
        }
        Kind::Table if tree && matches!(&*ext, "jsonl" | "ndjson") => out.extend([Viewer::Table, Viewer::Data]),
        Kind::Table if tree => out.extend([Viewer::Data, Viewer::Table]),
        Kind::Table => out.push(Viewer::Table),
        Kind::Markdown => out.push(Viewer::Reader),
        Kind::Image | Kind::ForeignImage => out.push(Viewer::Picture),
        Kind::Pdf => out.push(Viewer::Pages),
        Kind::ForeignText => out.push(Viewer::Text),
        Kind::Text if tree && (!hex || info.format.starts_with("Property list")) && !data::is_loose(name) => out.push(Viewer::Data),
        Kind::Text => {}
    }
    let source = matches!(info.kind, Kind::Text | Kind::Markdown) && !hex;
    let table_text = info.kind == Kind::Table && is_text_table(info);
    if source || table_text || ext == "svg" {
        if code::reads(name) {
            out.push(Viewer::Code);
        }
        out.push(Viewer::Text);
    }
    if source && tree && data::is_loose(name) {
        out.push(Viewer::Data);
    }
    if is_preview(info) {
        out.push(Viewer::Archive);
    }
    out.push(Viewer::Hex);
    out
}

/// What can't be shown on this system yet, when it is this viewer that shows it.
pub fn missing(viewer: Viewer, info: &Info, ext: &str) -> Option<&'static str> {
    let (works, what) = match viewer {
        Viewer::Web => (web::WORKS, "Web pages"),
        Viewer::Book => (web::WORKS, "Books"),
        Viewer::Notebook => (web::WORKS, "Notebooks"),
        Viewer::Slides => (web::WORKS, "Slides"),
        Viewer::Document => (web::WORKS && (office::WORKS || !office::is_old(ext)), "Documents of this type"),
        Viewer::Text if info.kind == Kind::ForeignText => (office::WORKS, "Documents of this type"),
        Viewer::Model => (model::WORKS && model::reads(ext), if model::WORKS { "3D models of this type" } else { "3D models" }),
        Viewer::Font => (font::WORKS, "Fonts"),
        Viewer::Picture if info.kind == Kind::ForeignImage => (picture::WORKS, "Pictures of this type"),
        Viewer::Draw => (edit::picture::WORKS && picture::WORKS, "The picture editor"),
        Viewer::Rich => (edit::rich::WORKS, "The editor for formatted text"),
        _ => (true, ""),
    };
    (!works).then_some(what)
}

/// Whether the document is only the preview in a file of Apple's apps, which is a ZIP otherwise.
pub fn is_preview(info: &Info) -> bool {
    matches!(&*info.format, "Pages" | "Numbers" | "Keynote")
}

fn is_binary(info: &Info) -> bool {
    info.format.ends_with("inary") || info.format.ends_with("as binary")
}

fn is_text_table(info: &Info) -> bool {
    ["CSV", "TSV", "JSON"].iter().any(|f| info.format.starts_with(f))
}

/// What a viewer reads.
pub struct Source {
    pub path: PathBuf,
    /// The file's name, without the ending of a compressed file.
    pub name: String,
    /// `doc.text()` is the file as it is, unpacked if it was compressed.
    pub doc: Arc<Doc>,
}

/// Finishes a viewer on the window's thread, from what a worker has read.
pub type Make = Box<dyn FnOnce(Waker) -> Box<dyn Body> + Send>;

/// Runs on a worker, so slow work belongs here.
pub fn prepare(viewer: Viewer, source: Source) -> Result<Option<Make>, String> {
    match viewer {
        Viewer::Archive => archive::prepare(source).map(Some),
        Viewer::Log => logs::prepare(source).map(Some),
        Viewer::Code => code::prepare(source).map(Some),
        Viewer::Data => data::prepare(source).map(Some),
        Viewer::Web => web::prepare(source).map(Some),
        Viewer::Pages => pdf::prepare(source).map(Some),
        Viewer::Model => model::prepare(source).map(Some),
        Viewer::Font => font::prepare(source).map(Some),
        Viewer::Media => media::prepare(source).map(Some),
        Viewer::Book => book::prepare(source).map(Some),
        Viewer::Notebook => notebook::prepare(source).map(Some),
        Viewer::Slides | Viewer::Document => office::prepare(source).map(Some),
        Viewer::Repo => repo::prepare(source).map(Some),
        Viewer::Edit => edit::text::prepare(source).map(Some),
        Viewer::Cells => edit::grid::prepare(source).map(Some),
        Viewer::Hex => Ok(Some(edit::hex::look(source))),
        Viewer::Bytes => edit::hex::edit(source).map(Some),
        Viewer::Draw => edit::picture::prepare(source).map(Some),
        Viewer::Paper => edit::pdf::prepare(source).map(Some),
        Viewer::Rich => edit::rich::prepare(source).map(Some),
        _ => Ok(None),
    }
}

/// A viewer that draws itself. `State::body` and `State::body_mut` reach it from handlers.
pub trait Body: Any {
    /// Everything under the panel's toolbar.
    fn view(&self, s: &State, pane: &Pane, k: &Kit) -> El;

    /// Menus and dialogs, which go over the whole window.
    fn over(&self, _pane: &Pane, _k: &Kit, _layer: &mut Vec<El>) {}

    /// What the toolbar says after the format, such as `120 lines`.
    fn summary(&self) -> String {
        String::new()
    }

    /// Buttons for the toolbar, before the viewer picker. `width` is the panel's.
    fn tools(&self, _pane: &Pane, _width: f32, _k: &Kit) -> Vec<El> {
        Vec::new()
    }

    /// The filter field's placeholder, or `None` for a viewer that can't search.
    fn search_hint(&self) -> Option<&'static str> {
        None
    }

    /// The text in the filter field changed.
    fn search(&mut self, _needle: &str) {}

    /// Goes to what a search in files found. `search` was given its text just before.
    fn go_to(&mut self, _to: &Seek) {}

    /// A key that nothing else took, while this panel is in use.
    fn on_key(&mut self, _ev: &KeyEvent, _tx: &mut Tx) -> bool {
        false
    }

    /// Takes in what workers have finished. Returns whether anything changed.
    fn poll(&mut self) -> bool {
        false
    }

    /// Runs before each frame of a window, for what moves by itself. Returns whether to draw again.
    fn frame(&mut self, _now: f64, _tx: &mut Tx) -> bool {
        false
    }

    /// Waits for a worker, which headless runs then wait for too.
    fn busy(&self) -> bool {
        false
    }

    /// The file changed on disk. Returns whether the viewer reads it again by itself; otherwise a new one is made.
    fn reload(&mut self) -> bool {
        false
    }

    /// Takes over what the reader did in `old`, which showed the file before it changed.
    fn resume(&mut self, _old: &mut dyn Any) {}

    /// It has edits that are not saved.
    fn unsaved(&self) -> bool {
        false
    }

    /// Saves what is in an editor now.
    fn save(&mut self) -> Option<Job> {
        None
    }

    /// `save` gave nothing because the person has to answer something first. It is called again after that.
    fn asks(&self) -> bool {
        false
    }

    /// `save` has been done.
    fn saved(&mut self, _saved: Saved) {}

    /// Text was pasted while no field had the keyboard. Returns whether it was used.
    fn paste(&mut self, _text: &str) -> bool {
        false
    }

    /// How far down it is scrolled, for a viewer that takes its place. `None` when `Pane` knows.
    fn scrolled(&self) -> Option<f32> {
        None
    }

    /// The file follows one that was playing.
    fn start(&mut self) {}

    /// The panel came on screen, or left it because its tab did.
    fn shown(&mut self, _on: bool) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Bytes, Mode};
    use std::path::Path;

    fn of(name: &str) -> Vec<Viewer> {
        let bytes = Bytes::read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("samples").join(name)).unwrap();
        choices(&Doc::open(bytes, name, 0, Mode::Auto).unwrap().info().unwrap(), name)
    }

    #[test]
    fn each_file_gets_the_viewers_that_suit_it() {
        use Viewer::*;
        assert_eq!(of("people.csv.gz")[0], Table);
        assert!(of("people.csv").contains(&Text));
        assert_eq!(of("shop.sqlite"), [Table, Hex]);
        assert_eq!(of("files.zip"), [Archive, Table, Hex]);
        let whole = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/files.zip")).unwrap();
        let cut = Doc::open(crate::core::Bytes::Owned(whole[..200].into()), "cut.zip", 0, Mode::Auto).unwrap();
        assert_eq!(choices(&cut.info().unwrap(), "cut.zip"), [Hex]);
        assert_eq!(of("files.tgz"), [Archive, Table, Hex]);
        assert_eq!(of("book.xlsx"), [Table, Hex]);
        assert_eq!(of("dot.png"), [Picture, Hex]);
        assert_eq!(of("notes.md")[0], Reader);
        assert_eq!(of("raw.bin"), [Hex]);
        assert_eq!(of("deck.pptx"), [Slides, Archive, Table, Hex]);
        assert_eq!(of("deck.ppt"), [Slides, Hex]);
        assert_eq!(of("deck.odp"), [Slides, Archive, Table, Hex]);
        assert_eq!(of("book.xls"), [Table, Hex]);
        assert_eq!(of("book.ods"), [Table, Hex]);
        assert_eq!(of("letter.pages"), [Pages, Archive, Hex]);
        assert_eq!(of("book.numbers"), [Picture, Archive, Hex]);
        assert_eq!(of("letter.docx"), [Document, Text, Hex]);
        assert_eq!(of("letter.rtf"), [Document, Text, Hex]);
        assert_eq!(of("list.json")[..2], [Data, Table]);
        assert_eq!(of("log.jsonl")[..2], [Table, Data]);
        assert_eq!(of("deploy.yaml")[0], Data);
        assert_eq!(of("info.plist"), [Data, Hex]);
        assert_eq!(of("garden.epub"), [Book, Archive, Table, Hex]);
        assert_eq!(of("sales.ipynb")[..2], [Notebook, Data]);
        assert_eq!(of("shapes.ttf"), [Font, Hex]);
        assert_eq!(of("cube.stl"), [Model, Hex]);
        assert_eq!(of("robot.glb"), [Model, Hex]);
        assert_eq!(of("cube.3mf"), [Model, Archive, Table, Hex]);
        assert_eq!(of("cube.obj"), [Model, Text, Hex]);
        assert_eq!(extension("a.CSV.gz"), "csv");
        assert_eq!(extension("Makefile"), "");
        for v in ALL {
            assert_eq!(Viewer::parse(v.name()), Some(v));
        }
    }

    /// `ABP_TRY=list` reads each file in a list of paths, to try the readers on files from elsewhere.
    #[test]
    #[ignore = "a tool, not a test"]
    fn try_files() {
        for line in std::fs::read_to_string(std::env::var("ABP_TRY").unwrap()).unwrap().lines() {
            let start = std::time::Instant::now();
            let path = Path::new(line);
            let said = match &*extension(line) {
                "epub" => book::check(path),
                "ipynb" => notebook::check(path),
                _ => model::check(path),
            };
            let took = start.elapsed().as_millis();
            println!("{took:>6} ms  {}  {}", path.file_name().unwrap().to_string_lossy(), said.unwrap_or_else(|e| format!("ERROR {e}")));
        }
    }

    #[test]
    fn viewers_for_any_file_come_last_in_the_menu() {
        use Viewer::{Bytes, Cells, Code, Edit, Hex, Reader, Table, Text};
        let own = |all: &[Viewer]| all.iter().copied().filter(|v| !v.is_for_any(all)).collect::<Vec<_>>();
        assert_eq!(own(&[Table, Text, Hex, Cells, Edit, Bytes]), [Table, Cells]);
        assert_eq!(own(&[Reader, Code, Text, Hex, Edit, Bytes]), [Reader, Code, Edit]);
        assert_eq!(own(&[Text, Hex, Edit, Bytes]), [Text, Edit]);
    }
}
