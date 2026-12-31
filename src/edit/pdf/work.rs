//! What runs beside the window: writing the changed file to show it, and small pictures of its pages.

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;

use rune::{Pixels, Waker};

use super::draft::Draft;
use crate::details::words;
use crate::edit::lines::{self, Area};
use crate::pdf::{Read, draw, letters};
use crate::system::NAME;

/// Pictures that are kept. Those of a page take about 150 KB.
const MOST: usize = 300;
/// Further ones have left the screen by the time that they are drawn.
const WAITING: usize = 40;

/// A page with more letters of its own is not a scanned one, which can have a stamp or a number.
const SPARSE: usize = 200;
/// The longer side of a page whose text is looked for.
const SHARP: f64 = 2400.0;

/// A look of a page, and the size of its picture.
type Key = (u64, u32, u32);

/// A page of the file and how it is turned, whatever marks it has.
pub type Side = (u32, u8);

#[derive(Default)]
struct Now {
    draft: Option<(u64, Draft)>,
    wanted: Vec<Key>,
    /// `None` for one that could not be drawn.
    drawn: HashMap<Key, Option<Pixels>>,
    /// How many pictures have been drawn, and how many of them were told.
    done: u64,
    told: u64,
    /// The pages whose text is to be found, with their looks and sizes.
    asked: Vec<(Side, Key)>,
    /// The paragraphs of pages, in shares of the page. Empty until they are found, and where there are none.
    found: HashMap<Side, Arc<Vec<Vec<Area>>>>,
    finding: usize,
    recognition_error: Option<String>,
    ready: Option<(u64, Result<Read, String>)>,
    working: bool,
    over: bool,
}

#[derive(Default)]
struct Shared {
    now: Mutex<Now>,
    more: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub struct Worker {
    shared: Arc<Shared>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.shared.lock().over = true;
        self.shared.more.notify_all();
    }
}

/// Retry a failed request once. A successful request with no text is a blank page.
fn recognize(mut attempt: impl FnMut() -> Result<Vec<words::Line>, String>) -> Result<Vec<words::Line>, String> {
    attempt().or_else(|_| attempt())
}

fn work(shared: &Arc<Shared>, waker: &Waker) {
    let mut open: Option<(Read, Vec<u64>)> = None;
    loop {
        let mut now = shared.lock();
        now.working = false;
        while !now.over && now.draft.is_none() && now.wanted.is_empty() && (now.asked.is_empty() || open.is_none()) {
            now = shared.more.wait(now).unwrap_or_else(|e| e.into_inner());
        }
        if now.over {
            return;
        }
        now.working = true;
        // What is on the page comes before small pictures of it.
        if let Some((mark, draft)) = now.draft.take() {
            drop(now);
            let looks = draft.pages.iter().map(|p| p.look).collect();
            let read = draft.write().and_then(|bytes| {
                let two = || Read::new(&bytes).map(|r| r.0).ok_or_else(|| format!("{NAME} can't show this change"));
                Ok((two()?, two()?))
            });
            let shown = read.map(|(a, b)| {
                open = Some((b, looks));
                a
            });
            shared.lock().ready = Some((mark, shown));
        } else if let Some((side, (look, w, h))) = now.asked.pop() {
            now.finding += 1;
            drop(now);
            let page = open.as_ref().and_then(|(read, looks)| Some((read, looks.iter().position(|l| *l == look)?)));
            let rgba = page.map(|(read, i)| if letters(read, i) > SPARSE { None } else { draw(read, i, w, h) });
            match rgba {
                // It takes a second, and the pages on screen don't wait for it.
                Some(Some(rgba)) => {
                    let (shared, waker) = (shared.clone(), waker.clone());
                    thread::spawn(move || {
                        let result = recognize(|| words::on_pixels(&rgba, w, h)).map(|found| {
                            let [w, h] = [f64::from(w), f64::from(h)];
                            let areas = found.into_iter().map(|l| l.at.map(f64::from));
                            let all = lines::blocks(areas.map(|[x, y, wide, high]| [x * w, y * h, wide * w, high * h]).collect());
                            let share = |[x, y, wide, high]: Area| [x / w, y / h, wide / w, high / h];
                            all.into_iter().map(|b| b.into_iter().map(share).collect()).collect()
                        });
                        let mut now = shared.lock();
                        match result {
                            Ok(all) => {
                                now.found.insert(side, Arc::new(all));
                            }
                            Err(why) => now.recognition_error = Some(why),
                        }
                        now.finding -= 1;
                        drop(now);
                        waker();
                    });
                    continue;
                }
                Some(None) => shared.lock().finding -= 1,
                // Its last version is not open yet, so it is asked for again.
                None => {
                    let mut now = shared.lock();
                    if now.draft.is_some() {
                        now.found.remove(&side);
                    }
                    now.finding -= 1;
                }
            }
        } else if let Some(key) = now.wanted.pop() {
            drop(now);
            let (look, w, h) = key;
            let page = open.as_ref().and_then(|(read, looks)| Some((read, looks.iter().position(|l| *l == look)?)));
            // One of a version that is not open yet is asked for again.
            let picture = page.map(|(read, i)| draw(read, i, w, h).map(|rgba| Pixels::from_rgba(w, h, rgba)));
            let mut now = shared.lock();
            if now.drawn.len() > MOST {
                now.drawn.clear();
            }
            if picture.is_some() || now.draft.is_none() {
                now.drawn.insert(key, picture.flatten());
                now.done += 1;
            }
        }
        waker();
    }
}

impl Worker {
    pub fn new(waker: &Waker) -> Worker {
        let shared = Arc::<Shared>::default();
        let (own, waker) = (shared.clone(), waker.clone());
        thread::spawn(move || work(&own, &waker));
        Worker { shared }
    }

    /// Makes a document of a draft, which `ready` has later. Only the last one counts.
    pub fn show(&self, mark: u64, draft: Draft) {
        self.shared.lock().draft = Some((mark, draft));
        self.shared.more.notify_one();
    }

    pub fn ready(&self) -> Option<(u64, Result<Read, String>)> {
        self.shared.lock().ready.take()
    }

    /// The picture of a page, if there is one yet.
    pub fn picture(&self, key: Key) -> Option<Pixels> {
        let mut now = self.shared.lock();
        if let Some(p) = now.drawn.get(&key) {
            return p.clone();
        }
        if !now.wanted.contains(&key) {
            if now.wanted.len() >= WAITING {
                now.wanted.remove(0);
            }
            now.wanted.push(key);
            self.shared.more.notify_one();
        }
        None
    }

    /// The paragraphs of a page that is mostly a picture of text, in shares of the page. They come later, after the first call.
    pub fn paragraphs(&self, side: Side, look: u64, size: [f64; 2]) -> Arc<Vec<Vec<Area>>> {
        let mut now = self.shared.lock();
        if let Some(known) = now.found.get(&side) {
            return known.clone();
        }
        if words::AVAILABLE {
            let by = SHARP / size[0].max(size[1]).max(1.0);
            let [w, h] = size.map(|n| (n * by).round().max(1.0) as u32);
            now.asked.push((side, (look, w, h)));
            now.found.insert(side, Arc::default());
            self.shared.more.notify_one();
        }
        Arc::default()
    }

    pub fn recognition_error(&self) -> Option<String> {
        self.shared.lock().recognition_error.take()
    }

    /// Whether pictures have been drawn since the last call.
    pub fn news(&self) -> bool {
        let mut now = self.shared.lock();
        let new = now.told != now.done;
        now.told = now.done;
        new
    }

    pub fn done(&self) -> u64 {
        self.shared.lock().done
    }

    pub fn is_busy(&self) -> bool {
        let now = self.shared.lock();
        now.working || now.draft.is_some() || !now.wanted.is_empty() || !now.asked.is_empty() || now.finding > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognition_retries_errors_but_accepts_a_blank_page() {
        let mut attempts = [Err("busy".into()), Ok(Vec::new())].into_iter();
        assert!(recognize(|| attempts.next().unwrap()).unwrap().is_empty());
        assert!(recognize(|| Ok(Vec::new())).unwrap().is_empty());
        let mut failures = [Err("busy".into()), Err("failed".into())].into_iter();
        assert_eq!(recognize(|| failures.next().unwrap()).unwrap_err(), "failed");
    }
}
