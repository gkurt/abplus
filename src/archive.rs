//! The files in an archive as a tree of folders. A click unpacks one of them and opens it.
//!
//! Archives are untrusted. The Blood core lists and unpacks them (`core/archive.blood`), and nothing in an archive says
//! where a file goes on disk: each gets a numbered folder of its own inside a private one, which goes when the app quits.

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::{CStr, CString, OsString, c_char, c_int, c_long, c_void};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::{env, fs, process, thread};

use rune::{El, Key, KeyEvent, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::headless::tree::{TreeItemAria, TreeKey, TreeState, aria_tree};
use rune_kit::{Kit, natural_cmp};

use crate::core::{Bytes, Doc, Listing, Member, MemberKind, Mode, unpack};
use crate::data::fold_buttons;
use crate::load::file_name;
use crate::pane::{Pane, PaneId, next_version};
use crate::side::{GAP, ICON, Look, PAD, ROW, chevron, line, name_text};
use crate::view::{bytes, count, message, notice, thousands};
use crate::viewer::{Body, Make, Source};
use crate::window::WinId;
use crate::{Done, State, icons};

/// The largest file that is unpacked.
const MAX_SIZE: u64 = 1_000_000_000;
/// Files past `SMALL` can't grow by more than this. Text rarely grows by 20, and a file made to fill the disk by 1000.
const MAX_GROWTH: u64 = 200;
const SMALL: u64 = 16 << 20;
/// More rows than this aren't listed.
const MAX_ITEMS: usize = 2_000_000;
/// Folders deeper than this are part of a file's name.
const MAX_DEPTH: usize = 32;
/// An archive with more rows than this starts folded.
const FIRST_ROWS: usize = 60;
/// Under this width the dates are left out.
const WIDE: f32 = 520.0;

// The files on disk --------------------------------------------------------------------------------------------------

unsafe extern "C" {
    safe fn kill(pid: c_int, signal: c_int) -> c_int;
    fn getxattr(path: *const c_char, name: *const c_char, value: *mut c_void, size: usize, position: u32, options: c_int) -> isize;
    fn setxattr(path: *const c_char, name: *const c_char, value: *const c_void, size: usize, position: u32, options: c_int) -> c_int;
    fn localtime_r(time: *const i64, out: *mut Clock) -> *mut Clock;
}

const FOLDER: &str = "abplus-open-";

/// The private folder of this run.
#[derive(Default)]
struct Run {
    dir: Option<PathBuf>,
    /// The archive that each unpacked file is from.
    from: HashMap<PathBuf, String>,
    count: u64,
    ended: bool,
}

static RUN: LazyLock<Mutex<Run>> = LazyLock::new(Mutex::default);

fn lock(run: &Mutex<Run>) -> MutexGuard<'_, Run> {
    run.lock().unwrap_or_else(|e| e.into_inner())
}

/// The archive that a file was unpacked from.
pub fn origin(path: &Path) -> Option<String> {
    lock(&RUN).from.get(path).cloned()
}

/// Removes what this run unpacked, when the app quits.
pub fn leave() {
    lock(&RUN).end();
}

/// Makes an empty folder that only this user can enter.
fn private_folder(at: &Path) -> io::Result<()> {
    fs::DirBuilder::new().mode(0o700).create(at)
}

impl Run {
    /// A new path for `name`, alone in a folder of its own.
    fn place(&mut self, name: &str, archive: &Path) -> io::Result<PathBuf> {
        if self.ended {
            return Err(io::Error::other("the app is closing"));
        }
        if self.dir.is_none() {
            // A name that is taken was left by someone else, so it isn't used.
            let made = (0..100).find_map(|n| {
                let dir = env::temp_dir().join(format!("{FOLDER}{}-{n}", process::id()));
                match private_folder(&dir) {
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => None,
                    other => Some(other.map(|()| dir)),
                }
            });
            self.dir = Some(made.unwrap_or_else(|| Err(io::ErrorKind::AlreadyExists.into()))?);
        }
        self.count += 1;
        let own = self.dir.clone().unwrap_or_default().join(self.count.to_string());
        private_folder(&own)?;
        let path = own.join(name);
        let from = match self.from.get(archive) {
            Some(outer) => format!("{} in {outer}", file_name(archive)),
            None => file_name(archive),
        };
        self.from.insert(path.clone(), from);
        Ok(path)
    }

    fn end(&mut self) {
        self.ended = true;
        if let Some(dir) = self.dir.take() {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

/// Removes the folders of runs that ended without doing so.
pub fn clean_up() {
    clean(&env::temp_dir());
}

fn clean(within: &Path) {
    const NO_SUCH_PROCESS: i32 = 3;
    for entry in fs::read_dir(within).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let Some((pid, _)) = name.to_str().and_then(|n| n.strip_prefix(FOLDER)?.split_once('-')) else { continue };
        let Some(pid) = pid.parse::<c_int>().ok().filter(|&p| p > 0) else { continue };
        let dead = kill(pid, 0) != 0 && io::Error::last_os_error().raw_os_error() == Some(NO_SUCH_PROCESS);
        // A link isn't a folder here, and `remove_dir_all` follows none.
        if dead && entry.file_type().is_ok_and(|t| t.is_dir()) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// Characters that hide or turn around what is next to them, so that `gpj.exe` can look like `exe.jpg`.
fn is_hidden(c: char) -> bool {
    c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

/// The name that a file gets on disk: the end of its path in the archive, without what a file system could take for
/// something else.
fn safe_name(path: &str) -> String {
    const MOST: usize = 200;
    let last = path.rsplit(['/', '\\']).find(|p| !p.is_empty()).unwrap_or("");
    let name: String = last.chars().filter(|&c| !is_hidden(c)).map(|c| if c == ':' { '-' } else { c }).collect();
    let name = name.trim();
    if name.chars().all(|c| c == '.') {
        return "file".into();
    }
    if name.len() <= MOST {
        return name.into();
    }
    // The ending says what the file is, so a long name loses its middle.
    let (stem, ending) = name.rsplit_once('.').filter(|(_, e)| e.len() < 20).unwrap_or((name, ""));
    let stem = &stem[..stem.floor_char_boundary(MOST - ending.len() - 1)];
    if ending.is_empty() { stem.into() } else { format!("{stem}.{ending}") }
}

/// Marks a file as downloaded if the archive is, so that macOS asks before it runs.
fn copy_quarantine(from: &Path, to: &Path) {
    const NAME: &CStr = c"com.apple.quarantine";
    let (Ok(from), Ok(to)) = (CString::new(from.as_os_str().as_bytes()), CString::new(to.as_os_str().as_bytes())) else { return };
    let mut value = [0u8; 1024];
    // SAFETY: the names end in a zero, and `value` has the size that is passed.
    unsafe {
        let len = getxattr(from.as_ptr(), NAME.as_ptr(), value.as_mut_ptr().cast(), value.len(), 0, 0);
        if len > 0 {
            setxattr(to.as_ptr(), NAME.as_ptr(), value.as_ptr().cast(), len as usize, 0, 0);
        }
    }
}

/// Why a file isn't unpacked, as far as the list tells.
pub fn refusal(m: &Member) -> Option<String> {
    match m.kind {
        MemberKind::Link | MemberKind::HardLink if m.link.is_empty() => return Some("it is a link to another file".into()),
        MemberKind::Link | MemberKind::HardLink => return Some(format!("it is a link to {}", clean_text(&m.link))),
        _ => {}
    }
    if m.locked() {
        return Some("a password protects it, and AB+ doesn't support locked archives".into());
    }
    if m.size > MAX_SIZE {
        return Some(format!("it is {}, and files of up to {} can be unpacked", bytes(m.size as usize), bytes(MAX_SIZE as usize)));
    }
    if m.size > SMALL && m.size / MAX_GROWTH > m.packed {
        return Some(format!(
            "it would grow from {} to {}. Files that grow more than {MAX_GROWTH} times can be made to fill the disk",
            bytes(m.packed as usize),
            bytes(m.size as usize)
        ));
    }
    None
}

/// Unpacks one file into the private folder. Slow for a large one.
fn extract(run: &Mutex<Run>, archive: &Path, file: &[u8], zip: bool, m: &Member) -> Result<PathBuf, String> {
    if let Some(why) = refusal(m) {
        return Err(why);
    }
    let path = lock(run).place(&safe_name(&m.path), archive).map_err(|e| format!("there is no place to unpack it: {e}"))?;
    let write = || {
        let mut out = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path).map_err(|e| e.to_string())?;
        // A mark can't be put on a file that is read-only.
        copy_quarantine(archive, &path);
        unpack(file, zip, m, &mut out)?;
        out.set_permissions(fs::Permissions::from_mode(0o400)).map_err(|e| e.to_string())
    };
    if let Err(e) = write() {
        if let Some(own) = path.parent() {
            let _ = fs::remove_dir_all(own);
        }
        return Err(e);
    }
    Ok(path)
}

/// Unpacks the file that is called `name` in an archive, and says where it is.
pub fn extract_named(archive: &Path, name: &str) -> Result<PathBuf, String> {
    let bytes = Bytes::read(archive).map_err(|e| e.to_string())?;
    let file = match through_macos(archive, &bytes) {
        Some(converted) => Bytes::Owned(converted?.tar),
        None => bytes,
    };
    let doc = Doc::open(file, &file_name(archive), 0, Mode::Hex)?;
    let inside = doc.text()?;
    let list = Listing::read(&inside)?;
    let member = list.members.iter().find(|m| m.kind == MemberKind::File && m.path == name).ok_or("it is no longer in the archive")?;
    extract(&RUN, archive, &inside, list.zip, member)
}

// 7-Zip and RAR ------------------------------------------------------------------------------------------------------

/// An archive that macOS turned into a TAR.
pub struct Converted {
    pub format: &'static str,
    pub tar: Vec<u8>,
    pub note: String,
}

/// Reads an archive that the core can't, with the `bsdtar` of macOS. It writes no files. Slow for a large one, as all of
/// it is unpacked, into memory.
pub fn through_macos(path: &Path, start: &[u8]) -> Option<Result<Converted, String>> {
    let format = match start {
        [b'7', b'z', 0xbc, 0xaf, 0x27, 0x1c, ..] => "7-Zip archive",
        [b'R', b'a', b'r', b'!', 0x1a, 0x07, ..] => "RAR archive",
        _ => return None,
    };
    Some(convert(path, format, MAX_SIZE).map_err(|why| format!("This {format} can't be read: {why}")))
}

fn convert(path: &Path, format: &'static str, most: u64) -> Result<Converted, String> {
    let mut from = OsString::from("@");
    from.push(std::path::absolute(path).map_err(|e| e.to_string())?);
    let mut child = Command::new("/usr/bin/bsdtar")
        .args(["--format", "pax", "-cf", "-"])
        .arg(from)
        // Names are UTF-8 only under a locale that says so, and an app from the Dock has none.
        .env("LC_ALL", "en_US.UTF-8")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let errors = child.stderr.take().map(|e| thread::spawn(move || first_line(e)));
    let mut tar = Vec::new();
    let read = child.stdout.take().map_or(Ok(0), |out| out.take(most + 1).read_to_end(&mut tar));
    let cut = tar.len() as u64 > most;
    if cut {
        let _ = child.kill();
    }
    let good = child.wait().is_ok_and(|s| s.success());
    let why = errors.and_then(|e| e.join().ok()).unwrap_or_default();
    read.map_err(|e| e.to_string())?;
    if cut {
        return Ok(Converted { format, tar, note: format!("Only the files in the first {} are listed.", bytes(most as usize)) });
    }
    if good {
        return Ok(Converted { format, tar, note: String::new() });
    }
    // An archive with nothing in it is all zeros.
    if tar.iter().all(|&b| b == 0) {
        return Err(why);
    }
    Ok(Converted { format, tar, note: format!("The archive can't be read after these files: {why}") })
}

/// What a program says went wrong, without its name and the path it was given.
fn first_line(errors: impl Read) -> String {
    let mut out = Vec::new();
    let mut errors = errors.take(1 << 20);
    let _ = errors.read_to_end(&mut out);
    let _ = io::copy(&mut errors.into_inner(), &mut io::sink());
    let text = String::from_utf8_lossy(&out);
    let line = text.lines().next().unwrap_or_default();
    let why = line.rsplit(": ").next().unwrap_or(line);
    if why.is_empty() || why == "(null)" { "it is damaged".into() } else { why.into() }
}

// The tree -----------------------------------------------------------------------------------------------------------

struct Item {
    name: String,
    /// The place in the archive's list. A folder can be there only as a part of names.
    member: Option<usize>,
    dir: bool,
    /// Of a folder, what is in it.
    size: u64,
}

struct Contents {
    items: Vec<Item>,
    tree: TreeState,
    files: usize,
    /// There are folders to fold.
    folds: bool,
    note: Option<String>,
}

fn clean_text(s: &str) -> Cow<'_, str> {
    if s.contains(is_hidden) { s.replace(is_hidden, "\u{fffd}").into() } else { s.into() }
}

/// The folders a file is in, and its name.
fn parts(path: &str) -> Vec<Cow<'_, str>> {
    // Some Windows programs write their own separator.
    let by = if path.contains('/') { '/' } else { '\\' };
    let mut left = path.split(by).filter(|p| !p.is_empty() && *p != ".");
    let mut out: Vec<_> = left.by_ref().take(MAX_DEPTH).map(clean_text).collect();
    let rest: Vec<_> = left.map(clean_text).collect();
    if !rest.is_empty()
        && let Some(last) = out.last_mut()
    {
        *last = format!("{last}/{}", rest.join("/")).into();
    }
    out
}

struct Node {
    parent: usize,
    name: String,
    member: Option<usize>,
    dir: bool,
    size: u64,
    children: Vec<usize>,
}

/// Every file and folder, each after the one it is in. The first is the archive.
fn nodes(members: &[Member]) -> (Vec<Node>, bool) {
    let node = |parent, name, member, dir, size| Node { parent, name, member, dir, size, children: Vec::new() };
    let mut out = vec![node(0, String::new(), None, true, 0)];
    let mut folders: HashMap<(usize, String), usize> = HashMap::new();
    for (i, m) in members.iter().enumerate() {
        if out.len() + MAX_DEPTH > MAX_ITEMS {
            return (out, false);
        }
        let mut parts = parts(&m.path);
        let is_dir = m.kind == MemberKind::Folder;
        let name = if is_dir { None } else { Some(parts.pop().map_or("(no name)".into(), Cow::into_owned)) };
        let mut at = 0;
        for part in parts {
            let next = out.len();
            at = *folders.entry((at, part.into_owned())).or_insert_with_key(|(parent, name)| {
                out.push(node(*parent, name.clone(), None, true, 0));
                out[*parent].children.push(next);
                next
            });
        }
        match name {
            None if at > 0 => out[at].member = Some(i),
            None => {}
            Some(name) => {
                let next = out.len();
                out.push(node(at, name, Some(i), false, m.size));
                out[at].children.push(next);
            }
        }
    }
    (out, true)
}

impl Contents {
    fn new(list: &Listing) -> Contents {
        let (mut nodes, whole) = nodes(&list.members);
        for i in (1..nodes.len()).rev() {
            let (parent, size) = (nodes[i].parent, nodes[i].size);
            nodes[parent].size = nodes[parent].size.saturating_add(size);
        }
        let mut out = Contents { items: Vec::with_capacity(nodes.len()), tree: TreeState::new(), files: 0, folds: false, note: None };
        out.tree.set_key(format!("archive-{}", next_version()));
        if !whole {
            out.note = Some(format!("Only the first {} files and folders are listed.", thousands(MAX_ITEMS)));
        }
        let mut todo: Vec<(usize, Option<String>)> = vec![(0, None)];
        // A parent has to go in before what it holds.
        while let Some((at, parent)) = todo.pop() {
            let mut children = std::mem::take(&mut nodes[at].children);
            children.sort_by(|&a, &b| nodes[b].dir.cmp(&nodes[a].dir).then_with(|| natural_cmp(&nodes[a].name, &nodes[b].name)));
            for child in children {
                let (mut at, mut name) = (child, nodes[child].name.clone());
                let mut id = parent.as_ref().map_or(name.clone(), |p| format!("{p}/{name}"));
                // Folders that hold only the next share a row, as in the side panel.
                while let (true, &[only]) = (nodes[at].dir, &nodes[at].children[..])
                    && nodes[only].dir
                {
                    at = only;
                    name += &format!(" / {}", nodes[at].name);
                    id += &format!("/{}", nodes[at].name);
                }
                let n = &nodes[at];
                // An archive can have the same name twice. No name has a zero in it.
                if out.tree.contains(&id) {
                    id += &format!("\0{}", out.items.len());
                }
                out.tree.insert(parent.as_deref(), id.clone(), n.dir);
                out.items.push(Item { name, member: n.member, dir: n.dir, size: n.size });
                if n.dir {
                    out.folds = true;
                    todo.push((at, Some(id)));
                } else {
                    out.files += 1;
                }
            }
        }
        if out.items.len() <= FIRST_ROWS {
            out.tree.expand_all();
        } else if out.tree.visible_len() == 1 {
            let only = out.tree.visible_id(0).unwrap_or_default().to_owned();
            out.tree.set_expanded(&only, true);
        }
        out
    }
}

// The viewer ---------------------------------------------------------------------------------------------------------

struct Archive {
    path: PathBuf,
    doc: Arc<Doc>,
    list: Listing,
}

struct ArchiveView {
    archive: Arc<Archive>,
    contents: Contents,
    /// Where files are that have been unpacked, by their row.
    unpacked: HashMap<usize, PathBuf>,
    /// The row whose file is being unpacked.
    opening: Option<usize>,
    /// Why the last file did not open.
    problem: Option<String>,
    /// How many names match the search.
    hits: Option<usize>,
    wide: bool,
}

pub fn prepare(source: Source) -> Result<Make, String> {
    let list = Listing::read(source.doc.file())?;
    let view = ArchiveView::new(source.path, source.doc, list);
    Ok(Box::new(move |_| Box::new(view)))
}

/// What came of a click on a file.
pub struct Opened {
    win: WinId,
    pane: PaneId,
    row: usize,
    result: Result<PathBuf, String>,
}

/// Opens the file of a row in a new tab, unpacked first.
fn open(s: &mut State, win: WinId, pane: PaneId, row: usize) {
    let Some(v) = s.body_mut::<ArchiveView>(pane) else { return };
    let Some(member) = v.contents.items.get(row).and_then(|i| i.member) else { return };
    if v.opening.is_some() {
        return;
    }
    v.problem = None;
    if let Some(path) = v.unpacked.get(&row).filter(|p| p.exists()).cloned() {
        return s.load_in_tab(win, &path);
    }
    v.opening = Some(row);
    let a = v.archive.clone();
    s.work(move || {
        let result = extract(&RUN, &a.path, a.doc.file(), a.list.zip, &a.list.members[member]);
        Done::Unpacked(Opened { win, pane, row, result })
    });
}

pub fn opened(s: &mut State, done: Opened) {
    let Opened { win, pane, row, result } = done;
    // Its tab was closed meanwhile.
    let Some(v) = s.body_mut::<ArchiveView>(pane) else { return };
    v.opening = None;
    match result {
        Ok(path) => {
            v.unpacked.insert(row, path.clone());
            let win = if s.windows.iter().any(|w| w.id == win) { win } else { s.front };
            s.load_in_tab(win, &path);
        }
        Err(why) => v.problem = Some(format!("Can't open {}: {why}.", v.contents.items[row].name)),
    }
}

impl ArchiveView {
    fn new(path: PathBuf, doc: Arc<Doc>, list: Listing) -> ArchiveView {
        let contents = Contents::new(&list);
        ArchiveView {
            archive: Arc::new(Archive { path, doc, list }),
            contents,
            unpacked: HashMap::new(),
            opening: None,
            problem: None,
            hits: None,
            wide: true,
        }
    }

    fn row(&self, pane: PaneId, i: usize, look: Look, k: &Kit) -> El {
        let c = &self.contents;
        let Some((n, r)) = c.tree.row(i) else { return el() };
        let item = &c.items[n];
        let member = item.member.map(|m| &self.archive.list.members[m]);
        let mut out = TreeItemAria::from_row(&r).label(&item.name).apply(line(c.tree.id_of(n).to_owned(), r.depth, r.selected, false, look)).pr(PAD);
        out = match r.expanded {
            Some(open) => out.child(chevron(open, ICON, look)),
            None if item.dir => out.child(look.art(&icons::FOLDER)),
            None => out.child(look.art(icons::of(&item.name)).key("icon")),
        };
        let strong = r.matched && self.hits.is_some();
        let font = if strong { k.ty.text_small_medium } else { k.ty.text_small };
        out = out.child(name_text(&item.name, k).font(font).color(if r.selected || strong { k.c.text_base } else { look.ink }));
        let small = |s: String| text(s).font(k.ty.text_xsmall).color(look.muted).nowrap();
        if self.opening == Some(n) {
            out = out.child(small("Opening…".into()).key("opening"));
        }
        if member.is_some_and(Member::locked) {
            let what = "Protected by a password";
            out = out.child(icon(&rune_kit::glyphs::LOCK, 13.0).key("lock").color(look.muted).label(what).help(what));
        }
        let size = match member.filter(|m| matches!(m.kind, MemberKind::Link | MemberKind::HardLink)) {
            Some(_) => "Link".into(),
            None => bytes(item.size as usize),
        };
        out = out.child(small(size).key("size").align(rune::Align::End).w(SIZE_WIDTH));
        if self.wide {
            let time = member.map_or(0, |m| m.time);
            let date = if time == 0 { String::new() } else { date(time + if self.archive.list.zip { 0 } else { to_local(time) }) };
            out = out.child(small(date).key("date").w(DATE_WIDTH).ml(12.0));
        }
        out.on_press(move |s: &mut State, tx: &mut Tx| {
            let w = s.window_of(tx.window_key());
            let Some(v) = s.body_mut::<ArchiveView>(pane) else { return };
            v.problem = None;
            let tree = &mut v.contents.tree;
            let id = tree.id_of(n).to_owned();
            tx.focus(tree.key_str().to_owned(), false);
            if tree.click_row(&id, v.contents.items[n].dir, Default::default()).is_none() {
                open(s, w, pane, n);
            }
        })
    }

    /// Returns the row to open, if the key asks for that.
    fn tree_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> (bool, Option<usize>) {
        let Contents { tree, items, .. } = &mut self.contents;
        match tree.handle_key(ev, &|i| items[i].name.as_str(), tx) {
            TreeKey::Ignored => (false, None),
            TreeKey::Handled => (true, None),
            TreeKey::Open(id) => (true, tree.index_of(&id)),
        }
    }
}

const SIZE_WIDTH: f32 = 72.0;
const DATE_WIDTH: f32 = 112.0;

/// `2026-12-29 14:05`, from seconds since 1970 on the clock on the wall.
pub fn date(time: i64) -> String {
    let (days, secs) = (time.div_euclid(86_400), time.rem_euclid(86_400));
    // Counted from March of the year 0, so that a leap day is the last of its year.
    let z = days.saturating_add(719_468);
    let (era, day) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let (d, m) = (day - (153 * month + 2) / 5 + 1, if month < 10 { month + 3 } else { month - 9 });
    let y = era * 400 + year + i64::from(m <= 2);
    if y > 9999 {
        return String::new();
    }
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", secs / 3600, secs / 60 % 60)
}

/// The system's `struct tm`.
#[repr(C)]
struct Clock {
    parts: [c_int; 9],
    offset: c_long,
    zone: *const c_char,
}

/// Seconds between UTC and the time here, at `time`.
pub fn to_local(time: i64) -> i64 {
    let mut clock = Clock { parts: [0; 9], offset: 0, zone: std::ptr::null() };
    // SAFETY: both point to live values, and `Clock` has the layout of macOS's `struct tm`.
    if unsafe { localtime_r(&time, &mut clock) }.is_null() { 0 } else { clock.offset }
}

impl Body for ArchiveView {
    fn view(&self, _: &State, pane: &Pane, k: &Kit) -> El {
        let (id, c) = (pane.id, &self.contents);
        let mut look = Look::new(k);
        look.group = "archive";
        let mut out = col().key("archive").w_full().grow(1.0).min_h(0.0).fill(k.c.bg_base);
        for what in self.problem.iter().chain(&c.note) {
            out = out.child(notice(what, k));
        }
        let rows = c.tree.visible_len();
        if rows == 0 {
            return out.child(message(if self.hits.is_some() { "No file has this name." } else { "This archive is empty." }, k));
        }
        let title = |s: &str| text(s).key(s).font(k.ty.text_xsmall_medium).color(look.muted).nowrap();
        let head = row()
            .key("archive-head")
            .w_full()
            .h(28.0)
            .px(PAD * 2.0)
            .gap(GAP)
            .center_y()
            .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_muted)
            .child(title("Name").grow(1.0).min_w(0.0))
            .child(title("Size").align(rune::Align::End).w(SIZE_WIDTH))
            .children(self.wide.then(|| title("Modified").w(DATE_WIDTH).ml(12.0)));
        let kit = k.clone();
        let list = col()
            .key("rows")
            .w_full()
            .px(PAD)
            .py(6.0)
            .virtual_rows_key_with(
                rows,
                ROW,
                move |s: &State, i, emit| emit(s.body::<ArchiveView>(id).and_then(|v| v.contents.tree.visible_id(i)).unwrap_or_default()),
                move |s: &State, i| s.body::<ArchiveView>(id).map_or_else(el, |v| v.row(id, i, look, &kit)),
            )
            .virtual_rows_version(c.tree.visible_version());
        out.child(head).child(
            aria_tree(col().key(c.tree.key_str().to_owned()), Some("Files in the archive"), false, c.tree.cursor())
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .hover_group_shared(look.group)
                .scroll(ScrollSpec::default())
                .scroll_margin(ROW)
                .on_layout_tx(move |s: &mut State, r, tx| {
                    if let Some(v) = s.body_mut::<ArchiveView>(id) {
                        v.wide = r[2] >= WIDE;
                        v.contents.tree.update_viewport(r[3], ROW, tx);
                    }
                })
                .on_key(move |s: &mut State, ev, tx| {
                    let w = s.window_of(tx.window_key());
                    let Some((took, row)) = s.body_mut::<ArchiveView>(id).map(|v| v.tree_key(ev, tx)) else { return false };
                    if let Some(row) = row {
                        open(s, w, id, row);
                    }
                    took
                })
                .child(list),
        )
    }

    fn summary(&self) -> String {
        match self.hits {
            Some(0) => "No matches".into(),
            Some(1) => "1 match".into(),
            Some(n) => format!("{} matches", thousands(n)),
            None => count(self.contents.files, "file"),
        }
    }

    fn tools(&self, pane: &Pane, width: f32, k: &Kit) -> Vec<El> {
        if width < 460.0 || !self.contents.folds {
            return Vec::new();
        }
        let id = pane.id;
        vec![fold_buttons(k, move |s, open| {
            if let Some(v) = s.body_mut::<ArchiveView>(id) {
                let tree = &mut v.contents.tree;
                if open { tree.expand_all() } else { tree.collapse_all() }
            }
        })]
    }

    fn search_hint(&self) -> Option<&'static str> {
        Some("Find files")
    }

    fn search(&mut self, needle: &str) {
        let needle = needle.trim().to_lowercase();
        let Contents { tree, items, .. } = &mut self.contents;
        if needle.is_empty() {
            self.hits = None;
            tree.clear_filter();
            if let Some(c) = tree.cursor().map(str::to_owned) {
                tree.expand_to(&c);
            }
            return;
        }
        let hits = Cell::new(0);
        tree.filter(&|i| {
            let hit = items[i].name.to_lowercase().contains(&needle);
            hits.set(hits.get() + usize::from(hit));
            hit
        });
        self.hits = Some(hits.get());
        // Return in the field opens it.
        let first = (0..tree.visible_len()).filter_map(|i| tree.row(i)).find(|(n, r)| r.matched && !items[*n].dir).map(|(n, _)| n);
        if let Some(first) = first {
            let id = tree.id_of(first).to_owned();
            tree.select(&id);
        }
    }

    /// The tree takes its keys itself once it has been clicked. These come from the search field, or before a click.
    fn on_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let arrows = matches!(ev.key, Key::Up | Key::Down | Key::Left | Key::Right | Key::Home | Key::End | Key::PageUp | Key::PageDown);
        if !arrows && ev.key != Key::Enter {
            return false;
        }
        let key = self.contents.tree.key_str().to_owned();
        let (took, row) = self.tree_key(ev, tx);
        if arrows && took {
            tx.focus(key, false);
        } else if let Some(row) = row {
            // A viewer can't reach the window's state from here, so this waits for an answer that hands it over.
            tx.read_layout(key.clone(), move |s: &mut State, _, tx| {
                let w = s.window_of(tx.window_key());
                let pane = s.panes.iter().map(|p| p.id).find(|&p| s.body::<ArchiveView>(p).is_some_and(|v| v.contents.tree.key_str() == key));
                if let Some(pane) = pane {
                    open(s, w, pane, row);
                }
            });
        }
        took
    }

    fn busy(&self) -> bool {
        self.opening.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{Bytes, Mode};

    fn sample(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("samples").join(name)
    }

    fn crc(bytes: &[u8]) -> u32 {
        !bytes.iter().fold(!0, |c, &b| (0..8).fold(c ^ b as u32, |c, _| if c & 1 == 1 { (c >> 1) ^ 0xedb8_8320 } else { c >> 1 }))
    }

    /// One file of a ZIP, with whatever its headers say.
    struct Entry<'a> {
        name: &'a [u8],
        data: &'a [u8],
        size: u32,
        flags: u16,
        method: u16,
        mode: u32,
    }

    fn entry<'a>(name: &'a str, data: &'a [u8]) -> Entry<'a> {
        Entry { name: name.as_bytes(), data, size: data.len() as u32, flags: 0x800, method: 0, mode: 0o100_644 }
    }

    fn zip(entries: &[Entry]) -> Vec<u8> {
        let (mut out, mut list) = (Vec::new(), Vec::new());
        for e in entries {
            let at = out.len() as u32;
            let mut shared = Vec::new();
            shared.extend([20, e.flags, e.method, 0x4b20, 0x5d9d].map(u16::to_le_bytes).as_flattened());
            shared.extend([crc(e.data), e.data.len() as u32, e.size].map(u32::to_le_bytes).as_flattened());
            shared.extend([e.name.len() as u16, 0].map(u16::to_le_bytes).as_flattened());
            out.extend([b"PK\x03\x04", &shared[..], e.name, e.data].concat());
            list.extend([b"PK\x01\x02\x14\x03", &shared[..], &[0; 6]].concat());
            list.extend([e.mode << 16, at].map(u32::to_le_bytes).as_flattened());
            list.extend(e.name);
        }
        let (at, count) = (out.len() as u32, entries.len() as u16);
        out.extend([&list[..], b"PK\x05\x06\0\0\0\0", &count.to_le_bytes(), &count.to_le_bytes()].concat());
        out.extend([list.len() as u32, at].map(u32::to_le_bytes).as_flattened());
        out.extend([0, 0]);
        out
    }

    /// A folder of a test's own, which goes with it.
    struct Place(Mutex<Run>);

    impl Drop for Place {
        fn drop(&mut self) {
            lock(&self.0).end();
        }
    }

    impl Place {
        fn new() -> Place {
            Place(Mutex::default())
        }

        fn take(&self, file: &[u8], i: usize) -> Result<PathBuf, String> {
            let list = Listing::read(file)?;
            extract(&self.0, Path::new("/x/a.zip"), file, list.zip, &list.members[i])
        }
    }

    fn view(file: Vec<u8>) -> ArchiveView {
        let doc = Doc::open(Bytes::Owned(file), "a.zip", 0, Mode::Hex).unwrap();
        let list = Listing::read(doc.file()).unwrap();
        ArchiveView::new("a.zip".into(), doc, list)
    }

    fn names(v: &ArchiveView) -> Vec<&str> {
        let c = &v.contents;
        (0..c.tree.visible_len()).map(|i| c.items[c.tree.row(i).unwrap().0].name.as_str()).collect()
    }

    #[test]
    fn files_come_out_as_they_went_in() {
        for name in ["files.zip", "files.tar", "files.tgz"] {
            let doc = Doc::open(Bytes::read(&sample(name)).unwrap(), name, 0, Mode::Auto).unwrap();
            let file = doc.text().unwrap();
            let list = Listing::read(&file).unwrap();
            let place = Place::new();
            let paths: Vec<_> = list.members.iter().map(|m| extract(&place.0, &sample(name), &file, list.zip, m).unwrap()).collect();
            assert_eq!(paths.len(), 2, "{name}");
            assert_eq!(fs::read(&paths[0]).unwrap(), b"hello", "{name}");
            assert_eq!(file_name(&paths[1]), "b.csv");
            let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
            let own = paths[0].parent().unwrap();
            assert_eq!((mode(&paths[0]), mode(own), mode(own.parent().unwrap())), (0o400, 0o700, 0o700));
            assert_eq!(lock(&place.0).from[&paths[0]], name);
            let run = own.parent().unwrap().to_owned();
            // A test beside this one can take the name once it is free.
            let which = || fs::metadata(&run).ok().map(|m| std::os::unix::fs::MetadataExt::ino(&m));
            let mine = which();
            drop(place);
            assert!(mine.is_some() && which() != mine, "it goes when the app quits");
        }
    }

    #[test]
    fn files_from_a_download_are_marked_as_one() {
        let from = env::temp_dir().join(format!("abplus-download-{}.zip", process::id()));
        fs::copy(sample("files.zip"), &from).unwrap();
        let mark = "0081;00000000;Safari;";
        assert!(Command::new("/usr/bin/xattr").args(["-w", "com.apple.quarantine", mark]).arg(&from).status().unwrap().success());
        let file = fs::read(&from).unwrap();
        let list = Listing::read(&file).unwrap();
        let place = Place::new();
        let path = extract(&place.0, &from, &file, true, &list.members[0]).unwrap();
        fs::remove_file(from).unwrap();
        let out = Command::new("/usr/bin/xattr").args(["-p", "com.apple.quarantine"]).arg(path).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), mark);
    }

    #[test]
    fn names_do_not_decide_where_files_go() {
        let long = format!("{}é.csv", "x".repeat(5000));
        let bad = [
            ("/etc/passwd", "passwd"),
            ("../../../../tmp/evil", "evil"),
            ("a/../../b.txt", "b.txt"),
            ("C:\\Windows\\c.txt", "c.txt"),
            ("..", "file"),
            ("a/...", "file"),
            ("/", "file"),
            ("", "file"),
            ("A.txt", "A.txt"),
            ("a.txt", "a.txt"),
            ("a.txt", "a.txt"),
            ("x:y\n\0.txt", "x-y.txt"),
            ("photo\u{202e}gpj.exe", "photogpj.exe"),
            (".env", ".env"),
            (&long, ""),
        ];
        let file = zip(&bad.map(|(name, _)| Entry { mode: 0, ..entry(name, name.as_bytes()) }));
        let place = Place::new();
        let mut seen = std::collections::HashSet::new();
        for (i, (name, want)) in bad.iter().enumerate() {
            // The one that is only a separator is a folder in the list.
            let list = Listing::read(&file).unwrap();
            let path = extract(&place.0, Path::new("/x/a.zip"), &file, true, &list.members[i]).unwrap();
            let run = lock(&place.0).dir.clone().unwrap();
            assert_eq!(path.parent().and_then(Path::parent), Some(&*run), "{name:?}");
            assert_eq!(fs::canonicalize(&path).unwrap(), fs::canonicalize(&run).unwrap().join(path.strip_prefix(&run).unwrap()));
            assert_eq!(fs::read(&path).unwrap(), name.as_bytes());
            assert!(want.is_empty() || file_name(&path) == *want, "{name:?} became {path:?}");
            assert!(seen.insert(path), "every file has a folder of its own");
        }
        let cut = safe_name(&long);
        assert!(cut.len() <= 200 && cut.ends_with(".csv"), "{cut}");
    }

    #[test]
    fn links_are_not_followed() {
        let link = Entry { mode: 0o120_777, ..entry("x", b"/etc/passwd") };
        let place = Place::new();
        assert_eq!(place.take(&zip(&[link]), 0).unwrap_err(), "it is a link to another file");
        // A link and a hard link to a file outside, then one through the link.
        let mut tar = Vec::new();
        for (name, kind, to, size) in [("out", b'2', "/etc", 0), ("hard", b'1', "/etc/passwd", 0), ("out/evil", b'0', "", 1)] {
            let mut head = [0u8; 512];
            head[..name.len()].copy_from_slice(name.as_bytes());
            head[100..108].copy_from_slice(b"0000644\0");
            head[108..116].copy_from_slice(b"0000000\0");
            head[116..124].copy_from_slice(b"0000000\0");
            head[124..136].copy_from_slice(format!("{size:011o}\0").as_bytes());
            head[136..148].copy_from_slice(b"00000000000\0");
            head[156] = kind;
            head[157..157 + to.len()].copy_from_slice(to.as_bytes());
            head[257..265].copy_from_slice(b"ustar\x0000");
            head[148..156].fill(b' ');
            let sum: u32 = head.iter().map(|&b| b as u32).sum();
            head[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
            tar.extend(head);
            tar.extend([b'!'; 1].iter().take(size).chain([0; 512].iter().take(if size > 0 { 511 } else { 0 })));
        }
        tar.extend([0; 1024]);
        assert_eq!(place.take(&tar, 0).unwrap_err(), "it is a link to /etc");
        assert_eq!(place.take(&tar, 1).unwrap_err(), "it is a link to /etc/passwd");
        let path = place.take(&tar, 2).unwrap();
        assert!(path.starts_with(lock(&place.0).dir.as_ref().unwrap()));
        assert_eq!(fs::read(path).unwrap(), b"!");
    }

    #[test]
    fn large_files_and_bombs_are_refused() {
        let place = Place::new();
        let huge = Entry { size: 3 << 30, ..entry("huge.mov", b"x") };
        assert!(place.take(&zip(&[huge]), 0).unwrap_err().starts_with("it is 3"));
        let bomb = Entry { size: 900 << 20, method: 8, ..entry("zeros", &[0; 1000]) };
        assert!(place.take(&zip(&[bomb]), 0).unwrap_err().starts_with("it would grow from 1.0 KB to 943.7 MB"));

        // One that says it is small. The core stops at the size that the list gives.
        let whole = fs::read(sample("files.zip")).unwrap();
        let mut list = Listing::read(&whole).unwrap();
        list.members[1].size = 4;
        let got = extract(&place.0, Path::new("a.zip"), &whole, true, &list.members[1]);
        assert_eq!(got.unwrap_err(), "it holds more than the archive says");
        list.members[1].size = 5000;
        assert_eq!(extract(&place.0, Path::new("a.zip"), &whole, true, &list.members[1]).unwrap_err(), "it is damaged");
        let run = lock(&place.0).dir.clone().unwrap();
        assert_eq!(fs::read_dir(run).unwrap().count(), 0, "nothing stays of what failed");
    }

    #[test]
    fn a_password_or_an_unknown_method_only_stops_its_own_file() {
        let file =
            zip(&[Entry { flags: 1, ..entry("secret.txt", b"????") }, Entry { method: 14, ..entry("lzma.txt", b"????") }, entry("open.txt", b"hi")]);
        let place = Place::new();
        assert!(place.take(&file, 0).unwrap_err().starts_with("a password protects it"));
        assert!(place.take(&file, 1).unwrap_err().contains("(method 14)"));
        assert_eq!(fs::read(place.take(&file, 2).unwrap()).unwrap(), b"hi");
        assert!(Listing::read(&fs::read(sample("locked.zip")).unwrap()).unwrap().members[0].locked());
    }

    /// A trap in the core would be an error with words of its own.
    #[test]
    fn damaged_archives_end_in_a_message() {
        let known = [
            "it is damaged",
            "it holds more",
            "it is a link",
            "a password",
            "the archive is cut off",
            "it is packed in a way",
            "it would grow",
            "it is ",
            "its list of files is missing",
            "it is not a ZIP",
        ];
        let check = |bytes: &[u8]| {
            let list = match Listing::read(bytes) {
                Ok(l) => l,
                Err(e) => return assert!(known.iter().any(|k| e.starts_with(k)), "{e}"),
            };
            Contents::new(&list);
            for m in &list.members {
                let result = match refusal(m) {
                    Some(why) => Err(why),
                    None => unpack(bytes, list.zip, m, &mut io::sink()),
                };
                if let Err(e) = result {
                    assert!(known.iter().any(|k| e.starts_with(k)), "{e}");
                }
            }
        };
        for name in ["files.zip", "files.tar", "locked.zip"] {
            let whole = fs::read(sample(name)).unwrap();
            for i in 0..whole.len() {
                // Most of a TAR is zeros.
                if name.ends_with("tar") && whole[i] == 0 && i % 64 != 0 {
                    continue;
                }
                check(&whole[..i]);
                for with in [0, 1, 0x2f, 0x7f, 0xff] {
                    let mut odd = whole.clone();
                    odd[i] = with;
                    check(&odd);
                }
            }
        }
    }

    #[test]
    fn folders_of_dead_runs_go_and_the_rest_stay() {
        let temp = env::temp_dir().join(format!("abplus-clean-{}", process::id()));
        let kept = temp.join("kept");
        fs::create_dir_all(&kept).unwrap();
        let mut ended = Command::new("/usr/bin/true").spawn().unwrap();
        ended.wait().unwrap();
        let (dead, live) = (format!("{FOLDER}{}-0", ended.id()), format!("{FOLDER}{}-0", process::id()));
        for name in [&dead, &live, "abplus-open-x-0", "abplus-open--1-0", "other"] {
            private_folder(&temp.join(name)).unwrap();
            fs::write(temp.join(name).join("a"), "").unwrap();
        }
        std::os::unix::fs::symlink(&kept, temp.join(format!("{FOLDER}{}-1", ended.id()))).unwrap();
        fs::write(kept.join("a"), "").unwrap();
        clean(&temp);
        let there = |name: &str| temp.join(name).exists();
        assert!(!there(&dead));
        assert!(there(&live) && there("abplus-open-x-0") && there("abplus-open--1-0") && there("other") && kept.join("a").exists());
        fs::remove_dir_all(temp).unwrap();
    }

    #[test]
    fn the_tree_has_every_file_once() {
        let mut v = view(zip(&[
            entry("src/main/java/App.java", b"12345"),
            entry("src/main/java/a10.txt", b"1"),
            entry("src/main/java/a2.txt", b"1"),
            entry("src/", b""),
            entry("readme.md", b"1"),
            entry("readme.md", b"2"),
            entry("../up", b"1"),
            entry("docs\\win.txt", b"1"),
            entry("bad\nname\u{202e}", b"1"),
        ]));
        assert_eq!(
            names(&v),
            [
                "..",
                "up",
                "docs",
                "win.txt",
                "src / main / java",
                "a2.txt",
                "a10.txt",
                "App.java",
                "bad\u{fffd}name\u{fffd}",
                "readme.md",
                "readme.md"
            ]
        );
        assert_eq!(v.summary(), "8 files");
        assert_eq!(v.contents.items.iter().find(|i| i.name.starts_with("src")).unwrap().size, 7);

        v.search("A1");
        assert_eq!((names(&v), v.summary()), (vec!["src / main / java", "a10.txt"], "1 match".into()));
        assert_eq!(v.contents.tree.cursor(), Some("src/main/java/a10.txt"));
        v.search("nothing");
        assert_eq!((names(&v).len(), v.summary()), (0, "No matches".into()));
        v.search("");
        assert_eq!(names(&v).len(), 11);
    }

    #[test]
    fn very_deep_and_empty_archives() {
        let deep = "a/".repeat(20_000) + "x.txt";
        let v = view(zip(&[entry(&deep, b"")]));
        assert!(v.contents.items.len() <= MAX_DEPTH);
        assert!(v.contents.items.last().unwrap().name.ends_with("/a/x.txt"));
        assert_eq!(names(&view(zip(&[]))).len(), 0);
    }

    /// Run with `BENCH=big.zip` and `--nocapture` to see how long each step takes.
    #[test]
    fn times() {
        for path in env::var("BENCH").unwrap_or_default().split_whitespace() {
            let at = std::cell::Cell::new(std::time::Instant::now());
            let step = |what: &str| println!("{what:>8} {:>7.1} ms", at.replace(std::time::Instant::now()).elapsed().as_secs_f64() * 1e3);
            let doc = Doc::open(Bytes::read(Path::new(path)).unwrap(), path, 0, Mode::Hex).unwrap();
            step("read");
            let list = Listing::read(doc.file()).unwrap();
            step("list");
            let mut v = ArchiveView::new(path.into(), doc, list);
            step("tree");
            v.contents.tree.expand_all();
            v.contents.tree.visible_len();
            step("expand");
            v.search("99");
            step("search");
            println!("{}, {}", v.contents.items.len(), v.summary());
        }
    }

    #[test]
    fn dates_are_as_on_a_clock() {
        assert_eq!(date(0), "1970-01-01 00:00");
        assert_eq!(date(951_782_340), "2000-02-28 23:59");
        assert_eq!(date(951_782_400), "2000-02-29 00:00");
        assert_eq!(date(1_798_553_100), "2026-12-29 14:05");
        assert_eq!(date(-1), "1969-12-31 23:59");
        assert_eq!((date(i64::MAX), date(i64::MIN).is_empty()), (String::new(), false));
        let v = view(zip(&[entry("a", b"")]));
        assert_eq!(date(v.archive.list.members[0].time), "2026-12-29 09:25");
    }

    #[test]
    fn macos_reads_7z() {
        let path = sample("files.7z");
        let whole = fs::read(&path).unwrap();
        let a = through_macos(&path, &whole).unwrap().unwrap();
        assert_eq!((a.format, &*a.note), ("7-Zip archive", ""));
        let list = Listing::read(&a.tar).unwrap();
        assert_eq!(list.members.iter().map(|m| (&*m.path, m.size)).collect::<Vec<_>>(), [("data/a.txt", 5), ("data/c\u{327}.csv", 23)]);
        assert!(convert(&path, "7-Zip archive", 700).unwrap().note.starts_with("Only the files in the first 700 bytes"));

        let cut = env::temp_dir().join(format!("abplus-cut-{}.7z", process::id()));
        fs::write(&cut, &whole[..whole.len() / 2]).unwrap();
        assert!(through_macos(&cut, &whole).unwrap().is_err_and(|e| e.starts_with("This 7-Zip archive can't be read: ")));
        fs::remove_file(cut).unwrap();
        assert!(through_macos(&path, b"PK\x03\x04").is_none());
    }
}
