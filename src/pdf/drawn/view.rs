//! The pages in a panel: where they are, scrolling and zooming them, and what is selected and found. Everything here answers at once,
//! and `work.rs` does what takes time.

use std::cell::{RefCell, RefMut};
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hayro::kurbo::{Point, Rect};
use rune::{Color, Cursor, Drag, El, GesturePhase, Mods, NativeView, Phase, PointerEvent, Shape, Tx, Waker, WheelEvent, el, row, text};
use rune_kit::Kit;

use super::doc::{Doc, Goal};
use super::work::{Key, Match, Shared};
use super::{Read, words};
use crate::pane::PaneId;
use crate::pdf::{Line, Now, Place, Spot};
use crate::theme::Paint;
use crate::{State, links};

/// Around and between pages.
const GAP: f64 = 8.0;
/// Zooming ends here.
const ZOOM: [f64; 2] = [0.1, 20.0];
const STEP: f64 = 1.25;
/// Pages of more pixels are drawn in parts of this size.
const WHOLE: u32 = 6_000_000;
const PART: u32 = 1024;
/// The picture that stands in for a page until its parts are there.
const SMALL: f64 = 1_500_000.0;
/// How far a key scrolls.
const LINE: f64 = 40.0;
/// How wide a scroll bar is, and the least that its handle is long.
const BAR: f64 = 10.0;
const HANDLE: f64 = 28.0;
/// Pages that are on screen at once, at most.
const MOST: usize = 64;
/// Text for the clipboard ends after this many bytes.
const LONGEST: usize = 64 << 20;

pub struct View {
    now: RefCell<Sight>,
    shared: Arc<Shared>,
}

/// A place in the text: a page, and letters before it.
type Caret = (usize, usize);

struct Sight {
    doc: Arc<Doc>,
    /// The height of all pages before each one, without the gaps, and of all of them.
    tops: Vec<f64>,
    widest: f64,
    size: [f64; 2],
    /// Pixels of a point.
    dots: f64,
    /// 0 fits the width.
    zoom: f64,
    x: f64,
    y: f64,
    /// What covers the top.
    top: f64,
    /// Where it is scrolling to.
    glide: Option<f64>,
    clock: f64,
    /// Where to go once there is a size.
    back: Option<Spot>,
    go: Option<(usize, f64)>,
    picked: Option<[Caret; 2]>,
    /// The mouse selects from here, by letters, words or rows.
    from: Option<(usize, [f64; 2], u32)>,
    pointer: Option<[f64; 2]>,
    over: Option<Goal>,
    on_text: bool,
    /// The selection goes to the clipboard once its text has been read: what there is of it, and the page that is next.
    copying: Option<(String, usize)>,
    marks: (usize, Vec<[f64; 4]>),
    at: usize,
    /// Matches that have been looked at for `wanted`, which is a page from 1 or 0, and those to pass over on it.
    heard: usize,
    wanted: usize,
    skipped: usize,
    found: usize,
    dragging: Option<f64>,
    /// What the workers have told so far.
    news: u64,
}

impl Drop for View {
    fn drop(&mut self) {
        self.shared.stop();
    }
}

fn measure(doc: &Doc) -> (Vec<f64>, f64) {
    let mut tops = vec![0.0];
    let mut sum = 0.0;
    for s in &doc.sheets {
        sum += s.size[1];
        tops.push(sum);
    }
    (tops, doc.sheets.iter().map(|s| s.size[0]).fold(1.0, f64::max))
}

impl Sight {
    fn count(&self) -> usize {
        self.doc.sheets.len()
    }

    fn scale(&self) -> f64 {
        if self.zoom > 0.0 { self.zoom } else { ((self.size[0] - 2.0 * GAP) / self.widest).max(0.01) }
    }

    fn top_of(&self, page: usize) -> f64 {
        self.tops[page] * self.scale() + GAP * (page + 1) as f64
    }

    /// How large everything is.
    fn all(&self) -> [f64; 2] {
        [self.widest * self.scale() + 2.0 * GAP, self.top_of(self.count())]
    }

    fn keep_in(&mut self) {
        let all = self.all();
        self.x = self.x.clamp(0.0, (all[0] - self.size[0]).max(0.0));
        let last = (all[1] - self.size[1]).max(-self.top);
        self.y = self.y.clamp(-self.top, last);
        self.glide = self.glide.map(|g| g.clamp(-self.top, last));
    }

    fn page_at(&self, y: f64) -> usize {
        let (mut low, mut high) = (0, self.count());
        while low + 1 < high {
            let mid = (low + high) / 2;
            if self.top_of(mid) <= y { low = mid } else { high = mid }
        }
        low
    }

    fn place(&self, page: usize) -> Place {
        let scale = self.scale();
        let [w, h] = self.doc.sheets[page].size.map(|s| s * scale);
        // Pages stay in the middle of the widest one.
        let x = (self.all()[0].max(self.size[0]) - w) / 2.0 - self.x;
        // On whole pixels, so that they are sharp.
        let whole = |v: f64| (v * self.dots).round() / self.dots;
        let least = 1.0 / self.dots;
        Place { page: page as i32, x: whole(x), y: whole(self.top_of(page) - self.y), w: whole(w).max(least), h: whole(h).max(least) }
    }

    fn places(&self) -> Vec<Place> {
        if self.size[0] < 1.0 || self.size[1] < 1.0 {
            return Vec::new();
        }
        (self.page_at(self.y)..self.count())
            .map(|p| self.place(p))
            .take_while(|p| p.y < self.size[1])
            .filter(|p| p.y + p.h > 0.0)
            .take(MOST)
            .collect()
    }

    /// The page that takes most of the panel.
    fn page(&self) -> usize {
        let seen = |p: &Place| (p.y + p.h).min(self.size[1]) - p.y.max(self.top);
        let mut best = None;
        for p in self.places() {
            // Of pages that are all in view, it is the first.
            if best.is_none_or(|(_, most)| seen(&p) > most + 1.0) {
                best = Some((p.page as usize, seen(&p)));
            }
        }
        best.map_or(0, |b| b.0 + 1)
    }

    fn go(&mut self, page: usize, down: f64) {
        if self.size[0] < 1.0 {
            self.go = Some((page, down));
            return;
        }
        self.glide = None;
        self.y = self.top_of(page) + down * self.scale() - GAP - self.top;
        self.keep_in();
    }

    /// Zooms and keeps what is at a point of the panel there.
    fn magnify(&mut self, to: f64, [x, y]: [f64; 2]) {
        let page = self.page_at(self.y + y);
        let p = self.place(page);
        let before = self.scale();
        let on = [(x - p.x) / before, (y - p.y) / before];
        self.zoom = to;
        self.glide = None;
        let (now, after) = (self.place(page), self.scale());
        self.x += now.x + on[0] * after - x;
        self.y += now.y + on[1] * after - y;
        self.keep_in();
    }

    fn step(&mut self, by: f64) {
        let to = (self.scale() * by).clamp(ZOOM[0], ZOOM[1]);
        self.magnify(to, [self.size[0] / 2.0, self.top]);
    }

    fn sized(&mut self, size: [f64; 2]) -> bool {
        if size == self.size || size[0] < 1.0 || size[1] < 1.0 {
            return false;
        }
        let first = self.size[0] < 1.0;
        let top = self.page_at(self.y + self.top);
        let part = (self.y + self.top - self.top_of(top)) / self.scale();
        self.size = size;
        if let Some(b) = self.back.take() {
            (self.zoom, self.x, self.y) = (b.zoom, b.x, b.y);
        } else if !first && self.zoom == 0.0 {
            // The same line stays at the top.
            self.y = self.top_of(top) + part * self.scale() - self.top;
        }
        if let Some((page, down)) = self.go.take() {
            self.go(page, down);
        }
        self.keep_in();
        true
    }

    /// The page at a point of the panel or the nearest one, and the point on it.
    fn on_page(&self, [x, y]: [f64; 2]) -> Option<(usize, [f64; 2], bool)> {
        let away = |p: &Place| (p.y - y).max(y - p.y - p.h).max(0.0);
        let p = self.places().into_iter().min_by(|a, b| away(a).total_cmp(&away(b)))?;
        let size = self.doc.sheets[p.page as usize].size;
        let inside = away(&p) == 0.0 && x >= p.x && x <= p.x + p.w;
        Some((p.page as usize, [(x - p.x) / p.w * size[0], (y - p.y) / p.h * size[1]], inside))
    }

    /// The letters that are selected on a page with `count` of them.
    fn picked_on(&self, page: usize, count: usize) -> Range<usize> {
        let Some([a, b]) = self.picked.filter(|[a, b]| a.0 <= page && page <= b.0) else { return 0..0 };
        let from = if a.0 == page { a.1 } else { 0 };
        from..if b.0 == page { b.1.min(count) } else { count }
    }
}

/// The part of a page on the panel.
fn over(p: &Place, size: [f64; 2], [l, t, r, b]: [f32; 4]) -> [f32; 4] {
    let (sx, sy) = (p.w / size[0], p.h / size[1]);
    [(p.x + f64::from(l) * sx) as f32, (p.y + f64::from(t) * sy) as f32, (f64::from(r - l) * sx) as f32, (f64::from(b - t) * sy) as f32]
}

/// Runs `f` with the view of a panel, if it is there.
#[cfg(not(target_os = "macos"))]
fn with(s: &mut State, id: PaneId, f: impl FnOnce(&View)) {
    if let Some(v) = crate::pdf::view_of(s, id) {
        f(v);
    }
}

#[cfg(target_os = "macos")]
fn with(_: &mut State, _: PaneId, _: impl FnOnce(&View)) {}

// What `apple.rs` can do as well -------------------------------------------------------------------------------------

impl View {
    /// It is there even without a window system, unlike the one of macOS.
    pub fn new(_: &NativeView, read: Read, waker: Waker) -> Option<View> {
        let doc = read.0;
        let (tops, widest) = measure(&doc);
        let shared = Shared::new(doc.clone(), waker);
        let now = Sight {
            doc,
            tops,
            widest,
            size: [0.0; 2],
            dots: 1.0,
            zoom: 0.0,
            x: 0.0,
            y: 0.0,
            top: 0.0,
            glide: None,
            clock: 0.0,
            back: None,
            go: None,
            picked: None,
            from: None,
            pointer: None,
            over: None,
            on_text: false,
            copying: None,
            marks: (0, Vec::new()),
            at: 0,
            heard: 0,
            wanted: 0,
            skipped: 0,
            found: 0,
            dragging: None,
            news: 0,
        };
        Some(View { now: RefCell::new(now), shared })
    }

    fn sight(&self) -> RefMut<'_, Sight> {
        self.now.borrow_mut()
    }

    pub fn command(&self, key: char) {
        let mut s = self.sight();
        let page = (s.size[1] - s.top) * 0.9;
        let from = s.glide.unwrap_or(s.y);
        let to = match key {
            '+' => return s.step(STEP),
            '-' => return s.step(1.0 / STEP),
            '0' => {
                let at = [s.size[0] / 2.0, s.top];
                return s.magnify(0.0, at);
            }
            'u' => from - page,
            'd' => from + page,
            'k' => from - LINE,
            'j' => from + LINE,
            'h' => return s.go(0, 0.0),
            'e' => {
                let last = s.count() - 1;
                let down = s.doc.sheets[last].size[1];
                return s.go(last, down);
            }
            _ => return,
        };
        s.glide = Some(to);
        s.keep_in();
    }

    pub fn find(&self, needle: &str) {
        let mut s = self.sight();
        (s.at, s.heard, s.wanted, s.skipped, s.found, s.picked) = (0, 0, 0, 0, 0, None);
        self.shared.find(needle);
    }

    /// Goes to a page, and the search that has just begun to a match on it.
    pub fn want(&self, page: u32, skip: u32) {
        let mut s = self.sight();
        if page > 0 && page as usize <= s.count() {
            s.go(page as usize - 1, 0.0);
        }
        (s.wanted, s.skipped) = (page as usize, skip as usize);
    }

    pub fn step(&self, back: bool) {
        let mut s = self.sight();
        let count = s.found;
        if count > 0 {
            s.at = (s.at + if back { count - 1 } else { 1 }) % count;
            self.show_match(&mut s);
        }
    }

    fn show_match(&self, s: &mut Sight) {
        let Some(m) = self.shared.lock().matches.get(s.at).cloned() else { return };
        let Match { page, letters, areas } = m;
        s.picked = Some([(page, letters.start), (page, letters.end)]);
        if s.size[0] < 1.0 {
            return s.go(page, 0.0);
        }
        let Some(area) = areas.first() else { return s.go(page, 0.0) };
        let [x, y, w, h] = over(&s.place(page), s.doc.sheets[page].size, *area).map(f64::from);
        if y < s.top || y + h > s.size[1] {
            s.y += y - s.top - (s.size[1] - s.top - h) / 3.0;
        }
        if x < 0.0 || x + w > s.size[0] {
            s.x += x - (s.size[0] - w).max(0.0) / 2.0;
        }
        s.glide = None;
        s.keep_in();
    }

    /// Takes in what the search has found since.
    fn hear(&self, s: &mut Sight) {
        let first = {
            let now = self.shared.lock();
            s.found = now.matches.len();
            let mut first = None;
            for (i, m) in now.matches.iter().enumerate().skip(s.heard) {
                if s.wanted == 0 {
                    first = first.or((i == 0).then_some(0));
                    break;
                }
                if m.page + 1 < s.wanted {
                    continue;
                }
                if m.page + 1 == s.wanted && s.skipped > 0 {
                    s.skipped -= 1;
                    continue;
                }
                s.wanted = 0;
                first = Some(i);
                break;
            }
            s.heard = now.matches.len();
            if !now.searching && s.wanted > 0 && s.found > 0 {
                (s.wanted, first) = (0, Some(0));
            }
            first
        };
        if let Some(i) = first {
            s.at = i;
            self.show_match(s);
        }
    }

    /// Goes to a page, from 1. A zoom of 0 fits the width.
    pub fn go(&self, page: i32, zoom: f64) {
        let mut s = self.sight();
        if zoom > 0.0 {
            s.zoom = zoom;
        }
        if page > 0 && page as usize <= s.count() {
            s.go(page as usize - 1, 0.0);
        }
    }

    /// Marks places on a page, which counts from 1.
    pub fn mark(&self, page: usize, places: &[[f64; 4]]) {
        self.sight().marks = (page, places.to_vec());
    }

    pub fn show(&self, on: bool, _: Paint) {
        if !on {
            self.shared.want(Vec::new());
        }
    }

    pub fn now(&self) -> Now {
        let mut s = self.sight();
        self.hear(&mut s);
        let searching = self.shared.lock().searching;
        Now { zoom: s.zoom, page: s.page() as i32, at: if s.found > 0 { s.at as i32 + 1 } else { 0 }, found: s.found as i32, searching }
    }

    /// What is not right on the page in view.
    pub fn note(&self) -> String {
        let page = self.sight().page();
        self.shared.lock().notes(page.wrapping_sub(1)).join(". ")
    }

    /// The first `top` points are covered, so the pages can be scrolled out from under that.
    pub fn follow(&self, top: f64) {
        let mut s = self.sight();
        s.top = top;
        s.y = -top;
    }

    pub fn spot(&self) -> Spot {
        let s = self.sight();
        s.back.unwrap_or(Spot { x: s.x, y: s.y, zoom: s.zoom })
    }

    /// Goes to a spot, as soon as there is a size.
    pub fn go_back(&self, to: Spot) {
        let mut s = self.sight();
        if s.size[0] < 1.0 {
            s.back = Some(to);
            return;
        }
        (s.zoom, s.x, s.y, s.glide) = (to.zoom, to.x, to.y, None);
        s.keep_in();
    }

    /// Shows a new version of the document in the same place.
    pub fn swap(&self, read: Read) {
        let mut s = self.sight();
        s.doc = read.0;
        (s.tops, s.widest) = measure(&s.doc);
        (s.picked, s.from, s.over, s.at, s.heard, s.found, s.wanted) = (None, None, None, 0, 0, 0, 0);
        s.keep_in();
        self.shared.swap(s.doc.clone());
    }

    /// Whether the pages in view show the last version.
    pub fn is_current(&self) -> bool {
        self.shared.is_done()
    }

    pub fn places(&self) -> Vec<Place> {
        self.sight().places()
    }

    /// Moves the pages. A wheel with notches does it in jumps, which are made smooth.
    pub fn scroll(&self, dx: f64, dy: f64, smooth: bool) {
        let mut s = self.sight();
        s.x -= dx;
        if smooth {
            s.glide = Some(s.glide.unwrap_or(s.y) - dy);
        } else {
            s.glide = None;
            s.y -= dy;
        }
        s.keep_in();
    }

    pub fn magnify(&self, by: f64, x: f64, y: f64) {
        let mut s = self.sight();
        let to = (s.scale() * by).clamp(ZOOM[0], ZOOM[1]);
        s.magnify(to, [x, y]);
    }

    /// Selects the text between two points of pages, by letters, words or lines for one, two or three clicks. Text that has not been
    /// read yet is not selected: pages in view have it soon.
    pub fn select(&self, from: (usize, [f64; 2]), to: (usize, [f64; 2]), clicks: u32) -> Vec<Line> {
        let mut s = self.sight();
        let seen = |(page, [x, y]): (usize, [f64; 2])| {
            let p = s.doc.sheets.get(page)?.matrix * Point::new(x, y);
            Some((page, [p.x, p.y]))
        };
        let (Some(a), Some(b)) = (seen(from), seen(to)) else { return Vec::new() };
        self.pick(&mut s, a, b, clicks);
        self.lines(&s)
    }

    fn pick(&self, s: &mut Sight, a: (usize, [f64; 2]), b: (usize, [f64; 2]), clicks: u32) {
        let (Some(first), Some(last)) = (self.shared.words(a.0), self.shared.words(b.0)) else { return };
        let small = |p: [f64; 2]| p.map(|v| v as f32);
        let (mut ends, other) = if clicks < 2 {
            let (a, b) = ((a.0, first.caret(small(a.1))), (b.0, last.caret(small(b.1))));
            ([a.min(b), a.max(b)], None)
        } else {
            let (p, q) = (first.piece(small(a.1), clicks), last.piece(small(b.1), clicks));
            ([(a.0, p.start), (a.0, p.end)], Some([(b.0, q.start), (b.0, q.end)]))
        };
        if let Some([from, to]) = other {
            ends = [ends[0].min(from), ends[1].max(to)];
        }
        s.picked = (ends[0] != ends[1]).then_some(ends);
    }

    /// The selection, line by line, in the space of its pages.
    fn lines(&self, s: &Sight) -> Vec<Line> {
        let Some([a, b]) = s.picked else { return Vec::new() };
        let mut out = Vec::new();
        for page in a.0..=b.0 {
            let Some(words) = self.shared.words(page) else { continue };
            let back = s.doc.sheets[page].matrix.inverse();
            for [l, t, r, b] in words.areas(s.picked_on(page, words.letters.len())) {
                let r = back.transform_rect_bbox(Rect::new(l.into(), t.into(), r.into(), b.into()));
                out.push(Line { page: page as i32, area: [r.x0, r.y0, r.x1, r.y1] });
            }
            if out.len() > 4000 {
                break;
            }
        }
        out
    }

    /// Tells how large the panel is. Returns whether that is new.
    pub fn sized(&self, size: [f64; 2]) -> bool {
        self.sight().sized(size)
    }

    /// Whether a point of a page is on a line of text.
    pub fn on_text(&self, page: usize, [x, y]: [f64; 2]) -> bool {
        let s = self.sight();
        let Some(p) = s.doc.sheets.get(page).map(|p| p.matrix * Point::new(x, y)) else { return false };
        let (x, y) = (p.x as f32, p.y as f32);
        let on = |r: &words::Row| {
            let [l, t, right, b] = r.place;
            let near = (right - l).min(b - t) * 0.25;
            l - near <= x && x <= right + near && t - near <= y && y <= b + near
        };
        self.shared.words(page).is_some_and(|w| w.rows.iter().any(on))
    }

    pub fn select_none(&self) {
        self.sight().picked = None;
    }

    pub fn select_all(&self) -> bool {
        let mut s = self.sight();
        s.picked = Some([(0, 0), (s.count() - 1, usize::MAX)]);
        true
    }

    /// The text that is selected goes to the clipboard, now or once it has been read.
    pub fn copy(&self, tx: &mut Tx) -> bool {
        let mut s = self.sight();
        let Some([a, _]) = s.picked else { return false };
        s.copying = Some((String::new(), a.0));
        self.go_on_copying(&mut s, tx);
        true
    }

    fn go_on_copying(&self, s: &mut Sight, tx: &mut Tx) {
        let Some((mut said, mut page)) = s.copying.take() else { return };
        let Some([_, last]) = s.picked else { return };
        while page <= last.0 && said.len() < LONGEST {
            let Some(words) = self.shared.words(page) else {
                s.copying = Some((said, page));
                return;
            };
            let more = words.said(s.picked_on(page, words.letters.len()));
            if !said.is_empty() && !more.is_empty() {
                said.push('\n');
            }
            said.push_str(more);
            page += 1;
        }
        if !said.is_empty() {
            tx.copy(said);
        }
    }

    /// Runs before each frame.
    pub fn frame(&self, now: f64, tx: &mut Tx) -> bool {
        let mut s = self.sight();
        let past = (now - s.clock).clamp(0.0, 0.1);
        s.clock = now;
        let dots = f64::from(tx.scale()).clamp(0.5, 8.0);
        let mut moved = dots != s.dots;
        s.dots = dots;
        if s.copying.is_some() {
            self.go_on_copying(&mut s, tx);
        }
        if let Some(to) = s.glide {
            let far = to - s.y;
            s.y += far * (1.0 - (-past * 18.0).exp());
            if far.abs() < 0.5 {
                (s.y, s.glide) = (to, None);
            }
            s.keep_in();
            moved = true;
        }
        // Selecting past the edge goes on there.
        if let (Some(at), Some(_)) = (s.pointer, s.from) {
            let past_edge = (at[1] - s.size[1] + 1.0).max(0.0) - (s.top + 1.0 - at[1]).max(0.0);
            if past_edge != 0.0 {
                s.y += past_edge.clamp(-60.0, 60.0) * past * 15.0;
                s.keep_in();
                self.pull(&mut s, at);
                moved = true;
            }
        }
        if moved {
            tx.wake_at(now);
        }
        let news = self.shared.news();
        moved || std::mem::replace(&mut s.news, news) != news
    }

    /// Runs without a window don't take real time, so they wait for the pictures.
    pub fn wait(&self) {
        let from = Instant::now();
        while !self.shared.is_done() && from.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

// How it is drawn ----------------------------------------------------------------------------------------------------

impl View {
    /// The pictures that the panel needs now, and those that it may need next.
    fn wants(s: &Sight, places: &[Place]) -> Vec<Key> {
        let whole = |p: &Place| [p.w, p.h].map(|v| (v * s.dots).round().max(1.0) as u32);
        let small = |[w, h]: [u32; 2]| u64::from(w) * u64::from(h) <= u64::from(WHOLE) && w <= 8192 && h <= 8192;
        let middle = |p: &Place| (p.y + p.h / 2.0 - s.size[1] / 2.0).abs();
        let mut order: Vec<&Place> = places.iter().collect();
        order.sort_by(|a, b| middle(a).total_cmp(&middle(b)));
        let mut out = Vec::new();
        for p in order {
            let size = whole(p);
            if small(size) {
                out.push(Key::page(p.page as usize, size));
                continue;
            }
            out.push(stand_in(p.page as usize, size));
            out.extend(parts(p, size, s.size, s.dots));
        }
        let (Some(first), Some(last)) = (places.first(), places.last()) else { return out };
        let beside = [Some(last.page as usize + 1), (first.page as usize).checked_sub(1)];
        for page in beside.into_iter().flatten().filter(|p| *p < s.count()) {
            let size = whole(&s.place(page));
            if small(size) {
                out.push(Key::page(page, size));
            }
        }
        out
    }

    /// Asks for the pictures of what is in view, as drawing the panel does.
    #[cfg(test)]
    pub fn look(&self, dots: f64) {
        let mut s = self.sight();
        s.dots = dots;
        self.shared.want(View::wants(&s, &s.places()));
    }

    /// Puts the pages in `el`, which fills the panel.
    pub fn under(&self, el_: El, _: &NativeView, id: PaneId, k: &Kit) -> El {
        let s = self.sight();
        let places = s.places();
        self.shared.want(View::wants(&s, &places));
        let sized = move |s: &mut State, r: [f32; 4], tx: &mut Tx| {
            with(s, id, |v| {
                if v.sized([r[2].into(), r[3].into()]) {
                    tx.wake_at(0.0);
                }
            });
        };
        let mut out = el_.clip_rounded(0.0).on_layout_tx(sized);
        {
            let now = self.shared.lock();
            for p in &places {
                let page = p.page as usize;
                let size = [p.w, p.h].map(|v| (v * s.dots).round().max(1.0) as u32);
                let sheet = |x: f64, y: f64, w: f64, h: f64| el().absolute(x as f32, y as f32).size(w as f32, h as f32).instant_changes();
                let mut paper = sheet(p.x, p.y, p.w, p.h).key(format!("page-{page}")).fill(Color::WHITE);
                let exact = now.picture(&Key::page(page, size));
                if let Some(picture) = exact.or_else(|| now.nearly(page)) {
                    paper = paper.pixels(picture);
                }
                if exact.is_none() {
                    for part in parts(p, size, s.size, s.dots) {
                        if let Some(picture) = now.picture(&part) {
                            let at = |v: u32| f64::from(v) / s.dots;
                            let own = sheet(at(part.at[0]), at(part.at[1]), at(part.size[0]), at(part.size[1]));
                            paper = paper.child(own.key(format!("part-{}-{}", part.at[0], part.at[1])).pixels(picture));
                        }
                    }
                }
                out = out.child(paper.children(said(&now, page, k)));
            }
        }
        out.child(el().key("page-marks").absolute(0.0, 0.0).w_full().h_full().inert().shape(self.paint(&s, &places)))
    }

    /// Matches, the selection and marks.
    fn paint(&self, s: &Sight, places: &[Place]) -> Shape {
        let mut shape = Shape::new();
        let (yellow, orange, blue) = (Color::srgb(0xffcc00), Color::srgb(0xff8800), Color::srgb(0x2f7bf6));
        let (Some(first), Some(last)) = (places.first(), places.last()) else { return shape };
        let on = |page: usize| places.iter().find(|p| p.page as usize == page).map(|p| (p, s.doc.sheets[page].size));
        {
            let now = self.shared.lock();
            let from = now.matches.partition_point(|m| m.page < first.page as usize);
            for (i, m) in now.matches.iter().enumerate().skip(from).take_while(|(_, m)| m.page <= last.page as usize) {
                let Some((p, size)) = on(m.page) else { continue };
                let ink = if i == s.at { orange.alpha(0.55) } else { yellow.alpha(0.4) };
                for a in &m.areas {
                    shape = shape.rect(over(p, size, *a), ink);
                }
            }
        }
        if let Some([a, b]) = s.picked.filter(|_| s.found == 0 || s.from.is_some()) {
            for p in places.iter().filter(|p| (a.0..=b.0).contains(&(p.page as usize))) {
                let page = p.page as usize;
                let Some(words) = self.shared.words(page) else { continue };
                for a in words.areas(s.picked_on(page, words.letters.len())) {
                    shape = shape.rect(over(p, s.doc.sheets[page].size, a), blue.alpha(0.3));
                }
            }
        }
        if let Some((p, _)) = s.marks.0.checked_sub(1).and_then(on) {
            for [x, y, w, h] in &s.marks.1 {
                let [x, y, w, h] = [p.x + x * p.w, p.y + y * p.h, w * p.w, h * p.h].map(|v| v as f32);
                shape = shape.rect([x, y, w, h], blue.alpha(0.12));
                shape = shape.stroke(vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h], [x, y]], 1.0, blue.alpha(0.8));
            }
        }
        shape
    }

    /// What the mouse does with the pages when nothing else is over them, and the scroll bars.
    pub fn over(&self, id: PaneId, mouse: bool, k: &Kit) -> Vec<El> {
        let mut out = Vec::new();
        if mouse {
            out.push(self.glass(id));
        }
        let s = self.sight();
        let all = s.all();
        for side in [1, 0] {
            // Pages that fit have a bar for neither way.
            let (room, start) = (s.size[side] - if side == 1 { s.top } else { BAR }, if side == 1 { s.top } else { 0.0 });
            let full = all[side] + if side == 1 { 0.0 } else { -BAR };
            if room < HANDLE * 2.0 || full <= room + 1.0 {
                continue;
            }
            let long = (room / full * room).max(HANDLE);
            let gone = if side == 1 { s.y + s.top } else { s.x };
            let at = start + gone / (full - room) * (room - long);
            let [x, y, w, h] = if side == 1 { [s.size[0] - BAR, at, BAR, long] } else { [at, s.size[1] - BAR, long, BAR] }.map(|v| v as f32);
            let held = s.dragging.is_some();
            let face = el().absolute(2.0, 2.0).size(w - 4.0, h - 4.0).radius(3.0).fill(k.alpha(k.c.text_base, if held { 0.55 } else { 0.3 }));
            let pull = move |s: &mut State, d: &mut Drag, _: &mut Tx| {
                with(s, id, |v| {
                    let mut s = v.sight();
                    match d.phase {
                        Phase::Down => s.dragging = Some(if side == 1 { s.y } else { s.x }),
                        Phase::Move => {
                            let Some(from) = s.dragging else { return };
                            let by = f64::from(if side == 1 { d.dy } else { d.dx }) / (room - long) * (full - room);
                            if side == 1 {
                                s.y = from + by
                            } else {
                                s.x = from + by
                            }
                            s.glide = None;
                            s.keep_in();
                        }
                        Phase::Up => s.dragging = None,
                    }
                });
            };
            let name = if side == 1 { "pages-bar" } else { "pages-bar-across" };
            out.push(el().key(name).role("scrollbar").label("Scroll").absolute(x, y).size(w, h).instant_changes().on_drag(pull).child(face));
        }
        out
    }

    fn glass(&self, id: PaneId) -> El {
        let s = self.sight();
        let cursor = match &s.over {
            Some(_) => Cursor::Pointer,
            None if s.on_text => Cursor::Text,
            None => Cursor::Default,
        };
        el().key("pages-glass")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .cursor(cursor)
            .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
                if d.phase == Phase::Down {
                    let w = s.window_of(tx.window_key());
                    s.use_pane(w, id);
                }
                let mut to = None;
                with(s, id, |v| to = v.drag(d));
                match to {
                    Some(Goal::Web(url)) if is_web(&url) => links::open(s, id, &url, tx),
                    Some(Goal::Page(page, down)) => with(s, id, |v| v.sight().go(page, down)),
                    // A file can name any address, so only these leave the app.
                    _ => {}
                }
            })
            .on_pointer_move_local(move |s: &mut State, ev: PointerEvent, tx: &mut Tx| {
                let mut same = true;
                with(s, id, |v| same = !v.hover([ev.x.into(), ev.y.into()]));
                if same {
                    tx.live_only();
                }
            })
            .on_wheel(move |s: &mut State, ev: WheelEvent, _| {
                with(s, id, |v| match ev.mods {
                    // Mice have no other way to zoom.
                    Mods { ctrl: true, .. } => v.magnify((f64::from(ev.dy) / 200.0).exp(), ev.x.into(), ev.y.into()),
                    _ => v.scroll(ev.dx.into(), ev.dy.into(), !ev.precise),
                });
                true
            })
            .on_magnify(move |s: &mut State, ev, _| {
                if ev.phase != GesturePhase::Ended {
                    with(s, id, |v| v.magnify(1.0 + f64::from(ev.delta), ev.x.into(), ev.y.into()));
                }
                true
            })
    }

    fn goal_at(&self, s: &Sight, at: [f64; 2]) -> Option<Goal> {
        let (page, [x, y], true) = s.on_page(at)? else { return None };
        let (x, y) = (x as f32, y as f32);
        let words = self.shared.words(page)?;
        words.links.iter().rfind(|l| l.place[0] <= x && x <= l.place[2] && l.place[1] <= y && y <= l.place[3]).map(|l| l.goal.clone())
    }

    /// Returns whether the pointer looks different now.
    fn hover(&self, at: [f64; 2]) -> bool {
        let mut s = self.sight();
        let over = self.goal_at(&s, at);
        let on_text = s.on_page(at).filter(|p| p.2).is_some_and(|(page, [x, y], _)| {
            let (x, y) = (x as f32, y as f32);
            let inside = |r: &words::Row| r.place[0] <= x && x <= r.place[2] && r.place[1] <= y && y <= r.place[3];
            self.shared.words(page).is_some_and(|w| w.rows.iter().any(inside))
        });
        let new = over != s.over || on_text != s.on_text;
        (s.over, s.on_text) = (over, on_text);
        new
    }

    /// Selects while the mouse is down. Gives the link that was clicked.
    fn drag(&self, d: &Drag) -> Option<Goal> {
        let mut s = self.sight();
        let at = [d.x.into(), d.y.into()];
        match d.phase {
            Phase::Down => {
                s.picked = None;
                s.glide = None;
                s.pointer = Some(at);
                s.from = s.on_page(at).map(|(page, p, _)| (page, p, d.clicks));
                if d.clicks > 1 {
                    self.pull(&mut s, at);
                }
            }
            Phase::Move => {
                s.pointer = Some(at);
                if d.dx.hypot(d.dy) > 2.0 {
                    self.pull(&mut s, at);
                }
            }
            Phase::Up => {
                (s.from, s.pointer) = (None, None);
                if !d.cancelled() && d.clicks < 2 && d.dx.hypot(d.dy) <= 2.0 {
                    return self.goal_at(&s, at);
                }
            }
        }
        None
    }

    fn pull(&self, s: &mut Sight, at: [f64; 2]) {
        let (Some((page, p, clicks)), Some((to, q, _))) = (s.from, s.on_page(at)) else { return };
        self.pick(s, (page, p), (to, q), clicks);
    }
}

fn is_web(url: &str) -> bool {
    url.split_once(':').is_some_and(|(s, _)| ["http", "https", "mailto"].contains(&&*s.to_ascii_lowercase()))
}

/// The parts of a large page that are in view.
fn parts(p: &Place, whole: [u32; 2], room: [f64; 2], dots: f64) -> Vec<Key> {
    let range = |from: f64, size: u32, room: f64| {
        let first = ((-from).max(0.0) * dots) as u32 / PART;
        let last = (((room - from) * dots).max(0.0) as u32).min(size.saturating_sub(1)) / PART;
        first..=last
    };
    let mut out = Vec::new();
    for y in range(p.y, whole[1], room[1]) {
        for x in range(p.x, whole[0], room[0]) {
            let at = [x * PART, y * PART];
            let size = [0, 1].map(|i| PART.min(whole[i].saturating_sub(at[i])));
            if size.iter().all(|s| *s > 0) {
                out.push(Key { page: p.page as usize, whole, at, size });
            }
        }
    }
    out
}

/// All of a large page, with fewer pixels.
fn stand_in(page: usize, [w, h]: [u32; 2]) -> Key {
    let by = (SMALL / (f64::from(w) * f64::from(h))).sqrt();
    // Powers of two, so that a little zooming doesn't need another.
    let by = by.min(4096.0 / f64::from(w.max(h))).log2().floor().exp2();
    Key::page(page, [w, h].map(|v| ((f64::from(v) * by) as u32).max(1)))
}

/// Why a page can't be shown, in its place.
fn said(now: &super::work::Now, page: usize, k: &Kit) -> Option<El> {
    let why = text(format!("{}.", now.failed.get(&page)?)).font(k.ty.text_small).color(Color::srgb(0x555555)).wrap();
    Some(row().key("page-trouble").absolute(0.0, 0.0).w_full().h_full().px(16.0).center().child(why))
}
