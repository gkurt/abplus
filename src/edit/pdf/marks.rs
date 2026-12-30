//! Marks on pages, which PDF calls annotations. Each gets its own drawing, an appearance stream, so that every viewer shows it the
//! same way. Places here are those that a person sees: from the top left corner of the page as it is turned, in points.

use std::time::SystemTime;

use super::draft::{Draft, Rect};
use super::font::FACE;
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
const LINE: f64 = 1.25;
/// Room around written text.
const PAD: f64 = 2.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Highlight,
    Underline,
    Strike,
    Note,
    Text,
    Ink,
    Box,
    Arrow,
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

/// The two short lines at the end of an arrow.
pub fn head(from: Point, to: Point, width: f64) -> [Point; 2] {
    let angle = (from[1] - to[1]).atan2(from[0] - to[0]);
    let long = 6.0 + width * 3.0;
    [0.45, -0.45].map(|by: f64| [to[0] + long * (angle + by).cos(), to[1] + long * (angle + by).sin()])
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
                b"Ink" => Kind::Ink,
                b"Square" => Kind::Box,
                b"Line" => Kind::Arrow,
                b"Stamp" => Kind::Picture,
                b"Circle" | b"Polygon" | b"PolyLine" | b"Caret" | b"FileAttachment" => Kind::Other,
                _ => return None,
            };
            let flags = self.of(d, "F").int().unwrap_or(0);
            // Invisible, or not to be seen on a screen.
            if flags & 0x22 != 0 {
                return None;
            }
            let [a, b, c, e] = self.numbers::<4>(d, "Rect")?;
            Some(Mark {
                index,
                kind,
                area: sight.area_from([a, b, c, e]),
                text: self.of(d, "Contents").text().unwrap_or_default().replace("\r\n", "\n").replace('\r', "\n"),
                // Read only, or locked.
                free: flags & 0xc0 == 0,
            })
        };
        self.annotations(page).iter().enumerate().filter_map(mark).collect()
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
        if let Some(p) = self.pages.get(page) {
            d.set("P", self.reference(p.num));
        }
        more.iter().for_each(|(k, v)| d.put(k.to_vec(), v.clone()));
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
        if lines.is_empty() {
            return;
        }
        let sight = self.sight(&self.page(page));
        let corners: Vec<Point> = lines.iter().flat_map(|[x, y, w, h]| [[*x, *y], [x + w, y + h]]).collect();
        let mut pen = Pen::new(wider(around(&corners), 1.0));
        let mut resources = Dict::default();
        if kind == Kind::Highlight {
            resources = darkens(&mut pen);
            pen.fill(colour);
            lines.iter().for_each(|l| _ = pen.area(*l));
            pen.put("f");
        } else {
            for [x, y, w, h] in lines {
                let at = y + h * if kind == Kind::Underline { 0.93 } else { 0.56 };
                pen.stroke(colour, (h * 0.07).max(0.5)).line(&[[*x, at], [x + w, at]]).put("S");
            }
        }
        // The corners of each line in the order that every program expects, which is not the one that is written down.
        let quads: Vec<f64> =
            lines.iter().flat_map(|[x, y, w, h]| [[*x, *y], [x + w, *y], [*x, y + h], [x + w, y + h]]).flat_map(|p| sight.to_page(p)).collect();
        let name = match kind {
            Kind::Highlight => "Highlight",
            Kind::Underline => "Underline",
            _ => "StrikeOut",
        };
        self.add_mark(page, name, pen, resources, Dict::default().with("C", Obj::numbers(&colour)).with("QuadPoints", Obj::numbers(&quads)));
    }

    pub fn add_note(&mut self, page: usize, [x, y]: Point, text: &str, colour: Colour) {
        let mut pen = Pen::new([x, y, NOTE, NOTE]);
        let dark = colour.map(|c| c * 0.45);
        pen.fill(colour).stroke(dark, 1.0);
        pen.line(&[[1.0, 2.0], [23.0, 2.0], [23.0, 18.0], [12.0, 18.0], [7.0, 23.0], [7.0, 18.0], [1.0, 18.0]].map(|p| [x + p[0], y + p[1]]))
            .put("b");
        for i in 0..3 {
            let at = y + 6.5 + 3.5 * f64::from(i);
            pen.line(&[[x + 5.0, at], [x + if i == 2 { 13.0 } else { 19.0 }, at]]).put("S");
        }
        let more = Dict::default().with("Contents", Obj::words(text)).with("Name", Obj::name("Comment")).with("C", Obj::numbers(&colour));
        self.add_mark(page, "Text", pen, Dict::default(), more);
    }

    /// Writes on a page, with the top left corner of the text at `at`.
    pub fn add_text(&mut self, page: usize, at: Point, text: &str, size: f64, colour: Colour) {
        let (pen, resources) = self.written(at, text, size, colour);
        let [r, g, b] = colour;
        let more = Dict::default()
            .with("Contents", Obj::words(text))
            .with("DA", Obj::words(&format!("{r:.3} {g:.3} {b:.3} rg /Helv {size} Tf")))
            .with("BS", Obj::Dict(Dict::default().with("W", Obj::Int(0))));
        self.add_mark(page, "FreeText", pen, resources, more);
    }

    fn written(&mut self, [x, y]: Point, text: &str, size: f64, colour: Colour) -> (Pen, Dict) {
        let lines: Vec<&str> = text.split('\n').collect();
        let wide = lines.iter().map(|l| FACE.wide(l)).fold(0.0, f64::max) * size;
        let mut pen = Pen::new([x, y, wide + 2.0 * PAD, lines.len() as f64 * size * LINE + 2.0 * PAD]);
        pen.fill(colour).put("BT").put(&format!("/{} {size} Tf", super::font::NAME));
        for (i, line) in lines.iter().enumerate() {
            let at = pen.at([x + PAD, y + PAD + first_line(size) + i as f64 * size * LINE]);
            pen.put(&format!("1 0 0 1 {at} Tm {}", FACE.shown(line)));
        }
        pen.put("ET");
        (pen, self.letters(text))
    }

    /// Lines drawn by hand.
    pub fn add_ink(&mut self, page: usize, points: &[Point], width: f64, colour: Colour) {
        let sight = self.sight(&self.page(page));
        let mut pen = Pen::new(wider(around(points), width));
        pen.stroke(colour, width).curve(points).put("S");
        let list = points.iter().flat_map(|p| sight.to_page(*p)).collect::<Vec<_>>();
        self.add_mark(page, "Ink", pen, Dict::default(), lined(colour, width).with("InkList", Obj::List(vec![Obj::numbers(&list)])));
    }

    pub fn add_box(&mut self, page: usize, area: Area, width: f64, colour: Colour) {
        let mut pen = Pen::new(wider(area, width / 2.0));
        pen.stroke(colour, width).area(area).put("S");
        self.add_mark(page, "Square", pen, Dict::default(), lined(colour, width));
    }

    pub fn add_arrow(&mut self, page: usize, from: Point, to: Point, width: f64, colour: Colour) {
        let sight = self.sight(&self.page(page));
        let [a, b] = head(from, to, width);
        let mut pen = Pen::new(wider(around(&[from, to, a, b]), width));
        pen.stroke(colour, width).line(&[from, to]).line(&[a, to, b]).put("S");
        let ends = Obj::numbers(&[sight.to_page(from), sight.to_page(to)].concat());
        let more = lined(colour, width).with("L", ends).with("LE", Obj::List(vec![Obj::name("None"), Obj::name("OpenArrow")]));
        self.add_mark(page, "Line", pen, Dict::default(), more);
    }

    pub fn add_picture(&mut self, page: usize, area: Area, picture: &Picture, says: &str) {
        let image = picture.add(self);
        let mut pen = Pen::new(area);
        // White paper around a signature doesn't hide the line under it.
        let resources = if picture.is_whole() { darkens(&mut pen) } else { Dict::default() };
        pen.put(&format!("{:.3} 0 0 {:.3} 0 0 cm /Im0 Do", area[2], area[3]));
        let resources = resources.with("XObject", Obj::Dict(Dict::default().with("Im0", image)));
        self.add_mark(page, "Stamp", pen, resources, Dict::default().with("Contents", Obj::words(says)));
    }

    /// Removes marks, with the notes that open from them and the answers to them.
    pub fn remove_mark(&mut self, page: usize, index: usize) {
        let all = self.annotations(page);
        let gone = all.get(index).and_then(Obj::reference);
        let goes = |i: usize, o: &Obj| {
            let o = self.at(o);
            let leads = |key| gone.is_some() && o.dict().and_then(|d| d.get(key)).and_then(Obj::reference) == gone;
            i == index || leads("IRT") || (leads("Parent") && o.dict().is_some_and(|d| d.is("Subtype", "Popup")))
        };
        let left = all.iter().enumerate().filter(|(i, o)| !goes(*i, o)).map(|(_, o)| o.clone()).collect();
        self.put_annotations(page, left);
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
        let (pen, resources) = self.written([mark.area[0], mark.area[1]], text, size, colour);
        let sight = self.sight(&self.page(page));
        let shown = self.appearance(&pen, sight, resources);
        self.edit_mark(page, mark.index, |d| {
            ["RC", "DS", "RD", "CL"].iter().for_each(|k| d.remove(k));
            d.set("Contents", Obj::words(text));
            d.set("Rect", Obj::numbers(&sight.area_to(pen.area)));
            d.set("AP", Obj::Dict(Dict::default().with("N", shown)));
            d.set("M", date());
        });
    }

    /// The size and the colour of text that is written on a page.
    pub fn style(&self, page: usize, index: usize) -> (f64, Colour) {
        let look = self.annotations(page).get(index).and_then(|o| Some(self.of(self.at(o).dict()?, "DA")));
        let Some(Obj::Text(look)) = look else { return (12.0, [0.0; 3]) };
        let (size, colour) = super::forms::look(&look);
        (if size > 0.0 { size } else { 12.0 }, colour)
    }
}

/// How far below the top of its line the letters stand.
pub fn first_line(size: f64) -> f64 {
    size * (LINE + FACE.up - FACE.down) / 2.0
}

/// What is drawn from here on darkens what is under it, as a marker does.
fn darkens(pen: &mut Pen) -> Dict {
    pen.put("/G0 gs");
    let how = Dict::default().with("Type", Obj::name("ExtGState")).with("BM", Obj::name("Multiply"));
    Dict::default().with("ExtGState", Obj::Dict(Dict::default().with("G0", Obj::Dict(how))))
}

fn lined(colour: Colour, width: f64) -> Dict {
    let border = Dict::default().with("W", Obj::real(width)).with("S", Obj::name("S"));
    Dict::default().with("C", Obj::numbers(&colour)).with("BS", Obj::Dict(border))
}
