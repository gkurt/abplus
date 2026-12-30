//! The bar of tools that the editors of pictures and of PDFs share. It looks and works like the toolbar of drawz: tools of a kind are
//! behind one key, and holding a key opens what is behind it, to slide to one of them. What only one editor has comes after a line at the
//! end. An editor says what is in use with `Marks`, and hears what was picked.

mod dropper;
pub mod icons;
mod picker;

use std::cell::RefCell;
use std::time::Duration;

use drawz::toolbar::layout::DEFAULT_TOOLS;
use rune::{Align, Drag, El, Icon, KeyEvent, Keybind, Phase, Side, TextStyle, Tx, WheelEvent, col, el, icon, row, text};
use rune_headless::Popover;
use rune_kit::{Kit, Menu, MenuItem};

use crate::State;
use crate::pane::{PaneId, next_version};
use crate::viewer::Body;
use picker::Picker;

/// The height of the bar, with the line under it.
pub const BAR: f32 = 40.0;
/// The colours in the order of the keys 1 to 7, which is that of drawz.
pub const COLOURS: [(&str, u32); 7] =
    [("Red", 0xc8102e), ("White", 0xf6f2ec), ("Black", 0x111111), ("Yellow", 0xffd400), ("Blue", 0x2e7dee), ("Green", 0x22b573), ("Pink", 0xec008c)];
/// What a pen and a highlighter have at first.
pub const FIRST: [Ink; 2] = [Ink::solid(COLOURS[0].1), Ink::solid(COLOURS[3].1)];
/// Widths of lines, in thousandths of the width of the picture or page. Letters are five times as large.
pub const SIZES: [f64; 2] = [1.0, 32.0];
pub const SIZE: f64 = 4.0;
pub const LETTERS: f64 = 5.0;

const KEY: f32 = 32.0;
const GAP: f32 = 2.0;
/// A line between two groups, with the room around it.
const LINE: f32 = 13.0;
/// How long a key is held before it opens.
const HOLD: Duration = Duration::from_millis(180);
/// Points that a trackpad moves for a step of the wheel.
const NOTCH: f32 = 24.0;
/// The slider behind the key of the size.
const TRACK: [f32; 2] = [132.0, 28.0];
/// The room around what opens from a key.
const EDGE: f32 = 6.0;

/// A colour, and how much of it is there.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Ink {
    pub rgb: u32,
    pub alpha: f64,
}

impl Ink {
    pub const fn solid(rgb: u32) -> Ink {
        Ink { rgb, alpha: 1.0 }
    }

    /// As drawz writes it, such as `#c8102e80`.
    pub fn code(self) -> String {
        let alpha = (self.alpha * 255.0).round() as u8;
        if alpha == 255 { format!("#{:06x}", self.rgb) } else { format!("#{:06x}{alpha:02x}", self.rgb) }
    }

    pub fn read(code: &str) -> Option<Ink> {
        let digits = code.strip_prefix('#')?;
        let n = u32::from_str_radix(digits, 16).ok()?;
        match digits.len() {
            6 => Some(Ink::solid(n)),
            8 => Some(Ink { rgb: n >> 8, alpha: f64::from(n & 0xff) / 255.0 }),
            _ => None,
        }
    }

    fn colour(self) -> rune::Color {
        rune::Color::srgb(self.rgb).alpha(self.alpha as f32)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tool {
    Select,
    Pen,
    Highlighter,
    Line,
    Arrow,
    Box,
    Ellipse,
    Text,
    Image,
    Deleter,
}

pub struct Entry {
    pub tool: Tool,
    name: &'static str,
    key: &'static str,
    /// What drawz calls it.
    pub id: &'static str,
}

const fn entry(tool: Tool, name: &'static str, key: &'static str, id: &'static str) -> Entry {
    Entry { tool, name, key, id }
}

/// The tools of both editors, with the keys of drawz.
pub const TOOLS: [Entry; 10] = [
    entry(Tool::Select, "Select", "V", "select"),
    entry(Tool::Pen, "Pen", "P", "pen"),
    entry(Tool::Highlighter, "Highlighter", "H", "highlighter"),
    entry(Tool::Line, "Line", "shift+A", "line"),
    entry(Tool::Arrow, "Arrow", "A", "arrow"),
    entry(Tool::Box, "Rectangle", "R", "rect"),
    entry(Tool::Ellipse, "Ellipse", "O", "ellipse"),
    entry(Tool::Text, "Text", "T", "text"),
    entry(Tool::Image, "Picture", "K", "image"),
    entry(Tool::Deleter, "Delete marks", "D", "deleter"),
];

/// A button that only one of the editors has. Those that drawz has too get the place that it gives them.
#[derive(Clone)]
pub struct Own {
    pub id: &'static str,
    pub name: &'static str,
    pub key: &'static str,
    /// Its tool is in use, or what it shows is open.
    pub on: bool,
    /// A line goes before it.
    pub apart: bool,
}

/// What the bar shows.
pub struct Shown {
    /// `None` while a tool of `own` is in use.
    pub tool: Option<Tool>,
    /// The colour and the size of the mark in use, or else of the next one.
    pub ink: Ink,
    /// It is the ink of a highlighter, which keeps how clear it is when another colour is picked.
    pub marker: bool,
    pub size: f64,
    /// The range of `size`, and the number under its key.
    pub range: [f64; 2],
    pub number: f64,
}

/// An editor that has the bar.
pub trait Marks: Body {
    fn bar(&mut self) -> &mut Bar;
    fn current(&self) -> Shown;
    fn own(&self) -> Vec<Own>;
    fn take(&mut self, tool: Tool);
    fn ink(&mut self, ink: Ink);
    fn size(&mut self, size: f64);
    /// Presses a button of `own`.
    fn press(&mut self, id: &str);
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Open {
    /// The tools behind a key, by the first of them.
    Stack(&'static str),
    Size,
    Colour,
    More,
}

/// What the bar needs between frames.
pub struct Bar {
    /// Another one for each file, or the bar would not be measured when a file takes the place of another.
    key: u64,
    wide: f32,
    open: Option<Open>,
    /// The key is still held, and what is open closes when it is let go.
    held: bool,
    /// The held pointer has left the key.
    slid: bool,
    /// Where what is open is, in the window.
    panel: [f32; 4],
    /// The tool under the held pointer.
    over: Option<&'static str>,
    /// The way that the wheel has gone since the last step.
    turned: f32,
    /// Which tool each key shows, by the first of those behind it.
    worn: RefCell<Vec<(&'static str, &'static str)>>,
    picker: Picker,
}

impl Default for Bar {
    fn default() -> Bar {
        Bar {
            key: next_version(),
            wide: 0.0,
            open: None,
            held: false,
            slid: false,
            panel: [0.0; 4],
            over: None,
            turned: 0.0,
            worn: RefCell::default(),
            picker: Picker::default(),
        }
    }
}

impl Bar {
    fn close(&mut self) {
        (self.open, self.held, self.slid, self.over) = (None, false, false, None);
    }

    /// Steps of the wheel, up being more.
    fn notches(&mut self, ev: &WheelEvent) -> i32 {
        // A wheel with notches sends a step at a time.
        self.turned += ev.dy;
        let steps = (self.turned / NOTCH).trunc();
        self.turned -= steps * NOTCH;
        steps as i32
    }

    /// The tool that a key shows: the one in use, or else the last one that was.
    fn shows(&self, tools: &[Item]) -> usize {
        let first = tools[0].id;
        let mut worn = self.worn.borrow_mut();
        let at = worn.iter().position(|w| w.0 == first);
        if let Some(on) = tools.iter().position(|t| t.on) {
            match at {
                Some(i) => worn[i].1 = tools[on].id,
                None => worn.push((first, tools[on].id)),
            }
            return on;
        }
        at.and_then(|i| tools.iter().position(|t| t.id == worn[i].1)).unwrap_or(0)
    }
}

/// A tool or a button, as the bar draws it.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Item {
    id: &'static str,
    name: &'static str,
    key: &'static str,
    on: bool,
}

/// The keys for tools, each with the tools behind it, in the order of drawz.
fn stacks(used: Option<Tool>, own: &[Own]) -> Vec<Vec<Item>> {
    let find = |id: &str| {
        let shared = TOOLS.iter().find(|t| t.id == id).map(|t| Item { id: t.id, name: t.name, key: t.key, on: used == Some(t.tool) });
        shared.or_else(|| own.iter().find(|o| o.id == id).map(item))
    };
    DEFAULT_TOOLS
        .iter()
        .flat_map(|group| group.iter())
        .map(|key| key.iter().filter_map(|id| find(id)).collect::<Vec<_>>())
        .filter(|k| !k.is_empty())
        .collect()
}

fn item(o: &Own) -> Item {
    Item { id: o.id, name: o.name, key: o.key, on: o.on }
}

/// The buttons that drawz has no place for.
fn rest(own: &[Own]) -> impl Iterator<Item = &Own> {
    own.iter().filter(|o| !DEFAULT_TOOLS.iter().any(|group| group.iter().any(|key| key.contains(&o.id))))
}

/// Whether the editor's own buttons fit in the bar beside the tools, and need no menu.
fn fits(wide: f32, stacks: usize, own: &[Own]) -> bool {
    let keys = |n: usize| n as f32 * (KEY + GAP);
    let lines = 1 + rest(own).skip(1).filter(|o| o.apart).count();
    keys(stacks + 2 + rest(own).count()) + (1 + lines) as f32 * (LINE + GAP) + 16.0 <= wide
}

/// Takes what the eyedropper picked. For the `poll` of an editor.
pub fn poll<M: Marks>(m: &mut M) -> bool {
    let picked = m.bar().picker.picked();
    if let Some(rgb) = picked {
        recolour(m, rgb);
        let ink = m.current().ink;
        m.bar().picker.start(Ink { rgb, ..ink });
    }
    picked.is_some()
}

fn on<M: Marks>(id: PaneId, f: impl Fn(&mut M) + Clone + 'static) -> impl Fn(&mut State) + Clone + 'static {
    move |s| {
        if let Some(m) = s.body_mut::<M>(id) {
            f(m);
        }
    }
}

/// Uses a tool of either editor.
fn use_item<M: Marks>(m: &mut M, id: &str) {
    match TOOLS.iter().find(|t| t.id == id) {
        Some(t) => m.take(t.tool),
        None => m.press(id),
    }
}

fn line(k: &Kit) -> El {
    el().w(1.0).h(20.0).mx((LINE - 1.0) / 2.0).shrink_by(0.0).fill(k.c.border_muted)
}

/// The strip for the tools, or for what takes their place for a while.
pub fn strip(key: &str, k: &Kit) -> El {
    row().key(key.to_owned()).role("toolbar").w_full().h(BAR - 1.0).px(8.0).gap(GAP).center_y().scroll_x().fill(k.c.page)
}

pub fn framed(bar: El, k: &Kit) -> El {
    col().key("tools-bar").w_full().h(BAR).shrink_by(0.0).fill(k.c.page).child(bar).child(el().w_full().h(1.0).fill(k.c.border_muted))
}

/// A square key of the bar, filled while it is on.
fn key(name: &str, keys: &str, pressed: bool, k: &Kit) -> El {
    let out = el().role("button").label(name).help(name).size(KEY, KEY).radius(6.0).center().shrink_by(0.0);
    let out = if keys.is_empty() { out } else { out.help_keys([Keybind::new(keys).label()]) };
    if pressed { out.checked(true).fill(k.c.bg_accent).color(k.c.text_contrast) } else { out.color(k.c.text_muted).hover_fill(k.c.surface_hover) }
}

/// An icon in the colour that goes with its key.
fn art(drawn: &'static Icon, size: f32, pressed: bool, k: &Kit) -> El {
    icon(drawn, size).color(if pressed { k.c.text_contrast } else { k.c.text_muted }).inert()
}

/// The notch in the corner of a key that has more behind it.
fn notch(pressed: bool, k: &Kit) -> El {
    el().absolute(KEY - 10.0, 0.0).size(10.0, 10.0).inert().child(art(&icons::NOTCH, 10.0, pressed, k).opacity(0.5))
}

/// A key that opens `what` when it is held or pressed with the other button, and lets the held pointer slide to a choice.
fn opens<M: Marks>(face: El, what: Open, id: PaneId) -> El {
    face.on_secondary_press(move |s: &mut State, _, _| {
        if let Some(m) = s.body_mut::<M>(id) {
            show(m, what, false);
        }
    })
    .long_press_delay(HOLD)
    .on_long_press_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| {
        if let Some(m) = s.body_mut::<M>(id) {
            slide(m, what, d);
        }
    })
}

/// Follows a held key.
fn slide<M: Marks>(m: &mut M, what: Open, d: &Drag) {
    if d.phase == Phase::Down {
        return show(m, what, true);
    }
    if d.cancelled() || m.bar().open != Some(what) {
        return m.bar().close();
    }
    let bar = m.bar();
    bar.slid |= d.x < 0.0 || d.y < 0.0 || d.x > d.w || d.y > d.h;
    // Let go on the key, it stays open.
    if !bar.slid {
        bar.held = d.phase != Phase::Up;
        return;
    }
    let ([left, top, wide, high], [x, y]) = (bar.panel, d.window_point());
    let at = [x - left, y - top];
    match what {
        _ if wide <= 0.0 => {}
        Open::Stack(first) => {
            let (used, own) = (m.current().tool, m.own());
            let tools = stacks(used, &own).into_iter().find(|t| t[0].id == first).unwrap_or_default();
            let near = at[0] > -KEY && at[0] < wide + KEY && at[1] > -EDGE && at[1] < high + KEY;
            let over = if near { cell_at(at[1], tools.len()).map(|i| tools[i].id) } else { None };
            m.bar().over = over;
            if let Some(id) = over.filter(|_| d.phase == Phase::Up) {
                use_item(m, id);
            }
        }
        Open::Size => {
            let range = m.current().range;
            m.size(size_at(at[0] - EDGE, range));
        }
        Open::Colour => picker::slide(m, at, true),
        Open::More => {}
    }
    if d.phase == Phase::Up {
        m.bar().close();
    }
}

/// The tool at a height of the list behind a key.
fn cell_at(y: f32, count: usize) -> Option<usize> {
    let at = ((y - 4.0) / (KEY + GAP)).floor().max(0.0) as usize;
    count.checked_sub(1).map(|last| at.min(last))
}

/// The size at a place of the slider, in halves.
fn size_at(x: f32, [low, high]: [f64; 2]) -> f64 {
    let by = f64::from((x / TRACK[0]).clamp(0.0, 1.0));
    ((low + by * (high - low)) * 2.0).round() / 2.0
}

/// The bar.
pub fn view<M: Marks>(m: &M, bar: &Bar, id: PaneId, k: &Kit) -> El {
    let now = m.current();
    let own = m.own();
    let stacks = stacks(now.tool, &own);
    let fits = fits(bar.wide, stacks.len(), &own);
    let mut out = strip(&format!("tools-{}", bar.key), k).label("Tools").on_layout(move |s: &mut State, r| {
        if let Some(m) = s.body_mut::<M>(id) {
            m.bar().wide = r[2];
        }
    });
    // In the middle, unless there is no room to spare.
    out = out.child(el().grow(1.0));
    for tools in &stacks {
        out = out.child(tool_key::<M>(tools, bar, id, k));
    }
    out = out.child(line(k)).child(size_key::<M>(&now, bar, id, k)).child(colour_key::<M>(&now, bar, id, k));
    if rest(&own).next().is_some() {
        out = out.child(line(k));
    }
    if fits {
        for (i, o) in rest(&own).enumerate() {
            out = out.children((i > 0 && o.apart).then(|| line(k)));
            let b = key(o.name, o.key, o.on, k).child(art(icons::of(o.id), 16.0, o.on, k));
            let name = o.id;
            out = out.child(b.key(format!("own-{name}")).on_press(on::<M>(id, move |m| m.press(name))));
        }
    } else if rest(&own).next().is_some() {
        // The menu has the icon of its tool that is in use.
        let used = rest(&own).find(|o| o.on && o.apart || o.on && now.tool.is_none());
        let more = key(used.map_or("More tools", |o| o.name), "", used.is_some(), k).child(art(
            used.map_or(&icons::MORE, |o| icons::of(o.id)),
            16.0,
            used.is_some(),
            k,
        ));
        let more = more.key("more").on_press(on::<M>(id, |m| toggle(m, Open::More)));
        out = out.child(Menu::new(format!("more-{id}")).trigger(more).build_trigger(k));
    }
    framed(out.child(el().grow(1.0)), k)
}

fn show<M: Marks>(m: &mut M, what: Open, held: bool) {
    let ink = m.current().ink;
    let bar = m.bar();
    bar.close();
    (bar.open, bar.held, bar.panel) = (Some(what), held, [0.0; 4]);
    bar.picker.start(ink);
}

fn toggle<M: Marks>(m: &mut M, what: Open) {
    if m.bar().open == Some(what) { m.bar().close() } else { show(m, what, false) }
}

fn anchor(what: Open, id: PaneId) -> String {
    match what {
        Open::Stack(first) => format!("tool-{first}-{id}"),
        Open::Size => format!("size-{id}"),
        Open::Colour => format!("colour-{id}"),
        Open::More => format!("more-{id}"),
    }
}

fn tool_key<M: Marks>(tools: &[Item], bar: &Bar, id: PaneId, k: &Kit) -> El {
    let shown = tools[bar.shows(tools)];
    let first = tools[0].id;
    let what = Open::Stack(first);
    let face = key(shown.name, shown.key, shown.on, k).key(anchor(what, id)).child(art(icons::of(shown.id), 16.0, shown.on, k));
    let face = face.on_press(on::<M>(id, move |m| use_item(m, shown.id)));
    if tools.len() == 1 {
        return face;
    }
    let all = tools.iter().map(|t| t.id).collect::<Vec<_>>();
    let face = face.child(notch(shown.on, k)).on_wheel(move |s: &mut State, ev, _| {
        let Some(m) = s.body_mut::<M>(id) else { return false };
        let steps = m.bar().notches(&ev);
        if steps != 0 {
            let at = all.iter().position(|t| *t == shown.id).unwrap_or(0) as i32;
            use_item(m, all[(at - steps).rem_euclid(all.len() as i32) as usize]);
        }
        true
    });
    opens::<M>(face, what, id)
}

/// An icon with a small number under it, as the keys for the size and the colour have.
fn with_number(face: El, number: String, k: &Kit) -> El {
    let number = text(number).color(k.c.text_muted).font(TextStyle { size: 8.0, line_height: 9.0, weight: 600.0, ..k.ty.text_xsmall });
    col().center().gap(2.0).inert().child(face).child(number)
}

fn size_key<M: Marks>(now: &Shown, bar: &Bar, id: PaneId, k: &Kit) -> El {
    let letters = (now.number - now.size).abs() > 0.5;
    let (name, art_) = if letters { ("Text size", &icons::LETTERS) } else { ("Size", &icons::SIZE) };
    let face = key(name, "", false, k).key(anchor(Open::Size, id)).child(with_number(art(art_, 14.0, false, k), format!("{:.0}", now.number), k));
    let face = if bar.open == Some(Open::Size) { face.fill(k.c.surface_hover) } else { face };
    let face = face
        .on_press(on::<M>(id, |m| toggle(m, Open::Size)))
        .on_double_press(on::<M>(id, |m| {
            m.bar().close();
            m.size(SIZE);
        }))
        .on_wheel(move |s: &mut State, ev, _| {
            let Some(m) = s.body_mut::<M>(id) else { return false };
            let steps = m.bar().notches(&ev);
            if steps != 0 {
                let now = m.current();
                m.size((now.size + f64::from(steps) * 0.5).clamp(now.range[0], now.range[1]));
            }
            true
        });
    opens::<M>(face, Open::Size, id)
}

fn colour_key<M: Marks>(now: &Shown, bar: &Bar, id: PaneId, k: &Kit) -> El {
    let face = key("Colour", "", false, k).key(anchor(Open::Colour, id));
    let face = face.child(with_number(picker::wheel(now.ink, k), format!("{:.0}%", now.ink.alpha * 100.0), k));
    let face = if bar.open == Some(Open::Colour) { face.fill(k.c.surface_hover) } else { face };
    let face = face
        .on_press(on::<M>(id, |m| toggle(m, Open::Colour)))
        .on_double_press(on::<M>(id, |m| {
            m.bar().close();
            let first = FIRST[usize::from(m.current().marker)];
            m.ink(first);
        }))
        .on_wheel(move |s: &mut State, ev, _| {
            let Some(m) = s.body_mut::<M>(id) else { return false };
            let steps = m.bar().notches(&ev);
            if steps != 0 {
                let ink = m.current().ink;
                m.ink(Ink { alpha: (ink.alpha + f64::from(steps) * 0.05).clamp(0.0, 1.0), ..ink });
            }
            true
        });
    opens::<M>(face, Open::Colour, id)
}

/// The tools behind a key.
fn stack_view<M: Marks>(tools: &[Item], bar: &Bar, id: PaneId, k: &Kit) -> El {
    let shown = bar.over.unwrap_or(tools[bar.shows(tools)].id);
    let mut out = col().padding(4.0).gap(GAP);
    for t in tools {
        let name = t.id;
        let cell = key(t.name, t.key, t.id == shown, k)
            .help_side(Side::Right)
            .child(art(icons::of(name), 16.0, name == shown, k))
            .key(format!("cell-{name}"));
        out = out.child(cell.on_press(on::<M>(id, move |m| {
            m.bar().close();
            use_item(m, name);
        })));
    }
    out
}

/// The slider for the size, whose name and number are in it.
fn size_view<M: Marks>(now: &Shown, id: PaneId, k: &Kit) -> El {
    let [wide, high] = TRACK;
    let by = ((now.size - now.range[0]) / (now.range[1] - now.range[0])).clamp(0.0, 1.0) as f32;
    let letters = (now.number - now.size).abs() > 0.5;
    let ink = k.c.text_base;
    let wedge = el().absolute(0.0, (high - wide) / 2.0).size(wide, wide).child(icon(&icons::WEDGE, wide).color(ink.alpha(0.16)));
    let words = row().absolute(0.0, 0.0).size(wide, high).px(10.0).center_y().font(k.ty.text_xsmall).color(ink);
    let track = el()
        .key("size-track")
        .role("slider")
        .label("Size")
        .size(wide, high)
        .radius(6.0)
        .clip_rounded(6.0)
        .fill(ink.alpha(0.06))
        .child(wedge.inert())
        .child(el().absolute(0.0, 0.0).size(wide * by, high).fill(ink.alpha(0.12)).inert())
        .child(el().absolute((wide * by - 1.0).clamp(0.0, wide - 2.0), 4.0).size(2.0, high - 8.0).radius(1.0).fill(ink).inert())
        .child(words.child(text(if letters { "Text size" } else { "Size" })).child(el().grow(1.0)).child(text(format!("{:.0}", now.number))).inert())
        .on_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| {
            if let Some(m) = s.body_mut::<M>(id) {
                let range = m.current().range;
                m.size(size_at(d.x, range));
            }
        });
    el().padding(EDGE).child(track)
}

/// What opens from the bar.
pub fn over<M: Marks>(m: &M, bar: &Bar, id: PaneId, k: &Kit, layer: &mut Vec<El>) {
    let Some(what) = bar.open else { return };
    let close = on::<M>(id, |m| m.bar().close());
    let now = m.current();
    let own = m.own();
    let inside = match what {
        Open::More => {
            let mut menu = Menu::new(format!("more-{id}")).label("More tools").open(true).on_close(close);
            for (i, o) in rest(&own).enumerate() {
                if i > 0 && o.apart {
                    menu = menu.separator();
                }
                let name = o.id;
                let item = MenuItem::new(o.name).key(name).icon(icons::of(name)).checked(o.on);
                let item = if o.key.is_empty() { item } else { item.shortcut(Keybind::new(o.key).label()) };
                menu = menu.item(item.on_select(on::<M>(id, move |m| {
                    m.bar().close();
                    m.press(name);
                })));
            }
            return menu.build_overlay(k, layer);
        }
        Open::Stack(first) => match stacks(now.tool, &own).into_iter().find(|t| t[0].id == first) {
            Some(tools) => stack_view::<M>(&tools, bar, id, k),
            None => return,
        },
        Open::Size => size_view::<M>(&now, id, k),
        Open::Colour => picker::view::<M>(&bar.picker, now.ink, now.marker, id, k),
    };
    let panel = inside.radius(12.0).fill(k.c.surface_raised).border(1.0, k.c.border_base).shadow(4.0, 16.0, rune::Color::BLACK.alpha(0.18));
    let panel = panel.on_layout(move |s: &mut State, r| {
        if let Some(m) = s.body_mut::<M>(id) {
            m.bar().panel = r;
        }
    });
    let key = anchor(what, id);
    if bar.held {
        // Something that takes the pointer would end the press that opened it.
        return layer.push(panel.key(format!("{key}-panel")).inert().anchored(key, Side::Bottom, Align::Center, 8.0));
    }
    let place = rune_headless::Placement::Bottom;
    let trigger = el().key(key);
    let _ = Popover::new(format!("{}-open", anchor(what, id)))
        .label("Tools")
        .placement(place)
        .gap(8.0)
        .wrap_trigger(false)
        .trigger(trigger)
        .content(panel)
        .open(true)
        .on_close(close)
        .build(layer);
}

/// Takes the keys of the bar, and Escape while something of it is open. The page of the picture editor has them itself while it has the keyboard.
pub fn on_key<M: Marks>(m: &mut M, ev: &KeyEvent) -> bool {
    if ev.key == rune::Key::Escape {
        let open = m.bar().open.is_some();
        m.bar().close();
        return open;
    }
    let rune::Key::Text(t) = &ev.key else { return false };
    if ev.mods.ctrl || ev.mods.alt || ev.mods.cmd {
        return false;
    }
    if let Some(tool) = TOOLS.iter().find(|e| is_key(e.key, t, ev.mods.shift)).map(|e| e.tool) {
        m.take(tool);
        return true;
    }
    if let Some(id) = m.own().iter().find(|o| is_key(o.key, t, ev.mods.shift)).map(|o| o.id) {
        m.press(id);
        return true;
    }
    let step = match &**t {
        "[" => -1.0,
        "]" => 1.0,
        _ => {
            let colour = t.parse::<usize>().ok().and_then(|n| COLOURS.get(n.checked_sub(1)?));
            return colour.map(|c| recolour(m, c.1)).is_some();
        }
    };
    let now = m.current();
    m.size((now.size + step).round().clamp(now.range[0], now.range[1]));
    true
}

fn is_key(key: &str, typed: &str, shift: bool) -> bool {
    let (letter, with) = key.strip_prefix("shift+").map_or((key, false), |l| (l, true));
    shift == with && !letter.is_empty() && typed.eq_ignore_ascii_case(letter)
}

/// Gives another colour, which a highlighter's ink doesn't get less clear by.
fn recolour<M: Marks>(m: &mut M, rgb: u32) {
    let now = m.current();
    m.ink(Ink { rgb, alpha: if now.marker { now.ink.alpha } else { 1.0 } });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_names_are_used_once() {
        for (i, a) in TOOLS.iter().enumerate() {
            assert!(TOOLS[i + 1..].iter().all(|b| b.key != a.key && b.id != a.id && b.tool != a.tool));
        }
        assert!(is_key("shift+A", "A", true) && !is_key("shift+A", "a", false) && is_key("A", "a", false) && !is_key("A", "A", true));
        assert!(!is_key("", "", false) && !is_key("mod+L", "l", false));
    }

    #[test]
    fn the_bar_agrees_with_drawz() {
        use drawz::toolbar::tools;
        assert_eq!(drawz::model::palette::COLORS, COLOURS.map(|c| format!("#{:06X}", c.1)));
        assert_eq!((tools::SizeMeaning::Size.range(), tools::TEXT_SIZE_FACTOR), ((SIZES[0], SIZES[1]), LETTERS));
        for t in &TOOLS {
            let same = tools::tool(t.id).unwrap_or_else(|| panic!("drawz has no {}", t.id));
            assert!(same.keys.iter().any(|k| k.eq_ignore_ascii_case(t.key)), "{}: {:?}, not {}", t.id, same.keys, t.key);
        }
    }

    fn own(id: &'static str, apart: bool) -> Own {
        Own { id, name: "", key: "", on: false, apart }
    }

    #[test]
    fn tools_are_behind_the_keys_of_drawz() {
        let all = [own("brush", false), own("mosaic", false), own("crop", true), own("resize", false)];
        let ids = |own: &[Own]| stacks(Some(Tool::Line), own).iter().map(|k| k.iter().map(|t| t.id).collect()).collect::<Vec<Vec<_>>>();
        assert_eq!(ids(&all)[..4], [vec!["select"], vec!["brush", "pen", "highlighter"], vec!["arrow", "line"], vec!["ellipse", "rect"]]);
        // PDFs have no brush, so its key has only the others.
        assert_eq!(ids(&[])[1], ["pen", "highlighter"]);
        assert_eq!(rest(&all).map(|o| o.id).collect::<Vec<_>>(), ["crop", "resize"]);
        assert!(fits(900.0, 9, &all) && !fits(380.0, 9, &all));
    }

    #[test]
    fn a_key_shows_the_tool_that_was_used_last() {
        let bar = Bar::default();
        let lines = |used| stacks(Some(used), &[]).into_iter().find(|k| k[0].id == "arrow").unwrap();
        assert_eq!(bar.shows(&lines(Tool::Pen)), 0);
        assert_eq!(bar.shows(&lines(Tool::Line)), 1);
        assert_eq!(bar.shows(&lines(Tool::Pen)), 1);
    }

    #[test]
    fn a_held_pointer_finds_what_it_is_over() {
        assert_eq!([-9.0, 5.0, 37.0, 71.0, 400.0].map(|y| cell_at(y, 3)), [Some(0), Some(0), Some(0), Some(1), Some(2)]);
        assert_eq!(cell_at(5.0, 0), None);
        assert_eq!([-5.0, 0.0, TRACK[0] / 2.0, 999.0].map(|x| size_at(x, SIZES)), [1.0, 1.0, 16.5, 32.0]);
    }

    #[test]
    fn colours_are_written_as_drawz_reads_them() {
        let half = Ink { rgb: 0x0a0b0c, alpha: 128.0 / 255.0 };
        assert_eq!((Ink::solid(0xc8102e).code().as_str(), half.code().as_str()), ("#c8102e", "#0a0b0c80"));
        assert_eq!((Ink::read("#0a0b0c80"), Ink::read("#fff"), Ink::read("red")), (Some(half), None, None));
    }
}
