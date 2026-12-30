//! What runs beside the window: one thread draws the pages in view, and another reads text and finds in it.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use hayro::RenderCache;
use hayro::hayro_interpret::InterpreterCache;
use rune::{Pixels, Waker};

use super::doc::Doc;
use super::draw;
use super::words::{self, TOO_SLOW, Words, read};

/// Bytes of pictures that are kept, besides those in view.
const PICTURES: usize = 96 << 20;
/// Bytes of text that are kept.
const TEXTS: usize = 64 << 20;
/// Finding more than this takes too long and helps nobody.
const MOST: usize = 5000;
/// Fonts and the like are kept for this many pages, and then read again.
const PAGES: usize = 100;
/// No page is drawn longer than this. The thread that draws it can't be stopped, so only a few may be left behind.
const LONGEST: Duration = Duration::from_secs(20);
const LEFT_BEHIND: usize = 2;
/// Pages can hold others many times over, which takes room on the stack.
const STACK: usize = 64 << 20;

/// A picture: a page, how large all of it is, and which part of it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Key {
    pub page: usize,
    pub whole: [u32; 2],
    pub at: [u32; 2],
    pub size: [u32; 2],
}

impl Key {
    pub fn page(page: usize, whole: [u32; 2]) -> Key {
        Key { page, whole, at: [0; 2], size: whole }
    }

    pub fn is_whole(&self) -> bool {
        self.size == self.whole
    }

    fn bytes(&self) -> usize {
        self.size[0] as usize * self.size[1] as usize * 4
    }
}

#[derive(Clone, Debug)]
pub struct Match {
    pub page: usize,
    pub letters: Range<usize>,
    pub areas: Vec<[f32; 4]>,
}

struct Kept {
    pixels: Pixels,
    used: u64,
}

pub struct Now {
    doc: Arc<Doc>,
    /// In the order that they are drawn.
    wanted: Vec<Key>,
    /// Pages whose text is wanted.
    reading: Vec<usize>,
    pictures: HashMap<Key, Kept>,
    /// Pictures of the version before, until there are new ones.
    pub before: HashMap<usize, Pixels>,
    texts: HashMap<usize, (Arc<Words>, u64)>,
    weight: usize,
    /// Pages that can't be drawn, and what is wrong with others.
    pub failed: HashMap<usize, &'static str>,
    notes: HashMap<usize, Vec<&'static str>>,
    clock: u64,
    drawing: Option<Instant>,
    page: usize,
    /// The thread that draws. One that takes too long is replaced.
    drawer: u64,
    needle: Option<Vec<char>>,
    pub matches: Vec<Match>,
    pub searching: bool,
    busy: bool,
    over: bool,
}

pub struct Shared {
    now: Mutex<Now>,
    more: Condvar,
    /// Count up with each version of the file, and each search.
    version: AtomicU64,
    search: AtomicU64,
    waker: Waker,
    /// How often a worker has finished something that shows.
    news: AtomicU64,
}

impl Shared {
    pub fn new(doc: Arc<Doc>, waker: Waker) -> Arc<Shared> {
        let now = Now {
            doc,
            wanted: Vec::new(),
            reading: Vec::new(),
            pictures: HashMap::new(),
            before: HashMap::new(),
            texts: HashMap::new(),
            weight: 0,
            failed: HashMap::new(),
            notes: HashMap::new(),
            clock: 0,
            drawing: None,
            page: 0,
            drawer: 0,
            needle: None,
            matches: Vec::new(),
            searching: false,
            busy: false,
            over: false,
        };
        let shared = Arc::new(Shared {
            now: Mutex::new(now),
            more: Condvar::new(),
            version: AtomicU64::new(0),
            search: AtomicU64::new(0),
            news: AtomicU64::new(0),
            waker,
        });
        start(&shared, |s| draw_pages(&s, 0));
        start(&shared, |s| read_pages(&s));
        shared
    }

    fn tell(&self) {
        self.news.fetch_add(1, Ordering::Relaxed);
        (self.waker)();
    }

    pub fn news(&self) -> u64 {
        self.news.load(Ordering::Relaxed)
    }

    pub fn lock(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn wait<'n>(&self, now: MutexGuard<'n, Now>) -> MutexGuard<'n, Now> {
        self.more.wait(now).unwrap_or_else(|e| e.into_inner())
    }

    pub fn stop(&self) {
        self.lock().over = true;
        self.version.fetch_add(1, Ordering::Relaxed);
        self.more.notify_all();
    }

    /// Goes on with another version of the file.
    pub fn swap(&self, doc: Arc<Doc>) {
        let mut now = self.lock();
        let same = |now: &Now, k: &Key| {
            let size = |d: &Doc| d.sheets.get(k.page).map(|s| s.size);
            k.is_whole() && now.doc.sheets.len() == doc.sheets.len() && size(&now.doc) == size(&doc)
        };
        let mut old: Vec<(u64, usize, Pixels)> =
            now.pictures.iter().filter(|(k, _)| same(&now, k)).map(|(k, p)| (p.used, k.page, p.pixels.clone())).collect();
        old.sort_by_key(|p| p.0);
        now.before = old.into_iter().map(|(_, page, p)| (page, p)).collect();
        now.doc = doc;
        now.wanted.clear();
        now.reading.clear();
        now.pictures.clear();
        now.texts.clear();
        now.failed.clear();
        now.notes.clear();
        now.weight = 0;
        now.needle = None;
        now.matches.clear();
        now.searching = false;
        self.version.fetch_add(1, Ordering::Relaxed);
        self.search.fetch_add(1, Ordering::Relaxed);
        drop(now);
        self.more.notify_all();
    }

    pub fn find(&self, text: &str) {
        let needle = words::needle(text);
        let mut now = self.lock();
        now.matches.clear();
        now.searching = !needle.is_empty();
        now.needle = now.searching.then_some(needle);
        self.search.fetch_add(1, Ordering::Relaxed);
        drop(now);
        self.more.notify_all();
    }

    /// Says which pictures are wanted, the first one first, instead of those before.
    pub fn want(&self, keys: Vec<Key>) {
        let mut now = self.lock();
        now.clock += 1;
        let clock = now.clock;
        for k in &keys {
            if let Some(p) = now.pictures.get_mut(k) {
                p.used = clock;
            }
        }
        let wanted: Vec<Key> = keys.into_iter().filter(|k| !now.pictures.contains_key(k) && !now.failed.contains_key(&k.page)).collect();
        if wanted != now.wanted {
            now.wanted = wanted;
            drop(now);
            self.more.notify_all();
        }
    }

    /// Whether everything that was wanted is there.
    pub fn is_done(&self) -> bool {
        let now = self.lock();
        now.wanted.is_empty() && now.drawing.is_none() && now.reading.is_empty() && !now.busy && !now.searching
    }

    /// The text of a page, if it has been read. Otherwise it will be.
    pub fn words(&self, page: usize) -> Option<Arc<Words>> {
        let mut now = self.lock();
        now.clock += 1;
        let clock = now.clock;
        if let Some((w, used)) = now.texts.get_mut(&page) {
            *used = clock;
            return Some(w.clone());
        }
        if !now.reading.contains(&page) {
            now.reading.push(page);
            drop(now);
            self.more.notify_all();
        }
        None
    }

    fn known(&self, page: usize) -> Option<Arc<Words>> {
        self.lock().texts.get(&page).map(|t| t.0.clone())
    }

    /// The text of a page for a worker, which keeps it for the others. `None` when it is not wanted any more.
    fn read<'d>(&self, doc: &'d Doc, page: usize, cache: &InterpreterCache<'d>, version: u64, go_on: &dyn Fn() -> bool) -> Option<Arc<Words>> {
        if let Some(w) = self.known(page) {
            return Some(w);
        }
        let words = read(doc, page, cache, go_on)?;
        let mut now = self.lock();
        if self.version.load(Ordering::Relaxed) != version {
            return None;
        }
        now.clock += 1;
        let clock = now.clock;
        now.weight += words.weight();
        now.texts.insert(page, (words.clone(), clock));
        if now.weight > TEXTS {
            let mut old: Vec<(u64, usize)> = now.texts.iter().map(|(p, t)| (t.1, *p)).collect();
            old.sort_unstable();
            for (_, p) in old {
                if now.weight < TEXTS * 3 / 4 {
                    break;
                }
                if let Some((w, _)) = now.texts.remove(&p) {
                    now.weight -= w.weight();
                }
            }
        }
        if let Some(why) = words.trouble {
            now.failed.insert(page, why);
        }
        if !words.notes.is_empty() {
            now.notes.entry(page).or_default().extend(&words.notes);
        }
        Some(words)
    }

    /// Replaces a thread that takes too long with a page.
    fn watch(self: &Arc<Self>, now: &mut Now) {
        if now.drawing.is_none_or(|from| from.elapsed() < LONGEST) {
            return;
        }
        now.drawing = None;
        now.drawer += 1;
        let page = now.page;
        now.failed.insert(page, TOO_SLOW);
        now.wanted.retain(|k| k.page != page);
        let drawer = now.drawer;
        if drawer as usize <= LEFT_BEHIND {
            start(self, move |s| draw_pages(&s, drawer));
        } else {
            let all = 0..now.doc.sheets.len();
            now.failed.extend(all.map(|p| (p, "Several pages took too long, so no more are drawn")));
            now.wanted.clear();
        }
        self.tell();
    }
}

impl Now {
    pub fn picture(&self, key: &Key) -> Option<&Pixels> {
        self.pictures.get(key).map(|p| &p.pixels)
    }

    /// The last picture of all of a page, of any size.
    pub fn nearly(&self, page: usize) -> Option<&Pixels> {
        let any = self.pictures.iter().filter(|(k, _)| k.page == page && k.is_whole()).max_by_key(|(_, p)| p.used);
        any.map(|(_, p)| &p.pixels).or(self.before.get(&page))
    }

    pub fn notes(&self, page: usize) -> Vec<&'static str> {
        let mut out = Vec::new();
        self.notes.get(&page).into_iter().flatten().for_each(|n| words::note(&mut out, n));
        out
    }

    fn keep(&mut self, key: Key, rgba: Vec<u8>) {
        self.clock += 1;
        let kept = Kept { pixels: Pixels::from_rgba(key.size[0], key.size[1], rgba), used: self.clock };
        self.pictures.insert(key, kept);
        if key.is_whole() {
            self.before.remove(&key.page);
        }
        let mut all: usize = self.pictures.keys().map(Key::bytes).sum();
        if all <= PICTURES {
            return;
        }
        let mut old: Vec<(u64, Key)> = self.pictures.iter().map(|(k, p)| (p.used, *k)).collect();
        old.sort_unstable_by_key(|o| o.0);
        // The newest ones are in view.
        let last = old.last().map_or(0, |o| o.0);
        for (used, k) in old {
            if all <= PICTURES || used + 3 > last {
                break;
            }
            self.pictures.remove(&k);
            all -= k.bytes();
        }
    }
}

fn start(shared: &Arc<Shared>, f: impl FnOnce(Arc<Shared>) + Send + 'static) {
    let own = shared.clone();
    // Without the thread the pages stay white, which is all that can be done then.
    let _ = thread::Builder::new().name("pdf".into()).stack_size(STACK).spawn(move || f(own));
}

fn draw_pages(shared: &Arc<Shared>, me: u64) {
    loop {
        let (doc, version) = {
            let mut now = shared.lock();
            while !now.over && now.drawer == me && now.wanted.is_empty() {
                now = shared.wait(now);
            }
            if now.over || now.drawer != me {
                return;
            }
            (now.doc.clone(), shared.version.load(Ordering::Relaxed))
        };
        let same = || shared.version.load(Ordering::Relaxed) == version;
        let (cache, fonts) = (RenderCache::new(), InterpreterCache::new());
        for _ in 0..PAGES {
            let key = {
                let mut now = shared.lock();
                while !now.over && now.drawer == me && now.wanted.is_empty() && same() {
                    now = shared.wait(now);
                }
                if now.over || now.drawer != me || !same() {
                    break;
                }
                let key = now.wanted.remove(0);
                (now.drawing, now.page) = (Some(Instant::now()), key.page);
                key
            };
            shared.more.notify_all();
            let words = shared.read(&doc, key.page, &fonts, version, &same);
            let drawn = match words {
                None => None,
                Some(w) if w.trouble.is_some() => None,
                Some(_) => Some(draw::part(&doc, key.page, &cache, key.whole, key.at, key.size)),
            };
            let mut now = shared.lock();
            if now.drawer != me {
                return;
            }
            now.drawing = None;
            if !same() {
                break;
            }
            let panicked = matches!(drawn, Some(Err(_)));
            match drawn {
                Some(Ok((rgba, notes))) => {
                    now.keep(key, rgba);
                    if !notes.is_empty() {
                        now.notes.entry(key.page).or_default().extend(notes);
                    }
                }
                Some(Err(why)) => _ = now.failed.insert(key.page, why),
                None => {}
            }
            now.wanted.retain(|k| *k != key);
            drop(now);
            shared.more.notify_all();
            shared.tell();
            if panicked {
                // Whatever is kept can be half done.
                break;
            }
        }
    }
}

fn read_pages(shared: &Arc<Shared>) {
    loop {
        let (doc, version) = (shared.lock().doc.clone(), shared.version.load(Ordering::Relaxed));
        let same = || shared.version.load(Ordering::Relaxed) == version;
        let mut fonts = InterpreterCache::new();
        let mut count = 0;
        // The search that is on, and the page that is next in it.
        let mut on: Option<(u64, usize)> = None;
        while same() {
            let mut now = shared.lock();
            now.busy = false;
            let search = shared.search.load(Ordering::Relaxed);
            if on.is_none_or(|o| o.0 != search) {
                on = now.needle.is_some().then_some((search, 0));
            }
            shared.watch(&mut now);
            if now.over {
                return;
            }
            if now.reading.is_empty() && on.is_none() {
                shared.more.notify_all();
                let wait = if now.drawing.is_some() { Duration::from_secs(1) } else { Duration::from_hours(1) };
                drop(shared.more.wait_timeout(now, wait).unwrap_or_else(|e| e.into_inner()));
                continue;
            }
            count += 1;
            if count % PAGES == 0 {
                fonts = InterpreterCache::new();
            }
            now.busy = true;
            if let Some(page) = now.reading.first().copied() {
                drop(now);
                let _ = shared.read(&doc, page, &fonts, version, &same);
                let mut now = shared.lock();
                if same() {
                    now.reading.retain(|p| *p != page);
                }
                drop(now);
                shared.tell();
                continue;
            }
            let (Some((search, page)), Some(needle)) = (on, now.needle.clone()) else { continue };
            let room = MOST - now.matches.len().min(MOST);
            drop(now);
            let go_on = || same() && shared.search.load(Ordering::Relaxed) == search;
            let Some(words) = shared.read(&doc, page, &fonts, version, &go_on) else { continue };
            let found = words.find(&needle, room);
            let matches: Vec<Match> = found.into_iter().map(|l| Match { page, areas: words.areas(l.clone()), letters: l }).collect();
            let mut now = shared.lock();
            if !go_on() {
                continue;
            }
            let news = !matches.is_empty() || page % 64 == 0;
            now.matches.extend(matches);
            on = Some((search, page + 1));
            if page + 1 >= doc.sheets.len() || now.matches.len() >= MOST {
                now.searching = false;
                now.needle = None;
                on = None;
            }
            let news = news || !now.searching;
            drop(now);
            if news {
                shared.tell();
            }
        }
        if shared.lock().over {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::pdf::tests::four;

    #[test]
    fn a_page_that_never_ends_is_left_behind() {
        let shared = Shared::new(Doc::open(&four(false)).unwrap(), Arc::new(|| {}));
        // As if a thread had been at the page for too long.
        let hang = |page: usize| {
            let mut now = shared.lock();
            (now.page, now.drawing) = (page, Instant::now().checked_sub(LONGEST * 2));
            shared.watch(&mut now);
        };
        let draw = |page: usize| {
            let key = Key::page(page, [40, 30]);
            shared.want(vec![key]);
            let from = Instant::now();
            while !shared.is_done() && from.elapsed() < Duration::from_secs(10) {
                thread::sleep(Duration::from_millis(1));
            }
            shared.lock().picture(&key).is_some()
        };
        assert!(draw(0));
        hang(1);
        assert_eq!(shared.lock().failed.get(&1), Some(&TOO_SLOW));
        // Another thread goes on with the others.
        assert!(draw(2) && !draw(1));
        hang(1);
        assert!(draw(3));
        hang(1);
        assert_eq!(shared.lock().failed.len(), 4);
        shared.stop();
    }
}
