//! What a player has beyond its buttons: subtitles, sound tracks, chapters, a part that repeats, pictures of the film, and the place
//! where a long one was left. Rarely used, so it is in one menu and on keys.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use rune::{
    Align, ClipboardContent, ClipboardImage, Color, El, FileDialogOptions, Icon, Key, KeyEvent, MediaSource, Player, PlayerState, Span, TextStyle,
    Tx, Waker, col, el, text,
};
use rune_kit::{Button, ButtonVariant, IconButton, IconButtonVariant, Kit, Menu, MenuEntry, MenuItem, MenuState, Placement};

use super::captions::Captions;
use super::film::{self, Film, Kind, Track};
use super::player::{picture_at, with_sound};
use super::subtitles::{self, BOLD, Cue, ITALIC, UNDERLINE};
use super::{Playing, SPEEDS, clock, with};
use crate::State;
use crate::core::Doc;
use crate::load::file_name;
use crate::pane::PaneId;
use crate::settings::{self, side_file};
use crate::system::home;

/// Shorter films start from their beginning.
const LONG: f64 = 600.0;
/// This close to an end, there is nothing to go on with.
const EDGE: f64 = 30.0;
const PLACES: &str = "films.txt";
/// How long a message shows.
const TOLD: f64 = 4.0;

/// What is the same for every film, also after a restart.
#[derive(Clone, Debug, PartialEq)]
pub struct Kept {
    pub volume: f32,
    pub subtitles: bool,
    /// How large they are, where 1 is usual.
    pub size: f32,
    /// Of the subtitles picked last.
    pub language: String,
}

impl Kept {
    fn parse(all: &str) -> Kept {
        let mut out = Kept { volume: 1.0, subtitles: true, size: 1.0, language: String::new() };
        for (key, value) in all.lines().filter_map(|l| l.split_once('=')) {
            match key {
                "volume" => out.volume = value.parse().ok().filter(|v: &f32| v.is_finite()).map_or(1.0, |v| v.clamp(0.0, 1.0)),
                "subtitles" => out.subtitles = value != "false",
                "size" => out.size = value.parse().ok().filter(|v: &f32| v.is_finite()).map_or(1.0, |v| v.clamp(0.5, 2.0)),
                "language" => out.language = value.into(),
                _ => {}
            }
        }
        out
    }

    fn print(&self) -> String {
        format!("volume={}\nsubtitles={}\nsize={}\nlanguage={}\n", self.volume, self.subtitles, self.size, self.language.replace(['\n', '\r'], " "))
    }
}

static KEPT: Mutex<Option<Kept>> = Mutex::new(None);

pub fn kept() -> Kept {
    let read = || Kept::parse(&side_file("player.txt").and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default());
    KEPT.lock().map_or_else(|_| read(), |mut k| k.get_or_insert_with(read).clone())
}

/// Writes shortly after the last change, so that dragging the volume writes once.
pub fn keep(change: impl FnOnce(&mut Kept)) {
    let mut now = kept();
    let before = now.clone();
    change(&mut now);
    if now == before {
        return;
    }
    if let Ok(mut k) = KEPT.lock() {
        *k = Some(now.clone());
    }
    let Some(file) = side_file("player.txt") else { return };
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(300));
        if kept() == now {
            let _ = file.parent().map(std::fs::create_dir_all);
            // Losing a preference is not worth an error on screen.
            let _ = std::fs::write(file, now.print());
        }
    });
}

enum From {
    Track(Track),
    File(PathBuf),
}

/// Subtitles that can be picked.
struct Subs {
    from: From,
    label: String,
    kind: String,
    language: String,
}

impl Subs {
    fn of_file(path: PathBuf, between: &str) -> Subs {
        let name = file_name(&path);
        let language = between.split('.').next().unwrap_or_default().to_owned();
        let label = film::language(between.split('.').next().unwrap_or_default()).filter(|l| l.to_lowercase() != language);
        let kind = crate::viewer::extension(&name);
        Subs { label: label.unwrap_or(name), kind: format!("{} file", kind.to_uppercase()), language, from: From::File(path) }
    }

    fn of_track(t: &Track) -> Subs {
        Subs { label: t.label(), kind: t.codec.clone(), language: t.language.clone(), from: From::Track(t.clone()) }
    }
}

/// What a worker has finished.
enum News {
    Text(u64, Result<Captions, String>),
    Sound(u64, Result<MediaSource, String>),
    Saved(Result<PathBuf, String>),
    Copied(Result<ClipboardImage, String>),
}

pub struct More {
    path: PathBuf,
    doc: Arc<Doc>,
    film: Film,
    subs: Vec<Subs>,
    chosen: Option<usize>,
    generation: u64,
    captions: Option<Captions>,
    /// How much later the subtitles come, in seconds.
    shift: f64,
    /// The track that plays.
    sound: Option<u64>,
    /// The start and end of the part that repeats.
    pub part: [Option<f64>; 2],
    /// A message, and when it goes.
    told: Option<(String, Option<f64>)>,
    send: Sender<News>,
    news: Receiver<News>,
    waker: Waker,
    /// To copy as soon as a window can.
    copy: Option<ClipboardImage>,
    pub menu: MenuState,
    /// Where the film went on, until it moves.
    resumed: Option<f64>,
    /// The place that was written last.
    written: f64,
    /// How high the picture is on screen.
    tall: f32,
}

impl More {
    /// `heard` is the sound track that plays, when the core picked it.
    pub fn new(path: PathBuf, doc: Arc<Doc>, film: Film, beside: Vec<(PathBuf, String)>, heard: Option<u64>, waker: Waker) -> More {
        let mut subs: Vec<Subs> = beside.into_iter().map(|(path, between)| Subs::of_file(path, &between)).collect();
        subs.extend(film.of(Kind::Text).map(Subs::of_track));
        let first = film.of(Kind::Sound).find(|t| t.preferred).or(film.of(Kind::Sound).next()).map(|t| t.id);
        let (send, news) = channel();
        More {
            path,
            doc,
            film,
            subs,
            chosen: None,
            generation: 0,
            captions: None,
            shift: 0.0,
            sound: heard.or(first),
            part: [None; 2],
            told: None,
            send,
            news,
            waker,
            copy: None,
            menu: MenuState::new(),
            resumed: None,
            written: 0.0,
            tall: 400.0,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn work(&self, f: impl FnOnce() -> News + Send + 'static) {
        let (send, waker) = (self.send.clone(), self.waker.clone());
        let run = move || {
            let _ = send.send(f());
            waker();
        };
        // Headless runs draw before a thread would be done.
        if cfg!(feature = "tooling") { run() } else { drop(thread::spawn(run)) }
    }

    /// Shows a message for a moment.
    fn say(&mut self, what: impl Into<String>) {
        self.told = Some((what.into(), None));
        let waker = self.waker.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_secs_f64(TOLD + 0.1));
            waker();
        });
    }

    /// The subtitles to start with: in the language picked last, from a file beside the film, or what the film prefers.
    fn first_text(&self) -> Option<usize> {
        let Kept { subtitles: true, language, .. } = kept() else { return None };
        let shown = |i: &usize| !matches!(&self.subs[*i].from, From::Track(t) if t.words == film::Words::Unknown);
        let find = |suits: &dyn Fn(&Subs) -> bool| (0..self.subs.len()).filter(shown).find(|i| suits(&self.subs[*i]));
        let wanted = film::language(&language);
        let forced = |s: &Subs| matches!(&s.from, From::Track(t) if t.forced);
        let preferred = |s: &Subs| matches!(&s.from, From::Track(t) if t.preferred);
        let only = (self.subs.len() == 1).then_some(0).filter(shown);
        find(&|s| wanted.is_some() && !forced(s) && film::language(&s.language) == wanted)
            .or_else(|| find(&|s| matches!(s.from, From::File(_))))
            .or_else(|| find(&preferred))
            .or(only)
            .or_else(|| find(&|s| film::language(&s.language).as_deref() == Some("English")))
    }

    pub fn has_text(&self) -> bool {
        !self.subs.is_empty()
    }

    pub fn needs_time(&self) -> bool {
        self.chosen.is_some() || self.part[0].is_some()
    }

    /// How long the file says that it is.
    pub fn seconds(&self) -> f64 {
        self.film.seconds
    }

    pub fn chapters(&self) -> &[film::Chapter] {
        &self.film.chapters
    }

    pub fn chapter(&self, time: f64) -> Option<usize> {
        // A seek can land a moment early.
        self.film.chapters.iter().rposition(|c| c.at <= time + 0.05)
    }
}

impl Playing {
    /// Runs once, when the player has its panel.
    pub fn begin(&mut self) {
        let first = self.more.first_text();
        self.show_text(first);
        let place = settings::place_in(PLACES, &self.more.path).map(|p| p as f64);
        if let Some(p) = place.filter(|p| self.is_long() && *p > EDGE && *p < self.seconds() - EDGE) {
            self.go(p);
            (self.more.resumed, self.more.written) = (Some(p), p);
        }
    }

    fn is_long(&self) -> bool {
        !self.clip.is_audio() && self.seconds() >= LONG
    }

    /// Writes where a long film is, at once or when it has gone on for a while.
    pub fn keep_place(&mut self, now: bool) {
        let at = self.clip.time();
        let far = (at - self.more.written).abs();
        if !self.is_long() || self.more.resumed.is_some() || far < 1.0 || !now && far < 10.0 {
            return;
        }
        self.more.written = at;
        let (path, place) = (self.more.path.clone(), if at < EDGE || at > self.seconds() - EDGE { 0.0 } else { at });
        settings::keep_place(PLACES, &path, place as usize);
    }

    // Subtitles.

    fn show_text(&mut self, which: Option<usize>) {
        self.more.chosen = which;
        self.more.captions = None;
        self.more.generation += 1;
        let generation = self.more.generation;
        let wake = self.more.waker.clone();
        let Some(s) = which.and_then(|i| self.more.subs.get(i)) else {
            return;
        };
        match &s.from {
            From::File(path) => {
                let path = path.clone();
                self.more.work(move || News::Text(generation, Captions::file(&path, wake)));
            }
            From::Track(t) => {
                let (doc, t, fonts) = (self.more.doc.clone(), t.clone(), self.more.film.fonts.clone());
                self.more.work(move || News::Text(generation, Captions::embedded(doc.file(), &t, &fonts, wake)));
            }
        }
    }

    fn pick_text(&mut self, which: Option<usize>) {
        self.show_text(which);
        let language = which.and_then(|i| self.more.subs.get(i)).map(|s| s.language.clone());
        keep(|k| {
            k.subtitles = which.is_some();
            if let Some(l) = language {
                k.language = l;
            }
        });
    }

    pub fn toggle_text(&mut self) {
        if self.more.subs.is_empty() {
            return self.more.say("This video has no subtitles.");
        }
        if self.more.chosen.is_some() {
            return self.pick_text(None);
        }
        keep(|k| k.subtitles = true);
        let first = self.more.first_text().unwrap_or(0);
        self.show_text(Some(first));
    }

    pub fn text_is_on(&self) -> bool {
        self.more.chosen.is_some()
    }

    /// Adds a file with subtitles, and shows it.
    pub fn add_text(&mut self, path: PathBuf) {
        let known = self.more.subs.iter().position(|s| matches!(&s.from, From::File(p) if *p == path));
        let i = known.unwrap_or(self.more.subs.len());
        let mut new = Subs::of_file(path.clone(), "");
        new.label = file_name(&path);
        if known.is_some() {
            self.more.subs[i] = new;
        } else {
            self.more.subs.push(new);
        }
        self.show_text(Some(i));
        keep(|k| k.subtitles = true);
    }

    fn shift_text(&mut self, by: f64) {
        self.more.shift = if by == 0.0 { 0.0 } else { ((self.more.shift + by) * 10.0).round() / 10.0 };
        let said = shift_name(self.more.shift);
        self.more.say(said);
    }

    // Sound tracks.

    fn pick_sound(&mut self, id: u64) {
        if self.more.sound == Some(id) {
            return;
        }
        let doc = self.more.doc.clone();
        self.more.work(move || News::Sound(id, with_sound(doc, id)));
    }

    fn next_sound(&mut self) {
        let all: Vec<&Track> = self.more.film.of(Kind::Sound).collect();
        if all.len() < 2 {
            return self.more.say("This file has no other sound track.");
        }
        let at = all.iter().position(|t| Some(t.id) == self.more.sound).map_or(0, |i| (i + 1) % all.len());
        let id = all[at].id;
        self.pick_sound(id);
    }

    /// Goes on with another source of the same film.
    fn swap(&mut self, id: u64, source: MediaSource) {
        let old = &self.clip;
        let new = if old.is_audio() { Player::audio(source.clone()) } else { Player::new(source.clone()) };
        new.set_volume(old.volume());
        new.set_muted(old.muted());
        new.set_rate(old.rate());
        new.set_looping(old.looping());
        new.set_waker(self.waker.clone());
        new.preload();
        new.seek(old.time());
        if old.is_playing() {
            new.play();
        }
        old.pause();
        self.source = source;
        self.clip = new;
        self.more.sound = Some(id);
        let Some(t) = self.more.film.of(Kind::Sound).find(|t| t.id == id) else { return };
        let video = self.codecs.split(", ").next().filter(|_| !self.clip.is_audio()).map(str::to_owned);
        self.codecs = video.into_iter().chain([t.codec.clone()]).collect::<Vec<_>>().join(", ");
        let label = format!("Sound: {}", t.label());
        self.more.say(label);
    }

    // The part that repeats.

    /// Sets the start, then the end, and then plays everything again.
    fn mark_part(&mut self) {
        let now = self.clip.time();
        self.more.part = match self.more.part {
            [None, _] => [Some(now), None],
            [Some(a), None] if (now - a).abs() > 0.05 => [Some(a.min(now)), Some(a.max(now))],
            [Some(a), None] => [Some(a), None],
            _ => [None, None],
        };
        match self.more.part {
            [Some(a), None] => self.more.say(format!("Repeats from {}. Press B again at the end of the part.", clock(a.floor()))),
            [Some(a), Some(b)] => {
                self.go(a);
                self.more.say(format!("Repeats {} to {}", clock(a.floor()), clock(b.floor())));
            }
            _ => self.more.say("Plays everything"),
        }
    }

    fn keep_in_part(&mut self) {
        let [Some(a), Some(b)] = self.more.part else { return };
        let ended = self.clip.state() == PlayerState::Ended;
        if ended || self.clip.is_playing() && self.scrub.is_none() && !self.clip.is_seeking() && self.clip.time() >= b {
            self.go(a);
            if ended {
                self.clip.play();
            }
        }
    }

    // Chapters.

    fn step_chapter(&mut self, by: isize) {
        let time = self.clip.time();
        let Some(now) = self.more.chapter(time) else { return };
        // Back goes to the start of this one first.
        let back = by < 0 && time - self.more.film.chapters[now].at > 3.0;
        let to = if back { now } else { now.saturating_add_signed(by) };
        if let Some(c) = self.more.film.chapters.get(to) {
            self.go(c.at);
        }
    }

    // Pictures of the film.

    fn take_picture(&mut self, save: bool) {
        if self.clip.is_audio() {
            return;
        }
        let at = self.clip.presented_time().unwrap_or_else(|| self.clip.time());
        let (source, path) = (self.source.clone(), self.more.path.clone());
        self.more.work(move || {
            let png = picture_at(source, &path, at);
            if !save {
                return News::Copied(png.and_then(|p| ClipboardImage::from_png(p).ok_or_else(|| "It is too large to copy.".to_owned())));
            }
            let from_archive = crate::archive::origin(&path).is_some();
            let folder = path.parent().filter(|_| !from_archive).map_or_else(|| home().join("Downloads"), Path::to_owned);
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            let name = format!("{stem} {}.{:02}", clock(at.floor()).replace(':', "."), (at.fract() * 100.0) as u32);
            News::Saved(png.and_then(|p| crate::convert::put_new(&folder, &name, "png", &p)))
        });
    }

    /// Takes in what workers have finished. Returns whether anything changed.
    pub fn absorb(&mut self) -> bool {
        self.keep_in_part();
        self.keep_place(!self.clip.is_playing());
        if self.more.resumed.is_some_and(|r| self.clip.is_playing() || (self.clip.time() - r).abs() > 1.0 && !self.clip.is_seeking()) {
            self.more.resumed = None;
        }
        let mut changed = false;
        while let Ok(news) = self.more.news.try_recv() {
            changed = true;
            match news {
                News::Text(g, _) if g != self.more.generation => {}
                News::Text(_, Ok(mut captions)) => {
                    if let Some(notice) = captions.notice.take() {
                        self.more.say(notice);
                    }
                    self.more.captions = Some(captions);
                }
                News::Text(_, Err(why)) => {
                    self.more.chosen = None;
                    self.more.say(why);
                }
                News::Sound(id, Ok(source)) => self.swap(id, source),
                News::Saved(Ok(path)) => self.more.say(format!("Saved as {}", file_name(&path))),
                News::Copied(Ok(image)) => self.more.copy = Some(image),
                News::Sound(_, Err(why)) => self.more.say(why),
                News::Saved(Err(why)) | News::Copied(Err(why)) => self.more.say(format!("There is no picture: {why}")),
            }
        }
        if self.more.captions.as_ref().is_none_or(|c| c.layer.is_none()) {
            return changed;
        }
        let frame = self.video_frame();
        // Use the frame on screen. A reply from the subtitle worker also wakes the
        // window, but should not immediately request another image of the same frame.
        let at = if self.clip.is_playing() && self.scrub.is_none() {
            self.clip.presented_time().unwrap_or_else(|| (self.time() * 60.).floor() / 60.)
        } else {
            self.time()
        };
        let time = at - self.more.shift;
        if let Some(c) = &mut self.more.captions
            && let Some(layer) = &mut c.layer
        {
            match layer.update(time, frame, kept().size) {
                Ok(new) => changed |= new,
                Err(why) => {
                    c.layer = None;
                    if c.text.is_empty() {
                        self.more.chosen = None;
                    }
                    self.more.say(why);
                    changed = true;
                }
            }
        }
        changed
    }

    fn video_frame(&self) -> [f32; 4] {
        let [w, h] = self.room;
        let Some((x, y)) = self.clip.natural_size().filter(|_| self.turned == 0).or(self.info.natural_size) else {
            return [0., 0., w, h];
        };
        let (x, y) = (x.max(1) as f32, y.max(1) as f32);
        let scale = (w / x).min(h / y);
        [(w - x * scale) / 2., (h - y * scale) / 2., x * scale, y * scale]
    }

    pub fn tick_more(&mut self, now: f64, tx: &mut Tx) -> bool {
        let mut changed = false;
        if let Some(image) = self.more.copy.take() {
            tx.copy_rich(ClipboardContent::new("").with_image(image));
            self.more.say("The picture is copied.");
            changed = true;
        }
        match &mut self.more.told {
            Some((_, until @ None)) => *until = Some(now + TOLD),
            Some((_, Some(until))) if now >= *until => {
                self.more.told = None;
                changed = true;
            }
            _ => {}
        }
        changed
    }

    /// The keys that the buttons don't have.
    pub fn more_keys(&mut self, ev: &KeyEvent) -> bool {
        let Key::Text(t) = &ev.key else {
            match ev.key {
                Key::Left if ev.mods.shift => self.skip(-10.0),
                Key::Right if ev.mods.shift => self.skip(10.0),
                Key::PageUp => self.step_chapter(-1),
                Key::PageDown => self.step_chapter(1),
                _ => return false,
            }
            return true;
        };
        match t.as_str() {
            "c" => self.toggle_text(),
            "z" => self.shift_text(-0.1),
            "x" => self.shift_text(0.1),
            "a" => self.next_sound(),
            "b" => self.mark_part(),
            "s" => self.take_picture(true),
            _ => return false,
        }
        true
    }

    // What shows of it.

    /// What goes over the picture: subtitles, a message, and the button that starts a film over.
    pub fn over_picture(&self, id: PaneId, k: &Kit) -> Vec<El> {
        let tall = self.more.tall;
        let mut out = Vec::new();
        let size = (tall * 0.055).clamp(12.0, 52.0) * kept().size;
        let time = self.time() - self.more.shift;
        let mut said = Vec::new();
        if time >= 0.
            && let Some(c) = &self.more.captions
        {
            if let Some(layer) = &c.layer {
                out.extend(layer.view(self.video_frame(), kept().size));
            } else {
                said = subtitles::at(&c.text, time);
            }
        }
        for top in [true, false] {
            let all: Vec<&&Cue> = said.iter().filter(|c| c.top == top).collect();
            if all.is_empty() {
                continue;
            }
            let lines = all.iter().enumerate().map(|(i, c)| words(c, size).key(format!("cue-{i}")));
            let place = col().key(if top { "subtitles-top" } else { "subtitles" }).absolute(0.0, 0.0).w_full().h_full().px(16.0).py(tall * 0.05);
            let place = if top { place.justify_start() } else { place.justify_end() };
            out.push(place.items_center().gap(4.0).clip_rounded(0.0).children(lines));
        }
        if self.more.resumed.is_some() && !self.clip.is_playing() {
            let again = Button::new("Start from the beginning").variant(ButtonVariant::Neutral).on_press(with(id, |p| {
                p.more.resumed = None;
                p.go(0.0);
            }));
            out.push(el().key("again").absolute(12.0, 12.0).child(again.build(k).key("start-over")));
        }
        out.extend(self.more.told.as_ref().map(|(what, _)| {
            let words = text(what.as_str()).font(k.ty.text_small).color(Color::WHITE).wrap().role("status");
            el().key("told").absolute(12.0, 12.0).max_w(420.0).px(10.0).py(6.0).radius(7.0).fill(Color::srgba(0x0000_00b0)).child(words)
        }));
        out
    }

    /// A message for a player without a picture.
    pub fn told(&self, k: &Kit) -> Option<El> {
        let (what, _) = self.more.told.as_ref()?;
        Some(text(what.as_str()).key("told").font(k.ty.text_small).color(k.c.text_muted).wrap().role("status"))
    }

    pub fn picture_is(&mut self, tall: f32) {
        self.more.tall = tall;
    }

    /// The button of the menu, or the menu itself in `layer`.
    pub fn menu_button(&self, id: PaneId, k: &Kit) -> El {
        let button = IconButton::new(&MORE).variant(IconButtonVariant::Ghost).help("More").build(k).key("more");
        self.menu(id).trigger(button).build_trigger(k)
    }

    pub fn menu(&self, id: PaneId) -> Menu {
        let item = |name: &str| MenuItem::new(name);
        let does = |i: MenuItem, f: fn(&mut Playing)| i.on_select(with(id, f));
        let film = !self.clip.is_audio();
        let menu = Menu::new(format!("player-{id}")).label("More").placement(Placement::TopEnd).min_width(230.0).open_state(
            &self.more.menu,
            move |s: &mut State| match s.body_mut::<Playing>(id).is_some() {
                true => &mut s.body_mut::<Playing>(id).expect("just seen").more.menu,
                false => &mut s.no_menu,
            },
        );
        let mut menu = menu;
        if film {
            menu = menu.item(item("Subtitles").submenu_entries(self.text_items(id)));
        }
        let sounds: Vec<&Track> = self.more.film.of(Kind::Sound).collect();
        if sounds.len() > 1 {
            let one = |t: &&Track| {
                let n = t.id;
                let more = format!("{}{}", t.codec, if t.channels > 0 { format!(", {}", super::speakers(t.channels)) } else { String::new() });
                let i = item(&t.label()).key(format!("sound-{n}")).description(more).radio(self.more.sound == Some(n));
                MenuEntry::item(i.on_select(with(id, move |p| p.pick_sound(n))))
            };
            menu = menu.item(item("Sound Track").submenu_entries(sounds.iter().map(one).collect()));
        }
        let chapters = self.more.chapters();
        if !chapters.is_empty() {
            let now = self.more.chapter(self.time());
            let one = |(i, c): (usize, &film::Chapter)| {
                let (at, name) = (c.at, c.name.chars().take(80).collect::<String>());
                let i = item(&name).key(format!("chapter-{i}")).shortcut(clock(at.floor())).radio(now == Some(i));
                MenuEntry::item(i.on_select(with(id, move |p| p.go(at))))
            };
            menu = menu.item(item("Chapters").submenu_entries(chapters.iter().enumerate().map(one).collect()));
        }
        let speeds = SPEEDS.iter().map(|v| {
            let i = item(&format!("{v}×")).key(format!("speed-{v}")).radio((self.clip.rate() - v).abs() < 0.01);
            MenuEntry::item(i.on_select(with(id, move |p| p.clip.set_rate(*v))))
        });
        menu = menu.item(item("Speed").submenu_entries(speeds.collect())).separator();
        let part = match self.more.part {
            [None, _] => "Repeat a Part from Here",
            [_, None] => "Repeat the Part until Here",
            _ => "Stop Repeating the Part",
        };
        menu = menu
            .item(does(item("Repeat").shortcut("L").checked(self.clip.looping()), |p| p.clip.set_looping(!p.clip.looping())))
            .item(does(item(part).key("part").shortcut("B"), Playing::mark_part));
        if film {
            menu = menu
                .separator()
                .item(does(item("Save This Picture").shortcut("S"), |p| p.take_picture(true)))
                .item(does(item("Copy This Picture"), |p| p.take_picture(false)));
        }
        menu
    }

    fn text_items(&self, id: PaneId) -> Vec<MenuEntry> {
        let mut out =
            vec![MenuEntry::item(MenuItem::new("Off").key("text-off").radio(self.more.chosen.is_none()).on_select(with(id, |p| p.pick_text(None))))];
        for (i, s) in self.more.subs.iter().enumerate() {
            let one = MenuItem::new(&s.label).key(format!("text-{i}")).description(&s.kind).radio(self.more.chosen == Some(i));
            out.push(MenuEntry::item(one.on_select(with(id, move |p| p.pick_text(Some(i))))));
        }
        out.push(MenuEntry::Separator);
        out.push(MenuEntry::item(MenuItem::new("Add a File…").key("text-add").on_select_tx(move |s: &mut State, tx: &mut Tx| {
            let folder = s.body::<Playing>(id).and_then(|p| p.more.path.parent().map(Path::to_owned));
            let options = FileDialogOptions { title: "Add Subtitles".into(), directory: folder, ..Default::default() };
            tx.open_file(options, move |s: &mut State, result, _| {
                if let (Ok(Some(path)), Some(p)) = (result, s.body_mut::<Playing>(id)) {
                    p.add_text(path);
                }
            });
        })));
        if self.more.chosen.is_some() {
            let shift =
                |name: &str, key: &str, by: f64| MenuEntry::item(MenuItem::new(name).shortcut(key).on_select(with(id, move |p| p.shift_text(by))));
            out.push(shift("0.1 Seconds Earlier", "Z", -0.1));
            out.push(shift("0.1 Seconds Later", "X", 0.1));
            if self.more.shift != 0.0 {
                out.push(shift("Usual Time", "", 0.0));
            }
            let now = kept().size;
            let sizes = [("Small", 0.75), ("Usual", 1.0), ("Large", 1.35), ("Largest", 1.75)].map(|(name, size)| {
                let one = MenuItem::new(name).key(format!("text-size-{name}")).radio((now - size).abs() < 0.01);
                MenuEntry::item(one.on_select(move |_: &mut State| keep(|k| k.size = size)))
            });
            out.push(MenuEntry::item(MenuItem::new("Size").key("text-size").submenu_entries(sizes.into())));
        }
        out
    }
}

fn shift_name(shift: f64) -> String {
    if shift == 0.0 {
        return "Subtitles at their usual time".into();
    }
    format!("Subtitles {:.1} seconds {}", shift.abs(), if shift < 0.0 { "earlier" } else { "later" })
}

fn words(c: &Cue, size: f32) -> El {
    let spans = c.marks.iter().map(|(at, style)| {
        let mut s = Span::new(at.start, at.end);
        if style & BOLD != 0 {
            s = s.weight(800.0);
        }
        if style & ITALIC != 0 {
            s = s.italic();
        }
        s.underline = (style & UNDERLINE != 0).then_some(Color::WHITE);
        s
    });
    text(c.text.as_str())
        .font(TextStyle::new(size, 600.0))
        .color(Color::WHITE)
        .text_stroke((size * 0.06).max(1.0), Color::BLACK)
        .text_shadow(0.0, 1.0, size * 0.2, Color::BLACK)
        .align(Align::Center)
        .wrap()
        .max_w_full()
        .spans(spans.collect::<Vec<_>>())
}

pub static SUBTITLES: Icon = Icon {
    name: "ab-subtitles",
    view: 16.0,
    body: r#"<rect x="1.8" y="3" width="12.4" height="10" rx="2" stroke="currentColor" stroke-width="1.2" fill="none"/><path d="M4.4 8h2.4M8.6 8h3M4.4 10.4h4M10.2 10.4h1.4" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" fill="none"/>"#,
};
static MORE: Icon = Icon {
    name: "ab-more",
    view: 16.0,
    body: r#"<circle cx="3.5" cy="8" r="1.3" fill="currentColor"/><circle cx="8" cy="8" r="1.3" fill="currentColor"/><circle cx="12.5" cy="8" r="1.3" fill="currentColor"/>"#,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_kept_survives_a_restart() {
        let k = Kept { volume: 0.5, subtitles: false, size: 1.35, language: "fr".into() };
        assert_eq!(Kept::parse(&k.print()), k);
        let odd = Kept::parse("volume=NaN\nsubtitles=what\nx");
        assert_eq!((odd.volume, odd.subtitles), (1.0, true));
        assert_eq!(Kept::parse("volume=7").volume, 1.0);
        assert_eq!((Kept::parse("size=900").size, Kept::parse("size=inf").size), (2.0, 1.0));
    }

    #[test]
    fn a_picture_of_a_film_is_saved_whole() {
        let film = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/clip.mp4");
        let png = picture_at(MediaSource::from(&*film), &film, 0.5).unwrap();
        assert_eq!(ClipboardImage::from_png(png.clone()).unwrap().size(), (320, 180));
        let folder = std::env::temp_dir().join(format!("abplus-shot-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let names = [(); 2].map(|()| file_name(&crate::convert::put_new(&folder, "film 0.00.50", "png", &png).unwrap()));
        assert_eq!(names, ["film 0.00.50.png", "film 0.00.50 2.png"]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn every_kind_of_shift_has_a_name() {
        assert_eq!(shift_name(-0.3), "Subtitles 0.3 seconds earlier");
        assert_eq!(shift_name(0.0), "Subtitles at their usual time");
    }
}
