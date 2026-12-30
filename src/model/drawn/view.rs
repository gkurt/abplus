//! The model in a panel: where it is seen from, and what the mouse does with it. A thread beside the window draws it, and what it has not
//! got to yet is left out when there is something newer.

use std::cell::{RefCell, RefMut};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use rune::{Drag, El, GesturePhase, NativeView, Phase, Pixels, PointerButton, Tx, Waker, WheelEvent, el, row, text};
use rune_kit::Kit;

use super::draw::{Drawing, Look};
use super::scene::Scene;
use super::space::{Mat, Room, V3, add, cross, long, sub, times, unit};
use crate::State;
use crate::pane::PaneId;
use crate::theme::Paint;

/// From the bottom of the view to its top.
const TALL: f32 = 35.0 * std::f32::consts::PI / 180.0;
const START: V3 = [0.8, 0.55, 1.0];
/// How far the model turns for a point of the mouse, and for a key.
const TURN: f32 = 0.0075;
const KEY: f32 = 12.0 * std::f32::consts::PI / 180.0;
/// Going to another view takes this many seconds, and a step closer this many.
const GLIDE: [f64; 2] = [0.35, 0.15];
/// A picture that takes longer is drawn with fewer pixels while the model moves.
const SLOW: f32 = 0.022;
/// For so long after the last turn of the wheel the model counts as moving.
const REST: f64 = 0.15;
const LARGEST: u32 = 8192;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Camera {
    /// What it turns around.
    to: V3,
    around: f32,
    up: f32,
    far: f32,
}

impl Camera {
    /// Towards the viewer.
    fn back(&self) -> V3 {
        [self.up.cos() * self.around.sin(), self.up.sin(), self.up.cos() * self.around.cos()]
    }

    fn above(&self) -> V3 {
        [-self.up.sin() * self.around.sin(), self.up.cos(), -self.up.sin() * self.around.cos()]
    }

    fn eye(&self) -> V3 {
        add(self.to, times(self.back(), self.far))
    }

    fn turn(&mut self, x: f32, y: f32) {
        let most = std::f32::consts::FRAC_PI_2;
        self.around += x;
        self.up = (self.up + y).clamp(-most, most);
    }

    fn between(a: &Camera, b: &Camera, t: f32) -> Camera {
        let mix = |a: f32, b: f32| a + (b - a) * t;
        // The shorter way around.
        let whole = std::f32::consts::TAU;
        let by = (b.around - a.around + whole / 2.0).rem_euclid(whole) - whole / 2.0;
        Camera { to: std::array::from_fn(|i| mix(a.to[i], b.to[i])), around: a.around + by * t, up: mix(a.up, b.up), far: mix(a.far, b.far) }
    }
}

/// Lines on the ground, as far apart as a round number.
fn ground(room: &Room, radius: f32) -> Vec<V3> {
    let (size, middle) = (room.size(), room.middle());
    let span = if size[0].max(size[2]) > 0.0 { size[0].max(size[2]) } else { radius };
    let mut step = 10f32.powf((span / 4.0).log10().floor());
    if span / step > 20.0 {
        step *= 5.0;
    } else if span / step > 10.0 {
        step *= 2.0;
    }
    let half = (span * 0.9 / step).ceil().min(100.0) as i32;
    let (x, z) = ((middle[0] / step).round() * step, (middle[2] / step).round() * step);
    let (reach, y) = (half as f32 * step, room.low[1] - radius * 0.001);
    let line = |i: i32| {
        let by = i as f32 * step;
        [[x + by, y, z - reach], [x + by, y, z + reach], [x - reach, y, z + by], [x + reach, y, z + by]]
    };
    (-half..=half).flat_map(line).collect()
}

#[derive(Default)]
struct Asked {
    look: Option<(Look, bool)>,
    ground: Option<Vec<V3>>,
    busy: bool,
    over: bool,
    trouble: Option<String>,
}

struct Shared {
    now: Mutex<Asked>,
    more: Condvar,
    /// How often there has been something new to show.
    news: AtomicU64,
    pixels: Pixels,
    waker: Waker,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Asked> {
        self.now.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn fail(&self, why: String) {
        let mut now = self.lock();
        now.trouble = Some(why);
        now.busy = false;
        drop(now);
        self.news.fetch_add(1, Ordering::Relaxed);
        self.more.notify_all();
        (self.waker)();
    }

    fn work(&self, scene: Scene) {
        let stopped = || "The graphics card stopped while drawing this model".to_owned();
        let made = catch_unwind(AssertUnwindSafe(|| Drawing::new(scene))).unwrap_or_else(|_| Err(stopped()));
        let mut drawing = match made {
            Ok(d) => d,
            Err(why) => return self.fail(why),
        };
        // Seconds for a million pixels, of a whole model and of a rough one.
        let mut costs = [0.0f32; 2];
        loop {
            let (mut look, moving, ground) = {
                let mut now = self.lock();
                now.busy = false;
                self.more.notify_all();
                while !now.over && now.look.is_none() {
                    now = self.more.wait(now).unwrap_or_else(|e| e.into_inner());
                }
                let Some((look, moving)) = now.look.take().filter(|_| !now.over) else { return };
                now.busy = true;
                (look, moving, now.ground.take())
            };
            let area = |s: [u32; 2]| s[0] as f32 * s[1] as f32 / 1e6;
            let rough = moving && costs[0] * area(look.size) > SLOW * 1.5;
            let whole = costs[usize::from(rough)] * area(look.size);
            if moving && whole > SLOW {
                let by = (SLOW / whole).sqrt().max(0.4);
                look.size = look.size.map(|s| ((s as f32 * by) as u32).max(1));
                look.dots *= by;
            }
            let from = Instant::now();
            let drawn = catch_unwind(AssertUnwindSafe(|| {
                if let Some(lines) = ground {
                    drawing.ground(&lines);
                }
                drawing.draw(&look, rough)
            }));
            let Ok(rgba) = drawn.map_err(|_| ()).and_then(|r| if r.is_empty() { Err(()) } else { Ok(r) }) else {
                return self.fail(stopped());
            };
            costs[usize::from(rough)] = from.elapsed().as_secs_f32() / area(look.size).max(0.01);
            self.pixels.set(look.size[0], look.size[1], rgba);
            self.news.fetch_add(1, Ordering::Relaxed);
            (self.waker)();
        }
    }
}

pub struct View {
    now: RefCell<Sight>,
    shared: Arc<Shared>,
}

struct Sight {
    /// The box around the model as it is in the file, and when its third axis is up.
    rooms: [Room; 2],
    third: bool,
    size: [f32; 2],
    dots: f32,
    camera: Camera,
    /// Where it is going, from where, and when it began and how long it takes.
    glide: Option<(Camera, Camera, f64, f64)>,
    /// How fast it goes on turning.
    spin: [f32; 2],
    dragging: Option<[f32; 2]>,
    /// It counts as moving until then.
    until: f64,
    clock: f64,
    lengths: Vec<f32>,
    clip: usize,
    time: f32,
    playing: bool,
    on: bool,
    paint: Paint,
    ground: bool,
    edges: i32,
    asked: Option<(Look, bool)>,
    news: u64,
    begun: bool,
}

impl Drop for View {
    fn drop(&mut self) {
        self.shared.lock().over = true;
        self.shared.more.notify_all();
    }
}

impl Sight {
    fn room(&self) -> &Room {
        &self.rooms[usize::from(self.third)]
    }

    fn radius(&self) -> f32 {
        (long(self.room().size()) / 2.0).max(1e-6)
    }

    /// All of the model, seen from a direction.
    fn whole(&self, from: V3) -> Camera {
        let [x, y, z] = unit(from);
        let mut far = self.radius() / (TALL / 2.0).sin() * 1.05;
        let narrow = self.size[0] / self.size[1].max(1.0);
        if narrow < 1.0 && narrow > 0.1 {
            far /= narrow;
        }
        Camera { to: self.room().middle(), around: x.atan2(z), up: y.asin(), far }
    }

    fn go(&mut self, to: Camera, seconds: f64) {
        self.spin = [0.0; 2];
        self.glide = Some((self.camera, to, self.clock, seconds));
    }

    /// Closer, or away. Not into the model's middle, nor so far that it is a dot.
    fn zoomed(&self, by: f32) -> Camera {
        let c = self.glide.map_or(self.camera, |g| g.1);
        Camera { far: (c.far * by).clamp(self.radius() * 0.01, self.radius() * 200.0), ..c }
    }

    fn pan(&mut self, dx: f32, dy: f32) {
        let c = &mut self.camera;
        let by = 2.0 * c.far * (TALL / 2.0).tan() / self.size[1].max(1.0);
        let right = cross(c.above(), c.back());
        c.to = add(c.to, add(times(right, -dx * by), times(c.above(), dy * by)));
    }

    fn is_moving(&self) -> bool {
        self.dragging.is_some() || self.glide.is_some() || self.spin != [0.0; 2] || self.clock < self.until || self.playing && self.on
    }

    fn look(&self) -> Look {
        let size = self.size.map(|s| ((s * self.dots).round() as u32).clamp(1, LARGEST));
        let (eye, radius) = (self.camera.eye(), self.radius());
        // The ground goes on for a while around the model.
        let far = long(sub(eye, self.room().middle())) + radius * 4.0;
        let near = (long(sub(eye, self.room().middle())) - radius * 4.0).max(far / 5000.0);
        let screen = Mat::perspective(TALL, size[0] as f32 / size[1] as f32, near, far);
        let view = screen.after(&Mat::look(eye, self.camera.to, self.camera.above()));
        let line = if self.paint.dark { 1.0 } else { 0.0 };
        let some = |a: f32| [line, line, line, a];
        Look {
            eye,
            view,
            turn: if self.third { Mat::upright() } else { Mat::ONE },
            size,
            dots: self.dots,
            back: self.paint.desk_or([0.93, 0.935, 0.95, 1.0], [0.10, 0.105, 0.12, 1.0]),
            ink: some(if self.edges > 1 { 0.75 } else { 0.45 }),
            grid: some(match (self.ground, self.paint.dark) {
                (false, _) => 0.0,
                (_, true) => 0.16,
                _ => 0.13,
            }),
            edges: self.edges,
            clip: self.lengths.get(self.clip).map(|_| (self.clip, self.time)),
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn with(s: &mut State, id: PaneId, f: impl FnOnce(&View)) {
    if let Some(v) = crate::model::view_of(s, id) {
        f(v);
    }
}

#[cfg(target_os = "macos")]
fn with(_: &mut State, _: PaneId, _: impl FnOnce(&View)) {}

impl View {
    pub fn new(_: &NativeView, scene: Scene, waker: Waker) -> Option<View> {
        let places = scene.places(None);
        let rooms = [Mat::ONE, Mat::upright()].map(|turn| scene.room(&places, &turn));
        let lengths = scene.clips.iter().map(|c| c.length).collect();
        let shared = Arc::new(Shared { now: Mutex::default(), more: Condvar::new(), news: AtomicU64::new(0), pixels: Pixels::new(), waker });
        let own = shared.clone();
        thread::Builder::new().name("model".into()).spawn(move || own.work(scene)).ok()?;
        let camera = Camera { to: [0.0; 3], around: 0.0, up: 0.0, far: 1.0 };
        let now = Sight {
            rooms,
            third: false,
            size: [0.0; 2],
            dots: 1.0,
            camera,
            glide: None,
            spin: [0.0; 2],
            dragging: None,
            until: 0.0,
            clock: 0.0,
            lengths,
            clip: 0,
            time: 0.0,
            playing: false,
            on: true,
            paint: Paint::default(),
            ground: true,
            edges: 0,
            asked: None,
            news: 0,
            begun: false,
        };
        Some(View { now: RefCell::new(now), shared })
    }

    fn sight(&self) -> RefMut<'_, Sight> {
        self.now.borrow_mut()
    }

    /// Stands the model on its feet, which are at the bottom of its second or its third axis.
    pub fn stand(&self, third: bool, _dark: bool) {
        let mut s = self.sight();
        s.third = third;
        s.begun = false;
        self.shared.lock().ground = Some(ground(s.room(), s.radius()));
    }

    pub fn show(&self, on: bool, paint: Paint, ground: bool, edges: i32) {
        let mut s = self.sight();
        (s.on, s.paint, s.ground, s.edges) = (on, paint, ground, edges);
    }

    pub fn play(&self, clip: i32, play: bool) {
        let mut s = self.sight();
        if s.clip != clip as usize {
            (s.clip, s.time) = (clip as usize, 0.0);
        }
        s.playing = play;
    }

    /// `h` goes back to the start. `f`, `b`, `l`, `r` and `t` look from the front, back, left, right and top. `+` and `-` go closer and
    /// away, and `<`, `>`, `^` and `v` turn it.
    pub fn command(&self, key: char) {
        let mut s = self.sight();
        let from = match key {
            'h' => START,
            'f' => [0.0, 0.0, 1.0],
            'b' => [0.0, 0.0, -1.0],
            'l' => [-1.0, 0.0, 0.0],
            'r' => [1.0, 0.0, 0.0],
            't' => [0.0, 1.0, 0.0],
            '+' | '-' => {
                let to = s.zoomed(if key == '+' { 0.8 } else { 1.25 });
                return s.go(to, GLIDE[1]);
            }
            _ => {
                let mut to = s.glide.map_or(s.camera, |g| g.1);
                match key {
                    '<' => to.turn(KEY, 0.0),
                    '>' => to.turn(-KEY, 0.0),
                    '^' => to.turn(0.0, KEY),
                    _ => to.turn(0.0, -KEY),
                }
                return s.go(to, GLIDE[1]);
            }
        };
        let to = s.whole(from);
        s.go(to, GLIDE[0]);
    }

    /// Runs before each frame.
    pub fn frame(&self, now: f64, tx: &mut Tx) -> bool {
        let mut s = self.sight();
        let past = (now - s.clock).clamp(0.0, 0.1) as f32;
        s.clock = now;
        s.dots = tx.scale().clamp(0.5, 8.0);
        let moving = s.is_moving();
        if let Some((from, to, start, seconds)) = s.glide {
            let t = ((now - start) / seconds).clamp(0.0, 1.0) as f32;
            s.camera = Camera::between(&from, &to, t * t * (3.0 - 2.0 * t));
            if t >= 1.0 {
                s.glide = None;
            }
        }
        if s.dragging.is_none() && s.spin != [0.0; 2] {
            let [x, y] = s.spin.map(|v| v * past);
            s.camera.turn(x, y);
            let left = (-past * 5.0).exp();
            s.spin = s.spin.map(|v| v * left);
            if s.spin[0].hypot(s.spin[1]) < 0.05 {
                s.spin = [0.0; 2];
            }
        }
        if s.playing && s.on {
            let long = s.lengths.get(s.clip).copied().unwrap_or(1.0).max(1e-3);
            s.time = (s.time + past) % long;
        }
        if s.on && moving {
            tx.wake_at(now);
        }
        // The last picture is drawn as fine as it gets once nothing moves.
        s.on && (moving || s.asked.as_ref().is_some_and(|a| a.1))
    }

    /// Goes up with each new picture.
    pub fn news(&self) -> u64 {
        self.shared.news.load(Ordering::Relaxed)
    }

    /// Runs without a window don't take real time, so they wait for the picture.
    pub fn wait(&self) {
        let from = Instant::now();
        let mut now = self.shared.lock();
        while (now.busy || now.look.is_some()) && now.trouble.is_none() && from.elapsed() < Duration::from_secs(60) {
            now = self.shared.more.wait_timeout(now, Duration::from_millis(50)).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    fn ask(&self, s: &mut Sight) {
        if s.size[0] < 1.0 || s.size[1] < 1.0 || !s.on {
            return;
        }
        if !s.begun {
            s.begun = true;
            s.glide = None;
            s.camera = s.whole(START);
        }
        let now = (s.look(), s.is_moving());
        if s.asked != Some(now) {
            s.asked = Some(now);
            self.shared.lock().look = Some(now);
            self.shared.more.notify_all();
        }
    }

    /// Puts the model in `el`, which fills the panel.
    pub fn under(&self, el_: El, _: &NativeView, id: PaneId, k: &Kit) -> El {
        let mut s = self.sight();
        self.ask(&mut s);
        s.news = self.news();
        let sized = move |s: &mut State, r: [f32; 4], tx: &mut Tx| {
            with(s, id, |v| {
                let mut s = v.sight();
                if s.size != [r[2], r[3]] {
                    s.size = [r[2], r[3]];
                    tx.wake_at(0.0);
                }
            });
        };
        let trouble = self.shared.lock().trouble.clone();
        let picture = el().key("model-picture").absolute(0.0, 0.0).w_full().h_full().instant_changes();
        let picture = match trouble {
            Some(why) => picture.child(row().w_full().h_full().px(24.0).center().child(text(why).font(k.ty.ui).color(k.c.text_muted).wrap())),
            None if s.news > 0 => picture.pixels(&self.shared.pixels),
            None => picture,
        };
        el_.clip_rounded(0.0).on_layout_tx(sized).child(picture).child(glass(id))
    }
}

/// What the mouse does.
fn glass(id: PaneId) -> El {
    el().key("model-glass")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .pointer_buttons([PointerButton::Secondary, PointerButton::Middle])
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
            if d.phase == Phase::Down {
                let w = s.window_of(tx.window_key());
                s.use_pane(w, id);
            }
            let (moves, twice) = (tx.button() != PointerButton::Primary || tx.mods().shift, d.phase == Phase::Down && d.clicks == 2);
            with(s, id, |v| {
                if twice {
                    v.command('h');
                }
                v.drag(d, moves);
            });
        })
        .on_wheel(move |s: &mut State, ev: WheelEvent, _| {
            with(s, id, |v| {
                let mut s = v.sight();
                let by = if ev.precise { 1.0 / 300.0 } else { 1.0 / 600.0 };
                (s.camera, s.glide) = (s.zoomed((-ev.dy * by).clamp(-1.0, 1.0).exp()), None);
                s.until = s.clock + REST;
            });
            true
        })
        .on_magnify(move |s: &mut State, ev, _| {
            if ev.phase != GesturePhase::Ended {
                with(s, id, |v| {
                    let mut s = v.sight();
                    (s.camera, s.glide) = (s.zoomed(1.0 / (1.0 + ev.delta).max(0.1)), None);
                    s.until = s.clock + REST;
                });
            }
            true
        })
}

impl View {
    fn drag(&self, d: &Drag, moves: bool) {
        let mut s = self.sight();
        match d.phase {
            Phase::Down => {
                s.spin = [0.0; 2];
                if d.clicks < 2 {
                    s.glide = None;
                }
                s.dragging = Some([0.0; 2]);
            }
            Phase::Move => {
                let Some([x, y]) = s.dragging.replace([d.dx, d.dy]) else { return };
                let (x, y) = (d.dx - x, d.dy - y);
                if x == 0.0 && y == 0.0 {
                    return;
                }
                s.glide = None;
                if moves {
                    s.pan(x, y);
                } else {
                    s.camera.turn(-x * TURN, y * TURN);
                }
            }
            Phase::Up => {
                s.dragging = None;
                if !moves && !d.cancelled() {
                    s.spin = [-d.velocity[0] * TURN, d.velocity[1] * TURN].map(|v| v.clamp(-12.0, 12.0));
                }
                s.until = s.clock + 0.05;
            }
        }
    }
}

/// A picture of a scene that fits in a square, without anything behind it.
pub fn small(scene: Scene, side: u32) -> Option<Vec<u8>> {
    let third = !scene.upright;
    let turn = if third { Mat::upright() } else { Mat::ONE };
    let room = scene.room(&scene.places(None), &turn);
    let radius = (long(room.size()) / 2.0).max(1e-6);
    let up = unit(START)[1].asin();
    let camera = Camera { to: room.middle(), around: START[0].atan2(START[2]), up, far: radius / (TALL / 2.0).sin() };
    let eye = camera.eye();
    let screen = Mat::perspective(TALL, 1.0, camera.far - radius * 1.1, camera.far + radius * 1.1);
    let look = Look {
        eye,
        view: screen.after(&Mat::look(eye, camera.to, camera.above())),
        turn,
        size: [side; 2],
        dots: 1.0,
        back: [0.0; 4],
        ink: [0.0; 4],
        grid: [0.0; 4],
        edges: 0,
        clip: None,
    };
    let mut rgba = catch_unwind(AssertUnwindSafe(|| Drawing::new(scene).map(|mut d| d.draw(&look, false)))).ok()?.ok()?;
    if rgba.len() != (side * side * 4) as usize {
        return None;
    }
    for p in rgba.as_chunks_mut::<4>().0.iter_mut().filter(|p| p[3] > 0 && p[3] < 255) {
        let a = u32::from(p[3]);
        (0..3).for_each(|i| p[i] = (u32::from(p[i]) * 255 / a).min(255) as u8);
    }
    Some(rgba)
}

#[cfg(test)]
impl View {
    pub fn sized(&self, w: f32, h: f32) {
        self.sight().size = [w, h];
    }

    /// The picture that the panel would show now.
    pub fn picture(&self) -> Result<(u32, u32, Vec<u8>), String> {
        self.ask(&mut self.sight());
        self.wait();
        match &self.shared.lock().trouble {
            Some(why) => Err(why.clone()),
            None => self.shared.pixels.to_rgba().ok_or("no picture".into()),
        }
    }

    pub fn drags(&self, x: f32, y: f32) {
        self.sight().camera.turn(-x * TURN, y * TURN);
    }

    /// Whether it counts as moving, however long nothing happens.
    pub fn moves(&self, on: bool) {
        self.sight().until = if on { f64::INFINITY } else { 0.0 };
    }

    /// Shows its animation at a time.
    pub fn at(&self, time: f32) {
        self.sight().time = time;
    }
}
