//! Marks on pages, which PDF calls annotations. Each gets its own drawing, an appearance stream, so that every viewer shows it the
//! same way. Places here are those that a person sees: from the top left corner of the page as it is turned, in points.

use std::time::SystemTime;

use super::draft::{Draft, Rect};
use super::font::FACE;
use super::forms::shade;
use super::object::{Data, Dict, Obj};
use super::pages::Picture;

/// Left, top, width and height.
pub type Area = [f64; 4];
pub type Point = [f64; 2];
/// Red, green and blue, from 0 to 1.
pub type Colour = [f64; 3];

const PRINTS: i64 = 4;
/// Side of the sign that stands for a note. PDFKit draws every note at this size.
const NOTE: f64 = 24.0;
/// What a signature says about itself.
pub const SIGNATURE: &str = "Signature";
const LINE: f64 = 1.25;
/// Room around written text.
const PAD: f64 = 2.0;
/// Points of the lines in one mark that can be drawn again. Others can still be moved and removed.
const MOST: usize = 100_000;
/// How far a circle's curves reach along the sides of its square.
const ROUND: f64 = 0.552_285;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Highlight,
    Underline,
    Strike,
    Note,
    Text,
    Ink,
    /// Drawn by hand like `Ink`, but it darkens what is under it.
    Marker,
    Line,
    Arrow,
    Box,
    Ellipse,
    Picture,
    Other,
}

/// A mark that is on a page.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    /// Its place in the page's list.
    pub index: usize,
    pub kind: Kind,
    pub area: Area,
    pub text: String,
    /// It can be moved and removed.
    pub free: bool,
    /// `None` when there is more to it than AB+ can draw, such as the dashes or clouds of another program.
    pub look: Option<Look>,
}

/// What a mark is made of, as far as it can be drawn again with another place, size or colour.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub kind: Kind,
    /// Lines drawn by hand, the ends of a line, or two corners: of a shape, of text, or of each line of text that is marked.
    pub lines: Vec<Vec<Point>>,
    /// The width of the line, or the size of the letters.
    pub width: f64,
    pub colour: Colour,
    pub fill: Option<Colour>,
    /// From 0 to 1.
    pub alpha: f64,
}

impl Look {
    pub fn new(kind: Kind, points: &[Point], width: f64, colour: Colour) -> Look {
        Look { kind, lines: vec![points.to_vec()], width, colour, fill: None, alpha: 1.0 }
    }

    /// Two ends, or two corners.
    pub fn two(&self) -> Option<[Point; 2]> {
        self.lines.first()?.as_slice().try_into().ok()
    }

    /// The area without the width of its line.
    pub fn frame(&self) -> Area {
        around(&self.lines.concat())
    }

    /// The same with what is in `from` stretched to `to`. The line stays as wide as it is.
    pub fn fitted(&self, from: Area, to: Area) -> Look {
        let at =
            |p: &Point| [0, 1].map(|i| if from[i + 2] > 0.01 { to[i] + (p[i] - from[i]) * to[i + 2] / from[i + 2] } else { p[i] + to[i] - from[i] });
        Look { lines: self.lines.iter().map(|l| l.iter().map(at).collect()).collect(), ..self.clone() }
    }
}

/// The two corners of an area.
pub fn corners([x, y, w, h]: Area) -> Vec<Point> {
    vec![[x, y], [x + w, y + h]]
}

/// How a page is shown.
#[derive(Clone, Copy)]
pub struct Sight {
    shown: Rect,
    turn: u8,
}

impl Sight {
    pub fn to_page(self, [x, y]: Point) -> Point {
        let [l, b, r, t] = self.shown;
        match self.turn {
            0 => [l + x, t - y],
            1 => [l + y, b + x],
            2 => [r - x, b + y],
            _ => [r - y, t - x],
        }
    }

    pub fn seen(self, [x, y]: Point) -> Point {
        let [l, b, r, t] = self.shown;
        match self.turn {
            0 => [x - l, t - y],
            1 => [y - b, x - l],
            2 => [r - x, y - b],
            _ => [t - y, r - x],
        }
    }

    pub fn area_from(self, [l, b, r, t]: Rect) -> Area {
        around(&[self.seen([l, b]), self.seen([r, t])])
    }

    fn area_to(self, [x, y, w, h]: Area) -> Rect {
        let [l, b, w, h] = around(&[self.to_page([x, y]), self.to_page([x + w, y + h])]);
        [l, b, l + w, b + h]
    }

    /// Makes what is drawn upright show upright.
    fn matrix(self) -> Obj {
        let (sin, cos) = [(0.0, 1.0), (1.0, 0.0), (0.0, -1.0), (-1.0, 0.0)][usize::from(self.turn)];
        Obj::numbers(&[cos, sin, -sin, cos, 0.0, 0.0])
    }
}

/// The smallest area with all the points.
pub fn around(points: &[Point]) -> Area {
    let low = |i: usize| points.iter().map(|p| p[i]).fold(f64::INFINITY, f64::min);
    let high = |i: usize| points.iter().map(|p| p[i]).fold(f64::NEG_INFINITY, f64::max);
    if points.is_empty() { [0.0; 4] } else { [low(0), low(1), high(0) - low(0), high(1) - low(1)] }
}

fn wider([x, y, w, h]: Area, by: f64) -> Area {
    [x - by, y - by, w + 2.0 * by, h + 2.0 * by]
}

fn date() -> Obj {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (days, s) = ((now / 86400) as i64, now % 86400);
    // The civil calendar, counted from a March so that leap days come last.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + i64::from(m <= 2);
    Obj::words(&format!("D:{y:04}{m:02}{d:02}{:02}{:02}{:02}Z", s / 3600, s / 60 % 60, s % 60))
}

/// Draws in an area with its lower left corner at 0, as PDF counts.
struct Pen {
    area: Area,
    out: String,
}

impl Pen {
    fn new(area: Area) -> Pen {
        Pen { area, out: String::new() }
    }

    fn at(&self, [x, y]: Point) -> String {
        format!("{:.3} {:.3}", x - self.area[0], self.area[1] + self.area[3] - y)
    }

    fn put(&mut self, what: &str) -> &mut Pen {
        self.out += what;
        self.out.push('\n');
        self
    }

    fn fill(&mut self, [r, g, b]: Colour) -> &mut Pen {
        self.put(&format!("{r:.3} {g:.3} {b:.3} rg"))
    }

    /// Lines with round ends and corners.
    fn stroke(&mut self, [r, g, b]: Colour, width: f64) -> &mut Pen {
        self.put(&format!("{r:.3} {g:.3} {b:.3} RG {width:.3} w 1 J 1 j"))
    }

    fn line(&mut self, points: &[Point]) -> &mut Pen {
        for (i, p) in points.iter().enumerate() {
            let at = self.at(*p);
            self.put(&format!("{at} {}", if i == 0 { "m" } else { "l" }));
        }
        self
    }

    fn area(&mut self, [x, y, w, h]: Area) -> &mut Pen {
        let at = self.at([x, y + h]);
        self.put(&format!("{at} {w:.3} {h:.3} re"))
    }

    fn ellipse(&mut self, [x, y, w, h]: Area) -> &mut Pen {
        let (rx, ry) = (w / 2.0, h / 2.0);
        let (cx, cy) = (x + rx, y + ry);
        let at = |p: &Pen, dx: f64, dy: f64| p.at([cx + dx * rx, cy + dy * ry]);
        let start = at(self, 1.0, 0.0);
        self.put(&format!("{start} m"));
        for (sin, cos) in [(0.0, 1.0), (1.0, 0.0), (0.0, -1.0), (-1.0, 0.0)] {
            // Each quarter ends where the next one starts.
            let part = [(cos - ROUND * sin, sin + ROUND * cos), (ROUND * cos - sin, ROUND * sin + cos), (-sin, cos)].map(|(dx, dy)| at(self, dx, dy));
            self.put(&format!("{} c", part.join(" ")));
        }
        self.put("h")
    }

    /// A line through the points with its corners rounded off.
    fn curve(&mut self, points: &[Point]) -> &mut Pen {
        let [first, .., last] = points else { return self.line(&[points, points].concat()) };
        self.line(&[*first]);
        let mid = |a: Point, b: Point| [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
        let mut from = *first;
        for pair in points.windows(2).skip(1) {
            let (corner, to) = (pair[0], mid(pair[0], pair[1]));
            let near = |end: Point| [end[0] + (corner[0] - end[0]) * 2.0 / 3.0, end[1] + (corner[1] - end[1]) * 2.0 / 3.0];
            let part = format!("{} {} {} c", self.at(near(from)), self.at(near(to)), self.at(to));
            self.put(&part);
            from = to;
        }
        let end = self.at(*last);
        self.put(&format!("{end} l"))
    }
}

/// The two short lines at the end of an arrow, as drawzee draws them.
pub fn head(from: Point, to: Point, width: f64) -> [Point; 2] {
    let angle = (from[1] - to[1]).atan2(from[0] - to[0]);
    let long = (width * 3.0).max(6.0);
    let open = std::f64::consts::PI / 7.0;
    [open, -open].map(|by: f64| [to[0] + long * (angle + by).cos(), to[1] + long * (angle + by).sin()])
}

impl Draft {
    pub fn sight(&self, page: &Dict) -> Sight {
        Sight { shown: self.shown(page), turn: self.turn(page) }
    }

    pub fn annotations(&self, page: usize) -> Vec<Obj> {
        self.list_of(&self.page(page), "Annots")
    }

    pub fn put_annotations(&mut self, page: usize, all: Vec<Obj>) {
        self.edit_page(page, |d| if all.is_empty() { d.remove("Annots") } else { d.set("Annots", Obj::List(all)) });
    }

    /// The marks on a page that a person can do something with, the ones on top last.
    pub fn marks(&self, page: usize) -> Vec<Mark> {
        let sight = self.sight(&self.page(page));
        let mark = |(index, o): (usize, &Obj)| {
            let o = self.at(o);
            let d = o.dict()?;
            let kind = match d.get("Subtype")?.as_name()? {
                b"Highlight" => Kind::Highlight,
                b"Underline" | b"Squiggly" => Kind::Underline,
                b"StrikeOut" => Kind::Strike,
                b"Text" => Kind::Note,
                b"FreeText" => Kind::Text,
                b"Ink" if self.is_marker(d) => Kind::Marker,
                b"Ink" => Kind::Ink,
                b"Square" => Kind::Box,
                b"Circle" => Kind::Ellipse,
                b"Line" if self.list_of(d, "LE").iter().any(|o| !self.at(o).is_name("None")) => Kind::Arrow,
                b"Line" => Kind::Line,
                b"Stamp" => Kind::Picture,
                b"Polygon" | b"PolyLine" | b"Caret" | b"FileAttachment" => Kind::Other,
                _ => return None,
            };
            let flags = self.of(d, "F").int().unwrap_or(0);
            // Invisible, or not to be seen on a screen.
            if flags & 0x22 != 0 {
                return None;
            }
            let area = sight.area_from(self.numbers::<4>(d, "Rect")?);
            let text = self.of(d, "Contents").text().unwrap_or_default().replace("\r\n", "\n").replace('\r', "\n");
            Some(Mark {
                index,
                kind,
                area,
                look: self.look_of(d, kind, area, &text, sight),
                text,
                // Read only, or locked.
                free: flags & 0xc0 == 0,
            })
        };
        self.annotations(page).iter().enumerate().filter_map(mark).collect()
    }

    /// A line by hand that darkens what is under it: it says so, or its drawing does.
    fn is_marker(&self, d: &Dict) -> bool {
        let darkens = || {
            let look = self.of(&self.dict_of(d, "AP"), "N");
            let states = self.dict_of(&self.dict_of(look.dict()?, "Resources"), "ExtGState");
            Some(states.iter().any(|(_, s)| self.at(s).dict().is_some_and(|s| self.of(s, "BM").is_name("Multiply"))))
        };
        d.is("IT", "InkHighlight") || darkens().unwrap_or_default()
    }

    /// Reads what a mark is made of. `None` when something in it would be lost by drawing it again.
    fn look_of(&self, d: &Dict, kind: Kind, area: Area, text: &str, sight: Sight) -> Option<Look> {
        let shown = self.of(&self.dict_of(d, "AP"), "N");
        if !matches!(shown, Obj::Stream(..) | Obj::Null) || d.has("Path") || d.has("Measure") {
            return None;
        }
        let colour = |key| shade(&self.list_of(d, key).iter().map(|o| self.at(o).number()).collect::<Option<Vec<_>>>()?);
        let alpha = self.of(d, "CA").number().unwrap_or(1.0).clamp(0.0, 1.0);
        let look = |lines, width, colour| Look { kind, lines, width, colour, fill: None, alpha };
        let seen = |all: &[Obj]| -> Option<Vec<Point>> {
            let all: Vec<f64> = all.iter().map(|o| self.at(o).number().filter(|n| n.is_finite())).collect::<Option<_>>()?;
            all.len().is_multiple_of(2).then(|| all.as_chunks::<2>().0.iter().map(|p| sight.seen(*p)).collect())
        };
        // Letters lie on their side when the page was turned after they were written.
        if let (Kind::Note | Kind::Text, Obj::Stream(s, _)) = (kind, &shown)
            && self.numbers::<6>(s, "Matrix").map(|m| Obj::numbers(&m)) != Some(sight.matrix())
        {
            return None;
        }
        match kind {
            Kind::Note => {
                let ours = d.is("Name", "Comment") && (area[2] - NOTE).abs() < 0.1 && (area[3] - NOTE).abs() < 0.1;
                ours.then_some(look(vec![corners(area)], 1.0, colour("C")?))
            }
            Kind::Text => {
                // Only text with lines that end where AB+ would end them.
                if ["RC", "DS", "CL", "C", "IT"].iter().any(|k| d.has(k)) || self.of(d, "Q").int().unwrap_or(0) != 0 {
                    return None;
                }
                let (size, ink) = self.written_style(d);
                let [w, h] = extent(text, size);
                let fits = (w - area[2]).abs() < 1.0 && (h - area[3]).abs() < 1.0 && FACE.missing(text).is_empty();
                fits.then_some(look(vec![corners(area)], size, ink))
            }
            Kind::Highlight | Kind::Underline | Kind::Strike => {
                let points = seen(&self.list_of(d, "QuadPoints"))?;
                let level = |q: &[Point; 4]| {
                    let [x, y, w, h] = around(q);
                    q.iter().all(|p| [x, x + w].iter().any(|v| (v - p[0]).abs() < 0.1) && [y, y + h].iter().any(|v| (v - p[1]).abs() < 0.1))
                };
                let (quads, rest) = points.as_chunks::<4>();
                let good = !quads.is_empty() && rest.is_empty() && quads.iter().all(level) && !d.is("Subtype", "Squiggly");
                good.then_some(look(quads.iter().map(|q| corners(around(q))).collect(), 1.0, colour("C")?))
            }
            Kind::Ink | Kind::Marker | Kind::Line | Kind::Arrow | Kind::Box | Kind::Ellipse => {
                let width = self.plain_line(d)?;
                let mut out = look(Vec::new(), width, colour("C")?);
                match kind {
                    Kind::Ink | Kind::Marker => {
                        let all = self.list_of(d, "InkList");
                        out.lines = all.iter().map(|l| seen(self.at(l).list()?)).collect::<Option<_>>()?;
                        let count = out.lines.iter().map(Vec::len).sum::<usize>();
                        (count <= MOST && !out.lines.is_empty() && out.lines.iter().all(|l| !l.is_empty())).then_some(out)
                    }
                    Kind::Line | Kind::Arrow => {
                        let more = ["LL", "LLE", "LLO", "IC"].iter().any(|k| d.has(k)) || self.of(d, "Cap") == Obj::Bool(true);
                        let mut ends = seen(&self.list_of(d, "L")).filter(|e| e.len() == 2 && !more)?;
                        let heads: Vec<Obj> = self.list_of(d, "LE").iter().map(|o| self.at(o)).collect();
                        match &heads[..] {
                            [] => {}
                            [a, b] if a.is_name("None") && (b.is_name("None") || b.is_name("OpenArrow")) => {}
                            [a, b] if a.is_name("OpenArrow") && b.is_name("None") => ends.reverse(),
                            _ => return None,
                        }
                        out.lines = vec![ends];
                        Some(out)
                    }
                    _ => {
                        // The rectangle has the line in it, and sometimes more room.
                        let [l, b, r, t] = self.numbers::<4>(d, "Rect")?;
                        let [left, top, right, bottom] = self.numbers::<4>(d, "RD").unwrap_or([0.0; 4]).map(|n| n + width / 2.0);
                        let inner = [l.min(r) + left, b.min(t) + bottom, l.max(r) - right, b.max(t) - top];
                        if inner[2] < inner[0] || inner[3] < inner[1] {
                            return None;
                        }
                        out.lines = vec![corners(sight.area_from(inner))];
                        if !self.list_of(d, "IC").is_empty() {
                            out.fill = Some(colour("IC")?);
                        }
                        Some(out)
                    }
                }
            }
            Kind::Picture | Kind::Other => None,
        }
    }

    /// The width of a mark's line, when it has no dashes, clouds or other effects.
    fn plain_line(&self, d: &Dict) -> Option<f64> {
        let effect = self.dict_of(d, "BE");
        if effect.has("S") && !effect.is("S", "S") {
            return None;
        }
        let style = self.dict_of(d, "BS");
        let border = self.list_of(d, "Border");
        if (style.has("S") && !style.is("S", "S")) || (!d.has("BS") && border.len() > 3) {
            return None;
        }
        let width = if d.has("BS") { self.of(&style, "W").number() } else { border.get(2).and_then(|w| self.at(w).number()) };
        width.or(Some(1.0)).filter(|w| *w > 0.0 && *w < 1000.0)
    }

    /// Puts a mark on a page, with what `pen` drew.
    fn add_mark(&mut self, page: usize, kind: &str, pen: Pen, resources: Dict, more: Dict) {
        let sight = self.sight(&self.page(page));
        let shown = self.appearance(&pen, sight, resources);
        let mut d = Dict::default()
            .with("Type", Obj::name("Annot"))
            .with("Subtype", Obj::name(kind))
            .with("Rect", Obj::numbers(&sight.area_to(pen.area)))
            .with("F", Obj::Int(PRINTS))
            .with("CreationDate", date())
            .with("M", date())
            .with("AP", Obj::Dict(Dict::default().with("N", shown)));
        more.iter().for_each(|(k, v)| d.put(k.to_vec(), v.clone()));
        self.put_mark(page, d);
    }

    /// Adds an annotation, over the others.
    fn put_mark(&mut self, page: usize, mut d: Dict) {
        if let Some(p) = self.pages.get(page) {
            d.set("P", self.reference(p.num));
        }
        let mut all = self.annotations(page);
        all.push(self.add(Obj::Dict(d)));
        self.put_annotations(page, all);
    }

    fn appearance(&mut self, pen: &Pen, sight: Sight, resources: Dict) -> Obj {
        let d = Dict::default()
            .with("Type", Obj::name("XObject"))
            .with("Subtype", Obj::name("Form"))
            .with("BBox", Obj::numbers(&[0.0, 0.0, pen.area[2], pen.area[3]]))
            .with("Matrix", sight.matrix())
            .with("Group", Obj::Dict(Dict::default().with("S", Obj::name("Transparency"))))
            .with("Resources", Obj::Dict(resources));
        let packed = Data::new(rune_deflate::compress_zlib(pen.out.as_bytes(), 6));
        self.add(Obj::Stream(d.with("Filter", Obj::name("FlateDecode")), packed))
    }

    /// Highlights, underlines or strikes out lines of text.
    pub fn mark_text(&mut self, page: usize, kind: Kind, lines: &[Area], colour: Colour) {
        if !lines.is_empty() {
            self.add_look(page, &Look { lines: lines.iter().map(|l| corners(*l)).collect(), ..Look::new(kind, &[], 1.0, colour) }, "");
        }
    }

    /// Adds a mark of any kind but a picture. `text` is what a note says, or what is written.
    pub fn add_look(&mut self, page: usize, look: &Look, text: &str) {
        let (pen, resources) = self.drawn(look, text);
        let mut more = Dict::default();
        if matches!(look.kind, Kind::Note | Kind::Text) {
            more.set("Contents", Obj::words(text));
        }
        self.describe(page, look, &mut more);
        let name = match look.kind {
            Kind::Highlight => "Highlight",
            Kind::Underline => "Underline",
            Kind::Strike => "StrikeOut",
            Kind::Note => "Text",
            Kind::Text => "FreeText",
            Kind::Line | Kind::Arrow => "Line",
            Kind::Box => "Square",
            Kind::Ellipse => "Circle",
            Kind::Ink | Kind::Marker | Kind::Picture | Kind::Other => "Ink",
        };
        self.add_mark(page, name, pen, resources, more);
    }

    /// Draws a mark again with another look. What else is known about it, such as who made it, stays.
    pub fn reshape(&mut self, page: usize, index: usize, look: &Look, text: &str) {
        let (pen, resources) = self.drawn(look, text);
        let sight = self.sight(&self.page(page));
        let shown = self.appearance(&pen, sight, resources);
        let mut more = Dict::default();
        self.describe(page, look, &mut more);
        self.edit_mark(page, index, |d| {
            ["RD", "Border", "BE", "AS"].iter().for_each(|k| d.remove(k));
            more.iter().for_each(|(k, v)| d.put(k.to_vec(), v.clone()));
            d.set("Rect", Obj::numbers(&sight.area_to(pen.area)));
            d.set("AP", Obj::Dict(Dict::default().with("N", shown)));
            d.set("M", date());
        });
    }

    /// The facts of a look, for programs that draw marks themselves.
    fn describe(&self, page: usize, look: &Look, d: &mut Dict) {
        let sight = self.sight(&self.page(page));
        let flat = |points: &[Point]| points.iter().flat_map(|p| sight.to_page(*p)).collect::<Vec<_>>();
        if look.alpha < 1.0 {
            d.set("CA", Obj::real(look.alpha));
        }
        if look.kind == Kind::Text {
            let [r, g, b] = look.colour;
            d.set("DA", Obj::words(&format!("{r:.3} {g:.3} {b:.3} rg /Helv {} Tf", look.width)));
            d.set("BS", Obj::Dict(Dict::default().with("W", Obj::Int(0))));
            return;
        }
        d.set("C", Obj::numbers(&look.colour));
        match look.kind {
            Kind::Note => return d.set("Name", Obj::name("Comment")),
            Kind::Highlight | Kind::Underline | Kind::Strike => {
                // The corners of each line in the order that every program expects, which is not the one that is written down.
                let quads = look.lines.iter().flat_map(|l| {
                    let [x, y, w, h] = around(l);
                    flat(&[[x, y], [x + w, y], [x, y + h], [x + w, y + h]])
                });
                return d.set("QuadPoints", Obj::numbers(&quads.collect::<Vec<_>>()));
            }
            Kind::Ink | Kind::Marker => d.set("InkList", Obj::List(look.lines.iter().map(|l| Obj::numbers(&flat(l))).collect())),
            Kind::Line | Kind::Arrow => {
                d.set("L", Obj::numbers(&flat(&look.lines.concat())));
                let end = if look.kind == Kind::Arrow { "OpenArrow" } else { "None" };
                d.set("LE", Obj::List(vec![Obj::name("None"), Obj::name(end)]));
            }
            _ => {}
        }
        if look.kind == Kind::Marker {
            d.set("IT", Obj::name("InkHighlight"));
        }
        if let Some(fill) = look.fill {
            d.set("IC", Obj::numbers(&fill));
        }
        d.set("BS", Obj::Dict(Dict::default().with("W", Obj::real(look.width)).with("S", Obj::name("S"))));
    }

    fn drawn(&mut self, look: &Look, text: &str) -> (Pen, Dict) {
        let (colour, width, frame) = (look.colour, look.width, look.frame());
        match look.kind {
            Kind::Text => return self.written([frame[0], frame[1]], text, width, colour),
            Kind::Note => return (note([frame[0], frame[1]], colour), Dict::default()),
            _ => {}
        }
        let two = look.two().unwrap_or_default();
        let ends = if look.kind == Kind::Arrow { head(two[0], two[1], width) } else { two };
        let room = match look.kind {
            Kind::Highlight | Kind::Underline | Kind::Strike => 1.0,
            Kind::Box | Kind::Ellipse => width / 2.0,
            _ => width,
        };
        let all = around(&[look.lines.concat(), ends.to_vec()].concat());
        let mut pen = Pen::new(wider(all, room));
        let darkens = matches!(look.kind, Kind::Highlight | Kind::Marker);
        let resources = if darkens || look.alpha < 1.0 { state(&mut pen, darkens, look.alpha) } else { Dict::default() };
        if look.kind == Kind::Highlight {
            pen.fill(colour);
            look.lines.iter().for_each(|l| _ = pen.area(around(l)));
            pen.put("f");
            return (pen, resources);
        }
        if let Some(fill) = look.fill {
            pen.fill(fill);
        }
        pen.stroke(colour, width);
        let ends_with = if look.fill.is_some() { "B" } else { "S" };
        match look.kind {
            Kind::Underline | Kind::Strike => {
                for [x, y, w, h] in look.lines.iter().map(|l| around(l)) {
                    let at = y + h * if look.kind == Kind::Underline { 0.93 } else { 0.56 };
                    pen.stroke(colour, (h * 0.07).max(0.5)).line(&[[x, at], [x + w, at]]).put("S");
                }
            }
            Kind::Box => _ = pen.put("0 j").area(frame).put(ends_with),
            Kind::Ellipse => _ = pen.ellipse(frame).put(ends_with),
            Kind::Line => _ = pen.line(&two).put("S"),
            Kind::Arrow => _ = pen.line(&two).line(&[ends[0], two[1], ends[1]]).put("S"),
            // One path, so that a line which crosses itself is as dark there as elsewhere.
            _ => {
                look.lines.iter().for_each(|l| _ = pen.curve(l));
                pen.put("S");
            }
        }
        (pen, resources)
    }

    pub fn add_note(&mut self, page: usize, at: Point, text: &str, colour: Colour) {
        self.add_look(page, &Look::new(Kind::Note, &[at], 1.0, colour), text);
    }

    /// Writes on a page, with the top left corner of the text at `at`.
    pub fn add_text(&mut self, page: usize, at: Point, text: &str, size: f64, colour: Colour) {
        self.add_look(page, &Look::new(Kind::Text, &[at], size, colour), text);
    }

    fn written(&mut self, [x, y]: Point, text: &str, size: f64, colour: Colour) -> (Pen, Dict) {
        let [w, h] = extent(text, size);
        let mut pen = Pen::new([x, y, w, h]);
        pen.fill(colour).put("BT").put(&format!("/{} {size} Tf", super::font::NAME));
        for (i, line) in text.split('\n').enumerate() {
            let at = pen.at([x + PAD, y + PAD + first_line(size) + i as f64 * size * LINE]);
            pen.put(&format!("1 0 0 1 {at} Tm {}", FACE.shown(line)));
        }
        pen.put("ET");
        (pen, self.letters(text))
    }

    pub fn add_picture(&mut self, page: usize, area: Area, picture: &Picture, says: &str) {
        let image = picture.add(self);
        let mut pen = Pen::new(area);
        // White paper around a signature doesn't hide the line under it.
        let resources = if picture.is_whole() && says == SIGNATURE { state(&mut pen, true, 1.0) } else { Dict::default() };
        pen.put(&format!("{:.3} 0 0 {:.3} 0 0 cm /Im0 Do", area[2], area[3]));
        let resources = resources.with("XObject", Obj::Dict(Dict::default().with("Im0", image)));
        let more = if says.is_empty() { Dict::default() } else { Dict::default().with("Contents", Obj::words(says)) };
        self.add_mark(page, "Stamp", pen, resources, more);
    }

    pub fn remove_mark(&mut self, page: usize, index: usize) {
        self.remove_marks(page, &[index]);
    }

    /// Removes marks, with the notes that open from them and the answers to them.
    pub fn remove_marks(&mut self, page: usize, which: &[usize]) {
        let all = self.annotations(page);
        let gone: Vec<u32> = which.iter().filter_map(|i| all.get(*i)?.reference()).collect();
        let goes = |i: usize, o: &Obj| {
            let o = self.at(o);
            let leads = |key| o.dict().and_then(|d| d.get(key)).and_then(Obj::reference).is_some_and(|n| gone.contains(&n));
            which.contains(&i) || leads("IRT") || (leads("Parent") && o.dict().is_some_and(|d| d.is("Subtype", "Popup")))
        };
        let left = all.iter().enumerate().filter(|(i, o)| !goes(*i, o)).map(|(_, o)| o.clone()).collect();
        self.put_annotations(page, left);
    }

    /// Adds a copy of a mark beside it, over all others.
    pub fn duplicate_mark(&mut self, page: usize, index: usize, by: Point) {
        let Some(mut d) = self.annotations(page).get(index).and_then(|o| self.at(o).dict().cloned()) else { return };
        // The name is for one mark, and so are its window and its place in a conversation or a structure.
        ["NM", "Popup", "IRT", "RT", "StructParent"].iter().for_each(|k| d.remove(k));
        d.set("CreationDate", date());
        self.put_mark(page, d);
        self.move_mark(page, self.annotations(page).len() - 1, by);
    }

    /// Changes a mark, wherever it is kept.
    pub fn edit_mark(&mut self, page: usize, index: usize, f: impl FnOnce(&mut Dict)) {
        let mut all = self.annotations(page);
        let Some(o) = all.get_mut(index) else { return };
        if let Some(n) = o.reference() {
            self.edit(n, f);
        } else if let Some(d) = o.dict_mut() {
            f(d);
        }
        self.put_annotations(page, all);
    }

    pub fn move_mark(&mut self, page: usize, index: usize, by: Point) {
        let sight = self.sight(&self.page(page));
        let (a, b) = (sight.to_page([0.0, 0.0]), sight.to_page(by));
        let by = [b[0] - a[0], b[1] - a[1]];
        let Some(d) = self.annotations(page).get(index).and_then(|o| self.at(o).dict().cloned()) else { return };
        // The drawing goes where the rectangle is. The rest is for programs that draw it again.
        let mut moved: Vec<(&str, Obj)> = Vec::new();
        for key in ["Rect", "QuadPoints", "L", "Vertices", "CL", "InkList"] {
            let shift = |all: Vec<Obj>| {
                Obj::List(all.iter().enumerate().map(|(i, o)| self.at(o).number().map_or(Obj::Null, |n| Obj::real(n + by[i % 2]))).collect())
            };
            let all = self.list_of(&d, key);
            if key == "InkList" && !all.is_empty() {
                moved.push((key, Obj::List(all.iter().map(|l| shift(self.at(l).list().map(<[Obj]>::to_vec).unwrap_or_default())).collect())));
            } else if !all.is_empty() {
                moved.push((key, shift(all)));
            }
        }
        self.edit_mark(page, index, |d| {
            moved.into_iter().for_each(|(k, v)| d.set(k, v));
            d.set("M", date());
        });
    }

    /// Gives a picture another size. Its drawing is stretched to it.
    pub fn size_mark(&mut self, page: usize, index: usize, area: Area) {
        let rect = self.sight(&self.page(page)).area_to(area);
        self.edit_mark(page, index, |d| d.set("Rect", Obj::numbers(&rect)));
    }

    /// Changes what a note says, or text that is written on a page.
    pub fn reword(&mut self, page: usize, mark: &Mark, text: &str) {
        if mark.kind != Kind::Text {
            return self.edit_mark(page, mark.index, |d| {
                d.set("Contents", Obj::words(text));
                d.remove("RC");
                d.set("M", date());
            });
        }
        let (size, colour) = self.style(page, mark.index);
        self.reshape(page, mark.index, &Look::new(Kind::Text, &[[mark.area[0], mark.area[1]]], size, colour), text);
        self.edit_mark(page, mark.index, |d| {
            ["RC", "DS", "CL", "IT", "Q", "C"].iter().for_each(|k| d.remove(k));
            d.set("Contents", Obj::words(text));
        });
    }

    /// The size and the colour of text that is written on a page.
    pub fn style(&self, page: usize, index: usize) -> (f64, Colour) {
        self.annotations(page).get(index).and_then(|o| Some(self.written_style(self.at(o).dict()?))).unwrap_or((12.0, [0.0; 3]))
    }

    fn written_style(&self, d: &Dict) -> (f64, Colour) {
        let Obj::Text(look) = self.of(d, "DA") else { return (12.0, [0.0; 3]) };
        let (size, colour) = super::forms::look(&look);
        (if size > 0.0 { size } else { 12.0 }, colour)
    }
}

/// The width and height of text, with the room around it.
pub fn extent(text: &str, size: f64) -> [f64; 2] {
    let wide = text.split('\n').map(|l| FACE.wide(l)).fold(0.0, f64::max) * size;
    [wide + 2.0 * PAD, text.split('\n').count() as f64 * size * LINE + 2.0 * PAD]
}

/// The sign that stands for a note, with its top left corner at `x` and `y`.
fn note([x, y]: Point, colour: Colour) -> Pen {
    let mut pen = Pen::new([x, y, NOTE, NOTE]);
    pen.fill(colour).stroke(colour.map(|c| c * 0.45), 1.0);
    pen.line(&[[1.0, 2.0], [23.0, 2.0], [23.0, 18.0], [12.0, 18.0], [7.0, 23.0], [7.0, 18.0], [1.0, 18.0]].map(|p| [x + p[0], y + p[1]])).put("b");
    for i in 0..3 {
        let at = y + 6.5 + 3.5 * f64::from(i);
        pen.line(&[[x + 5.0, at], [x + if i == 2 { 13.0 } else { 19.0 }, at]]).put("S");
    }
    pen
}

/// How far below the top of its line the letters stand.
pub fn first_line(size: f64) -> f64 {
    size * (LINE + FACE.up - FACE.down) / 2.0
}

/// What is drawn from here on lets `alpha` of it be seen, and can darken what is under it, as a marker does.
fn state(pen: &mut Pen, darkens: bool, alpha: f64) -> Dict {
    pen.put("/G0 gs");
    let mut how = Dict::default().with("Type", Obj::name("ExtGState"));
    if darkens {
        how.set("BM", Obj::name("Multiply"));
    }
    if alpha < 1.0 {
        how = how.with("CA", Obj::real(alpha)).with("ca", Obj::real(alpha));
    }
    Dict::default().with("ExtGState", Obj::Dict(Dict::default().with("G0", Obj::Dict(how))))
}
