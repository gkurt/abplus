//! What a file says about its picture beside the pixels: EXIF, XMP, IPTC and the resolution. EXIF data and TIFF files are built alike.

/// Longer lists and texts are damage.
const MOST: usize = 4000;
const LARGEST: usize = 16 << 20;

const WAY: u16 = 0x112;
const EXIF: u16 = 0x8769;
const GPS: u16 = 0x8825;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    /// Built like a TIFF file, without a name before it.
    pub exif: Option<Vec<u8>>,
    pub xmp: Option<Vec<u8>>,
    pub iptc: Option<Vec<u8>>,
    /// Pixels to an inch, across and down.
    pub dpi: Option<[f64; 2]>,
}

/// One value of a list, in the order of bytes of this machine's files: the smallest first.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub tag: u16,
    pub kind: u16,
    pub count: u32,
    pub bytes: Vec<u8>,
}

impl Entry {
    pub fn shorts(tag: u16, all: &[u16]) -> Entry {
        Entry { tag, kind: 3, count: all.len() as u32, bytes: all.iter().flat_map(|v| v.to_le_bytes()).collect() }
    }

    pub fn longs(tag: u16, all: &[u32]) -> Entry {
        Entry { tag, kind: 4, count: all.len() as u32, bytes: all.iter().flat_map(|v| v.to_le_bytes()).collect() }
    }

    pub fn part(tag: u16, v: f64) -> Entry {
        let all = [(v * 1000.0).round() as u32, 1000];
        Entry { tag, kind: 5, count: 1, bytes: all.iter().flat_map(|v| v.to_le_bytes()).collect() }
    }

    pub fn raw(tag: u16, bytes: Vec<u8>) -> Entry {
        Entry { tag, kind: 7, count: bytes.len() as u32, bytes }
    }

    fn number(&self) -> Option<f64> {
        let at = |i: usize| self.bytes.get(i..i + 4).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes);
        match self.kind {
            3 => Some(u16::from_le_bytes(self.bytes.get(..2)?.try_into().ok()?).into()),
            4 => at(0).map(f64::from),
            5 => Some(f64::from(at(0)?) / f64::from(at(4).filter(|n| *n > 0)?)),
            _ => None,
        }
    }
}

/// How many bytes a value of each kind has, and how many of them turn around together.
fn size(kind: u16) -> (usize, usize) {
    match kind {
        3 | 8 => (2, 2),
        4 | 9 | 11 | 13 => (4, 4),
        5 | 10 => (8, 4),
        12 => (8, 8),
        _ => (1, 1),
    }
}

struct Tiff<'a> {
    b: &'a [u8],
    big: bool,
}

/// An entry as it is in the file: its tag, kind and count, and where it and its value are.
struct Found {
    tag: u16,
    kind: u16,
    count: usize,
    at: usize,
    value: usize,
}

impl<'a> Tiff<'a> {
    fn new(b: &'a [u8]) -> Option<Tiff<'a>> {
        let big = match b.get(..4)? {
            b"MM\0*" => true,
            b"II*\0" => false,
            _ => return None,
        };
        Some(Tiff { b, big })
    }

    fn short(&self, at: usize) -> Option<u16> {
        let b = self.b.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if self.big { u16::from_be_bytes(b) } else { u16::from_le_bytes(b) })
    }

    fn long(&self, at: usize) -> Option<u32> {
        let b = self.b.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if self.big { u32::from_be_bytes(b) } else { u32::from_le_bytes(b) })
    }

    fn first(&self) -> Option<usize> {
        Some(self.long(4)? as usize)
    }

    /// The entries of the list at `at`, and where the place of the next list is.
    fn list(&self, at: usize) -> Option<(Vec<Found>, usize)> {
        let count = usize::from(self.short(at)?);
        let one = |i: usize| {
            let at = at.checked_add(2 + i * 12)?;
            let (tag, kind, count) = (self.short(at)?, self.short(at + 2)?, self.long(at + 4)? as usize);
            let long = size(kind).0.checked_mul(count).filter(|n| *n <= LARGEST)?;
            let value = if long <= 4 { at + 8 } else { self.long(at + 8)? as usize };
            self.b.get(value..value.checked_add(long)?)?;
            Some(Found { tag, kind, count, at, value })
        };
        Some(((0..count.min(MOST)).filter_map(one).collect(), at + 2 + count * 12))
    }

    fn entry(&self, f: &Found) -> Entry {
        let (one, turn) = size(f.kind);
        let mut bytes = self.b[f.value..f.value + one * f.count].to_vec();
        if self.big && turn > 1 {
            bytes.chunks_exact_mut(turn).for_each(<[u8]>::reverse);
        }
        Entry { tag: f.tag, kind: f.kind, count: f.count as u32, bytes }
    }

    fn entries(&self, at: usize) -> Vec<Entry> {
        self.list(at).map(|(all, _)| all.iter().map(|f| self.entry(f)).collect()).unwrap_or_default()
    }

    fn find(&self, at: usize, tag: u16) -> Option<Entry> {
        self.list(at)?.0.iter().find(|f| f.tag == tag).map(|f| self.entry(f))
    }

    fn write(&self, out: &mut [u8], f: &Found, v: u32) {
        let bytes: Vec<u8> = match (f.kind, self.big) {
            (3, true) => (v as u16).to_be_bytes().into(),
            (3, false) => (v as u16).to_le_bytes().into(),
            (4, true) => v.to_be_bytes().into(),
            (4, false) => v.to_le_bytes().into(),
            _ => return,
        };
        if let Some(to) = out.get_mut(f.value..f.value + bytes.len()) {
            to.copy_from_slice(&bytes);
        }
    }
}

/// How a picture has to be turned to be upright, from 1 to 8.
pub fn way(exif: &[u8]) -> i32 {
    let find = || {
        let t = Tiff::new(exif)?;
        t.find(t.first()?, WAY)?.number()
    };
    find().map_or(1, |w| w as i32).clamp(1, 8)
}

/// Pixels to an inch.
pub fn dpi(exif: &[u8]) -> Option<[f64; 2]> {
    let t = Tiff::new(exif)?;
    let at = t.first()?;
    let each = match t.find(at, 0x128).and_then(|e| e.number()) {
        Some(3.0) => 2.54,
        Some(1.0) => return None,
        _ => 1.0,
    };
    let [x, y] = [0x11a, 0x11b].map(|tag| t.find(at, tag).and_then(|e| e.number()).map(|v| v * each).filter(|v| *v > 0.0));
    Some([x?, y.or(x)?])
}

/// EXIF data that says which way up the picture is now and how large, and has no small copy of the picture as it was.
pub fn changed(exif: &[u8], way: i32, size: Option<(u32, u32)>) -> Option<Vec<u8>> {
    let t = Tiff::new(exif)?;
    let mut out = exif.to_vec();
    let first = t.first()?;
    let (all, next) = t.list(first)?;
    if let Some((w, h)) = size {
        let inside = all.iter().find(|f| f.tag == EXIF).and_then(|f| t.list(t.entry(f).number()? as usize));
        for f in inside.iter().flat_map(|i| &i.0) {
            match f.tag {
                0xa002 => t.write(&mut out, f, w),
                0xa003 => t.write(&mut out, f, h),
                _ => {}
            }
        }
        // The small copy shows what was cut away.
        if let Some((small, _)) = t.long(next).filter(|n| *n > 0).and_then(|n| t.list(n as usize)) {
            let value = |tag| small.iter().find(|f| f.tag == tag).and_then(|f| t.entry(f).number()).map(|v| v as usize);
            if let (Some(at), Some(long)) = (value(0x201), value(0x202))
                && let Some(b) = out.get_mut(at..at.saturating_add(long))
            {
                b.fill(0);
            }
            out[next..next + 4].fill(0);
        }
    }
    match all.iter().find(|f| f.tag == WAY) {
        Some(f) if matches!(f.kind, 3 | 4) => t.write(&mut out, f, way as u32),
        _ if way == 1 => {}
        // The list goes to the end, where there is room for one more.
        _ => {
            out.resize(out.len().next_multiple_of(2), 0);
            let (to, count) = (out.len() as u32, all.len() as u16 + 1);
            let short = |v: u16| if t.big { v.to_be_bytes() } else { v.to_le_bytes() };
            let long = |v: u32| if t.big { v.to_be_bytes() } else { v.to_le_bytes() };
            let new: Vec<u8> = [short(WAY), short(3)].concat().into_iter().chain(long(1)).chain(short(way as u16)).chain([0; 2]).collect();
            let split = all.iter().filter(|f| f.tag < WAY).count();
            let after = out.get(next..next + 4).map_or(vec![0; 4], <[u8]>::to_vec);
            let row = |f: &Found| exif[f.at..f.at + 12].to_vec();
            let rows: Vec<u8> = all[..split].iter().map(row).chain([new]).chain(all[split..].iter().map(row)).flatten().collect();
            out.extend(short(count).into_iter().chain(rows).chain(after));
            out[4..8].copy_from_slice(&long(to));
        }
    }
    Some(out)
}

/// EXIF data that says only which way up a picture is.
pub fn only_way(way: i32) -> Vec<u8> {
    block(&[Entry::shorts(WAY, &[way as u16])], &[], &[])
}

/// The lists of EXIF data: about the picture, the camera and the place.
pub struct Lists {
    pub main: Vec<Entry>,
    pub camera: Vec<Entry>,
    pub place: Vec<Entry>,
}

/// Reads the first picture's lists of a TIFF file, or those of EXIF data.
pub fn lists(b: &[u8]) -> Option<Lists> {
    /// Of the picture's own description, only what isn't about how its pixels are stored.
    const ABOUT: [u16; 12] = [0x10e, 0x10f, 0x110, 0x11a, 0x11b, 0x128, 0x131, 0x132, 0x13b, 0x13c, 0x8298, 0x9c9b];
    let t = Tiff::new(b)?;
    let first = t.first()?;
    let inside = |tag, without: &[u16]| {
        let at = t.find(first, tag).and_then(|e| e.number());
        let mut all = at.map(|at| t.entries(at as usize)).unwrap_or_default();
        all.retain(|e| !without.contains(&e.tag));
        all
    };
    // Where another list is would be wrong in a new file.
    let (camera, place) = (inside(EXIF, &[0xa005, 0xa002, 0xa003]), inside(GPS, &[]));
    let mut main = t.entries(first);
    main.retain(|e| ABOUT.contains(&e.tag) || (0x9c9b..=0x9c9f).contains(&e.tag));
    Some(Lists { main, camera, place })
}

/// Writes a list at `at`, with its longer values after it.
fn put(out: &mut Vec<u8>, all: &[Entry], next: u32) {
    let mut all: Vec<&Entry> = all.iter().collect();
    all.sort_by_key(|e| e.tag);
    let mut free = out.len() + 2 + all.len() * 12 + 4;
    let mut later = Vec::new();
    out.extend((all.len() as u16).to_le_bytes());
    for e in all {
        out.extend(e.tag.to_le_bytes());
        out.extend(e.kind.to_le_bytes());
        out.extend(e.count.to_le_bytes());
        if e.bytes.len() <= 4 {
            let mut short = [0; 4];
            short[..e.bytes.len()].copy_from_slice(&e.bytes);
            out.extend(short);
            continue;
        }
        out.extend((free as u32).to_le_bytes());
        later.extend(&e.bytes);
        later.resize(later.len().next_multiple_of(2), 0);
        free += e.bytes.len().next_multiple_of(2);
    }
    out.extend(next.to_le_bytes());
    out.extend(later);
}

/// Adds the lists to a TIFF file, and returns where the first is. `next` becomes the place of the next picture's list, which the caller fills in.
pub fn append(out: &mut Vec<u8>, main: &[Entry], camera: &[Entry], place: &[Entry]) -> usize {
    let mut main = main.to_vec();
    for (tag, list) in [(EXIF, camera), (GPS, place)] {
        if list.is_empty() {
            continue;
        }
        out.resize(out.len().next_multiple_of(2), 0);
        main.push(Entry::longs(tag, &[out.len() as u32]));
        put(out, list, 0);
    }
    out.resize(out.len().next_multiple_of(2), 0);
    let at = out.len();
    put(out, &main, 0);
    at
}

pub fn block(main: &[Entry], camera: &[Entry], place: &[Entry]) -> Vec<u8> {
    let mut out = b"II*\0\0\0\0\0".to_vec();
    let at = append(&mut out, main, camera, place);
    out[4..8].copy_from_slice(&(at as u32).to_le_bytes());
    out
}

/// The facts of a TIFF file, whose own lists hold them.
pub fn of_tiff(b: &[u8]) -> Facts {
    let Some((t, all)) = Tiff::new(b).zip(lists(b)) else { return Facts::default() };
    let find = |tag| t.first().and_then(|at| t.find(at, tag)).map(|e| e.bytes).filter(|b| !b.is_empty());
    let has = !(all.main.is_empty() && all.camera.is_empty() && all.place.is_empty());
    Facts { exif: has.then(|| block(&all.main, &all.camera, &all.place)), xmp: find(700), iptc: find(0x83bb), dpi: dpi(b) }
}

/// Whether the pixels of a TIFF file are packed.
pub fn packed(b: &[u8]) -> bool {
    let how = || {
        let t = Tiff::new(b)?;
        t.find(t.first()?, 0x103)?.number()
    };
    how() != Some(1.0)
}

/// The largest JPEG picture inside a camera's raw file, which is built like TIFF.
pub fn preview(b: &[u8]) -> Option<&[u8]> {
    let t = Tiff::new(b)?;
    let (mut todo, mut best) = (vec![t.first()?], None::<&[u8]>);
    let mut seen = Vec::new();
    while let Some(at) = todo.pop() {
        if seen.contains(&at) || seen.len() > 100 {
            continue;
        }
        seen.push(at);
        let Some((all, next)) = t.list(at) else { continue };
        todo.extend(t.long(next).filter(|n| *n > 0).map(|n| n as usize));
        let find = |tag| all.iter().find(|f| f.tag == tag).map(|f| t.entry(f));
        if let Some(e) = find(0x14a) {
            todo.extend(e.bytes.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b) as usize));
        }
        for (from, long) in [(0x201, 0x202), (0x111, 0x117)] {
            let value = |tag| find(tag).filter(|e| e.count == 1).and_then(|e| e.number()).map(|v| v as usize);
            let Some((from, long)) = value(from).zip(value(long)) else { continue };
            let found = b.get(from..from.saturating_add(long)).filter(|p| p.starts_with(b"\xff\xd8\xff"));
            if found.map_or(0, <[u8]>::len) > best.map_or(0, <[u8]>::len) {
                best = found;
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_way_up_is_changed_in_place_or_added() {
        let text = Entry { tag: 0x10f, kind: 2, count: 7, bytes: b"Camera\0".to_vec() };
        let time = Entry { tag: 0x132, kind: 2, count: 5, bytes: b"2026\0".to_vec() };
        let size = [Entry::longs(0xa002, &[4000]), Entry::longs(0xa003, &[3000])];
        let without = block(&[text.clone(), time.clone()], &size, &[]);
        assert_eq!(way(&without), 1);
        let added = changed(&without, 6, Some((30, 40))).unwrap();
        assert_eq!(way(&added), 6);
        let all = lists(&added).unwrap();
        assert_eq!(all.main, [text, time]);
        let t = Tiff::new(&added).unwrap();
        let camera = t.find(t.first().unwrap(), EXIF).unwrap().number().unwrap() as usize;
        assert_eq!([0xa002, 0xa003].map(|tag| t.find(camera, tag).unwrap().number().unwrap()), [30.0, 40.0]);
        let again = changed(&added, 1, None).unwrap();
        assert_eq!((way(&again), again.len()), (1, added.len()));
    }

    #[test]
    fn damaged_facts_do_not_crash() {
        let whole = block(&[Entry::part(0x11a, 144.0), Entry::shorts(0x128, &[2]), Entry::shorts(WAY, &[3])], &[Entry::longs(0xa002, &[7])], &[]);
        assert_eq!(dpi(&whole), Some([144.0, 144.0]));
        for i in 0..whole.len() {
            for v in [0, 1, 0x7f, 0xff] {
                let mut bad = whole.clone();
                bad[i] = v;
                for b in [&bad[..], &bad[..i]] {
                    let _ = (way(b), dpi(b), changed(b, 6, Some((1, 1))), lists(b).is_some(), preview(b).is_some(), of_tiff(b));
                }
            }
        }
    }
}
