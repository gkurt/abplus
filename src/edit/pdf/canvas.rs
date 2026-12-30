//! What is drawn over the pages, and what the mouse does there. The view under it shows the file as it is, and takes no mouse itself.

use rune::{
    Cursor, Drag, El, Family, GesturePhase, Key, KeyEvent, Phase, Shape, TextEdit, TextStyle, Tx, WheelEvent, col, el, row, text, text_input,
};
use rune_kit::{Button, ButtonVariant, Kit, Menu, MenuItem};

use super::draft::Draft;
use super::font::FACE;
use super::forms::{Control, Field};
use super::marks::{Area, Colour, Kind, Mark, Point, Sight, around, head};
use super::{BAR, Editor, SIZES, Tool, on, with};
use crate::State;
use crate::pane::PaneId;
use crate::pdf::Place;
use crate::view::Tone;

/// The side of the handle that gives a picture another size.
const HANDLE: f64 = 10.0;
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
    Text { from: (usize, Point), clicks: u32, tap: Option<usize> },
    Draw { page: usize, points: Vec<Point> },
    Move { page: usize, index: usize, area: Area, by: Point },
    Size { page: usize, index: usize, area: Area, to: Area },
}

/// A mark that is drawn here until the view shows it.
pub enum Drawn {
    Lines(Vec<(usize, Area)>, Kind, Colour),
    Shape { page: usize, points: Vec<Point>, kind: Kind, width: f64, colour: Colour },
}

pub enum What {
    Text,
    Note,
    Mark(Mark),
    Field(Field),
}

/// Text that is being typed on a page.
pub struct Writing {
    page: usize,
    area: Area,
    pub edit: TextEdit,
    what: What,
    size: f64,
    colour: Colour,
}

impl Writing {
    pub fn changed(&self) -> bool {
        let was = match &self.what {
            What::Text | What::Note => "",
            What::Mark(m) => &m.text,
            What::Field(f) => &f.value,
        };
        &*self.edit.text != was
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

    fn drag(&mut self, d: &Drag) {
        if self.task.is_some() {
            return;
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
                self.release();
            }
        }
    }

    fn press(&mut self, d: &Drag) {
        self.finish();
        // Text with letters that can't be written stays open.
        if self.writing.is_some() {
            return;
        }
        self.unselect();
        let was = self.picked.take();
        let Some((page, at)) = self.find(d.x, d.y) else { return };
        let zoom = self.frame(page).map_or(1.0, |f| f.1);
        let known = self.known(page);
        match self.tool {
            Tool::Select => {
                if let Some((p, i)) = was.filter(|w| w.0 == page)
                    && let Some(m) = known.0.iter().find(|m| m.index == i && m.kind == Kind::Picture && m.free)
                    && holds([m.area[0] + m.area[2], m.area[1] + m.area[3], 0.0, 0.0], at, HANDLE / zoom)
                {
                    self.picked = was;
                    self.gesture = Some(Gesture::Size { page: p, index: i, area: m.area, to: m.area });
                    return;
                }
                if let Some(f) = known.1.iter().rfind(|f| holds(f.area, at, 0.0)).filter(|_| !self.form.xfa) {
                    return self.use_field(page, f.clone());
                }
                let hit = known.0.iter().rfind(|m| m.free && holds(m.area, at, NEAR / zoom));
                match hit {
                    Some(m) if matches!(m.kind, Kind::Highlight | Kind::Underline | Kind::Strike) => {
                        self.gesture = Some(Gesture::Text { from: (page, at), clicks: d.clicks, tap: Some(m.index) });
                    }
                    Some(m) => {
                        self.picked = Some((page, m.index));
                        if d.clicks == 2 && matches!(m.kind, Kind::Note | Kind::Text) {
                            return self.reword(page, m.clone());
                        }
                        self.gesture = Some(Gesture::Move { page, index: m.index, area: m.area, by: [0.0; 2] });
                    }
                    None => self.gesture = Some(Gesture::Text { from: (page, at), clicks: d.clicks, tap: None }),
                }
            }
            Tool::Mark(Kind::Highlight | Kind::Underline | Kind::Strike) => {
                self.gesture = Some(Gesture::Text { from: (page, at), clicks: d.clicks, tap: None });
            }
            Tool::Mark(kind @ (Kind::Note | Kind::Text)) => {
                let size = SIZES[self.size].2;
                // The pointer is where the text stands, not above it.
                let at = if kind == Kind::Text { [at[0], (at[1] - size * 0.7).max(0.0)] } else { at };
                let what = if kind == Kind::Text { What::Text } else { What::Note };
                let ink = self.ink(kind);
                self.write(page, [at[0], at[1], 0.0, 0.0], "", what, size, ink);
                self.tool = Tool::Select;
            }
            Tool::Mark(_) => self.gesture = Some(Gesture::Draw { page, points: vec![at] }),
            Tool::Sign => self.put_signature(page, at),
        }
    }

    fn pull(&mut self, d: &Drag) {
        let shift = d.press_mods().shift;
        match &self.gesture {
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
                if tool == Tool::Mark(Kind::Ink) {
                    if points.last().is_some_and(|l| (l[0] - at[0]).hypot(l[1] - at[1]) > 0.7) {
                        points.push(at);
                    }
                    return;
                }
                let from = points[0];
                if shift {
                    at = straight(from, at, tool == Tool::Mark(Kind::Box));
                }
                points.truncate(1);
                points.push(at);
            }
            Some(Gesture::Move { page, .. } | Gesture::Size { page, .. }) => {
                let Some((_, zoom)) = self.frame(*page) else { return };
                let by = [f64::from(d.dx) / zoom, f64::from(d.dy) / zoom];
                match &mut self.gesture {
                    Some(Gesture::Move { by: moved, .. }) => *moved = by,
                    Some(Gesture::Size { area, to, .. }) => {
                        // The shape stays.
                        let grown = ((area[2] + by[0]) / area[2]).max((area[3] + by[1]) / area[3]);
                        let least = 8.0 / area[2].min(area[3]).max(0.1);
                        *to = [area[0], area[1], area[2] * grown.max(least), area[3] * grown.max(least)];
                    }
                    _ => {}
                }
            }
            None => {}
        }
    }

    fn release(&mut self) {
        let width = SIZES[self.size].1;
        match self.gesture.take() {
            Some(Gesture::Text { from, tap, .. }) => match (self.tool, tap) {
                (Tool::Mark(kind), _) => self.mark_lines(kind),
                (_, Some(i)) if self.lines.is_empty() => self.picked = Some((from.0, i)),
                _ => {}
            },
            Some(Gesture::Draw { page, points }) => {
                let Tool::Mark(kind) = self.tool else { return };
                let far = points.last().is_some_and(|l| (l[0] - points[0][0]).hypot(l[1] - points[0][1]) > 2.0);
                if kind != Kind::Ink && !far {
                    return;
                }
                let (area, ink) = (around(&points), self.ink(kind));
                self.change(|d| match kind {
                    Kind::Ink => d.add_ink(page, &points, width, ink),
                    Kind::Box => d.add_box(page, area, width, ink),
                    _ => d.add_arrow(page, points[0], points[1], width, ink),
                });
                self.fresh.push((self.mark, Drawn::Shape { page, points, kind, width, colour: ink }));
            }
            Some(Gesture::Move { page, index, by, .. }) if by[0].hypot(by[1]) > 0.5 => {
                self.change(|d| d.move_mark(page, index, by));
                self.picked = Some((page, index));
            }
            Some(Gesture::Size { page, index, area, to }) if area != to => {
                self.change(|d| d.size_mark(page, index, to));
                self.picked = Some((page, index));
            }
            _ => {}
        }
    }

    /// Marks the text that is selected.
    pub fn mark_lines(&mut self, kind: Kind) {
        let lines: Vec<(usize, Area)> = self.lines.iter().map(|l| (l.page as usize, self.sight(l.page as usize).area_from(l.area))).collect();
        if lines.is_empty() {
            return;
        }
        let ink = self.ink(kind);
        self.change(|d| {
            let mut pages: Vec<usize> = lines.iter().map(|l| l.0).collect();
            pages.dedup();
            for page in pages {
                let here: Vec<Area> = lines.iter().filter(|l| l.0 == page).map(|l| l.1).collect();
                d.mark_text(page, kind, &here, ink);
            }
        });
        self.fresh.push((self.mark, Drawn::Lines(lines, kind, ink)));
    }

    pub fn remove_picked(&mut self) {
        if let Some((page, index)) = self.picked.take() {
            self.change(|d| d.remove_mark(page, index));
        }
    }

    fn reword(&mut self, page: usize, mark: Mark) {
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
        self.change(|d| match &w.what {
            What::Text => d.add_text(page, at, &words, w.size, w.colour),
            What::Note => d.add_note(page, at, &words, w.colour),
            What::Mark(m) if words.trim().is_empty() && m.kind == Kind::Text => d.remove_mark(page, m.index),
            What::Mark(m) => d.reword(page, m, &words),
            What::Field(f) => d.fill(f, &words),
        });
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
        let shape = self.paint(k);
        let cursor = match self.tool {
            Tool::Select => Cursor::Default,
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
                on(s, id, |e| e.drag(d));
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
    fn paint(&self, k: &Kit) -> Shape {
        let mut s = Shape::new();
        let accent = rune::Color::srgb(0x2f7bf6);
        for (page, p, zoom) in self.frames() {
            let to = |a: Area| [p.x + a[0] * zoom, p.y + a[1] * zoom, a[2] * zoom, a[3] * zoom];
            let known = self.known(page);
            if !self.form.xfa {
                for f in known.1.iter().filter(|f| !f.locked && f.control != Control::Other) {
                    s = s.rect(over(to(f.area)), accent.alpha(0.1));
                }
            }
            for (_, drawn) in &self.fresh {
                s = match drawn {
                    Drawn::Lines(lines, kind, ink) => lines.iter().filter(|l| l.0 == page).fold(s, |s, l| {
                        let [x, y, w, h] = to(l.1);
                        let line = |at: f64| over([x, y + h * at, w, (h * 0.07).max(1.0)]);
                        match kind {
                            Kind::Highlight => s.rect(over([x, y, w, h]), colour(*ink).alpha(0.4)),
                            Kind::Underline => s.rect(line(0.9), colour(*ink)),
                            _ => s.rect(line(0.53), colour(*ink)),
                        }
                    }),
                    Drawn::Shape { page: at, points, kind, width, colour: ink } if *at == page => draw(s, points, *kind, *width, *ink, (p, zoom)),
                    Drawn::Shape { .. } => s,
                };
            }
            match &self.gesture {
                Some(Gesture::Draw { page: at, points }) if *at == page => {
                    if let Tool::Mark(kind) = self.tool {
                        s = draw(s, points, kind, SIZES[self.size].1, self.ink(kind), (p, zoom));
                    }
                }
                Some(Gesture::Move { page: at, area, by, .. }) if *at == page => {
                    s = outline(s, to([area[0] + by[0], area[1] + by[1], area[2], area[3]]), 1.5, accent);
                    continue;
                }
                Some(Gesture::Size { page: at, to: area, .. }) if *at == page => {
                    s = outline(s, to(*area), 1.5, accent);
                    continue;
                }
                _ => {}
            }
            if let Some(m) = self.picked.filter(|m| m.0 == page).and_then(|(_, i)| known.0.iter().find(|m| m.index == i)) {
                let [x, y, w, h] = to(m.area);
                s = outline(s, [x - 2.0, y - 2.0, w + 4.0, h + 4.0], 1.5, accent);
                if m.kind == Kind::Picture {
                    let side = HANDLE as f32;
                    let corner = [(x + w) as f32 - side / 2.0, (y + h) as f32 - side / 2.0, side, side];
                    s = s.rounded_rect(corner, 2.0, k.c.page).rounded_rect([corner[0] + 1.5, corner[1] + 1.5, side - 3.0, side - 3.0], 1.0, accent);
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
        let mut bar = row().gap(2.0).center_y();
        if matches!(mark.kind, Kind::Note | Kind::Text) {
            let words = mark.clone();
            let edit = Button::new("Edit").variant(ButtonVariant::Ghost).on_press(with(id, move |e| e.reword(page, words.clone())));
            bar = bar.child(edit.build(k).key("mark-edit"));
        }
        let remove = Button::new("Remove").variant(ButtonVariant::Ghost).shortcut("backspace").on_press(with(id, Editor::remove_picked));
        bar = bar.child(remove.build(k).key("mark-remove"));
        let says = mark.kind != Kind::Text && !mark.text.is_empty();
        let words = says.then(|| text(mark.text.clone()).font(k.ty.text_small).color(k.c.text_base).wrap().max_lines(8).px(8.0).pt(6.0).w_full());
        let high = if says { 76.0 } else { 40.0 };
        let (x, y) = (p.x + mark.area[0] * zoom, p.y + mark.area[1] * zoom);
        let top = if y - high > f64::from(BAR) { y - high } else { y + mark.area[3] * zoom + 8.0 };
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

fn draw(s: Shape, points: &[Point], kind: Kind, width: f64, ink: Colour, (p, zoom): (Place, f64)) -> Shape {
    let at = |q: &Point| [(p.x + q[0] * zoom) as f32, (p.y + q[1] * zoom) as f32];
    let (thick, ink) = ((width * zoom) as f32, colour(ink));
    match (kind, points) {
        (Kind::Box, [a, b]) => outline(
            s,
            over([p.x + a[0].min(b[0]) * zoom, p.y + a[1].min(b[1]) * zoom, (a[0] - b[0]).abs() * zoom, (a[1] - b[1]).abs() * zoom]).map(f64::from),
            thick,
            ink,
        ),
        (Kind::Arrow, [a, b]) => {
            let [c, d] = head(*a, *b, width);
            s.stroke(vec![at(a), at(b)], thick, ink).stroke(vec![at(&c), at(b), at(&d)], thick, ink)
        }
        (Kind::Ink, [one]) => {
            let [x, y] = at(one);
            s.rounded_rect([x - thick / 2.0, y - thick / 2.0, thick, thick], thick / 2.0, ink)
        }
        (Kind::Ink, all) => s.stroke(all.iter().map(at).collect::<Vec<_>>(), thick, ink),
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
