//! What is drawn over the pages, and what the mouse does there. The view under it shows the file as it is, and takes no mouse itself.

use std::collections::BTreeSet;
use std::sync::Arc;

use rune::{
    Cursor, Drag, El, Family, FileDialogOptions, GesturePhase, Key, KeyEvent, Phase, Shape, TextEdit, TextStyle, Tx, WheelEvent, col, el, row, text,
    text_input,
};
use rune_kit::{Button, ButtonVariant, IconButton, IconButtonVariant, Kit, Menu, MenuItem};

use super::draft::Draft;
use super::font::FACE;
use super::forms::{Control, Field};
use super::marks::{Area, Colour, Kind, Look, Mark, Point, Sight, around, corners, head};
use super::pages::Picture;
use super::{Editor, Tool, icons, on, with};
use crate::State;
use crate::edit::lines;
use crate::edit::tools::{BAR, LETTERS};
use crate::pane::PaneId;
use crate::pdf::{Line, Place};
use crate::view::Tone;

/// The side of a handle that gives a mark another size.
const HANDLE: f64 = 10.0;
/// The least room between two handles of a side.
const APART: f64 = 28.0;
/// How far from a mark a click still counts, in points of the screen.
const NEAR: f64 = 3.0;
/// Options that a menu shows.
const OPTIONS: usize = 300;
/// The width of a new note's card.
const CARD: f32 = 240.0;
/// Space around pages where there is no view.
const GAP: f64 = 8.0;

/// What the mouse is doing, from when it goes down.
pub enum Gesture {
    Text {
        from: (usize, Point),
        clicks: u32,
        tap: Option<usize>,
        /// The paragraph, on a page that is mostly a picture of text.
        found: Option<usize>,
    },
    Draw {
        page: usize,
        points: Vec<Point>,
    },
    Move {
        page: usize,
        index: usize,
        area: Area,
        by: Point,
    },
    Size {
        page: usize,
        mark: Box<Mark>,
        grip: Grip,
        to: Pulled,
    },
    /// The marks that go when the mouse is let go.
    Delete {
        page: usize,
        gone: BTreeSet<usize>,
    },
    /// A picture is asked for when the mouse is let go.
    Ask {
        page: usize,
        at: Point,
    },
}

/// Where a mark is pulled: a side or corner of its frame, with -1 for left and top and 1 for right and bottom, or one end of a line.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Grip {
    Side(i8, i8),
    End(usize),
}

/// What a mark becomes: another area for its picture, or another look.
#[derive(Clone, PartialEq, Debug)]
pub enum Pulled {
    Area(Area),
    Look(Look),
}

/// A mark that is drawn here until the view shows it.
pub enum Drawn {
    Lines(Vec<(usize, Area)>, Kind, Colour),
    Shape { page: usize, look: Look },
}

pub enum What {
    Text,
    Note,
    Mark(Mark),
    Field(Field),
}

/// Text that is being typed on a page.
pub struct Writing {
    pub page: usize,
    area: Area,
    pub edit: TextEdit,
    what: What,
    pub size: f64,
    pub colour: Colour,
}

/// The width of a highlighter's line, as drawz has it.
fn broad(size: f64) -> f64 {
    (size * 4.0).max(18.0)
}

impl Writing {
    /// It becomes a new mark, and so has the colour and size of the next one.
    pub fn is_new(&self) -> bool {
        matches!(self.what, What::Text | What::Note)
    }

    pub fn changed(&self) -> bool {
        let was = match &self.what {
            What::Text | What::Note => "",
            What::Mark(m) => &m.text,
            What::Field(f) => &f.value,
        };
        &*self.edit.text != was
    }
}

/// How far a point is from a line through `points`.
fn away(points: &[Point], at: Point) -> f64 {
    let to = |a: Point, b: Point| {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let t = (((at[0] - a[0]) * dx + (at[1] - a[1]) * dy) / (dx * dx + dy * dy).max(1e-9)).clamp(0.0, 1.0);
        (a[0] + t * dx - at[0]).hypot(a[1] + t * dy - at[1])
    };
    let one = points.first().map_or(f64::INFINITY, |p| to(*p, *p));
    points.windows(2).map(|w| to(w[0], w[1])).fold(one, f64::min)
}

impl Mark {
    /// Whether a point is on the mark. An arrow across a page leaves most of its rectangle free.
    fn hit(&self, at: Point, slack: f64) -> bool {
        match &self.look {
            Some(l) if matches!(l.kind, Kind::Ink | Kind::Marker | Kind::Line | Kind::Arrow) => {
                l.lines.iter().any(|line| away(line, at) <= l.width / 2.0 + slack)
            }
            Some(l) if matches!(l.kind, Kind::Highlight | Kind::Underline | Kind::Strike) => l.lines.iter().any(|q| holds(around(q), at, slack)),
            _ => holds(self.area, at, slack),
        }
    }

    /// Whether a point is inside the mark's line, where a drag selects the text that is there until the mark is in use.
    fn is_open(&self, at: Point, slack: f64) -> bool {
        match self.kind {
            Kind::Highlight | Kind::Underline | Kind::Strike => true,
            Kind::Box | Kind::Ellipse => {
                let edge = self.look.as_ref().map_or(1.0, |l| l.width) + slack;
                let [x, y, w, h] = self.area;
                self.look.as_ref().is_none_or(|l| l.fill.is_none()) && holds([x + edge, y + edge, w - 2.0 * edge, h - 2.0 * edge], at, 0.0)
            }
            _ => false,
        }
    }

    /// The area that the handles are on.
    fn frame(&self) -> Area {
        self.look.as_ref().map_or(self.area, Look::frame)
    }

    /// The handles, and where they are. `apart` is the least room between two.
    fn grips(&self, apart: f64) -> Vec<(Grip, Point)> {
        let [x, y, w, h] = self.frame();
        let all = |sides: bool| {
            let mut out = Vec::new();
            for (a, b) in [(-1, -1), (0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0)] {
                if (a == 0 && (!sides || w < 2.0 * apart)) || (b == 0 && (!sides || h < 2.0 * apart)) {
                    continue;
                }
                out.push((Grip::Side(a, b), [x + w * f64::from(a + 1) / 2.0, y + h * f64::from(b + 1) / 2.0]));
            }
            out
        };
        match (&self.look, self.kind) {
            _ if !self.free => Vec::new(),
            (_, Kind::Picture) | (Some(_), Kind::Text) => all(false),
            (Some(_), Kind::Box | Kind::Ellipse | Kind::Ink | Kind::Marker) => all(true),
            (Some(l), Kind::Line | Kind::Arrow) => l.two().iter().flatten().enumerate().map(|(i, p)| (Grip::End(i), *p)).collect(),
            _ => Vec::new(),
        }
    }

    /// The mark after one of its handles was pulled. `even` keeps the shape, or holds a line straight.
    fn pulled(&self, grip: Grip, by: Point, even: bool) -> Pulled {
        let from = self.frame();
        let Grip::Side(a, b) = grip else {
            let Some(mut look) = self.look.clone() else { return Pulled::Area(from) };
            if let (Grip::End(i), Some(mut ends)) = (grip, look.two()) {
                ends[i] = [ends[i][0] + by[0], ends[i][1] + by[1]];
                if even {
                    ends[i] = straight(ends[1 - i], ends[i], false);
                }
                look.lines = vec![ends.to_vec()];
            }
            return Pulled::Look(look);
        };
        let whole = matches!(self.kind, Kind::Picture | Kind::Text);
        let least = if whole { 8.0 } else { 1.0 };
        let (a, b) = (f64::from(a), f64::from(b));
        let mut size = [(from[2] + a * by[0]).max(least), (from[3] + b * by[1]).max(least)];
        if whole || (even && a != 0.0 && b != 0.0) {
            let grown = (size[0] / from[2].max(0.1)).max(size[1] / from[3].max(0.1)).max(least / from[2].min(from[3]).max(0.1));
            size = [from[2] * grown, from[3] * grown];
        }
        let place = |i: usize, side: f64| if side < 0.0 { from[i] + from[i + 2] - size[i] } else { from[i] };
        let to = [place(0, a), place(1, b), size[0], size[1]];
        match &self.look {
            Some(l) if self.kind == Kind::Text => {
                let width = (l.width * to[3] / from[3].max(0.1)).clamp(3.0, 400.0);
                Pulled::Look(Look { width, lines: vec![corners(to)], ..l.clone() })
            }
            Some(l) => Pulled::Look(l.fitted(from, to)),
            None => Pulled::Area(to),
        }
    }
}

fn holds([x, y, w, h]: Area, [px, py]: Point, slack: f64) -> bool {
    px >= x - slack && py >= y - slack && px <= x + w + slack && py <= y + h + slack
}

fn colour([r, g, b]: Colour) -> rune::Color {
    let byte = |v: f64| (v * 255.0).round() as u32;
    rune::Color::srgb(byte(r) << 16 | byte(g) << 8 | byte(b))
}

fn over([x, y, w, h]: Area) -> [f32; 4] {
    [x as f32, y as f32, w as f32, h as f32]
}

/// The outline of an area.
fn outline(s: Shape, [x, y, w, h]: Area, width: f32, ink: rune::Color) -> Shape {
    let [x, y, w, h] = over([x, y, w, h]);
    s.stroke(vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h], [x, y]], width, ink)
}

impl Editor {
    /// Without a window system the pages are pictures under each other, as wide as the panel.
    pub fn plain_places(&mut self) -> Vec<Place> {
        let (wide, high) = (f64::from(self.area[2]) - 2.0 * GAP, f64::from(self.area[3]));
        if wide < 1.0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        self.top = self.top.max(0.0);
        let mut y = f64::from(BAR) + GAP - self.top;
        for page in 0..self.draft.pages.len() {
            let [w, h] = self.draft.size(page);
            let h = wide * h / w;
            if y + h > 0.0 && y < high {
                out.push(Place { page: page as i32, x: GAP, y, w: wide, h });
            }
            y += h + GAP;
            if y > high {
                break;
            }
        }
        out
    }

    /// The pages in view, with how large a point is.
    fn frames(&self) -> impl Iterator<Item = (usize, Place, f64)> + '_ {
        // For a moment the view can show pages that are gone.
        self.places.iter().filter(|p| (p.page as usize) < self.draft.pages.len()).map(|p| {
            let page = p.page as usize;
            (page, *p, p.w / self.draft.size(page)[0].max(1.0))
        })
    }

    fn frame(&self, page: usize) -> Option<(Place, f64)> {
        self.frames().find(|f| f.0 == page).map(|(_, p, zoom)| (p, zoom))
    }

    fn sight(&self, page: usize) -> Sight {
        self.draft.sight(&self.draft.page(page))
    }

    /// The page at a point of the canvas, and the point on it.
    fn find(&self, x: f32, y: f32) -> Option<(usize, Point)> {
        let at = [f64::from(x), f64::from(y)];
        self.frames()
            .find(|(_, p, _)| holds([p.x, p.y, p.w, p.h], at, 0.0))
            .map(|(page, p, zoom)| (page, [(at[0] - p.x) / zoom, (at[1] - p.y) / zoom]))
    }

    /// The point on a page, which stays on it.
    fn on_page(&self, page: usize, x: f32, y: f32) -> Option<Point> {
        let (p, zoom) = self.frame(page)?;
        let [w, h] = self.draft.size(page);
        Some([((f64::from(x) - p.x) / zoom).clamp(0.0, w), ((f64::from(y) - p.y) / zoom).clamp(0.0, h)])
    }

    /// The page nearest to a point, for text that is selected across pages.
    fn nearest(&self, x: f32, y: f32) -> Option<(usize, Point)> {
        let away = |p: &Place| (p.y - f64::from(y)).max(f64::from(y) - p.y - p.h).max(0.0);
        let page = self.frames().min_by(|a, b| away(&a.1).total_cmp(&away(&b.1)))?.0;
        Some((page, self.on_page(page, x, y)?))
    }

    /// The answer is a place where a picture is to go.
    fn drag(&mut self, d: &Drag) -> Option<(usize, Point)> {
        if self.task.is_some() {
            return None;
        }
        match d.phase {
            Phase::Down => self.press(d),
            Phase::Move => self.pull(d),
            Phase::Up if d.cancelled() => {
                self.gesture = None;
                self.unselect();
            }
            Phase::Up => {
                self.pull(d);
                if let Some(Gesture::Ask { page, at }) = self.gesture {
                    self.gesture = None;
                    return Some((page, at));
                }
                self.release();
            }
        }
        None
    }

    /// The points of a page that a line of the chosen size covers, which is the same part of it as of a picture.
    pub fn unit(&self, page: usize) -> f64 {
        self.draft.size(page)[0] / 1000.0
    }

    fn mark_at(&self, page: usize, index: usize) -> Option<Mark> {
        self.known(page).0.iter().find(|m| m.index == index).cloned()
    }

    /// The mark in use, with its page.
    pub fn used(&self) -> Option<(usize, Mark)> {
        let (page, index) = self.picked.filter(|p| p.0 < self.draft.pages.len())?;
        Some((page, self.mark_at(page, index)?))
    }

    fn press(&mut self, d: &Drag) {
        self.folding = None;
        // A press beside text that is being written ends that, and does nothing else.
        if self.writing.is_some() {
            return self.finish();
        }
        self.unselect();
        let used = self.used();
        let quiet = std::mem::take(&mut self.quiet);
        let was = self.picked.take();
        let Some((page, at)) = self.find(d.x, d.y) else { return };
        let zoom = self.frame(page).map_or(1.0, |f| f.1);
        let near = NEAR / zoom;
        let known = self.known(page);
        // The mark in use answers to every tool that doesn't draw by hand.
        if !matches!(self.tool, Tool::Mark(Kind::Ink | Kind::Marker) | Tool::Deleter | Tool::Sign)
            && let Some((_, m)) = used.filter(|u| u.0 == page && u.1.free)
        {
            let grips = m.grips(APART / zoom);
            if let Some((grip, _)) = grips.into_iter().find(|(_, p)| holds([p[0], p[1], 0.0, 0.0], at, HANDLE / zoom)) {
                self.picked = was;
                let to = m.pulled(grip, [0.0; 2], false);
                self.gesture = Some(Gesture::Size { page, mark: Box::new(m), grip, to });
                return;
            }
            if m.hit(at, near) && !matches!(m.kind, Kind::Highlight | Kind::Underline | Kind::Strike) {
                return self.hold(page, m, d.clicks);
            }
        }
        // A tool takes hold of what it makes.
        let own = |m: &Mark| match self.tool {
            Tool::Select => true,
            Tool::Mark(kind @ (Kind::Text | Kind::Note)) => m.kind == kind,
            Tool::Image => m.kind == Kind::Picture,
            _ => false,
        };
        let field = known.1.iter().rfind(|f| holds(f.area, at, 0.0)).filter(|_| !self.form.xfa && self.tool == Tool::Select);
        if let Some(f) = field {
            return self.use_field(page, f.clone());
        }
        if let Some(m) = known.0.iter().rfind(|m| m.free && m.hit(at, near) && own(m)).cloned() {
            if m.is_open(at, near) {
                self.gesture = Some(Gesture::Text { from: (page, at), clicks: d.clicks, tap: Some(m.index), found: None });
                return;
            }
            return self.hold(page, m, d.clicks);
        }
        let ended = was.is_some() && !quiet;
        match self.tool {
            Tool::Select => self.gesture = Some(Gesture::Text { from: (page, at), clicks: d.clicks, tap: None, found: None }),
            Tool::Mark(Kind::Highlight | Kind::Underline | Kind::Strike) => {
                self.gesture = Some(Gesture::Text { from: (page, at), clicks: d.clicks, tap: None, found: None });
            }
            // The highlighter follows the text that it is put on. With Option it draws by hand there, too.
            Tool::Mark(Kind::Marker) if !d.press_mods().alt && self.text_at(page, at).is_some() => {
                let found = self.text_at(page, at).flatten();
                self.gesture = Some(Gesture::Text { from: (page, at), clicks: d.clicks, tap: None, found });
            }
            // A click beside a mark in use only lets go of it.
            Tool::Mark(Kind::Note | Kind::Text) | Tool::Image if ended => {}
            Tool::Mark(kind @ (Kind::Note | Kind::Text)) => {
                let size = self.size * LETTERS * self.unit(page);
                // The pointer is where the text stands, not above it.
                let at = if kind == Kind::Text { [at[0], (at[1] - size * 0.7).max(0.0)] } else { at };
                let what = if kind == Kind::Text { What::Text } else { What::Note };
                let ink = self.ink_of(kind).0;
                self.write(page, [at[0], at[1], 0.0, 0.0], "", what, size, ink);
            }
            Tool::Mark(_) => self.gesture = Some(Gesture::Draw { page, points: vec![at] }),
            Tool::Image => self.gesture = Some(Gesture::Ask { page, at }),
            Tool::Deleter => {
                self.gesture = Some(Gesture::Delete { page, gone: BTreeSet::new() });
                self.sweep(page, at);
            }
            Tool::Sign => self.put_signature(page, at),
        }
    }

    /// The paragraphs of a page that is mostly a picture of text, once they are found.
    pub fn paragraphs(&self, page: usize) -> Arc<Vec<Vec<Area>>> {
        let p = &self.draft.pages[page];
        self.worker.paragraphs((p.num, self.draft.turn(&self.draft.page(page))), p.look, self.draft.size(page))
    }

    /// Whether there is text at a point, and in which paragraph if it had to be found.
    pub fn text_at(&self, page: usize, at: Point) -> Option<Option<usize>> {
        if self.view.as_ref().is_some_and(|v| v.on_text(page, self.sight(page).to_page(at))) {
            return Some(None);
        }
        let [w, h] = self.draft.size(page);
        lines::at(&self.paragraphs(page), [at[0] / w, at[1] / h]).map(Some)
    }

    /// Takes hold of a mark, or writes in it with the second click.
    fn hold(&mut self, page: usize, m: Mark, clicks: u32) {
        self.picked = Some((page, m.index));
        if clicks == 2 && matches!(m.kind, Kind::Note | Kind::Text) {
            return self.reword(page, m);
        }
        self.gesture = Some(Gesture::Move { page, index: m.index, area: m.area, by: [0.0; 2] });
    }

    /// Adds what is at a point to the marks that go.
    fn sweep(&mut self, page: usize, at: Point) {
        let near = NEAR / self.frame(page).map_or(1.0, |f| f.1);
        let hit = self.known(page).0.iter().rfind(|m| m.free && m.hit(at, near)).map(|m| m.index);
        if let (Some(i), Some(Gesture::Delete { gone, .. })) = (hit, &mut self.gesture) {
            gone.insert(i);
        }
    }

    /// The look of what the tool in use draws through these points.
    fn look(&self, page: usize, kind: Kind, points: &[Point]) -> Look {
        let size = if kind == Kind::Marker { broad(self.size) } else { self.size };
        let (colour, alpha) = self.ink_of(kind);
        Look { alpha, ..Look::new(kind, points, size * self.unit(page), colour) }
    }

    fn pull(&mut self, d: &Drag) {
        let shift = d.press_mods().shift;
        match &self.gesture {
            Some(Gesture::Text { from, found: Some(block), .. }) => {
                let ((page, from), block) = (*from, *block);
                let Some(to) = self.on_page(page, d.x, d.y) else { return };
                let (all, [w, h]) = (self.paragraphs(page), self.draft.size(page));
                let part = |p: Point| [p[0] / w, p[1] / h];
                let taken = all.get(block).map(|b| lines::between(b, part(from), part(to))).unwrap_or_default();
                let sight = self.sight(page);
                let line = |[x, y, wide, high]: Area| Line { page: page as i32, area: sight.area_to([x * w, y * h, wide * w, high * h]) };
                self.lines = taken.into_iter().map(line).collect();
            }
            Some(Gesture::Text { from, clicks, .. }) => {
                let (from, clicks) = (*from, *clicks);
                // A click alone selects nothing.
                if clicks < 2 && d.dx.hypot(d.dy) < 2.0 {
                    return;
                }
                let Some((page, at)) = self.nearest(d.x, d.y) else { return };
                let (a, b) = (self.sight(from.0).to_page(from.1), self.sight(page).to_page(at));
                if let Some(v) = &self.view {
                    self.lines = v.select((from.0, a), (page, b), clicks);
                }
            }
            Some(Gesture::Draw { page, .. }) => {
                let Some(mut at) = self.on_page(*page, d.x, d.y) else { return };
                let tool = self.tool;
                let Some(Gesture::Draw { points, .. }) = &mut self.gesture else { return };
                if matches!(tool, Tool::Mark(Kind::Ink | Kind::Marker)) {
                    if points.last().is_some_and(|l| (l[0] - at[0]).hypot(l[1] - at[1]) > 0.7) {
                        points.push(at);
                    }
                    return;
                }
                let from = points[0];
                if shift {
                    at = straight(from, at, matches!(tool, Tool::Mark(Kind::Box | Kind::Ellipse)));
                }
                points.truncate(1);
                points.push(at);
            }
            Some(Gesture::Move { page, .. } | Gesture::Size { page, .. }) => {
                let Some((_, zoom)) = self.frame(*page) else { return };
                let by = [f64::from(d.dx) / zoom, f64::from(d.dy) / zoom];
                match &mut self.gesture {
                    Some(Gesture::Move { by: moved, .. }) => *moved = by,
                    Some(Gesture::Size { mark, grip, to, .. }) => *to = mark.pulled(*grip, by, shift),
                    _ => {}
                }
            }
            Some(Gesture::Delete { page, .. }) => {
                let page = *page;
                if let Some(at) = self.on_page(page, d.x, d.y) {
                    self.sweep(page, at);
                }
            }
            Some(Gesture::Ask { .. }) => {}
            None => {}
        }
    }

    fn release(&mut self) {
        match self.gesture.take() {
            Some(Gesture::Text { from, tap, .. }) => match (self.tool, tap) {
                (Tool::Mark(Kind::Marker), _) => {
                    self.mark_lines(Kind::Highlight);
                    self.unselect();
                }
                (Tool::Mark(kind), _) => self.mark_lines(kind),
                (_, Some(i)) if self.lines.is_empty() => self.picked = Some((from.0, i)),
                _ => {}
            },
            Some(Gesture::Draw { page, points }) => {
                let Tool::Mark(kind) = self.tool else { return };
                let far = points.iter().any(|p| (p[0] - points[0][0]).hypot(p[1] - points[0][1]) > 2.0);
                if !far {
                    return;
                }
                let points = if matches!(kind, Kind::Box | Kind::Ellipse) { corners(around(&points)) } else { points };
                let look = self.look(page, kind, &points);
                self.change(|d| d.add_look(page, &look, ""));
                // Drawing by hand is a run of lines, so none of them is taken hold of.
                if !matches!(kind, Kind::Ink | Kind::Marker) {
                    self.pick_last(page);
                }
                self.fresh.push((self.mark, Drawn::Shape { page, look }));
            }
            Some(Gesture::Move { page, index, by, .. }) if by[0].hypot(by[1]) > 0.5 => {
                self.change(|d| d.move_mark(page, index, by));
                self.picked = Some((page, index));
            }
            Some(Gesture::Size { page, mark, grip, to }) if to != mark.pulled(grip, [0.0; 2], false) => {
                self.change(|d| match &to {
                    Pulled::Area(area) => d.size_mark(page, mark.index, *area),
                    Pulled::Look(look) => d.reshape(page, mark.index, look, &mark.text),
                });
                self.picked = Some((page, mark.index));
            }
            Some(Gesture::Delete { page, gone }) if !gone.is_empty() => {
                let gone: Vec<usize> = gone.into_iter().collect();
                self.change(|d| d.remove_marks(page, &gone));
            }
            _ => {}
        }
    }

    /// Takes hold of the mark that was just added.
    pub fn pick_last(&mut self, page: usize) {
        self.picked = self.known(page).0.last().map(|m| (page, m.index));
    }

    pub fn duplicate_picked(&mut self) {
        let Some((page, index)) = self.picked else { return };
        let by = 12.0 * self.unit(page);
        self.change(|d| d.duplicate_mark(page, index, [by, by]));
        self.pick_last(page);
    }

    /// Moves the mark in use by thousandths of the page's width. A run of keys is one step to undo.
    pub fn nudge(&mut self, by: Point) {
        let Some((page, m)) = self.used().filter(|u| u.1.free) else { return };
        let by = by.map(|n| n * self.unit(page));
        self.fold((page, m.index, "nudge"), |d| d.move_mark(page, m.index, by));
    }

    /// Gives the mark in use another colour or size. Text and fields have sizes of letters.
    pub fn restyle(&mut self, change: impl Fn(&mut Look, f64)) -> bool {
        let Some((page, m)) = self.used().filter(|u| u.1.free) else { return false };
        let Some(mut look) = m.look.clone() else { return false };
        change(&mut look, self.unit(page));
        if Some(&look) != m.look.as_ref() {
            self.fold((page, m.index, "style"), |d| d.reshape(page, m.index, &look, &m.text));
        }
        true
    }

    /// Asks for a picture, and puts it at a point.
    fn ask_picture(id: PaneId, (page, at): (usize, Point), tx: &mut Tx) {
        let options = FileDialogOptions { title: "Choose a picture".into(), ..Default::default() };
        tx.open_file(options, move |s: &mut State, result, _| {
            if let Ok(Some(file)) = result {
                on(s, id, |e| e.place_picture(file, page, at));
            }
        });
    }

    /// The picture is as large as it says, but not larger than half of the page.
    pub fn put_picture(d: &mut Draft, page: usize, [x, y]: Point, picture: &Picture) {
        let [w, h] = d.size(page);
        let size = picture.size.map(|n| f64::from(n.max(1)) * 0.75);
        let by = (w / 2.0 / size[0]).min(h / 2.0 / size[1]).min(1.0);
        let [wide, tall] = size.map(|n| n * by);
        d.add_picture(page, [(x - wide / 2.0).clamp(0.0, w - wide), (y - tall / 2.0).clamp(0.0, h - tall), wide, tall], picture, "");
    }

    /// Marks the text that is selected.
    pub fn mark_lines(&mut self, kind: Kind) {
        let lines: Vec<(usize, Area)> = self.lines.iter().map(|l| (l.page as usize, self.sight(l.page as usize).area_from(l.area))).collect();
        if lines.is_empty() {
            return;
        }
        let ink = self.ink_of(kind);
        self.change(|d| {
            let mut pages: Vec<usize> = lines.iter().map(|l| l.0).collect();
            pages.dedup();
            for page in pages {
                let here: Vec<Area> = lines.iter().filter(|l| l.0 == page).map(|l| l.1).collect();
                d.mark_text(page, kind, &here, ink);
            }
        });
        self.fresh.push((self.mark, Drawn::Lines(lines, kind, ink.0)));
    }

    pub fn remove_picked(&mut self) {
        if let Some((page, index)) = self.picked.take() {
            self.change(|d| d.remove_mark(page, index));
        }
    }

    pub fn reword(&mut self, page: usize, mark: Mark) {
        let (size, ink) = self.draft.style(page, mark.index);
        let words = mark.text.clone();
        self.write(page, mark.area, &words, What::Mark(mark), size, ink);
    }

    fn write(&mut self, page: usize, area: Area, words: &str, what: What, size: f64, colour: Colour) {
        let mut edit = TextEdit::new(words);
        edit.focused = true;
        if matches!(what, What::Field(_)) {
            edit.set_selection(0, words.len());
        }
        self.gesture = None;
        self.writing = Some(Writing { page, area, edit, what, size, colour });
    }

    /// Puts what was typed on the page. It stays open when some of its letters can't be written.
    pub fn finish(&mut self) {
        let Some(w) = self.writing.take() else { return };
        if !w.changed() {
            return;
        }
        let words = w.edit.text.to_string();
        let missing = FACE.missing(&words);
        if !missing.is_empty() && !matches!(w.what, What::Note) && !matches!(&w.what, What::Mark(m) if m.kind == Kind::Note) {
            let list: Vec<String> = missing.iter().take(8).map(char::to_string).collect();
            self.said = Some((Tone::Warning, format!("The font has no letters for {}, so they can't be written on a page.", list.join(" ")), None));
            self.writing = Some(w);
            return;
        }
        let (page, at) = (w.page, [w.area[0], w.area[1]]);
        let alpha = self.ink_of(Kind::Text).1;
        self.change(|d| match &w.what {
            What::Text => d.add_look(page, &Look { alpha, ..Look::new(Kind::Text, &[at], w.size, w.colour) }, &words),
            What::Note => d.add_note(page, at, &words, w.colour),
            What::Mark(m) if words.trim().is_empty() && m.kind == Kind::Text => d.remove_mark(page, m.index),
            What::Mark(m) => d.reword(page, m, &words),
            What::Field(f) => d.fill(f, &words),
        });
        match &w.what {
            What::Text | What::Note => self.pick_last(page),
            What::Mark(m) if !words.trim().is_empty() || m.kind == Kind::Note => self.picked = Some((page, m.index)),
            _ => return,
        }
        self.quiet = true;
    }

    fn use_field(&mut self, page: usize, field: Field) {
        if field.locked {
            self.said = Some((Tone::Info, "This field is locked.".into(), None));
            return;
        }
        match &field.control {
            Control::Text { .. } => {
                let words = field.value.clone();
                let (size, ink) = self.draft.field_look(&field);
                let size = if size > 0.0 { size } else { (field.area[3] * 0.65).clamp(6.0, 12.0) };
                self.write(page, field.area, &words, What::Field(field), size, ink);
            }
            Control::Check { .. } => self.change(|d| d.check(&field)),
            Control::Choice { .. } => self.menu = Some((page, field)),
            Control::Other => self.said = Some((Tone::Info, "This field can't be filled in here.".into(), None)),
        }
    }

    /// The options of a field, in a menu.
    pub fn options(&self, id: PaneId, k: &Kit, layer: &mut Vec<El>) {
        let Some((page, field)) = &self.menu else { return };
        let (Control::Choice { options, many, typed }, Some((p, zoom))) = (&field.control, self.frame(*page)) else { return };
        let (x, y) = (p.x + field.area[0] * zoom, p.y + (field.area[1] + field.area[3]) * zoom + 2.0);
        let mut menu = Menu::new("pdf-options")
            .label("Options")
            .open(true)
            .at(self.area[0] + x as f32, self.area[1] + y as f32)
            .min_width((field.area[2] * zoom) as f32)
            .on_close(with(id, |e| e.menu = None));
        let many = *many;
        for (i, o) in options.iter().take(OPTIONS).enumerate() {
            let pick = move |e: &mut Editor| {
                let Some((_, field)) = e.menu.take() else { return };
                let Control::Choice { options, .. } = &field.control else { return };
                let picked: Vec<usize> = (0..options.len()).filter(|n| if many { options[*n].picked != (*n == i) } else { *n == i }).collect();
                e.change(|d| d.choose(&field, &picked));
            };
            menu = menu.item(MenuItem::new(&o.shown).key(format!("option-{i}")).checked(o.picked).on_select(with(id, pick)));
        }
        if *typed {
            let other = |e: &mut Editor| {
                if let Some((page, field)) = e.menu.take() {
                    let words = field.value.clone();
                    e.write(page, field.area, &words, What::Field(field), 12.0, [0.0; 3]);
                }
            };
            menu = menu.separator().item(MenuItem::new("Other…").key("option-other").on_select(with(id, other)));
        }
        menu.build_overlay(k, layer);
    }

    /// The pages, and everything over them.
    pub fn canvas(&self, id: PaneId, k: &Kit) -> El {
        let shown =
            el().key("pdf-view").label(format!("Page {} of {}", self.now.page.max(1), self.draft.pages.len())).absolute(0.0, 0.0).w_full().h_full();
        let shown = shown.fill(k.c.bg_deep).inert();
        let shown = self.view.iter().fold(shown, |el, v| v.under(el, &self.slot, id, k));
        let mut out = el().key("pdf-canvas").w_full().h_full().on_layout(move |s: &mut State, r| on(s, id, |e| e.area = r)).child(shown);
        if self.view.is_none() {
            out = out.children(self.frames().map(|(page, p, _)| {
                let picture = self.worker.picture((self.draft.pages[page].look, p.w as u32, p.h as u32));
                let sheet = el().key(format!("sheet-{page}")).absolute(p.x as f32, p.y as f32).size(p.w as f32, p.h as f32).fill(rune::Color::WHITE);
                picture.iter().fold(sheet, |s, p| s.pixels(p))
            }));
        }
        // It takes a while to find text, so that begins before the highlighter needs it.
        if self.tool == Tool::Mark(Kind::Marker) {
            self.frames().for_each(|(page, ..)| _ = self.paragraphs(page));
        }
        let shape = self.paint();
        let cursor = match self.tool {
            Tool::Select | Tool::Deleter => Cursor::Default,
            Tool::Mark(Kind::Highlight | Kind::Underline | Kind::Strike | Kind::Text) => Cursor::Text,
            _ => Cursor::Crosshair,
        };
        let glass = el()
            .key("pdf-glass")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .cursor(cursor)
            .shape(shape)
            .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
                if d.phase == Phase::Down {
                    let w = s.window_of(tx.window_key());
                    s.use_pane(w, id);
                }
                if let Some(place) = s.body_mut::<Editor>(id).and_then(|e| e.drag(d)) {
                    Editor::ask_picture(id, place, tx);
                }
            })
            .on_wheel(move |s: &mut State, ev: WheelEvent, _| {
                on(s, id, |e| e.scroll(f64::from(ev.dx), f64::from(ev.dy), !ev.precise));
                true
            })
            .on_magnify(move |s: &mut State, ev, _| {
                on(s, id, |e| {
                    if let Some(v) = e.view.as_ref().filter(|_| ev.phase != GesturePhase::Ended) {
                        v.magnify(1.0 + f64::from(ev.delta), ev.x.into(), ev.y.into());
                        e.places = v.places();
                    }
                });
                true
            });
        let bars = self.view.iter().flat_map(|v| v.over(id, false, k)).collect::<Vec<_>>();
        out.child(glass).children(bars).children(self.picked_bar(id, k)).children(self.writing_field(id, k))
    }

    fn scroll(&mut self, dx: f64, dy: f64, smooth: bool) {
        match &self.view {
            Some(v) => {
                v.scroll(dx, dy, smooth);
                self.places = v.places();
            }
            None => self.top -= dy,
        }
    }

    /// Marks that are being made, the fields of a form, and the frame around the mark in use.
    fn paint(&self) -> Shape {
        let mut s = Shape::new();
        let accent = rune::Color::srgb(0x2f7bf6);
        for (page, p, zoom) in self.frames() {
            let to_window = |a: Area| [p.x + a[0] * zoom, p.y + a[1] * zoom, a[2] * zoom, a[3] * zoom];
            let known = self.known(page);
            if !self.form.xfa {
                for f in known.1.iter().filter(|f| !f.locked && f.control != Control::Other) {
                    s = s.rect(over(to_window(f.area)), accent.alpha(0.1));
                }
            }
            for (_, drawn) in &self.fresh {
                s = match drawn {
                    Drawn::Lines(lines, kind, ink) => lines.iter().filter(|l| l.0 == page).fold(s, |s, l| {
                        let [x, y, w, h] = to_window(l.1);
                        let line = |at: f64| over([x, y + h * at, w, (h * 0.07).max(1.0)]);
                        match kind {
                            Kind::Highlight => s.rect(over([x, y, w, h]), colour(*ink).alpha(0.4)),
                            Kind::Underline => s.rect(line(0.9), colour(*ink)),
                            _ => s.rect(line(0.53), colour(*ink)),
                        }
                    }),
                    Drawn::Shape { page: at, look } if *at == page => draw(s, look, (p, zoom)),
                    Drawn::Shape { .. } => s,
                };
            }
            match &self.gesture {
                Some(Gesture::Draw { page: at, points }) if *at == page => {
                    if let Tool::Mark(kind) = self.tool {
                        s = draw(s, &self.look(page, kind, points), (p, zoom));
                    }
                }
                // The view shows other text that is selected.
                Some(Gesture::Text { found: Some(_), .. }) => {
                    let ink = colour(self.ink_of(Kind::Marker).0).alpha(0.4);
                    for l in self.lines.iter().filter(|l| l.page as usize == page) {
                        s = s.rect(over(to_window(self.sight(page).area_from(l.area))), ink);
                    }
                }
                Some(Gesture::Move { page: at, area, by, .. }) if *at == page => {
                    s = outline(s, to_window([area[0] + by[0], area[1] + by[1], area[2], area[3]]), 1.5, accent);
                    continue;
                }
                Some(Gesture::Size { page: at, to, .. }) if *at == page => {
                    s = match to {
                        Pulled::Area(area) => outline(s, to_window(*area), 1.5, accent),
                        Pulled::Look(l) if matches!(l.kind, Kind::Text | Kind::Line | Kind::Arrow) => {
                            let s = if l.kind == Kind::Text { outline(s, to_window(l.frame()), 1.5, accent) } else { s };
                            draw(s, l, (p, zoom))
                        }
                        Pulled::Look(l) => outline(draw(s, l, (p, zoom)), to_window(l.frame()), 1.0, accent),
                    };
                    continue;
                }
                Some(Gesture::Delete { page: at, gone }) if *at == page => {
                    let red = rune::Color::srgb(0xe5484d);
                    for m in known.0.iter().filter(|m| gone.contains(&m.index)) {
                        s = outline(s.rect(over(to_window(m.area)), red.alpha(0.2)), to_window(m.area), 1.0, red);
                    }
                }
                _ => {}
            }
            // While it is written in, the mark has no frame.
            let used = self.picked.filter(|m| m.0 == page && self.writing.is_none());
            if let Some(m) = used.and_then(|(_, i)| known.0.iter().find(|m| m.index == i)) {
                let grips = m.grips(APART / zoom);
                if !matches!(m.kind, Kind::Line | Kind::Arrow) || grips.is_empty() {
                    let [x, y, w, h] = to_window(if grips.is_empty() { m.area } else { m.frame() });
                    // Beside its line, which would be hard to see under it.
                    let line = m.look.as_ref().filter(|l| l.kind != Kind::Text).map_or(0.0, |l| l.width / 2.0 * zoom);
                    let out = line + if grips.is_empty() { 2.0 } else { 1.0 };
                    s = outline(s, [x - out, y - out, w + 2.0 * out, h + 2.0 * out], 1.5, accent);
                }
                let side = HANDLE as f32;
                for (_, at) in grips {
                    let [x, y, _, _] = over(to_window([at[0], at[1], 0.0, 0.0]));
                    let knob = [x - side / 2.0, y - side / 2.0, side, side];
                    s = s.rounded_rect(knob, side / 2.0, accent).rounded_rect(
                        [knob[0] + 1.5, knob[1] + 1.5, side - 3.0, side - 3.0],
                        side / 2.0 - 1.5,
                        rune::Color::WHITE,
                    );
                }
            }
        }
        s
    }

    /// What can be done with the mark in use, over it.
    fn picked_bar(&self, id: PaneId, k: &Kit) -> Option<El> {
        let (page, index) = self.picked.filter(|_| self.gesture.is_none() && self.writing.is_none())?;
        let (p, zoom) = self.frame(page)?;
        let known = self.known(page);
        let mark = known.0.iter().find(|m| m.index == index)?.clone();
        let button =
            |icon: &'static rune::Icon, name: &str, key: &str| IconButton::new(icon).variant(IconButtonVariant::Ghost).help(name).shortcut(key);
        let mut bar = row().gap(2.0).center_y();
        if matches!(mark.kind, Kind::Note | Kind::Text) {
            let words = mark.clone();
            let edit = button(&icons::WRITE, "Edit text", "enter").on_press(with(id, move |e| e.reword(page, words.clone())));
            bar = bar.child(edit.build(k).key("mark-edit"));
        }
        let copy = button(&icons::COPY, "Duplicate", "mod+d").on_press(with(id, Editor::duplicate_picked));
        let remove = button(&icons::BIN, "Delete", "backspace").on_press(with(id, Editor::remove_picked));
        bar = bar.child(copy.build(k).key("mark-copy")).child(remove.build(k).key("mark-remove"));
        let says = mark.kind != Kind::Text && !mark.text.is_empty();
        let words = says.then(|| text(mark.text.clone()).font(k.ty.text_small).color(k.c.text_base).wrap().max_lines(8).px(8.0).pt(6.0).w_full());
        let high = if says { 84.0 } else { 50.0 };
        let (x, y) = (p.x + mark.area[0] * zoom, p.y + mark.area[1] * zoom);
        let top = if y - high > f64::from(BAR) { y - high } else { y + mark.area[3] * zoom + 10.0 };
        let x = x.min(f64::from(self.area[2]) - 200.0).max(4.0);
        let card = col().key("mark-bar").absolute(x as f32, top as f32).max_w(CARD).fill(k.c.surface_raised).border(1.0, k.c.border_base).radius(8.0);
        Some(card.padding(3.0).children(words).child(bar))
    }

    /// The field for text that is being typed, as large as it will be on the page.
    fn writing_field(&self, id: PaneId, k: &Kit) -> Option<El> {
        let w = self.writing.as_ref()?;
        let (p, zoom) = self.frame(w.page)?;
        let lines = !matches!(&w.what, What::Field(f) if !matches!(f.control, Control::Text { lines: true, .. }));
        let keys = move |s: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            let done = ev.key == Key::Escape || (ev.key == Key::Enter && (!lines || ev.mods.cmd)) || ev.key == Key::Tab;
            if done {
                tx.blur();
                on(s, id, Editor::finish);
            }
            done
        };
        let note = matches!(w.what, What::Note) || matches!(&w.what, What::Mark(m) if m.kind == Kind::Note);
        let size = w.size * zoom;
        let style = if note {
            k.ty.text_small
        } else {
            TextStyle { family: Family::Named("Inter"), line_height: (size * 1.25) as f32, ..TextStyle::new(size as f32, 400.0) }
        };
        let ink = if note { k.c.text_base } else { colour(w.colour) };
        let field = text_input(&w.edit, style)
            .key(format!("pdf-writing-{id}"))
            .color(ink)
            .caret_color(ink)
            .return_inserts_newline(lines)
            .on_edit_opt(move |s: &mut State| s.body_mut::<Editor>(id).and_then(|e| e.writing.as_mut()).map(|w| &mut w.edit))
            .on_key_preview(keys)
            .on_mount(move |_: &mut State, tx: &mut Tx| tx.focus(format!("pdf-writing-{id}"), false));
        let (x, y) = ((p.x + w.area[0] * zoom) as f32, (p.y + w.area[1] * zoom) as f32);
        let blue = rune::Color::srgb(0x2f7bf6);
        if note {
            let x = x.min(self.area[2] - CARD - 8.0).max(4.0);
            let done = Button::new("Done").variant(ButtonVariant::Submit).on_press(with(id, Editor::finish)).build(k).key("note-done");
            let foot = row().w_full().child(el().grow(1.0)).child(done);
            let card =
                col().key("note-card").absolute(x, y).w(CARD).fill(k.c.surface_raised).border(1.0, k.c.border_base).radius(8.0).padding(8.0).gap(8.0);
            return Some(card.child(field.w_full().min_h(72.0)).child(foot));
        }
        if let What::Field(_) = w.what {
            let (wide, high) = ((w.area[2] * zoom) as f32, (w.area[3] * zoom) as f32);
            let place =
                el().key("field-writing").absolute(x, y).size(wide, high).fill(rune::Color::WHITE).border(1.5, blue).clip_rounded(0.0).px(2.0);
            return Some(if lines { place.child(field.w_full().min_h(high)) } else { place.center_y().child(field.w_full().single_line()) });
        }
        let pad = (2.0 * zoom) as f32;
        let longest = w.edit.text.split('\n').map(|l| FACE.wide(l)).fold(0.0, f64::max) * size;
        let wide = (longest as f32 + size as f32).max(40.0) + pad;
        Some(el().key("text-writing").absolute(x, y).w(wide + pad).padding(pad).outline(1.0, 0.0, blue).child(field.w_full()))
    }
}

/// The end of a line that is held straight, or the corner of a square.
fn straight(from: Point, to: Point, square: bool) -> Point {
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    if square {
        let side = dx.abs().max(dy.abs());
        return [from[0] + side.copysign(dx), from[1] + side.copysign(dy)];
    }
    let eighth = std::f64::consts::FRAC_PI_4;
    let angle = (dy.atan2(dx) / eighth).round() * eighth;
    let long = dx.hypot(dy);
    [from[0] + long * angle.cos(), from[1] + long * angle.sin()]
}

fn draw(s: Shape, look: &Look, (p, zoom): (Place, f64)) -> Shape {
    let at = |q: &Point| [(p.x + q[0] * zoom) as f32, (p.y + q[1] * zoom) as f32];
    let line = |points: &[Point]| points.iter().map(at).collect::<Vec<_>>();
    let ink = colour(look.colour);
    let (thick, ink) = ((look.width * zoom) as f32, if look.kind == Kind::Marker { ink.alpha(0.5) } else { ink });
    let [x, y, w, h] = look.frame();
    match look.kind {
        Kind::Box => s.stroke(line(&[[x, y], [x + w, y], [x + w, y + h], [x, y + h], [x, y]]), thick, ink),
        Kind::Ellipse => {
            let round = (0..=64).map(|i| f64::from(i) / 64.0 * std::f64::consts::TAU);
            let points: Vec<Point> = round.map(|a| [x + w / 2.0 * (1.0 + a.cos()), y + h / 2.0 * (1.0 + a.sin())]).collect();
            s.stroke(line(&points), thick, ink)
        }
        Kind::Line => s.stroke(line(&look.lines.concat()), thick, ink),
        Kind::Arrow => {
            let Some([a, b]) = look.two() else { return s };
            let [c, d] = head(a, b, look.width);
            s.stroke(line(&[a, b]), thick, ink).stroke(line(&[c, b, d]), thick, ink)
        }
        Kind::Ink | Kind::Marker => look.lines.iter().fold(s, |s, l| s.stroke(line(l), thick, ink)),
        _ => s,
    }
}

impl Draft {
    /// A page wide enough for a signature gets one of a third of its width.
    pub fn signature_area(&self, page: usize, [x, y]: Point, size: [u32; 2]) -> Area {
        let [w, h] = self.size(page);
        let wide = (w / 3.0).min(180.0);
        let tall = (wide * f64::from(size[1]) / f64::from(size[0].max(1))).min(h / 3.0);
        let wide = tall * f64::from(size[0]) / f64::from(size[1].max(1));
        [(x - wide / 2.0).clamp(0.0, (w - wide).max(0.0)), (y - tall / 2.0).clamp(0.0, (h - tall).max(0.0)), wide, tall]
    }
}
