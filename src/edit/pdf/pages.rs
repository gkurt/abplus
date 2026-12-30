//! Moving, turning, copying and deleting pages, and pages from elsewhere.

use std::collections::HashMap;

use super::draft::{Carrier, Draft};
use super::file::DAMAGED;
use super::object::{Data, Dict, Obj};

/// Nodes above a field.
const HIGHEST: usize = 32;

impl Draft {
    /// Moves pages, which keep their order, to before the page that is at `to` now. Returns where they are then.
    pub fn move_pages(&mut self, which: &[usize], to: usize) -> std::ops::Range<usize> {
        let at = to - which.iter().filter(|i| **i < to).count();
        let moved: Vec<_> = which.iter().map(|i| self.pages[*i].clone()).collect();
        self.delete_pages(which);
        let range = at..at + moved.len();
        self.pages.splice(at..at, moved);
        range
    }

    pub fn delete_pages(&mut self, which: &[usize]) {
        let mut i = 0;
        self.pages.retain(|_| {
            i += 1;
            !which.contains(&(i - 1))
        });
    }

    /// Turns pages by quarters to the right.
    pub fn turn_pages(&mut self, which: &[usize], by: u8) {
        for i in which {
            let turn = (self.turn(&self.page(*i)) + by) % 4;
            self.edit_page(*i, |d| d.set("Rotate", Obj::Int(i64::from(turn) * 90)));
        }
    }

    pub fn duplicate_pages(&mut self, which: &[usize]) -> Result<(), String> {
        let old = self.clone();
        for i in which.iter().rev() {
            self.bring(&old, &[*i], i + 1, true)?;
        }
        Ok(())
    }

    /// Puts pages of another PDF in before the page at `at`.
    pub fn insert_pages(&mut self, from: &Draft, which: &[usize], at: usize) -> Result<(), String> {
        self.bring(from, which, at, false)
    }

    /// A new PDF with some of the pages.
    pub fn extract(&self, which: &[usize]) -> Result<Vec<u8>, String> {
        let mut out = Draft::empty();
        out.insert_pages(self, which, 0)?;
        let mut few = self.clone();
        few.pages = which.iter().map(|i| self.pages[*i].clone()).collect();
        let old = self.root();
        let mut c = Carrier::new(self, &mut out, false);
        let mut root = Dict::default();
        for key in ["Lang", "Metadata"] {
            if let Some(v) = old.get(key) {
                root.set(key, c.copy(v));
            }
        }
        if let Some(labels) = few.labels() {
            root.set("PageLabels", c.copy(&labels));
        }
        let info = self.of(&self.pdf.trailer, "Info").dict().map(|d| c.copy_dict(d));
        c.finish();
        if let Some(info) = info {
            out.set_info(info);
        }
        out.edit(1, |d| root.iter().for_each(|(k, v)| d.put(k.to_vec(), v.clone())));
        let bytes = out.write()?;
        if self.pdf.is_damaged() {
            return Err(DAMAGED.into());
        }
        out.verify(&bytes)?;
        Ok(bytes)
    }

    /// Copies pages of `from`, which can be this PDF, with their marks and fields.
    fn bring(&mut self, from: &Draft, which: &[usize], at: usize, same: bool) -> Result<(), String> {
        let before = self.clone();
        let mut c = Carrier::new(from, self, same);
        let pages: Vec<Dict> = which.iter().map(|i| from.page(*i)).collect();
        for i in which {
            c.name(from.pages[*i].num);
        }
        let mut fields = Fields::default();
        let marks: Vec<Vec<Obj>> = pages.iter().map(|p| from.list_of(p, "Annots")).collect();
        for mark in marks.iter().flatten().filter_map(Obj::reference) {
            c.name(mark);
            if from.get(mark).dict().is_some_and(|d| d.is("Subtype", "Widget")) {
                fields.climb(from, &mut c, mark);
            }
        }
        for ((page, marks), i) in pages.iter().zip(&marks).zip(which) {
            let mut new = page.clone();
            ["Parent", "B", "Annots"].iter().for_each(|k| new.remove(k));
            let mut new = c.copy_dict(&new);
            let mut list = Vec::new();
            for mark in marks {
                list.push(c.copy(mark));
                if let Some(old) = mark.reference() {
                    let o = c.copy(&from.get(old));
                    let num = c.name(old);
                    c.to.set(num, o);
                }
            }
            if !list.is_empty() {
                new.set("Annots", Obj::List(list));
            }
            let num = c.name(from.pages[*i].num);
            c.to.set(num, Obj::Dict(new));
        }
        fields.plant(from, &mut c);
        if !same {
            layers(from, &mut c);
        }
        c.finish();
        let nums: Vec<u32> = which.iter().map(|i| c.name(from.pages[*i].num)).collect();
        for (k, (num, i)) in nums.into_iter().zip(which).enumerate() {
            self.place(at + k, num, if same { from.pages[*i].from } else { None });
        }
        if from.pdf.is_damaged() {
            *self = before;
            return Err(DAMAGED.into());
        }
        Ok(())
    }

    /// Adds a page with a picture on it, as wide as the page beside it.
    pub fn insert_picture(&mut self, picture: &Picture, at: usize) {
        let wide = if self.pages.is_empty() { 612.0 } else { self.size(at.saturating_sub(1).min(self.pages.len() - 1))[0] };
        self.insert_picture_as(picture, at, wide);
    }

    pub fn insert_picture_as(&mut self, picture: &Picture, at: usize, wide: f64) {
        let tall = (wide * f64::from(picture.size[1]) / f64::from(picture.size[0].max(1))).clamp(3.0, 14400.0);
        let image = picture.add(self);
        let content = Data::new(format!("q {wide:.3} 0 0 {tall:.3} 0 0 cm /Im0 Do Q").into_bytes());
        let content = self.add(Obj::Stream(Dict::default(), content));
        let resources = Dict::default().with("XObject", Obj::Dict(Dict::default().with("Im0", image)));
        let page = Dict::default()
            .with("Type", Obj::name("Page"))
            .with("MediaBox", Obj::numbers(&[0.0, 0.0, wide, tall]))
            .with("Resources", Obj::Dict(resources))
            .with("Contents", content);
        let Obj::Ref(num, _) = self.add(Obj::Dict(page)) else { return };
        self.place(at, num, None);
    }

    /// Changes the form of the document, and adds one when there is none.
    pub fn edit_form(&mut self, f: impl FnOnce(&mut Dict)) {
        let Some(root) = self.root_num() else { return };
        match self.root().get("AcroForm") {
            Some(Obj::Ref(n, _)) => self.edit(*n, f),
            here => {
                let mut form = here.and_then(Obj::dict).cloned().unwrap_or_default();
                f(&mut form);
                self.edit(root, |d| d.set("AcroForm", Obj::Dict(form)));
            }
        }
    }

    /// Takes the fields that were only on these pages out of the form.
    pub fn drop_fields(&mut self, pages: &[u32]) {
        for page in pages {
            let page = self.get(*page).dict().cloned().unwrap_or_default();
            for mark in self.list_of(&page, "Annots").iter().filter_map(Obj::reference) {
                if self.get(mark).dict().is_some_and(|d| d.is("Subtype", "Widget")) {
                    self.drop_field(mark);
                }
            }
        }
    }

    fn drop_field(&mut self, mut num: u32) {
        for _ in 0..HIGHEST {
            let d = self.get(num).dict().cloned().unwrap_or_default();
            let others = |list: Vec<Obj>| list.into_iter().filter(|o| o.reference() != Some(num)).collect::<Vec<_>>();
            let Some(parent) = d.get("Parent").and_then(Obj::reference) else {
                let root = self.root();
                if root.has("AcroForm") {
                    let left = others(self.list_of(&self.dict_of(&root, "AcroForm"), "Fields"));
                    self.edit_form(|f| f.set("Fields", Obj::List(left)));
                }
                return;
            };
            let left = others(self.list_of(&self.get(parent).dict().cloned().unwrap_or_default(), "Kids"));
            let more = !left.is_empty();
            self.edit(parent, |d| d.set("Kids", Obj::List(left)));
            if more {
                return;
            }
            num = parent;
        }
    }
}

/// The fields that copied pages show. Only the parts on those pages come along.
#[derive(Default)]
struct Fields {
    /// The copied kids of each field that has any, by its old number.
    kids: HashMap<u32, Vec<Obj>>,
    order: Vec<u32>,
    /// The old numbers of those that nothing is above.
    tops: Vec<u32>,
}

impl Fields {
    fn climb(&mut self, from: &Draft, c: &mut Carrier, mut num: u32) {
        for _ in 0..HIGHEST {
            let me = Obj::Ref(c.name(num), 0);
            let above = from.get(num).dict().and_then(|d| d.get("Parent")).and_then(Obj::reference);
            let Some(parent) = above.filter(|p| from.get(*p).dict().is_some()) else {
                if !self.tops.contains(&num) {
                    self.tops.push(num);
                }
                return;
            };
            c.name(parent);
            if !self.kids.contains_key(&parent) {
                self.order.push(parent);
            }
            let kids = self.kids.entry(parent).or_default();
            if kids.contains(&me) {
                return;
            }
            kids.push(me);
            num = parent;
        }
    }

    fn plant(self, from: &Draft, c: &mut Carrier) {
        if self.tops.is_empty() {
            return;
        }
        for old in &self.order {
            let mut d = from.get(*old).dict().cloned().unwrap_or_default();
            d.remove("Kids");
            let d = c.copy_dict(&d).with("Kids", Obj::List(self.kids[old].clone()));
            let num = c.name(*old);
            c.to.set(num, Obj::Dict(d));
        }
        let (theirs, ours) = (from.dict_of(&from.root(), "AcroForm"), c.to.dict_of(&c.to.root(), "AcroForm"));
        let mut list = c.to.list_of(&ours, "Fields");
        let mut names: Vec<String> = list.iter().filter_map(|f| c.to.of(c.to.at(f).dict()?, "T").text()).collect();
        for old in &self.tops {
            let num = c.name(*old);
            let mut d = c.to.get(num).dict().cloned().unwrap_or_default();
            // A field of the same name would get the same value.
            let name = c.to.of(&d, "T").text().unwrap_or_default();
            let free = (2..).map(|n| format!("{name} {n}")).find(|n| !names.contains(n)).filter(|_| names.contains(&name)).unwrap_or(name);
            d.set("T", Obj::words(&free));
            names.push(free);
            for key in ["DA", "Q"] {
                if let Some(v) = theirs.get(key).filter(|_| !d.has(key)) {
                    d.set(key, v.clone());
                }
            }
            // A signature is only good for the file it was made for.
            if d.is("FT", "Sig") {
                d.remove("V");
            }
            c.to.set(num, Obj::Dict(d));
            list.push(Obj::Ref(num, 0));
        }
        let mut resources = c.to.dict_of(&ours, "DR");
        let mut fonts = c.to.dict_of(&resources, "Font");
        for (name, font) in from.dict_of(&from.dict_of(&theirs, "DR"), "Font").iter() {
            if fonts.iter().all(|(n, _)| n != name) {
                fonts.put(name.to_vec(), c.copy(font));
            }
        }
        resources.set("Font", Obj::Dict(fonts));
        c.to.edit_form(|f| {
            f.set("Fields", Obj::List(list));
            f.set("DR", Obj::Dict(resources));
        });
    }
}

/// Takes the layers of the other PDF along, so that what is hidden there stays hidden.
fn layers(from: &Draft, c: &mut Carrier) {
    let theirs = from.dict_of(&from.root(), "OCProperties");
    let Some(root) = c.to.root_num().filter(|_| theirs != Dict::default()) else { return };
    let mut ours = c.to.dict_of(&c.to.root(), "OCProperties");
    let mut view = c.to.dict_of(&ours, "D");
    let more = from.dict_of(&theirs, "D");
    let mut all = c.to.list_of(&ours, "OCGs");
    let mut off = c.to.list_of(&view, "OFF");
    all.extend(from.list_of(&theirs, "OCGs").iter().map(|o| c.copy(o)));
    off.extend(from.list_of(&more, "OFF").iter().map(|o| c.copy(o)));
    view.set("OFF", Obj::List(off));
    ours.set("OCGs", Obj::List(all));
    ours.set("D", Obj::Dict(view));
    c.to.edit(root, |d| d.set("OCProperties", Obj::Dict(ours)));
}

/// A picture that is ready to go into a PDF.
#[derive(Clone)]
pub struct Picture {
    pub size: [u32; 2],
    kind: Pixels,
}

#[derive(Clone)]
enum Pixels {
    /// A JPEG file as it is, with its number of colours.
    Jpeg(Data, u8),
    /// Three colours for each pixel, and how much of it is there when that is not all. Both are packed.
    Plain(Data, Option<Data>),
}

impl Picture {
    /// `None` when `bytes` is not a JPEG that PDFs can hold as it is.
    pub fn jpeg(bytes: &[u8]) -> Option<Picture> {
        let mut rest = bytes.strip_prefix(&[0xff, 0xd8])?;
        loop {
            let [0xff, kind, a, b, ..] = *rest else { return None };
            if kind == 0xff {
                rest = &rest[1..];
                continue;
            }
            let part = rest.get(4..2 + usize::from(u16::from_be_bytes([a, b])))?;
            match kind {
                // It is turned with a note that PDFs don't have.
                0xe1 if part.starts_with(b"Exif\0\0") && !upright(&part[6..]) => return None,
                0xc0..=0xc2 => {
                    let [8, h1, h2, w1, w2, colours @ (1 | 3), ..] = *part else { return None };
                    let size = [u16::from_be_bytes([w1, w2]).into(), u16::from_be_bytes([h1, h2]).into()];
                    return (size[0] > 0 && size[1] > 0).then(|| Picture { size, kind: Pixels::Jpeg(Data::new(bytes.to_vec()), colours) });
                }
                0xda | 0xd9 => return None,
                _ => {}
            }
            rest = &rest[2 + usize::from(u16::from_be_bytes([a, b]))..];
        }
    }

    pub fn rgba(size: [u32; 2], rgba: &[u8]) -> Picture {
        let pixels = rgba.as_chunks::<4>().0;
        // Each row starts with the way it is packed: as the difference from the pixel before.
        let mut rgb = Vec::with_capacity(pixels.len() * 3 + size[1] as usize);
        for row in pixels.chunks(size[0].max(1) as usize) {
            rgb.push(1);
            let mut last = [0; 4];
            for p in row {
                rgb.extend((0..3).map(|i| p[i].wrapping_sub(last[i])));
                last = *p;
            }
        }
        let clear = pixels.iter().any(|p| p[3] != 255);
        let pack = |b: &[u8]| Data::new(rune_deflate::compress_zlib(b, 6));
        let alpha = clear.then(|| pack(&pixels.iter().map(|p| p[3]).collect::<Vec<_>>()));
        Picture { size, kind: Pixels::Plain(pack(&rgb), alpha) }
    }

    /// All of it covers what is under it.
    pub fn is_whole(&self) -> bool {
        !matches!(self.kind, Pixels::Plain(_, Some(_)))
    }

    pub fn add(&self, to: &mut Draft) -> Obj {
        let [w, h] = self.size.map(i64::from);
        let image = |colours: &str, filter: &str| {
            Dict::default()
                .with("Type", Obj::name("XObject"))
                .with("Subtype", Obj::name("Image"))
                .with("Width", Obj::Int(w))
                .with("Height", Obj::Int(h))
                .with("BitsPerComponent", Obj::Int(8))
                .with("ColorSpace", Obj::name(colours))
                .with("Filter", Obj::name(filter))
        };
        match &self.kind {
            Pixels::Jpeg(data, colours) => {
                to.add(Obj::Stream(image(if *colours == 1 { "DeviceGray" } else { "DeviceRGB" }, "DCTDecode"), data.clone()))
            }
            Pixels::Plain(rgb, alpha) => {
                let how = Dict::default().with("Predictor", Obj::Int(15)).with("Colors", Obj::Int(3)).with("Columns", Obj::Int(w));
                let mut d = image("DeviceRGB", "FlateDecode").with("DecodeParms", Obj::Dict(how));
                if let Some(a) = alpha {
                    d.set("SMask", to.add(Obj::Stream(image("DeviceGray", "FlateDecode"), a.clone())));
                }
                to.add(Obj::Stream(d, rgb.clone()))
            }
        }
    }
}

/// Whether the camera held the picture upright, from the TIFF in a JPEG.
fn upright(tiff: &[u8]) -> bool {
    let little = tiff.starts_with(b"II");
    let two = |at: usize| tiff.get(at..at + 2).map(|b| if little { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) });
    let find = || {
        let words = [two(4)?, two(6)?].map(usize::from);
        let first = if little { words[1] << 16 | words[0] } else { words[0] << 16 | words[1] };
        let count = usize::from(two(first)?);
        (0..count).map(|i| first + 2 + i * 12).find(|at| two(*at) == Some(0x112)).and_then(|at| two(at + 8))
    };
    find().is_none_or(|way| way <= 1)
}
