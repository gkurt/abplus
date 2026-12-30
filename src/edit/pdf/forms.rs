//! Filling in forms. A field keeps its value, and each place that it shows on a page has a drawing of that value.

use super::draft::Draft;
use super::font::{FACE, NAME};
use super::marks::{Area, Colour};
use super::object::{Data, Dict, Obj, Reader};

/// Nodes above a field.
const HIGHEST: usize = 32;
/// Fields that are looked at for signatures.
const MOST: usize = 50_000;

#[derive(Clone, Debug, PartialEq)]
pub enum Control {
    Text {
        lines: bool,
        most: Option<usize>,
    },
    /// A checkbox, or one of several buttons of which one is on.
    Check {
        on: bool,
        one_of: bool,
    },
    Choice {
        options: Vec<Choice>,
        many: bool,
        typed: bool,
    },
    /// A button that does something, a signature, or a field that can't be filled in here.
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub shown: String,
    value: Obj,
    pub picked: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    /// The object of its place on the page.
    widget: u32,
    pub area: Area,
    /// What it is for.
    pub label: String,
    pub value: String,
    pub control: Control,
    pub locked: bool,
}

/// What is special about the form of a document.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Form {
    pub any: bool,
    /// It is of the XFA kind, which describes the fields in a way of its own.
    pub xfa: bool,
    /// Its pages are made by a program too.
    pub made: bool,
    /// Some values are the result of scripts, which don't run here.
    pub counts: bool,
    pub signed: bool,
}

/// The size and the colour in a default appearance, such as `/Helv 12 Tf 0 g`.
pub fn look(da: &[u8]) -> (f64, Colour) {
    let mut r = Reader::new(da, 0);
    let (mut size, mut colour, mut numbers) = (0.0, [0.0; 3], Vec::new());
    while r.at < da.len() {
        let back = r.at;
        if r.name().is_some() {
            continue;
        }
        r.at = back;
        let word = r.token();
        if word.is_empty() {
            r.at += 1;
            continue;
        }
        if let Some(n) = std::str::from_utf8(word).ok().and_then(|w| w.parse::<f64>().ok()).filter(|n| n.is_finite()) {
            numbers.push(n);
            continue;
        }
        match (word, &numbers[..]) {
            (b"Tf", [.., n]) => size = n.clamp(0.0, 1000.0),
            (b"rg" | b"g" | b"k", n) => colour = shade(n).unwrap_or(colour),
            _ => {}
        }
        numbers.clear();
    }
    (size, colour)
}

pub fn shade(n: &[f64]) -> Option<Colour> {
    let c = match n {
        [g] => [*g; 3],
        [r, g, b] => [*r, *g, *b],
        [c, m, y, k] => [c, m, y].map(|v| (1.0 - v) * (1.0 - k)),
        _ => return None,
    };
    Some(c.map(|v| v.clamp(0.0, 1.0)))
}

impl Draft {
    pub fn form(&self) -> Form {
        let root = self.root();
        let form = self.dict_of(&root, "AcroForm");
        let signs = self.of(&form, "SigFlags").int().unwrap_or(0) & 1 != 0;
        let fields = self.list_of(&form, "Fields");
        Form {
            any: !fields.is_empty(),
            xfa: self.of(&form, "XFA") != Obj::Null,
            made: self.of(&root, "NeedsRendering") == Obj::Bool(true),
            counts: !self.list_of(&form, "CO").is_empty(),
            signed: (signs || root.has("Perms") || !fields.is_empty()) && self.signatures(fields),
        }
    }

    /// Whether one of the fields holds a signature.
    fn signatures(&self, mut todo: Vec<Obj>) -> bool {
        let mut seen = 0;
        while let Some(o) = todo.pop() {
            seen += 1;
            let Some(d) = self.at(&o).dict().cloned() else { continue };
            if self.inherited(&d, "FT").is_name("Sig") && self.of(&d, "V") != Obj::Null {
                return true;
            }
            if seen < MOST {
                todo.extend(self.list_of(&d, "Kids").into_iter().take(MOST));
            }
        }
        false
    }

    /// A value of a field, which the nodes above it can have for it.
    fn inherited(&self, d: &Dict, key: &str) -> Obj {
        let mut d = d.clone();
        for _ in 0..HIGHEST {
            if d.has(key) {
                return self.of(&d, key);
            }
            let Some(above) = d.get("Parent").and_then(|p| self.at(p).dict().cloned()) else { break };
            d = above;
        }
        Obj::Null
    }

    /// The object of the field that a widget shows, which can be the widget itself.
    fn field_of(&self, widget: u32) -> u32 {
        let mut num = widget;
        for _ in 0..HIGHEST {
            let Some(d) = self.get(num).dict().cloned() else { break };
            let above = d.get("Parent").and_then(Obj::reference);
            match above {
                Some(p) if !d.has("T") => num = p,
                _ => return num,
            }
        }
        widget
    }

    /// The places where a field shows.
    fn widgets(&self, field: u32) -> Vec<u32> {
        let d = self.get(field).dict().cloned().unwrap_or_default();
        let kids: Vec<u32> = self.list_of(&d, "Kids").iter().filter_map(Obj::reference).collect();
        let own = |n: &u32| self.get(*n).dict().is_some_and(|d| d.is("Subtype", "Widget") && !d.has("T"));
        if kids.is_empty() { vec![field] } else { kids.into_iter().filter(own).collect() }
    }

    pub fn fields(&self, page: usize) -> Vec<Field> {
        let sight = self.sight(&self.page(page));
        let mut out = Vec::new();
        for widget in self.annotations(page).iter().filter_map(Obj::reference) {
            let Some(d) = self.get(widget).dict().filter(|d| d.is("Subtype", "Widget")).cloned() else { continue };
            // Invisible, or not to be seen on a screen.
            let hidden = self.of(&d, "F").int().unwrap_or(0) & 0x22 != 0;
            let Some(rect) = self.numbers::<4>(&d, "Rect").filter(|_| !hidden) else { continue };
            let kind = self.inherited(&d, "FT");
            let flags = self.inherited(&d, "Ff").int().unwrap_or(0);
            let is = |bit: u32| flags & (1 << (bit - 1)) != 0;
            let value = self.inherited(&d, "V");
            let control = match kind.as_name() {
                // Passwords, files and formatted text.
                Some(b"Tx") if is(14) || is(21) || is(26) => Control::Other,
                Some(b"Tx") => {
                    let most = self.inherited(&d, "MaxLen").int().and_then(|n| usize::try_from(n).ok()).filter(|n| *n > 0);
                    Control::Text { lines: is(13), most }
                }
                Some(b"Btn") if is(17) => Control::Other,
                Some(b"Btn") => {
                    let on = self.on_name(&d).is_some_and(|n| self.of(&d, "AS") == Obj::Name(n));
                    Control::Check { on, one_of: is(16) }
                }
                Some(b"Ch") => {
                    let mine: Vec<Obj> = value.list().map_or_else(|| vec![value.clone()], <[Obj]>::to_vec);
                    let mut options = Vec::new();
                    for o in self.list_of(&Dict::default().with("Opt", self.inherited(&d, "Opt")), "Opt").iter().take(5000) {
                        let o = self.at(o);
                        let (value, shown) = match o.list() {
                            Some([v, s, ..]) => (self.at(v), self.at(s)),
                            _ => (o.clone(), o),
                        };
                        let picked = mine.iter().any(|m| m.text().is_some() && m.text() == value.text());
                        options.push(Choice { shown: shown.text().unwrap_or_default(), value, picked });
                    }
                    Control::Choice { options, many: is(22), typed: is(18) && is(19) }
                }
                _ => Control::Other,
            };
            let picked = |o: &[Choice]| o.iter().filter(|c| c.picked).map(|c| &*c.shown).collect::<Vec<_>>().join(", ");
            let value = match &control {
                Control::Choice { options, .. } if options.iter().any(|o| o.picked) => picked(options),
                _ => value.text().unwrap_or_default().replace("\r\n", "\n").replace('\r', "\n"),
            };
            let label = [self.inherited(&d, "TU"), self.inherited(&d, "T")].iter().find_map(|t| t.text().filter(|t| !t.is_empty()));
            out.push(Field { widget, area: sight.area_from(rect), label: label.unwrap_or_default(), value, control, locked: is(1) });
        }
        out
    }

    /// What a checkbox calls being on.
    fn on_name(&self, widget: &Dict) -> Option<Vec<u8>> {
        let shown = self.dict_of(&self.dict_of(widget, "AP"), "N");
        shown.iter().map(|(k, _)| k).find(|k| *k != b"Off").map(<[u8]>::to_vec)
    }

    /// A change of a field can show on other pages too.
    fn touch(&mut self, widgets: &[u32]) {
        for i in 0..self.pages.len() {
            let here = self.annotations(i).iter().filter_map(Obj::reference).any(|n| widgets.contains(&n));
            if here {
                self.edit_page(i, |_| ());
            }
        }
    }

    pub fn fill(&mut self, field: &Field, text: &str) {
        let num = self.field_of(field.widget);
        self.edit(num, |d| {
            d.set("V", Obj::words(text));
            ["RV", "I"].iter().for_each(|k| d.remove(k));
        });
        self.redraw(num, text, &[]);
    }

    /// Picks options of a list by their place in it.
    pub fn choose(&mut self, field: &Field, picked: &[usize]) {
        let Control::Choice { options, .. } = &field.control else { return };
        let num = self.field_of(field.widget);
        let all: Vec<&Choice> = picked.iter().filter_map(|i| options.get(*i)).collect();
        let value = match &all[..] {
            [] => Obj::Null,
            [one] => one.value.clone(),
            more => Obj::List(more.iter().map(|c| c.value.clone()).collect()),
        };
        self.edit(num, |d| {
            d.set("V", value);
            d.set("I", Obj::List(picked.iter().map(|i| Obj::Int(*i as i64)).collect()));
        });
        let shown: Vec<&str> = all.iter().map(|c| &*c.shown).collect();
        let options: Vec<(String, bool)> = options.iter().enumerate().map(|(i, o)| (o.shown.clone(), picked.contains(&i))).collect();
        self.redraw(num, &shown.join(", "), &options);
    }

    /// Turns a checkbox on or off, or one of several buttons on.
    pub fn check(&mut self, field: &Field) {
        let Control::Check { on, one_of } = field.control else { return };
        if on && one_of {
            return;
        }
        let num = self.field_of(field.widget);
        let widget = self.get(field.widget).dict().cloned().unwrap_or_default();
        let name = self.on_name(&widget).unwrap_or_else(|| {
            self.draw_check(field.widget);
            b"Yes".to_vec()
        });
        let value = if on { Obj::name("Off") } else { Obj::Name(name) };
        self.edit(num, |d| d.set("V", value.clone()));
        let all = self.widgets(num);
        for w in &all {
            let d = self.get(*w).dict().cloned().unwrap_or_default();
            let mine = self.on_name(&d).map(Obj::Name) == Some(value.clone());
            self.edit(*w, |d| d.set("AS", if mine { value.clone() } else { Obj::name("Off") }));
        }
        self.touch(&all);
    }

    /// A box without drawings of its own gets a tick.
    fn draw_check(&mut self, widget: u32) {
        let d = self.get(widget).dict().cloned().unwrap_or_default();
        let (w, h, start) = self.frame(&d);
        let (_, [r, g, b]) = self.style_of(&d);
        let side = w.min(h);
        let at = |x: f64, y: f64| format!("{:.3} {:.3}", w / 2.0 + side * x, h / 2.0 + side * y);
        let tick =
            format!("{start}{r:.3} {g:.3} {b:.3} RG {:.3} w 1 J 1 j {} m {} l {} l S", side * 0.1, at(-0.26, 0.0), at(-0.07, -0.2), at(0.28, 0.24));
        let yes = self.form_of(&d, (w, h), tick, Dict::default());
        let no = self.form_of(&d, (w, h), start, Dict::default());
        self.edit(widget, |d| d.set("AP", Obj::Dict(Dict::default().with("N", Obj::Dict(Dict::default().with("Yes", yes).with("Off", no))))));
    }

    /// The size and the colour of the text in a field. A size of 0 means that the field decides.
    pub fn field_look(&self, field: &Field) -> (f64, Colour) {
        self.style_of(&self.get(field.widget).dict().cloned().unwrap_or_default())
    }

    fn style_of(&self, widget: &Dict) -> (f64, Colour) {
        let own = self.inherited(widget, "DA");
        let da = if own == Obj::Null { self.of(&self.dict_of(&self.root(), "AcroForm"), "DA") } else { own };
        if let Obj::Text(da) = da { look(&da) } else { (0.0, [0.0; 3]) }
    }

    /// The width and height of a widget as it is read, and its background and border.
    fn frame(&self, widget: &Dict) -> (f64, f64, String) {
        let [a, b, c, d] = self.numbers::<4>(widget, "Rect").unwrap_or([0.0, 0.0, 1.0, 1.0]);
        let (w, h) = ((c - a).abs().max(1.0), (d - b).abs().max(1.0));
        let looks = self.dict_of(widget, "MK");
        let (w, h) = if self.of(&looks, "R").int().unwrap_or(0) % 180 == 0 { (w, h) } else { (h, w) };
        let colour = |key: &str| {
            let n: Vec<f64> = self.list_of(&looks, key).iter().filter_map(|o| self.at(o).number()).collect();
            shade(&n).map(|c| format!("{:.3} {:.3} {:.3}", c[0], c[1], c[2]))
        };
        let mut out = String::new();
        if let Some(c) = colour("BG") {
            out += &format!("q {c} rg 0 0 {w:.3} {h:.3} re f Q\n");
        }
        let thick = self.thick(widget);
        if let Some(c) = colour("BC").filter(|_| thick > 0.0) {
            out += &format!("q {c} RG {thick:.3} w {:.3} {:.3} {:.3} {:.3} re S Q\n", thick / 2.0, thick / 2.0, w - thick, h - thick);
        }
        (w, h, out)
    }

    fn thick(&self, widget: &Dict) -> f64 {
        let own = self.of(&self.dict_of(widget, "BS"), "W").number().or_else(|| self.list_of(widget, "Border").get(2).and_then(Obj::number));
        own.unwrap_or(1.0).clamp(0.0, 20.0)
    }

    fn form_of(&mut self, widget: &Dict, (w, h): (f64, f64), content: String, resources: Dict) -> Obj {
        let turn = self.of(&self.dict_of(widget, "MK"), "R").int().unwrap_or(0) / 90;
        let (sin, cos) = [(0.0, 1.0), (1.0, 0.0), (0.0, -1.0), (-1.0, 0.0)][turn.rem_euclid(4) as usize];
        let d = Dict::default()
            .with("Type", Obj::name("XObject"))
            .with("Subtype", Obj::name("Form"))
            .with("BBox", Obj::numbers(&[0.0, 0.0, w, h]))
            .with("Matrix", Obj::numbers(&[cos, sin, -sin, cos, 0.0, 0.0]))
            .with("Resources", Obj::Dict(resources));
        self.add(Obj::Stream(d, Data::new(content.into_bytes())))
    }

    /// Draws the value of a field wherever it shows. `options` are those of a list, with whether they are picked.
    fn redraw(&mut self, field: u32, text: &str, options: &[(String, bool)]) {
        let all = self.widgets(field);
        for w in &all {
            let d = self.get(*w).dict().cloned().unwrap_or_default();
            let (content, resources, size) = self.value(&d, text, options);
            let shown = self.form_of(&d, size, content, resources);
            self.edit(*w, |d| d.set("AP", Obj::Dict(Dict::default().with("N", shown))));
        }
        self.touch(&all);
    }

    fn value(&mut self, d: &Dict, text: &str, options: &[(String, bool)]) -> (String, Dict, (f64, f64)) {
        let (w, h, mut out) = self.frame(d);
        let flags = self.inherited(d, "Ff").int().unwrap_or(0);
        let is = |bit: u32| flags & (1 << (bit - 1)) != 0;
        let choice = self.inherited(d, "FT").is_name("Ch");
        let list = choice && !is(18);
        let (size, [r, g, b]) = self.style_of(d);
        let form = self.dict_of(&self.root(), "AcroForm");
        let side = Some(self.inherited(d, "Q")).filter(|q| *q != Obj::Null).unwrap_or_else(|| self.of(&form, "Q")).int().unwrap_or(0);
        let pad = (self.thick(d) * 2.0).max(2.0);
        let room = (w - 2.0 * pad).max(1.0);
        let lines = !choice && is(13);
        let high = FACE.up + FACE.down;
        // A size of 0 means that the text decides.
        let size = match size {
            s if s > 0.0 => s,
            _ if list => 12.0,
            _ if lines => {
                let fits = |s: &f64| FACE.lines(text, room / s).len() as f64 * s * high <= h - 2.0 * pad;
                (8..=24).rev().map(|s| f64::from(s) / 2.0).find(fits).unwrap_or(4.0)
            }
            _ => ((h - pad) / high).min(room / FACE.wide(text).max(0.01)).clamp(4.0, 144.0),
        };
        let most = self.inherited(d, "MaxLen").int().unwrap_or(0).clamp(0, 1000);
        out += &format!("/Tx BMC\nq {0:.3} {0:.3} {1:.3} {2:.3} re W n\n", pad / 2.0, w - pad, h - pad);
        let mut words = String::new();
        let mut put = |out: &mut String, x: f64, y: f64, s: &str| {
            *out += &format!("1 0 0 1 {x:.3} {y:.3} Tm {}\n", FACE.shown(s));
            words += s;
        };
        let line = size * high;
        let ink = format!("{r:.3} {g:.3} {b:.3} rg\nBT /{NAME} {size:.3} Tf\n");
        if list {
            let shown = ((h - 2.0 * pad) / line).floor().max(1.0) as usize;
            let first = options.iter().position(|o| o.1).filter(|i| *i >= shown).unwrap_or(0);
            let rows = || options.iter().skip(first).take(shown + 1).enumerate();
            for (i, _) in rows().filter(|(_, o)| o.1) {
                out += &format!("0.6 0.757 0.855 rg {:.3} {:.3} {:.3} {line:.3} re f\n", pad / 2.0, h - pad - line * (i + 1) as f64, w - pad);
            }
            out += &ink;
            rows().for_each(|(i, o)| put(&mut out, pad, h - pad - line * i as f64 - size * FACE.up, &o.0));
        } else if lines {
            out += &ink;
            for (i, l) in FACE.lines(text, room / size).iter().enumerate() {
                let l = l.trim_end();
                let left = room - FACE.wide(l) * size;
                put(&mut out, pad + left * side as f64 / 2.0, h - pad - line * i as f64 - size * FACE.up, l);
            }
        } else {
            out += &ink;
            let y = (h - line) / 2.0 + size * FACE.down;
            if is(25) && most > 0 && !choice {
                let cell = w / most as f64;
                for (i, c) in text.chars().take(most as usize).enumerate() {
                    let c = c.to_string();
                    put(&mut out, cell * (i as f64 + 0.5) - FACE.wide(&c) * size / 2.0, y, &c);
                }
            } else {
                let l = text.replace('\n', " ");
                put(&mut out, pad + (room - FACE.wide(&l) * size).max(0.0) * side as f64 / 2.0, y, &l);
            }
        }
        out += "ET\nQ\nEMC";
        (out, self.letters(&words), (w, h))
    }
}
