//! Edits a Markdown file as the formatted document. The page in `src/rich` shows it and takes what is typed. It gets the document as
//! blocks and sends blocks back, never a file. `rich/read.rs` makes the blocks and `rich/write.rs` puts the file together again from its own
//! lines and the blocks that were edited.

mod line;
mod read;
#[cfg(test)]
mod tests;
mod tree;
#[cfg(test)]
mod tries;
mod wire;
mod write;

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use rune::{El, FileDialogOptions, Icon, Key, KeyEvent, NativeView, Tx, Waker, col, el, row};
use rune_json::Value;
use rune_kit::{Button, ButtonVariant, IconButton, IconButtonVariant, Kit, Menu, MenuItem, Placement};

use self::read::Doc;
use self::tree::{Block, Node};
use self::wire::quoted;
use super::file::{Endings, Kept, Trouble, plain_endings, read};
use super::grid::{REDO, UNDO};
use super::picture::RawPart;
use super::picture::native::{attach, behind, draw_close, draw_focus, draw_run, draw_shown, open};
use super::text::Editor;
use super::tools::{BAR, icons};
use super::{Job, Saved};
use crate::convert::{page, paper};
use crate::pane::{Pane, PaneId, next_version};
use crate::theme::{self, Theme};
use crate::view::{message, thousands};
use crate::viewer::{Body, Make, Source};
use crate::{State, html, links};

pub use super::picture::native::WORKS;

/// Longer documents make typing slow. The viewer shows them as text, too.
pub const MOST: u64 = 1 << 20;
const PATIENCE: Duration = Duration::from_secs(30);
/// How long a page is given the keyboard again and again.
const TRIED: Duration = Duration::from_secs(1);

/// The page, which `src/rich/build.mjs` makes.
const PAGE: [(&CStr, &CStr, &[u8]); 3] = [
    (c"/", c"text/html; charset=utf-8", include_bytes!("../rich/page/index.html")),
    (c"/page.js", c"text/javascript; charset=utf-8", include_bytes!("../rich/page/page.js")),
    (c"/page.css", c"text/css; charset=utf-8", include_bytes!("../rich/page/page.css")),
];

/// The shortcuts of the page. On macOS and Windows the app gets all others first.
const KEYS: &[u8] = b"b i k shift+x shift+k shift+v shift+7 shift+8 shift+9 shift+. alt+0 alt+1 alt+2 alt+3 alt+4 alt+5 alt+6";

/// What the page last said about itself.
#[derive(Clone, PartialEq, Default, Debug)]
struct Now {
    ready: bool,
    error: String,
    /// The state of the document, 0 for the one the page started with.
    mark: u64,
    /// It has the keyboard.
    focused: bool,
    undo: bool,
    redo: bool,
    /// The kind of block that the caret is in.
    block: String,
    strong: bool,
    em: bool,
    strike: bool,
    code: bool,
    link: bool,
    list: String,
    quote: bool,
    table: bool,
    side: String,
    words: usize,
    /// How many matches there are, and which one is chosen, from 1.
    found: usize,
    at: usize,
}

/// A document of the page and its state.
type Sent = (u64, Arc<[u8]>);

/// What the page asks for that takes a moment.
enum Ask {
    Folder(PathBuf),
    Picture(usize, String),
    Colours(usize, String),
    Paste(usize, String),
}

/// What the page has sent, on the window's thread.
struct Inbox {
    now: RefCell<Now>,
    doc: RefCell<Option<Sent>>,
    saves: RefCell<HashMap<u64, Sender<Sent>>>,
    /// The line of the file at the top, and how far down the page that is.
    top: Cell<(f32, f32)>,
    open: RefCell<Option<String>>,
    asks: Sender<Ask>,
    waker: Waker,
}

impl Inbox {
    /// Takes in a message such as `save/7/3`. The page is ours, but what it says is checked all the same.
    fn hear(&self, what: &str, body: &[u8]) -> Option<()> {
        let mut parts = what.split('/');
        let name = parts.next()?;
        let mut number = || parts.next()?.parse::<u64>().ok();
        let text = || std::str::from_utf8(body).ok().map(str::to_owned);
        let json = || rune_json::parse_owned(std::str::from_utf8(body).ok()?).ok();
        match name {
            "ready" => self.now.borrow_mut().ready = true,
            "error" => {
                self.now.borrow_mut().error = text()?;
                // Nothing more comes from a page that has stopped.
                self.saves.borrow_mut().clear();
            }
            "state" => {
                let now = state(&json()?)?;
                let mut old = self.now.borrow_mut();
                *old = Now { ready: old.ready, error: std::mem::take(&mut old.error), ..now };
            }
            "doc" => {
                let mark = number()?;
                *self.doc.borrow_mut() = Some((mark, body.into()));
            }
            "save" => {
                let (id, mark) = (number()?, number()?);
                let send = self.saves.borrow_mut().remove(&id)?;
                let doc = self.doc.borrow().clone().filter(|d| d.0 == mark);
                // The document as the page started with it has not been sent.
                let doc = doc.or_else(|| (mark == 0).then(|| (0, Arc::default())))?;
                return send.send(doc).ok();
            }
            "top" => {
                let at = json()?;
                let part = |name| at.get(name).and_then(Value::as_f64).filter(|n| n.is_finite());
                self.top.set((part("line")? as f32, part("part")? as f32));
                return Some(());
            }
            "open" => *self.open.borrow_mut() = Some(text()?),
            "picture" => return self.asks.send(Ask::Picture(number()? as usize, text()?)).ok(),
            "colours" => return self.asks.send(Ask::Colours(number()? as usize, text()?)).ok(),
            "paste" => return self.asks.send(Ask::Paste(number()? as usize, text()?)).ok(),
            _ => return None,
        }
        (self.waker)();
        Some(())
    }
}

fn state(v: &Value) -> Option<Now> {
    let on = |name| v.get(name).and_then(Value::as_bool);
    let number = |name| v.get(name).and_then(Value::as_u64);
    let text = |name| v.get(name).and_then(Value::as_str).map(str::to_owned);
    Some(Now {
        ready: false,
        error: String::new(),
        mark: number("mark")?,
        focused: on("focused")?,
        undo: on("undo")?,
        redo: on("redo")?,
        block: text("block")?,
        strong: on("strong")?,
        em: on("em")?,
        strike: on("strike")?,
        code: on("code")?,
        link: on("link")?,
        list: text("list")?,
        quote: on("quote")?,
        table: on("table")?,
        side: text("side")?,
        words: number("words")? as usize,
        found: number("found")? as usize,
        at: number("at")? as usize,
    })
}

/// Answers what the page asks for, as scripts for it, until the page goes.
fn answer(asks: &Receiver<Ask>, scripts: &Sender<String>, mut folder: PathBuf, waker: &Waker) {
    for ask in asks {
        let script = match ask {
            Ask::Folder(path) => {
                folder = path;
                continue;
            }
            Ask::Picture(n, link) => match paper::inside(&link).or_else(|| paper::beside(&folder, &link)) {
                Some(p) => format!("ab.picture({n}, {}, '')", quoted(&page::data_url(&p.mime, &p.bytes))),
                None => format!("ab.picture({n}, null, 'There is no picture of this name in the folder of the file')"),
            },
            Ask::Colours(n, text) => {
                let (info, code) = text.split_once('\n').unwrap_or_default();
                format!("ab.coloured({n}, [{}])", colours(code, &html::language(info)))
            }
            Ask::Paste(n, text) => {
                let doc = pasted(&text).map_or("null".to_owned(), |blocks| wire::document(&blocks, false));
                format!("ab.pasted({n}, {doc}, {})", quoted(&text))
            }
        };
        if scripts.send(script).is_err() {
            return;
        }
        waker();
    }
}

/// The colours of code, with places as JavaScript counts them.
fn colours(code: &str, lang: &str) -> String {
    let mut out = String::new();
    let (mut byte, mut unit) = (0, 0);
    html::spans(code, lang, &mut |r, kind| {
        let mut place = |to: usize| {
            unit += code[byte..to].encode_utf16().count();
            byte = to;
            unit
        };
        let (from, to) = (place(r.start), place(r.end));
        let _ = write!(out, "{}[{from},{to},{kind}]", if out.is_empty() { "" } else { "," });
    });
    out
}

/// The blocks of a text that is Markdown. A single sign, as remarks in a program have, doesn't make it that.
fn pasted(text: &str) -> Option<Vec<Block>> {
    let (text, _) = plain_endings(text.to_owned());
    let doc = Doc::part(text);
    let clear = |b: &Block| matches!(b.node, Node::List { .. } | Node::Table { .. } | Node::Quote(..));
    (doc.blocks.iter().any(clear) || html::is_markdown("a.txt", doc.text.as_bytes())).then_some(doc.blocks)
}

/// The page in a web view. Lives on the window's thread, as `NativeView` can't leave it.
struct Page {
    raw: *mut c_void,
    inbox: *mut Inbox,
    scripts: Receiver<String>,
}

impl Page {
    /// `None` without a window system, as in tests.
    fn new(slot: &NativeView, doc: &Doc, folder: PathBuf, waker: Waker) -> Option<Page> {
        extern "C" fn told(context: *mut c_void, what: *const c_char, body: *const u8, length: usize) -> bool {
            // SAFETY: `context` is the inbox below, which outlives the web view, and the rest lasts for this call.
            unsafe {
                let body = if length == 0 { &[] } else { std::slice::from_raw_parts(body, length) };
                CStr::from_ptr(what).to_str().ok().and_then(|what| (*context.cast::<Inbox>()).hear(what, body)).is_some()
            }
        }
        let lines: Vec<String> = doc.blocks.iter().filter_map(|b| Some(format!("[{},{}]", b.id?, doc.lines[b.id?].first))).collect();
        let setup = format!(r#"{{"doc":{},"lines":[{}],"count":{}}}"#, wire::document(&doc.blocks, true), lines.join(","), doc.line_count());
        let look = html::colours();
        let part = |path: &CStr, mime: &CStr, bytes: &[u8], stays| RawPart {
            path: path.as_ptr(),
            mime: mime.as_ptr(),
            bytes: bytes.as_ptr(),
            length: bytes.len(),
            stays,
        };
        let font = |weight: usize| &**rune_text_fonts::fonts::default_fonts::native_inter_bytes(weight);
        let mut parts = vec![
            part(c"/app/setup", c"application/json", setup.as_bytes(), false),
            part(c"/colours.css", c"text/css; charset=utf-8", look.as_bytes(), false),
            part(c"/keys", c"text/plain", KEYS, true),
            part(c"/inter.ttf", c"font/ttf", font(0), true),
            part(c"/inter-bold.ttf", c"font/ttf", font(2), true),
        ];
        parts.extend(PAGE.iter().map(|(path, mime, bytes)| part(path, mime, bytes, true)));
        let ((asks, asked), (send, scripts)) = (channel(), channel());
        let inbox = Box::into_raw(Box::new(Inbox {
            now: RefCell::default(),
            doc: RefCell::default(),
            saves: RefCell::default(),
            top: Cell::default(),
            open: RefCell::default(),
            asks,
            waker: waker.clone(),
        }));
        // SAFETY: what doesn't stay is copied before this returns.
        let raw = unsafe { open(slot, parts.as_ptr(), parts.len(), told, inbox.cast()) };
        if raw.is_none() {
            // SAFETY: nothing else has it.
            drop(unsafe { Box::from_raw(inbox) });
        }
        thread::spawn(move || answer(&asked, &send, folder, &waker));
        Some(Page { raw: raw?, inbox, scripts })
    }

    fn inbox(&self) -> &Inbox {
        // SAFETY: it goes in `drop`, and all its changes are behind a cell.
        unsafe { &*self.inbox }
    }

    fn run(&self, script: &str) {
        if let Ok(script) = CString::new(script) {
            // SAFETY: the web view is alive until `drop`, as in every call below.
            unsafe { draw_run(self.raw, script.as_ptr()) };
        }
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        // SAFETY: the web view doesn't use the inbox after `draw_close`.
        unsafe {
            draw_close(self.raw);
            drop(Box::from_raw(self.inbox));
        }
    }
}

/// Where to go once the page is there.
#[derive(Clone, Copy)]
enum Start {
    Line(f32),
    /// How far down, from 0 to 1.
    Part(f32),
}

pub struct Rich {
    /// Before `slot`, so that the web view goes before the view it is in.
    page: Option<Page>,
    slot: NativeView,
    kept: Kept,
    endings: Endings,
    /// The file as the page started with it. Every save is made from it, so nothing changes a second time.
    base: Arc<Doc>,
    now: Now,
    /// The state that the file has. `None` for one that the page never had.
    on_disk: Option<u64>,
    start: Option<Start>,
    /// The page gets the keyboard at the next chance.
    focus: bool,
    /// When it was given the keyboard first. A page behind a menu can't take it, so this is tried for a moment.
    trying: Option<Instant>,
    /// The menu that is open.
    menu: Option<&'static str>,
    /// A link that was clicked, with a number of its own.
    opening: Option<(u64, String)>,
    needle: String,
    /// The theme that the page has.
    dressed: Cell<Option<Theme>>,
    waker: Waker,
}

pub fn prepare(source: Source) -> Result<Make, String> {
    let (kept, text) = read(&source.path, MOST)?;
    let (text, endings) = plain_endings(text);
    let base = Arc::new(Doc::read(text));
    Ok(Box::new(move |waker| {
        let slot = NativeView::new();
        let mut out = Rich {
            page: None,
            slot,
            kept,
            endings,
            base,
            now: Now::default(),
            on_disk: Some(0),
            start: None,
            focus: true,
            trying: None,
            menu: None,
            opening: None,
            needle: String::new(),
            dressed: Cell::new(None),
            waker,
        };
        out.load();
        Box::new(out)
    }))
}

/// The text of the file with the document of the page in it.
fn text_of(base: &Doc, sent: &Sent) -> Result<String, String> {
    if sent.0 == 0 {
        return Ok(base.text.clone());
    }
    let blocks = wire::read(&sent.1, &base.blocks).ok_or("the editor sent something that can't be read")?;
    write::write(base, blocks)
}

impl Rich {
    fn load(&mut self) {
        let folder = self.kept.path.parent().unwrap_or(Path::new("/")).to_owned();
        self.page = Page::new(&self.slot, &self.base, folder, self.waker.clone());
        self.now = Now::default();
        self.dressed.set(None);
    }

    fn run(&self, script: &str) {
        if let Some(p) = self.page.as_ref().filter(|_| self.now.ready) {
            p.run(script);
        }
    }

    /// Starts with the text of an editor, which is not in the file yet.
    pub fn take_text(&mut self, text: &str, kept: &Kept, endings: &Endings) {
        (self.kept, self.endings) = (kept.clone(), endings.clone());
        self.base = Arc::new(Doc::read(text.to_owned()));
        self.on_disk = None;
        self.load();
    }

    /// The text with its edits, for an editor of text. `None` when it can't be had at once.
    pub fn text(&self) -> Option<String> {
        if self.now.mark == 0 {
            return Some(self.base.text.clone());
        }
        let sent = self.page.as_ref()?.inbox().doc.borrow().clone().filter(|d| d.0 == self.now.mark)?;
        text_of(&self.base, &sent).ok()
    }

    pub fn kept(&self) -> (&Kept, &Endings) {
        (&self.kept, &self.endings)
    }

    /// Starts at a line of the file, where the editor of text was.
    pub fn start_at(&mut self, line: f32) {
        self.start = Some(Start::Line(line));
    }

    /// Starts as far down as the viewer was.
    pub fn start_part(&mut self, part: f32) {
        self.start = Some(Start::Part(part));
    }

    /// How far down the page is, from 0 to 1.
    pub fn part(&self) -> f32 {
        self.page.as_ref().map_or(0.0, |p| p.inbox().top.get().1)
    }

    pub fn take_keyboard(&mut self) {
        self.focus = true;
    }

    /// Gives the page the colours of the app.
    fn dress(&self, k: &Kit) {
        let hues = theme::hues(k);
        if !self.now.ready || self.dressed.replace(Some(hues.theme)) == Some(hues.theme) {
            return;
        }
        let colours = [
            ("background", k.c.bg_base),
            ("foreground", k.c.text_base),
            ("muted", k.c.layer_01),
            ("muted-foreground", k.c.text_muted),
            ("accent", k.c.hover),
            ("primary", k.c.text_accent),
            ("border", k.c.border_base),
            ("quote", k.c.layer_03),
            ("popover", k.c.surface_raised),
            ("tip", hues.green),
            ("warning", hues.amber),
            ("caution", hues.red),
            ("selection", hues.selection),
            ("mark", hues.mark),
        ];
        let mut all: Vec<String> = colours.iter().map(|(name, c)| format!("'{name}':'{}'", c.hex())).collect();
        let code = theme::syntax(k);
        all.extend(html::KINDS.iter().map(|kind| format!("'s{}':'{}'", *kind as usize, code.color(*kind).hex())));
        self.run(&format!("ab.look({{{}}}, {})", all.join(","), k.dark));
    }

    fn step(&self, by: i32) {
        self.run(&format!("ab.find({}, {by})", quoted(&self.needle)));
    }

    /// The buttons over the page. In a narrow panel they scroll.
    fn bar(&self, id: PaneId, k: &Kit) -> El {
        let now = &self.now;
        let tool = |icon: &'static Icon, help: &str, keys: &str, on: bool, name: &'static str| {
            let b = IconButton::new(icon).variant(IconButtonVariant::Ghost).help(help).shortcut(keys).pressed(on).disabled(!now.ready);
            b.on_press(does(id, name)).build(k).key(format!("rich-{name}"))
        };
        let line = |n: usize| el().key(format!("rich-line-{n}")).size(1.0, 16.0).mx(4.0).fill(k.c.border_muted).shrink_by(0.0);
        let block = BLOCKS.iter().find(|b| b.0 == now.block).map_or("Mixed", |b| b.1);
        let block = Button::new(block).variant(ButtonVariant::Ghost).help("Kind of text").build(k).key("rich-block");
        let picture = IconButton::new(icons::of("image")).variant(IconButtonVariant::Ghost).help("Insert a picture").disabled(!now.ready);
        let picture = picture.on_press(move |s: &mut State, tx: &mut Tx| choose_picture(s, id, tx)).build(k).key("rich-picture");
        let mut bar = row().key("rich-tools").role("toolbar").label("Formatting").w_full().h(BAR - 1.0).px(8.0).gap(2.0).center_y().scroll_x();
        bar = bar
            .child(self.blocks(id).trigger(block).build_trigger(k).shrink_by(0.0))
            .child(line(0))
            .child(tool(&BOLD, "Bold", "mod+b", now.strong, "strong"))
            .child(tool(&ITALIC, "Italic", "mod+i", now.em, "em"))
            .child(tool(&STRIKE, "Strikethrough", "mod+shift+x", now.strike, "strike"))
            .child(tool(&CODE, "Code in a line", "mod+shift+k", now.code, "literal"))
            .child(tool(&LINK, "Link", "mod+k", now.link, "link"))
            .child(line(1))
            .child(tool(&BULLETS, "Bulleted list", "mod+shift+8", now.list == "bullet", "bullet"))
            .child(tool(&NUMBERS, "Numbered list", "mod+shift+7", now.list == "number", "number"))
            .child(tool(&TASKS, "Task list", "mod+shift+9", now.list == "task", "task"))
            .child(tool(&QUOTE, "Quote", "mod+shift+.", now.quote, "quote"))
            .child(line(2))
            .child(picture);
        bar = if now.table {
            let table = IconButton::new(&TABLE).variant(IconButtonVariant::Ghost).help("Table").pressed(true).build(k).key("rich-table");
            bar.child(self.table(id).trigger(table).build_trigger(k).shrink_by(0.0))
        } else {
            bar.child(tool(&TABLE, "Insert a table", "", false, "table"))
        };
        bar = bar.child(tool(&RULE, "Insert a line", "", false, "rule"));
        col().key("rich-bar").w_full().h(BAR).shrink_by(0.0).fill(k.c.page).child(bar).child(el().w_full().h(1.0).fill(k.c.border_muted))
    }

    fn menu(&self, id: PaneId, name: &'static str) -> Menu {
        Menu::new(format!("rich-{name}-{id}"))
            .placement(Placement::BottomStart)
            .min_width(190.0)
            .open(self.menu == Some(name))
            .on_toggle(move |s: &mut State| on(s, id, |r| r.menu = if r.menu == Some(name) { None } else { Some(name) }))
            .on_close(move |s: &mut State| on(s, id, |r| r.menu = None))
    }

    fn blocks(&self, id: PaneId) -> Menu {
        BLOCKS.iter().filter(|b| b.0 != "source").fold(self.menu(id, "block").label("Kind of text"), |menu, (name, label, keys)| {
            menu.item(MenuItem::new(*label).shortcut(shown(keys)).checked(self.now.block == *name).on_select(does(id, name)))
        })
    }

    fn table(&self, id: PaneId) -> Menu {
        let item = |label: &str, name: &'static str| MenuItem::new(label).on_select(does(id, name));
        let side = |label: &str, name: &'static str| item(label, name).checked(self.now.side == name);
        self.menu(id, "table")
            .label("Table")
            .item(item("Insert Row Above", "row-above"))
            .item(item("Insert Row Below", "row-below"))
            .item(item("Insert Column Left", "column-left"))
            .item(item("Insert Column Right", "column-right"))
            .separator()
            .item(side("Align Left", "left"))
            .item(side("Align Center", "middle"))
            .item(side("Align Right", "right"))
            .separator()
            .item(item("Delete Row", "row-gone"))
            .item(item("Delete Column", "column-gone"))
            .item(item("Delete Table", "table-gone"))
    }
}

/// The kinds of text, with the names that the page has for them.
const BLOCKS: [(&str, &str, &str); 9] = [
    ("text", "Text", "mod+alt+0"),
    ("h1", "Heading 1", "mod+alt+1"),
    ("h2", "Heading 2", "mod+alt+2"),
    ("h3", "Heading 3", "mod+alt+3"),
    ("h4", "Heading 4", "mod+alt+4"),
    ("h5", "Heading 5", "mod+alt+5"),
    ("h6", "Heading 6", "mod+alt+6"),
    ("code", "Code", ""),
    ("source", "Source", ""),
];

fn shown(keys: &'static str) -> String {
    if keys.is_empty() { String::new() } else { rune::Keybind::new(keys).label().to_string() }
}

fn on(s: &mut State, id: PaneId, f: impl FnOnce(&mut Rich)) {
    if let Some(r) = s.body_mut::<Rich>(id) {
        f(r);
    }
}

/// Runs a button of the page of a panel, which gets the keyboard back.
fn does(id: PaneId, name: &'static str) -> impl Fn(&mut State) + 'static {
    move |s| {
        on(s, id, |r| {
            r.menu = None;
            r.focus = true;
            r.run(&format!("ab.run('{name}')"));
        });
    }
}

fn choose_picture(s: &State, id: PaneId, tx: &mut Tx) {
    let Some(folder) = s.body::<Rich>(id).and_then(|r| r.kept.path.parent().map(Path::to_owned)) else { return };
    let options = FileDialogOptions { title: "Insert a picture".into(), directory: Some(folder.clone()), ..Default::default() };
    tx.open_file(options, move |s: &mut State, result, _| {
        let Ok(Some(path)) = result else { return };
        on(s, id, |r| {
            r.focus = true;
            r.run(&format!("ab.image({})", quoted(&address(&folder, &path))));
        });
    });
}

/// The way from a folder to a file, as a link has it.
fn address(folder: &Path, file: &Path) -> String {
    let (from, to): (Vec<Component>, Vec<Component>) = (folder.components().collect(), file.components().collect());
    let same = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let up = std::iter::repeat_n("..".to_owned(), from.len() - same);
    let names =
        to[same..].iter().map(|c| c.as_os_str().to_string_lossy().replace('%', "%25").replace('#', "%23").replace('?', "%3F").replace(' ', "%20"));
    up.chain(names).collect::<Vec<_>>().join("/")
}

impl Body for Rich {
    fn view(&self, _: &State, pane: &Pane, k: &Kit) -> El {
        if !self.now.error.is_empty() {
            let more = if self.unsaved() { " Edits up to then are kept and can be saved." } else { "" };
            return message(&format!("The editor has stopped. Open the file again to go on.{more}"), k);
        }
        self.dress(k);
        let id = pane.id;
        let page = el().key("page").label("Formatted text").w_full().grow(1.0).min_h(0.0).fill(k.c.bg_base);
        let page = match &self.page {
            // SAFETY: the web view is alive.
            Some(p) => unsafe { behind(page, p.raw) },
            None => page,
        };
        // A click in the page doesn't reach the panel.
        let page = page.native_view_under(&self.slot).on_focus_change(move |s: &mut State, on, tx: &mut Tx| {
            if on {
                let w = s.window_of(tx.window_key());
                s.use_pane(w, id);
            }
        });
        let mut out = col().key("edit-rich").w_full().grow(1.0).min_h(0.0).child(self.bar(id, k)).child(page);
        if let Some((n, url)) = self.opening.clone() {
            // Only handlers can open something, and this one runs as soon as it is drawn.
            out = out.child(el().key(format!("open-{n}")).size(0.0, 0.0).on_mount(move |s: &mut State, tx: &mut Tx| {
                on(s, id, |r| r.opening = None);
                links::open(s, id, &url, tx);
            }));
        }
        out
    }

    fn over(&self, pane: &Pane, k: &Kit, layer: &mut Vec<El>) {
        let id = pane.id;
        let menu = match self.menu {
            Some("block") => self.blocks(id),
            Some("table") if self.now.table => self.table(id),
            _ => return,
        };
        let _ = menu.build(k, layer);
    }

    fn summary(&self) -> String {
        let words = crate::view::count(self.now.words, "word");
        if self.needle.is_empty() {
            return words;
        }
        match (self.now.found, self.now.at) {
            (0, _) => format!("No matches  ·  {words}"),
            (n, at) => format!("{} of {}  ·  {words}", thousands(at), thousands(n)),
        }
    }

    fn tools(&self, pane: &Pane, _: f32, k: &Kit) -> Vec<El> {
        let id = pane.id;
        let tool = |icon: &'static Icon, help: &str, keys: &str, able: bool, script: &'static str| {
            let b = IconButton::new(icon).variant(IconButtonVariant::Ghost).help(help).shortcut(keys).disabled(!able);
            let press = move |s: &mut State| on(s, id, |r| r.run(script));
            b.on_press(press).build(k).key(format!("{help}-{id}"))
        };
        vec![tool(&UNDO, "Undo", "mod+z", self.now.undo, "ab.undo()"), tool(&REDO, "Redo", "mod+shift+z", self.now.redo, "ab.redo()")]
    }

    fn search_hint(&self) -> Option<&'static str> {
        Some("Find")
    }

    fn search(&mut self, needle: &str) {
        self.needle = needle.to_owned();
        self.step(0);
    }

    /// Keys that come while the page doesn't have the keyboard, or that the system gives to the app first.
    fn on_key(&mut self, ev: &KeyEvent, _: &mut Tx) -> bool {
        let back = ev.mods.shift;
        match ev.key {
            Key::Enter | Key::Command('g') if !self.needle.is_empty() => self.step(if back { -1 } else { 1 }),
            Key::Command('z') => self.run(if back { "ab.redo()" } else { "ab.undo()" }),
            _ => return false,
        }
        true
    }

    fn poll(&mut self) -> bool {
        let Some(page) = &self.page else { return false };
        // SAFETY: the web view is alive.
        unsafe { attach(page.raw, &self.slot) };
        let inbox = page.inbox();
        let now = inbox.now.borrow().clone();
        let clicked = inbox.open.borrow_mut().take();
        for script in page.scripts.try_iter() {
            page.run(&script);
        }
        if now.ready && self.focus {
            // SAFETY: the web view is alive.
            unsafe { draw_focus(page.raw) };
            let done = self.trying.is_some_and(|since| now.focused || since.elapsed() > TRIED);
            self.focus = !done;
            self.trying = if done { None } else { self.trying.or_else(|| Some(Instant::now())) };
            if !done {
                let waker = self.waker.clone();
                thread::spawn(move || {
                    thread::sleep(TRIED / 20);
                    waker();
                });
            }
        }
        if now.ready
            && let Some(start) = self.start.take()
        {
            page.run(&match start {
                Start::Line(line) => format!("ab.go({line}, 0)"),
                Start::Part(part) => format!("ab.go(-1, {part})"),
            });
        }
        let changed = now != self.now || clicked.is_some();
        self.now = now;
        if let Some(url) = clicked {
            self.opening = Some((next_version(), url));
        }
        changed
    }

    fn scrolled(&self) -> Option<f32> {
        // As the lines of the text editor, which can take the place of this.
        Some(self.page.as_ref()?.inbox().top.get().0 * crate::code::LINE)
    }

    fn resume(&mut self, old: &mut dyn Any) {
        if let Some(text) = old.downcast_ref::<Editor>().filter(|e| e.unsaved()) {
            let (kept, endings) = text.kept();
            return self.take_text(&text.edit.text, kept, endings);
        }
        let Some(old) = old.downcast_mut::<Rich>() else { return };
        if old.kept.same_bytes(&self.kept) {
            // Nothing is new but the date, so what was done stays.
            std::mem::swap(&mut self.kept, &mut old.kept);
            std::mem::swap(self, old);
        } else {
            self.start = Some(Start::Line(old.page.as_ref().map_or(0.0, |p| p.inbox().top.get().0)));
            self.focus = false;
        }
    }

    fn unsaved(&self) -> bool {
        // Of a page that has stopped, what it sent last is left.
        let last = self.page.as_ref().filter(|_| !self.now.error.is_empty()).map(|p| p.inbox().doc.borrow().as_ref().map_or(0, |d| d.0));
        self.on_disk != Some(last.unwrap_or(self.now.mark))
    }

    fn save(&mut self) -> Option<Job> {
        let (kept, endings, base) = (self.kept.clone(), self.endings.clone(), self.base.clone());
        let last = self.page.as_ref().and_then(|p| p.inbox().doc.borrow().clone()).unwrap_or((0, Arc::default()));
        let (send, receive) = channel();
        if let Some(page) = self.page.as_ref().filter(|_| self.now.ready && self.now.error.is_empty()) {
            let id = next_version();
            page.inbox().saves.borrow_mut().insert(id, send);
            page.run(&format!("ab.save({id})"));
        } else {
            let _ = send.send(last);
        }
        Some(Box::new(move |over| {
            let failed = |why: String| Trouble::Failed(format!("{} can't be saved: {why}", crate::load::file_name(&kept.path)));
            let sent = receive.recv_timeout(PATIENCE).map_err(|_| failed("the editor has stopped".into()))?;
            let text = text_of(&base, &sent).map_err(failed)?;
            Ok(Saved { kept: kept.save(&endings.restore(&text), over)?, mark: sent.0, text: Some(text.into()) })
        }))
    }

    fn saved(&mut self, saved: Saved) {
        if let (Some(page), Some(folder)) = (&self.page, saved.kept.path.parent())
            && self.kept.path.parent() != Some(folder)
        {
            let _ = page.inbox().asks.send(Ask::Folder(folder.to_owned()));
        }
        self.kept = saved.kept;
        if let (Endings::Mixed(old), Some(text)) = (&mut self.endings, &saved.text) {
            *old = Endings::Mixed(std::mem::take(old)).restore(text);
        }
        self.on_disk = Some(saved.mark);
    }

    fn shown(&mut self, on: bool) {
        if let Some(p) = &self.page {
            // SAFETY: the web view is alive.
            unsafe { draw_shown(p.raw, on) };
        }
    }
}

macro_rules! icons {
    ($($name:ident $key:literal $body:literal;)*) => { $(static $name: Icon = Icon { name: $key, view: 16.0, body: $body };)* };
}

icons! {
    BOLD "ab-rich-bold" r#"<path d="M4.75 3H8.5A2.4 2.4 0 0 1 8.5 7.8H4.75ZM4.75 7.8H9.1A2.6 2.6 0 0 1 9.1 13H4.75Z" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round" fill="none"/>"#;
    ITALIC "ab-rich-italic" r#"<path d="M6.5 3H11.5M4.5 13H9.5M9.25 3L6.75 13" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" fill="none"/>"#;
    STRIKE "ab-rich-strike" r#"<path d="M11 5C11 3.7 9.7 3 8.1 3C6.3 3 5 3.9 5 5.3C5 6.7 6.2 7.3 8 7.9M10.6 9.3C11 9.7 11.2 10.2 11.2 10.7C11.2 12.2 9.8 13 8 13C6.2 13 4.8 12.2 4.7 10.8M2.5 8H13.5" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" fill="none"/>"#;
    CODE "ab-rich-code" r#"<path d="M5.5 4.5L2 8L5.5 11.5M10.5 4.5L14 8L10.5 11.5" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    LINK "ab-rich-link" r#"<path d="M6.8 9.2A2.6 2.6 0 0 0 10.5 9.2L12.7 7A2.6 2.6 0 0 0 9 3.3L8.2 4.1M9.2 6.8A2.6 2.6 0 0 0 5.5 6.8L3.3 9A2.6 2.6 0 0 0 7 12.7L7.8 11.9" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" fill="none"/>"#;
    BULLETS "ab-rich-bullets" r#"<circle cx="3" cy="4" r="1" fill="currentColor"/><circle cx="3" cy="8" r="1" fill="currentColor"/><circle cx="3" cy="12" r="1" fill="currentColor"/><path d="M6.5 4H13.5M6.5 8H13.5M6.5 12H13.5" stroke="currentColor" stroke-linecap="round" fill="none"/>"#;
    NUMBERS "ab-rich-numbers" r#"<path d="M2.2 3.2L3.2 2.5V5.5M2 10.7C2 9.5 4 9.5 4 10.7C4 11.5 2 12.2 2 13.2H4.2" stroke="currentColor" stroke-width="0.9" stroke-linecap="round" stroke-linejoin="round" fill="none"/><path d="M6.5 4H13.5M6.5 8H13.5M6.5 12H13.5" stroke="currentColor" stroke-linecap="round" fill="none"/>"#;
    TASKS "ab-rich-tasks" r#"<rect x="2" y="2.5" width="4" height="4" rx="1" stroke="currentColor" fill="none"/><path d="M2 11.2L3.5 12.7L6 9.7M8.5 4.5H14M8.5 11.5H14" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    QUOTE "ab-rich-quote" r#"<path d="M3 3V13" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" fill="none"/><path d="M6.5 4.5H13.5M6.5 8H13.5M6.5 11.5H11" stroke="currentColor" stroke-linecap="round" fill="none"/>"#;
    TABLE "ab-rich-table" r#"<rect x="2" y="3" width="12" height="10" rx="1.5" stroke="currentColor" fill="none"/><path d="M2 6.3H14M2 9.7H14M6 6.3V13M10 6.3V13" stroke="currentColor" fill="none"/>"#;
    RULE "ab-rich-rule" r#"<path d="M2.5 8H13.5" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" fill="none"/><path d="M4.5 4.5H11.5M4.5 11.5H11.5" stroke="currentColor" stroke-linecap="round" stroke-dasharray="1.5 2" fill="none"/>"#;
}
