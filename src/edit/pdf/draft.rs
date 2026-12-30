//! A PDF with changes. They are kept as whole objects that take the place of those in the file, and written after its last byte,
//! so that everything else stays as it was.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{DefaultHasher, Hasher};
use std::sync::Arc;

use super::file::{DAMAGED, INHERITED, Pdf, runs};
use super::font::Letters;
use super::object::{Data, Dict, Obj};
use crate::pane::next_version;

#[derive(Clone)]
pub struct Page {
    pub num: u32,
    /// The page of the file that it is, or that it is a copy of.
    pub from: Option<usize>,
    /// Changes with what the page looks like.
    pub look: u64,
    inherited: Arc<Dict>,
}

#[derive(Clone)]
pub struct Draft {
    pub pdf: Arc<Pdf>,
    pub pages: Vec<Page>,
    changed: BTreeMap<u32, Arc<Obj>>,
    next: u32,
    /// The node that holds all pages.
    top: u32,
    /// The facts about a new document, such as its title.
    info: Option<Obj>,
    pub letters: Letters,
}

/// Four corners in the space of a page: left, bottom, right, top.
pub type Rect = [f64; 4];

impl Draft {
    pub fn new(pdf: Arc<Pdf>) -> Result<Draft, String> {
        let (top, found) = pdf.pages().ok_or(DAMAGED)?;
        let page = |(i, f): (usize, super::file::Found)| Page { num: f.num, from: Some(i), look: next_version(), inherited: f.inherited };
        Ok(Draft {
            pages: found.into_iter().enumerate().map(page).collect(),
            changed: BTreeMap::new(),
            next: pdf.size,
            top,
            info: None,
            letters: Letters::default(),
            pdf,
        })
    }

    /// A PDF with nothing in it, to put pages in.
    pub fn empty() -> Draft {
        let mut d = Draft {
            pdf: Arc::new(Pdf::empty()),
            pages: Vec::new(),
            changed: BTreeMap::new(),
            next: 3,
            top: 2,
            info: None,
            letters: Letters::default(),
        };
        d.set(1, Obj::Dict(Dict::default().with("Type", Obj::name("Catalog")).with("Pages", Obj::Ref(2, 0))));
        d.set(2, Obj::Dict(Dict::default().with("Type", Obj::name("Pages"))));
        d
    }

    pub fn get(&self, num: u32) -> Obj {
        self.changed.get(&num).map_or_else(|| self.pdf.get(num), |o| (**o).clone())
    }

    /// What `o` is, or what it refers to.
    pub fn at(&self, o: &Obj) -> Obj {
        let mut o = o.clone();
        for _ in 0..32 {
            let Obj::Ref(n, _) = o else { return o };
            o = self.get(n);
        }
        Obj::Null
    }

    /// The value of a key, also when it is an object of its own. Null when there is none.
    pub fn of(&self, d: &Dict, key: &str) -> Obj {
        d.get(key).map_or(Obj::Null, |o| self.at(o))
    }

    pub fn dict_of(&self, d: &Dict, key: &str) -> Dict {
        self.of(d, key).dict().cloned().unwrap_or_default()
    }

    pub fn list_of(&self, d: &Dict, key: &str) -> Vec<Obj> {
        self.of(d, key).list().map(<[Obj]>::to_vec).unwrap_or_default()
    }

    /// The numbers of a list of at least `N`.
    pub fn numbers<const N: usize>(&self, d: &Dict, key: &str) -> Option<[f64; N]> {
        let all: Vec<f64> = self.list_of(d, key).iter().take(N).map(|o| self.at(o).number().filter(|n| n.is_finite())).collect::<Option<_>>()?;
        all.try_into().ok()
    }

    pub fn set(&mut self, num: u32, o: Obj) {
        self.changed.insert(num, Arc::new(o));
    }

    pub fn reference(&self, num: u32) -> Obj {
        Obj::Ref(num, self.pdf.generation(num))
    }

    pub fn reserve(&mut self) -> u32 {
        self.next += 1;
        self.next - 1
    }

    pub fn add(&mut self, o: Obj) -> Obj {
        let num = self.reserve();
        self.set(num, o);
        Obj::Ref(num, 0)
    }

    pub fn edit(&mut self, num: u32, f: impl FnOnce(&mut Dict)) {
        let mut o = self.get(num);
        if let Some(d) = o.dict_mut() {
            f(d);
            self.set(num, o);
        }
    }

    pub fn set_info(&mut self, info: Dict) {
        self.info = Some(self.add(Obj::Dict(info)));
    }

    pub fn root_num(&self) -> Option<u32> {
        self.pdf.trailer.get("Root")?.reference()
    }

    pub fn root(&self) -> Dict {
        self.root_num().and_then(|n| self.get(n).dict().cloned()).unwrap_or_default()
    }

    /// The page with what it gets from the nodes above it.
    pub fn page(&self, i: usize) -> Dict {
        let Some(p) = self.pages.get(i) else { return Dict::default() };
        let mut d = self.get(p.num).dict().cloned().unwrap_or_default();
        for (k, v) in p.inherited.iter() {
            if d.iter().all(|(own, _)| own != k) {
                d.put(k.to_vec(), v.clone());
            }
        }
        d
    }

    /// Changes a page in a way that can be seen.
    pub fn edit_page(&mut self, i: usize, f: impl FnOnce(&mut Dict)) {
        let Some(p) = self.pages.get_mut(i) else { return };
        p.look = next_version();
        let num = p.num;
        self.edit(num, f);
    }

    /// Adds a page that is an object of this PDF already.
    pub fn place(&mut self, at: usize, num: u32, from: Option<usize>) {
        self.pages.insert(at.min(self.pages.len()), Page { num, from, look: next_version(), inherited: Arc::default() });
    }

    /// Quarters of a turn to the right that the page is shown with.
    pub fn turn(&self, page: &Dict) -> u8 {
        (self.of(page, "Rotate").int().unwrap_or(0) / 90).rem_euclid(4) as u8
    }

    /// The part of the page that is shown, before it is turned.
    pub fn shown(&self, page: &Dict) -> Rect {
        let sorted = |key| self.numbers::<4>(page, key).map(|[a, b, c, d]| [a.min(c), b.min(d), a.max(c), b.max(d)]);
        let good = |r: &Rect| r[2] - r[0] > 0.1 && r[3] - r[1] > 0.1;
        let media = sorted("MediaBox").filter(good).unwrap_or([0.0, 0.0, 612.0, 792.0]);
        let Some(c) = sorted("CropBox") else { return media };
        Some([c[0].max(media[0]), c[1].max(media[1]), c[2].min(media[2]), c[3].min(media[3])]).filter(good).unwrap_or(media)
    }

    /// The width and height of a page as it is shown.
    pub fn size(&self, i: usize) -> [f64; 2] {
        let page = self.page(i);
        let [a, b, c, d] = self.shown(&page);
        if self.turn(&page).is_multiple_of(2) { [c - a, d - b] } else { [d - b, c - a] }
    }

    /// The pages are those of the file, in its order.
    fn same_pages(&self) -> bool {
        let count = self.pages.iter().zip(0..).filter(|(p, i)| p.from == Some(*i) && p.num < self.pdf.size).count();
        count == self.pages.len() && self.pdf.pages().is_some_and(|(_, all)| all.len() == count)
    }

    /// Puts the pages in their order into the tree, in one node.
    fn plant(&mut self) {
        let top = self.reference(self.top);
        let pages = std::mem::take(&mut self.pages);
        for p in &pages {
            let mut d = self.get(p.num).dict().cloned().unwrap_or_default();
            for (k, v) in p.inherited.iter() {
                if d.iter().all(|(own, _)| own != k) {
                    d.put(k.to_vec(), v.clone());
                }
            }
            d.set("Parent", top.clone());
            self.set(p.num, Obj::Dict(d));
        }
        let kids = pages.iter().map(|p| self.reference(p.num)).collect();
        self.edit(self.top, |d| {
            INHERITED.iter().chain(&["Parent"]).for_each(|k| d.remove(k));
            d.set("Count", Obj::Int(pages.len() as i64));
            d.set("Kids", Obj::List(kids));
        });
        self.pages = pages;
    }

    /// The whole file with the changes.
    pub fn write(&self) -> Result<Vec<u8>, String> {
        let mut last = self.clone();
        if !self.same_pages() {
            let kept: HashSet<u32> = self.pages.iter().map(|p| p.num).collect();
            let gone: Vec<u32> = self.pdf.pages().map_or(Vec::new(), |(_, all)| all.iter().map(|f| f.num).filter(|n| !kept.contains(n)).collect());
            last.drop_fields(&gone);
            last.relabel();
            last.plant();
        }
        if last.pdf.is_damaged() {
            return Err(DAMAGED.into());
        }
        Ok(last.append())
    }

    /// The new objects that something leads to. Others are left from pages that were added and deleted again.
    fn used(&self) -> HashSet<u32> {
        fn look(o: &Obj, first: u32, out: &mut Vec<u32>) {
            match o {
                Obj::Ref(n, _) if *n >= first => out.push(*n),
                Obj::List(l) => l.iter().for_each(|o| look(o, first, out)),
                Obj::Dict(d) | Obj::Stream(d, _) => d.iter().for_each(|(_, o)| look(o, first, out)),
                _ => {}
            }
        }
        let first = self.pdf.size;
        let mut todo = Vec::new();
        look(&Obj::Dict(self.pdf.trailer.clone()), first, &mut todo);
        self.info.iter().for_each(|o| look(o, first, &mut todo));
        self.changed.range(..first).for_each(|(_, o)| look(o, first, &mut todo));
        let mut used = HashSet::new();
        while let Some(n) = todo.pop() {
            if used.insert(n)
                && let Some(o) = self.changed.get(&n)
            {
                look(o, first, &mut todo);
            }
        }
        used
    }

    fn append(&self) -> Vec<u8> {
        let pdf = &self.pdf;
        let used = self.used();
        let objects: Vec<(u32, &Obj)> = self.changed.iter().filter(|(n, _)| **n < pdf.size || used.contains(n)).map(|(n, o)| (*n, &**o)).collect();
        if objects.is_empty() {
            return pdf.bytes.to_vec();
        }
        let mut out = Vec::with_capacity(pdf.bytes.len() + (64 << 10));
        out.extend(&*pdf.bytes);
        if out.is_empty() {
            out.extend(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n");
        } else if !out.ends_with(b"\n") {
            out.push(b'\n');
        }
        let from = out.len();
        let mut entries: Vec<(u32, usize, u16)> = Vec::new();
        for (num, o) in &objects {
            let gen_ = pdf.generation(*num);
            entries.push((*num, out.len() - pdf.before, gen_));
            out.extend(format!("{num} {gen_} obj\n").bytes());
            o.write(&mut out);
            out.extend(b"\nendobj\n");
        }
        let mut trailer = Dict::default();
        for key in ["Root", "Info"] {
            if let Some(v) = pdf.trailer.get(key) {
                trailer.set(key, v.clone());
            }
        }
        if let Some(info) = &self.info {
            trailer.set("Info", info.clone());
        }
        // The first part stays for good, and the second is of this version.
        let mut h = DefaultHasher::new();
        h.write(&out[from..]);
        h.write_usize(from);
        let now = Obj::Text([h.finish().to_be_bytes(), (from as u64).to_be_bytes()].concat());
        let old = self.of(&pdf.trailer, "ID").list().and_then(|l| l.first().cloned());
        trailer.set("ID", Obj::List(vec![old.unwrap_or_else(|| now.clone()), now]));
        if !pdf.bytes.is_empty() {
            trailer.set("Prev", Obj::Int(pdf.start as i64));
        }
        let start = out.len() - pdf.before;
        if pdf.streams {
            // A table that is a stream is an object too, and has itself in it.
            entries.push((self.next, start, 0));
            let nums: Vec<u32> = entries.iter().map(|e| e.0).collect();
            let index = runs(&nums).into_iter().flat_map(|r| [Obj::Int(i64::from(nums[r.start])), Obj::Int(r.len() as i64)]).collect();
            let rows = entries.iter().flat_map(|(_, at, g)| [&[1][..], &(*at as u64).to_be_bytes(), &g.to_be_bytes()].concat()).collect::<Vec<u8>>();
            let d = trailer
                .with("Type", Obj::name("XRef"))
                .with("Size", Obj::Int(i64::from(self.next) + 1))
                .with("Index", Obj::List(index))
                .with("W", Obj::List(vec![Obj::Int(1), Obj::Int(8), Obj::Int(2)]))
                .with("Filter", Obj::name("FlateDecode"));
            out.extend(format!("{} 0 obj\n", self.next).bytes());
            Obj::Stream(d, Data::new(rune_deflate::compress_zlib(&rows, 6))).write(&mut out);
            out.extend(b"\nendobj\n");
        } else {
            out.extend(b"xref\n");
            if pdf.bytes.is_empty() {
                out.extend(b"0 1\n0000000000 65535 f \n");
            }
            let nums: Vec<u32> = entries.iter().map(|e| e.0).collect();
            for r in runs(&nums) {
                out.extend(format!("{} {}\n", nums[r.start], r.len()).bytes());
                for (_, at, g) in &entries[r] {
                    out.extend(format!("{at:010} {g:05} n \n").bytes());
                }
            }
            out.extend(b"trailer\n");
            Obj::Dict(trailer.with("Size", Obj::Int(i64::from(self.next)))).write(&mut out);
            out.push(b'\n');
        }
        out.extend(format!("startxref\n{start}\n%%EOF\n").bytes());
        out
    }

    /// What `write` made is read again, and has to be the old file with these pages.
    pub fn verify(&self, new: &[u8]) -> Result<(), String> {
        let wrong = || Err("the new file could not be read back as it should be".to_owned());
        if !new.starts_with(&self.pdf.bytes) {
            return wrong();
        }
        let back = Pdf::open(new.into())?;
        let nums = |all: Vec<super::file::Found>| all.into_iter().map(|f| f.num).collect::<Vec<_>>();
        if back.pages().map(|(_, all)| nums(all)) != Some(self.pages.iter().map(|p| p.num).collect()) {
            return wrong();
        }
        let used = self.used();
        let whole = self.changed.keys().filter(|n| used.contains(n)).all(|n| back.get(*n) != Obj::Null);
        if whole && !back.is_damaged() { Ok(()) } else { wrong() }
    }

    /// Each page keeps the label it had, such as `iv`, in a file that has labels.
    fn relabel(&mut self) {
        if let (Some(labels), Some(n)) = (self.labels(), self.root_num()) {
            self.edit(n, |d| d.set("PageLabels", labels));
        }
    }

    pub fn labels(&self) -> Option<Obj> {
        let root = self.root();
        if !root.has("PageLabels") {
            return None;
        }
        let mut old: Vec<(i64, Dict)> = Vec::new();
        self.number_tree(&self.dict_of(&root, "PageLabels"), 0, &mut old);
        old.sort_by_key(|o| o.0);
        let mut nums: Vec<Obj> = Vec::new();
        let mut last: Option<Dict> = None;
        for (i, p) in self.pages.iter().enumerate() {
            let place = p.from.map(|f| f as i64);
            let range = place.and_then(|f| old.iter().rev().find(|(start, _)| *start <= f).map(|(start, d)| (f - start, d)));
            let label = range
                .map_or(Dict::default(), |(by, d)| d.clone().with("St", Obj::Int(d.get("St").and_then(Obj::int).unwrap_or(1).saturating_add(by))));
            let follows = last.as_ref().map(|l| l.clone().with("St", Obj::Int(l.get("St").and_then(Obj::int).unwrap_or(0).saturating_add(1))));
            if i == 0 || follows.as_ref() != Some(&label) {
                nums.extend([Obj::Int(i as i64), Obj::Dict(label.clone())]);
            }
            last = Some(label);
        }
        Some(Obj::Dict(Dict::default().with("Nums", Obj::List(nums))))
    }

    fn number_tree(&self, node: &Dict, depth: usize, out: &mut Vec<(i64, Dict)>) {
        for pair in self.list_of(node, "Nums").as_chunks::<2>().0 {
            if let (Some(n), Some(d)) = (self.at(&pair[0]).int(), self.at(&pair[1]).dict()) {
                out.push((n, d.clone()));
            }
        }
        if depth < 8 {
            for kid in self.list_of(node, "Kids").iter().take(super::file::MOST_PAGES) {
                if let Some(d) = self.at(kid).dict() {
                    self.number_tree(d, depth + 1, out);
                }
            }
        }
    }
}

/// Copies objects of one PDF into another, with all they lead to except other pages.
pub struct Carrier<'a> {
    from: &'a Draft,
    pub to: &'a mut Draft,
    /// Both are the same PDF, so that what isn't copied can be shared.
    same: bool,
    /// The new numbers of what has been copied, or will be.
    pub nums: HashMap<u32, u32>,
    todo: Vec<(u32, u32)>,
}

impl<'a> Carrier<'a> {
    pub fn new(from: &'a Draft, to: &'a mut Draft, same: bool) -> Carrier<'a> {
        Carrier { from, to, same, nums: HashMap::new(), todo: Vec::new() }
    }

    /// Gives the copy of an object its number, for an object that is copied apart from the others.
    pub fn name(&mut self, old: u32) -> u32 {
        if let Some(n) = self.nums.get(&old) {
            return *n;
        }
        let new = self.to.reserve();
        self.nums.insert(old, new);
        new
    }

    /// `o` as it has to be in the other PDF. `finish` copies what it refers to.
    pub fn copy(&mut self, o: &Obj) -> Obj {
        match o {
            Obj::Ref(n, _) => {
                if let Some(new) = self.nums.get(n) {
                    return Obj::Ref(*new, 0);
                }
                if self.same {
                    return o.clone();
                }
                let there = self.from.get(*n);
                let page = there.dict().is_some_and(|d| d.is("Type", "Page") || d.is("Type", "Pages") || d.is("Type", "Catalog"));
                if page || there == Obj::Null {
                    return Obj::Null;
                }
                let new = self.name(*n);
                self.todo.push((*n, new));
                Obj::Ref(new, 0)
            }
            Obj::List(l) => Obj::List(l.iter().map(|o| self.copy(o)).collect()),
            Obj::Dict(d) => Obj::Dict(self.copy_dict(d)),
            Obj::Stream(d, data) => Obj::Stream(self.copy_dict(d), data.clone()),
            other => other.clone(),
        }
    }

    pub fn copy_dict(&mut self, d: &Dict) -> Dict {
        let mut out = Dict::default();
        for (k, v) in d.iter() {
            // Both lead to the structure of the whole document.
            if k != b"StructParent" && k != b"StructParents" {
                out.put(k.to_vec(), self.copy(v));
            }
        }
        out
    }

    pub fn finish(&mut self) {
        while let Some((old, new)) = self.todo.pop() {
            let o = self.from.get(old);
            let o = self.copy(&o);
            self.to.set(new, o);
        }
    }
}
