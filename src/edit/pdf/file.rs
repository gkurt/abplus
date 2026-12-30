//! Finds the objects of a PDF through its cross-reference tables or streams. Unlike viewers, it repairs nothing: what is
//! written after damaged tables could not be found again.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rune_deflate::ZlibInflater;

use super::object::{Data, Dict, Obj, Reader};

/// Tables and object streams that unpack to more are taken for an attack.
const MOST_UNPACKED: usize = 256 << 20;
/// References that lead to references.
const HOPS: usize = 32;
/// Nested nodes in the tree of pages.
const DEEPEST: usize = 64;
pub const MOST_PAGES: usize = 100_000;

pub const DAMAGED: &str = "This PDF is damaged. It can be viewed, but AB+ can't edit it safely";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Free,
    /// The offset, and the generation.
    At(usize, u16),
    /// The number of an object stream, and the place in it.
    In(u32, usize),
}

/// Where the length of a stream may be. Each kind of object asks for less than the one before, so that nothing leads in circles.
#[derive(Clone, Copy)]
enum Lengths {
    Here,
    /// Also in an object of its own.
    Plain,
    /// Also in an object stream.
    Any,
}

/// The objects of an object stream, with their numbers.
type Packed = Arc<Vec<(u32, Obj)>>;

pub struct Pdf {
    pub bytes: Arc<[u8]>,
    places: HashMap<u32, Place>,
    pub trailer: Dict,
    /// Where the last table is, as the file counts.
    pub start: usize,
    /// The last table is a stream.
    pub streams: bool,
    /// What comes before the PDF, which offsets don't count.
    pub before: usize,
    pub size: u32,
    packed: Mutex<HashMap<u32, Packed>>,
    /// An object that should be there could not be read.
    damaged: AtomicBool,
}

/// A page as the file has it.
#[derive(Clone)]
pub struct Found {
    pub num: u32,
    /// What it gets from the nodes above it.
    pub inherited: Arc<Dict>,
}

pub const INHERITED: [&str; 4] = ["Resources", "MediaBox", "CropBox", "Rotate"];

impl Pdf {
    pub fn open(bytes: Arc<[u8]>) -> Result<Pdf, String> {
        Pdf::read(bytes).ok_or_else(|| DAMAGED.into())
    }

    /// A file with no bytes, to write a new one after.
    pub fn empty() -> Pdf {
        let trailer = Dict::default().with("Root", Obj::Ref(1, 0));
        Pdf {
            bytes: Vec::new().into(),
            places: HashMap::new(),
            trailer,
            start: 0,
            streams: false,
            before: 0,
            size: 1,
            packed: Mutex::default(),
            damaged: AtomicBool::new(false),
        }
    }

    fn read(bytes: Arc<[u8]>) -> Option<Pdf> {
        let head = &bytes[..bytes.len().min(1024)];
        let mark = head.windows(5).position(|w| w == b"%PDF-")?;
        let tail = bytes.len().saturating_sub(2048);
        let word = b"startxref";
        let last = tail + bytes[tail..].windows(word.len()).rposition(|w| w == word)?;
        let start = Reader::new(&bytes, last + word.len()).whole()? as usize;
        let mut pdf = Pdf { bytes: bytes.clone(), trailer: Dict::default(), start, size: 0, ..Pdf::empty() };
        // Offsets can count from the start of the file or from the mark.
        if !pdf.table_at(start) {
            pdf.before = mark;
            if !pdf.table_at(start) {
                return None;
            }
        }
        let (mut next, mut seen) = (Some(start), HashSet::new());
        while let Some(at) = next {
            if !seen.insert(at) {
                return None;
            }
            let (trailer, stream) = pdf.section(at)?;
            // Entries that readers of streams see and others don't.
            if let Some(more) = trailer.get("XRefStm").and_then(Obj::int)
                && seen.insert(usize::try_from(more).ok()?)
            {
                pdf.section(more as usize)?;
            }
            next = trailer.get("Prev").and_then(Obj::int).map(|n| usize::try_from(n).ok()).map_or(Some(None), |n| n.map(Some))?;
            if pdf.trailer == Dict::default() {
                pdf.streams = stream;
                pdf.trailer = trailer;
            }
        }
        let highest = pdf.places.keys().max().map_or(0, |n| n.saturating_add(1));
        pdf.size = pdf.trailer.get("Size").and_then(Obj::int).and_then(|n| u32::try_from(n).ok()).unwrap_or(0).max(highest);
        (pdf.size < 1 << 28 && pdf.trailer.has("Root")).then_some(pdf)
    }

    fn table_at(&self, at: usize) -> bool {
        let Some(at) = at.checked_add(self.before).filter(|a| *a < self.bytes.len()) else { return false };
        let mut r = Reader::new(&self.bytes, at);
        r.takes(b"xref") || (r.whole().is_some() && r.whole().is_some() && r.takes(b"obj"))
    }

    /// One table, whose entries count only where a later one has none.
    fn section(&mut self, at: usize) -> Option<(Dict, bool)> {
        let bytes = self.bytes.clone();
        let mut r = Reader::new(&bytes, at.checked_add(self.before)?);
        if !r.takes(b"xref") {
            return self.stream_section(at + self.before).map(|d| (d, true));
        }
        loop {
            if r.takes(b"trailer") {
                let Obj::Dict(d) = r.object()? else { return None };
                return Some((d, false));
            }
            let first = u32::try_from(r.whole()?).ok()?;
            for i in 0..r.whole()? {
                let num = first.checked_add(u32::try_from(i).ok()?)?;
                let (offset, gen_) = (r.whole()?, r.whole()?);
                let place = match r.token() {
                    b"n" => Place::At(offset as usize, u16::try_from(gen_).ok()?),
                    b"f" => Place::Free,
                    _ => return None,
                };
                self.places.entry(num).or_insert(place);
            }
        }
    }

    fn stream_section(&mut self, at: usize) -> Option<Dict> {
        let (_, _, Obj::Stream(d, data)) = self.indirect(at, Lengths::Here)? else { return None };
        let table = unpack(&d, data.bytes())?;
        let widths: Vec<usize> =
            d.get("W")?.list()?.iter().map(|w| w.int().and_then(|w| usize::try_from(w).ok()).filter(|w| *w <= 8)).collect::<Option<_>>()?;
        let [a, b, c] = widths[..] else { return None };
        let whole = Obj::List(vec![Obj::Int(0), d.get("Size")?.clone()]);
        let index = d.get("Index").unwrap_or(&whole).list()?;
        let number = |b: &[u8]| b.iter().fold(0u64, |n, b| n << 8 | u64::from(*b));
        let mut rows = table.chunks_exact((a + b + c).max(1));
        for part in index.as_chunks::<2>().0 {
            let (first, count) = (part[0].int()?, part[1].int()?);
            for i in 0..count {
                let row = rows.next()?;
                let num = u32::try_from(first.checked_add(i)?).ok()?;
                let kind = if a == 0 { 1 } else { number(&row[..a]) };
                let (x, y) = (number(&row[a..a + b]), number(&row[a + b..]));
                let place = match kind {
                    0 => Place::Free,
                    1 => Place::At(x as usize, u16::try_from(y).ok()?),
                    2 => Place::In(u32::try_from(x).ok()?, y as usize),
                    _ => continue,
                };
                self.places.entry(num).or_insert(place);
            }
        }
        Some(d)
    }

    /// The object that starts at `at`, with its number and generation.
    fn indirect(&self, at: usize, lengths: Lengths) -> Option<(u32, u16, Obj)> {
        let mut r = Reader::new(&self.bytes, at);
        let (num, gen_) = (u32::try_from(r.whole()?).ok()?, u16::try_from(r.whole()?).ok()?);
        if !r.takes(b"obj") {
            return None;
        }
        let o = r.object()?;
        let Obj::Dict(d) = o else { return Some((num, gen_, o)) };
        if !r.takes(b"stream") {
            return Some((num, gen_, Obj::Dict(d)));
        }
        match self.bytes.get(r.at..r.at + 2)? {
            b"\r\n" => r.at += 2,
            [b'\n' | b'\r', _] => r.at += 1,
            _ => {}
        }
        let length = match d.get("Length")? {
            Obj::Ref(n, _) => match (self.places.get(n)?, lengths) {
                (Place::At(at, _), Lengths::Plain | Lengths::Any) => self.indirect(at.checked_add(self.before)?, Lengths::Here)?.2.int()?,
                (Place::In(..), Lengths::Any) => self.get(*n).int()?,
                _ => return None,
            },
            other => other.int()?,
        };
        let range = r.at..r.at.checked_add(usize::try_from(length).ok()?)?;
        let mut end = Reader::new(&self.bytes, range.end);
        if range.end > self.bytes.len() || !end.takes(b"endstream") {
            return None;
        }
        Some((num, gen_, Obj::Stream(d, Data::part(&self.bytes, range))))
    }

    /// The object of a number. One that is not there is null, and so is one that can't be read, after which `is_damaged`.
    pub fn get(&self, num: u32) -> Obj {
        let found = match self.places.get(&num) {
            None | Some(Place::Free) => return Obj::Null,
            Some(Place::At(at, _)) => {
                at.checked_add(self.before).and_then(|at| self.indirect(at, Lengths::Any)).filter(|(n, _, _)| *n == num).map(|(_, _, o)| o)
            }
            Some(Place::In(stream, i)) => self.packed(*stream).and_then(|all| {
                let here = all.get(*i).filter(|(n, _)| *n == num);
                here.or_else(|| all.iter().find(|(n, _)| *n == num)).map(|(_, o)| o.clone())
            }),
        };
        found.unwrap_or_else(|| {
            self.damaged.store(true, Ordering::Relaxed);
            Obj::Null
        })
    }

    pub fn is_damaged(&self) -> bool {
        self.damaged.load(Ordering::Relaxed)
    }

    /// The generation that references to an object have.
    pub fn generation(&self, num: u32) -> u16 {
        if let Some(Place::At(_, g)) = self.places.get(&num) { *g } else { 0 }
    }

    fn packed(&self, num: u32) -> Option<Packed> {
        if let Some(p) = self.packed.lock().unwrap().get(&num) {
            return Some(p.clone());
        }
        // One object stream in another would lead in circles.
        let Some(Place::At(at, _)) = self.places.get(&num) else { return None };
        let (_, _, Obj::Stream(d, data)) = self.indirect(at.checked_add(self.before)?, Lengths::Plain)? else { return None };
        let (count, first) = (d.get("N")?.int()?, usize::try_from(d.get("First")?.int()?).ok()?);
        let bytes = unpack(&d, data.bytes())?;
        let mut head = Reader::new(&bytes, 0);
        let mut all = Vec::new();
        for _ in 0..count {
            let (num, at) = (u32::try_from(head.whole()?).ok()?, head.whole()? as usize);
            all.push((num, Reader::new(&bytes, first.checked_add(at)?).object()?));
        }
        let all = Arc::new(all);
        self.packed.lock().unwrap().insert(num, all.clone());
        Some(all)
    }

    /// What `o` is, or what it refers to.
    pub fn at(&self, o: &Obj) -> Obj {
        let mut o = o.clone();
        for _ in 0..HOPS {
            let Obj::Ref(n, _) = o else { return o };
            o = self.get(n);
        }
        Obj::Null
    }

    pub fn root(&self) -> Option<Dict> {
        self.at(self.trailer.get("Root")?).dict().cloned()
    }

    /// The pages in their order, and the number of the node that holds them all.
    pub fn pages(&self) -> Option<(u32, Vec<Found>)> {
        let top = self.root()?.get("Pages")?.reference()?;
        let (mut out, mut seen) = (Vec::new(), HashSet::new());
        self.walk(top, &Arc::default(), 0, &mut seen, &mut out)?;
        (!out.is_empty() && !self.is_damaged()).then_some((top, out))
    }

    fn walk(&self, num: u32, above: &Arc<Dict>, depth: usize, seen: &mut HashSet<u32>, out: &mut Vec<Found>) -> Option<()> {
        // A page that is in the tree twice could not be moved.
        if depth > DEEPEST || !seen.insert(num) || out.len() >= MOST_PAGES {
            return None;
        }
        let Obj::Dict(d) = self.get(num) else { return None };
        let Some(kids) = d.get("Kids").filter(|_| !d.is("Type", "Page")) else {
            out.push(Found { num, inherited: above.clone() });
            return Some(());
        };
        let mut mine = above.clone();
        for key in INHERITED {
            if let Some(v) = d.get(key) {
                Arc::make_mut(&mut mine).set(key, v.clone());
            }
        }
        for kid in self.at(kids).list()? {
            self.walk(kid.reference()?, &mine, depth + 1, seen, out)?;
        }
        Some(())
    }
}

/// The bytes of a stream that a PDF keeps its own objects in: plain, or packed with zlib.
pub fn unpack(d: &Dict, data: &[u8]) -> Option<Vec<u8>> {
    let first = |key: &str| {
        d.get(key).and_then(|v| match v {
            Obj::List(l) if l.len() > 1 => None,
            Obj::List(l) => l.first(),
            other => Some(other),
        })
    };
    if d.get("Filter").is_none_or(|f| f.list().is_some_and(<[Obj]>::is_empty)) {
        return Some(data.to_vec());
    }
    if !first("Filter")?.is_name("FlateDecode") {
        return None;
    }
    let plain = inflate(data)?;
    let Some(how) = first("DecodeParms").and_then(Obj::dict) else { return Some(plain) };
    let number = |key: &str, or: i64| how.get(key).and_then(Obj::int).unwrap_or(or);
    match number("Predictor", 1) {
        1 => Some(plain),
        10..=15 => {
            let bits = number("Colors", 1).checked_mul(number("BitsPerComponent", 8))?.checked_mul(number("Columns", 1))?;
            unfilter(&plain, usize::try_from(bits).ok()?.div_ceil(8), 1)
        }
        _ => None,
    }
}

fn inflate(data: &[u8]) -> Option<Vec<u8>> {
    let mut z = ZlibInflater::new_with_limit(MOST_UNPACKED as u64);
    let (mut out, mut at, mut room) = (Vec::new(), 0, vec![0; 64 << 10]);
    loop {
        // Some programs leave out the sum at the end or get it wrong. Whoever asked notices when something is missing.
        let so_far = |out: Vec<u8>| (!out.is_empty() && out.len() < MOST_UNPACKED).then_some(out);
        let Ok(step) = z.decompress(&data[at..], &mut room) else { return so_far(out) };
        out.extend(&room[..step.written]);
        at += step.consumed;
        if step.done {
            return Some(out);
        }
        if step.written == 0 && step.consumed == 0 {
            return so_far(out);
        }
    }
}

/// Undoes the filters of PNG, which tables are often packed with.
fn unfilter(data: &[u8], row: usize, step: usize) -> Option<Vec<u8>> {
    if row == 0 {
        return None;
    }
    let mut out: Vec<u8> = Vec::with_capacity(data.len());
    for line in data.chunks(row + 1) {
        let from = out.len();
        for (i, b) in line[1..].iter().enumerate() {
            let left = if i >= step { out[from + i - step] } else { 0 };
            let up = if from >= row { out[from + i - row] } else { 0 };
            let corner = if i >= step && from >= row { out[from + i - row - step] } else { 0 };
            let guess = match line[0] {
                0 => 0,
                1 => left,
                2 => up,
                3 => ((u16::from(left) + u16::from(up)) / 2) as u8,
                4 => {
                    let p = i16::from(left) + i16::from(up) - i16::from(corner);
                    let far = |b: u8| (p - i16::from(b)).abs();
                    if far(left) <= far(up) && far(left) <= far(corner) {
                        left
                    } else if far(up) <= far(corner) {
                        up
                    } else {
                        corner
                    }
                }
                _ => return None,
            };
            out.push(b.wrapping_add(guess));
        }
    }
    Some(out)
}

/// The place in the file of each object, for a table: runs of numbers that follow each other.
pub fn runs(nums: &[u32]) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for (i, n) in nums.iter().enumerate() {
        match out.last_mut() {
            Some(r) if nums[r.end - 1] + 1 == *n => r.end = i + 1,
            _ => out.push(i..i + 1),
        }
    }
    out
}
