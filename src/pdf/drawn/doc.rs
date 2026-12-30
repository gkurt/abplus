//! An open PDF: its pages, their sizes, and where its links lead.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, OnceLock};

use hayro::hayro_interpret::TransformExt;
use hayro::hayro_syntax::object::{Array, Dict, MaybeRef, Name, Object, ObjectIdentifier, Stream, String as Text};
use hayro::hayro_syntax::page::Page;
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use hayro::kurbo::{Affine, Point, Rect};

use super::guard::{self, Guard};
use crate::system::NAME;

pub const LOCKED: &str = "This PDF needs a password";
/// Pages are never taken as larger than this. It is more than the format allows.
const LARGEST: f64 = 200_000.0;
/// Nodes of a tree of names, and links of a page.
const NODES: usize = 10_000;
const LINKS: usize = 20_000;

/// How a page is shown.
pub struct Sheet {
    /// Its width and height, turned as it is shown.
    pub size: [f64; 2],
    /// From the space of the page to points from the top left corner of what is shown.
    pub matrix: Affine,
}

pub struct Doc {
    pub pdf: Pdf,
    pub sheets: Vec<Sheet>,
    pub guard: Guard,
    names: OnceLock<Vec<(Vec<u8>, Goal)>>,
}

/// Where a link leads.
#[derive(Clone, Debug, PartialEq)]
pub enum Goal {
    Web(String),
    /// A page from 0, and how far down it.
    Page(usize, f64),
}

#[derive(Clone, Debug)]
pub struct Link {
    /// Left, top, right and bottom as it is shown.
    pub place: [f32; 4],
    pub goal: Goal,
}

impl Doc {
    pub fn open(bytes: &[u8]) -> Result<Arc<Doc>, String> {
        let damaged = || format!("{NAME} can't read this PDF. It may be damaged");
        if !guard::opens(bytes) {
            return Err("This PDF unpacks to more than can be shown".into());
        }
        let mut bytes = bytes.to_vec();
        let read = |bytes: Vec<u8>| {
            Pdf::new(bytes).map_err(|e| match e {
                LoadPdfError::Decryption(DecryptionError::PasswordProtected) => LOCKED.to_owned(),
                LoadPdfError::Decryption(_) => "This PDF is protected in a way that can't be read".into(),
                LoadPdfError::Invalid => damaged(),
            })
        };
        catch_unwind(AssertUnwindSafe(|| {
            let mut pdf = read(bytes.clone())?;
            let groups = groups_of_marks(&pdf);
            if !groups.is_empty() {
                groups.into_iter().for_each(|at| bytes[at] = b'_');
                pdf = read(bytes)?;
            }
            let sheets: Vec<Sheet> = pdf.pages().iter().map(sheet).collect();
            if sheets.is_empty() {
                return Err(damaged());
            }
            Ok(Arc::new(Doc { pdf, sheets, guard: Guard::default(), names: OnceLock::new() }))
        }))
        .unwrap_or_else(|_| Err(damaged()))
    }

    pub fn page(&self, i: usize) -> Option<&Page<'_>> {
        self.pdf.pages().get(i)
    }

    pub fn is_encrypted(&self) -> bool {
        // The table that a file ends with says so, and is not among the objects.
        let file: &[u8] = self.pdf.data().as_ref();
        regex::bytes::Regex::new(r"/Encrypt\s*(?:\d+\s+\d+\s+R|<<)").is_ok_and(|r| r.is_match(file))
    }

    /// The links of a page.
    pub fn links(&self, i: usize) -> Vec<Link> {
        let (Some(page), Some(sheet)) = (self.page(i), self.sheets.get(i)) else { return Vec::new() };
        let Some(all) = page.raw().get::<Array<'_>>("Annots") else { return Vec::new() };
        let link = |a: Dict<'_>| {
            if !is(&a, "Subtype", "Link") {
                return None;
            }
            let area = a.get::<hayro::hayro_syntax::object::Rect>("Rect")?;
            let r = sheet.matrix.transform_rect_bbox(Rect::new(area.x0, area.y0, area.x1, area.y1));
            Some(Link { place: [r.x0 as f32, r.y0 as f32, r.x1 as f32, r.y1 as f32], goal: self.goal(&a)? })
        };
        all.filter_iter::<Dict<'_>>().take(LINKS).filter_map(link).collect()
    }

    fn goal(&self, link: &Dict<'_>) -> Option<Goal> {
        if let Some(to) = link.get::<Object<'_>>("Dest") {
            return self.place(to);
        }
        let act = link.get::<Dict<'_>>("A")?;
        if is(&act, "S", "URI") {
            let url = String::from_utf8_lossy(act.get::<Text<'_>>("URI")?.as_bytes()).trim().to_owned();
            return Some(Goal::Web(url));
        }
        // Links to other files and programs are left alone.
        is(&act, "S", "GoTo").then(|| self.place(act.get::<Object<'_>>("D")?))?
    }

    fn place(&self, to: Object<'_>) -> Option<Goal> {
        let name = match to {
            Object::Array(a) => return self.spot(&a),
            Object::Name(n) => n.as_ref().to_vec(),
            Object::String(s) => s.as_bytes().to_vec(),
            Object::Dict(d) => return self.spot(&d.get::<Array<'_>>("D")?),
            _ => return None,
        };
        let names = self.names.get_or_init(|| self.all_names());
        names.iter().find(|(n, _)| *n == name).map(|(_, g)| g.clone())
    }

    /// The page and the height that `[page /XYZ left top zoom]` and its like name.
    fn spot(&self, a: &Array<'_>) -> Option<Goal> {
        let mut parts = a.raw_iter();
        let page = match parts.next()? {
            MaybeRef::Ref(r) => {
                let id: ObjectIdentifier = r.into();
                self.pdf.pages().iter().position(|p| p.raw().obj_id() == Some(id))?
            }
            MaybeRef::NotRef(o) => usize::try_from(o.into_i32()?).ok().filter(|p| *p < self.sheets.len())?,
        };
        let rest: Vec<Object<'_>> = parts.take(5).filter_map(|p| if let MaybeRef::NotRef(o) = p { Some(o) } else { None }).collect();
        let how = rest.first().cloned().and_then(Object::into_name);
        let number = |i: usize| rest.get(i).cloned().and_then(Object::into_f32).map(f64::from);
        let [left, top] = match how.as_ref().map(Name::as_str) {
            Some("XYZ") => [number(1), number(2)],
            Some("FitH" | "FitBH") => [None, number(1)],
            Some("FitR") => [number(1), number(4)],
            _ => [None, None],
        };
        let sheet = &self.sheets[page];
        let down = top.map_or(0.0, |top| {
            let inside = sheet.matrix.inverse() * Point::ZERO;
            (sheet.matrix * Point::new(left.unwrap_or(inside.x), top)).y.clamp(0.0, sheet.size[1])
        });
        Some(Goal::Page(page, down))
    }

    fn all_names(&self) -> Vec<(Vec<u8>, Goal)> {
        let mut out = Vec::new();
        let Some(root) = self.pdf.xref().get::<Dict<'_>>(self.pdf.xref().root_id()) else { return out };
        let mut add = |name: &[u8], o: Object<'_>| {
            let goal = match o {
                Object::Array(a) => self.spot(&a),
                Object::Dict(d) => d.get::<Array<'_>>("D").and_then(|a| self.spot(&a)),
                _ => None,
            };
            out.extend(goal.map(|g| (name.to_vec(), g)));
        };
        if let Some(old) = root.get::<Dict<'_>>("Dests") {
            for key in old.keys().take(NODES * 10) {
                if let Some(o) = old.get::<Object<'_>>(key.as_ref()) {
                    add(key.as_ref(), o);
                }
            }
        }
        let mut open: Vec<Dict<'_>> = root.get::<Dict<'_>>("Names").and_then(|n| n.get("Dests")).into_iter().collect();
        // A tree can lead back to itself.
        for _ in 0..NODES {
            let Some(node) = open.pop() else { break };
            if let Some(kids) = node.get::<Array<'_>>("Kids") {
                open.extend(kids.filter_iter::<Dict<'_>>().take(NODES));
            }
            let Some(list) = node.get::<Array<'_>>("Names") else { continue };
            let mut pairs = list.flex_iter();
            while let (Some(name), Some(o)) = (pairs.next::<Text<'_>>(), pairs.next::<Object<'_>>()) {
                add(name.as_bytes(), o);
            }
        }
        out
    }
}

/// Where the key `Group` begins in the looks of marks. The renderer takes every group for an isolated one, in which a highlight has no text
/// under it to darken. A mark is drawn whole, where a group that is not isolated changes nothing, so that one can go.
fn groups_of_marks(pdf: &Pdf) -> Vec<usize> {
    let file: &[u8] = pdf.data().as_ref();
    let mut out = Vec::new();
    let mut add = |look: Stream<'_>| {
        let Some(group) = look.dict().get::<Dict<'_>>("Group") else { return };
        if group.get::<bool>("I") == Some(true) || group.get::<bool>("K") == Some(true) {
            return;
        }
        let own = look.dict().data();
        let Some(start) = (own.as_ptr() as usize).checked_sub(file.as_ptr() as usize).filter(|s| s + own.len() <= file.len()) else { return };
        // With two of them it can't be told which one is the key.
        let mut found = own.windows(6).enumerate().filter(|(_, w)| w == b"/Group").map(|(i, _)| start + i + 1);
        if let (Some(at), None) = (found.next(), found.next()) {
            out.push(at);
        }
    };
    for page in pdf.pages().iter() {
        let Some(marks) = page.raw().get::<Array<'_>>("Annots") else { continue };
        for look in marks.filter_iter::<Dict<'_>>().take(LINKS).filter_map(|m| m.get::<Dict<'_>>("AP")) {
            match look.get::<Object<'_>>("N") {
                Some(Object::Stream(s)) => add(s),
                Some(Object::Dict(states)) => states.keys().take(16).filter_map(|k| states.get::<Stream<'_>>(k.as_ref())).for_each(&mut add),
                _ => {}
            }
        }
    }
    out
}

fn is(d: &Dict<'_>, key: &str, name: &str) -> bool {
    d.get::<Name<'_>>(key).is_some_and(|n| n.as_str() == name)
}

fn sheet(page: &Page<'_>) -> Sheet {
    let (w, h) = page.render_dimensions();
    let size = [w, h].map(|s| f64::from(s).clamp(1.0, LARGEST));
    Sheet { size, matrix: page.initial_transform(true).to_kurbo() }
}
