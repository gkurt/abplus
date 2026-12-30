//! The bar of tools that the editors of pictures and of PDFs share, with the same tools, keys, colours and sizes. What only one of them
//! has comes after a line at the end. An editor says what is in use with `Marks`, and hears what was picked.

pub mod icons;

use rune::{Color, El, Icon, KeyEvent, Keybind, TextEdit, el, row, text};
use rune_kit::{ColorPicker, ControlSize, Hsv, IconButton, IconButtonVariant, Kit, Menu, MenuItem, Popover, Slider};

use crate::State;
use crate::pane::{PaneId, next_version};
use crate::viewer::Body;

/// The height of the bar, with the line under it.
pub const BAR: f32 = 40.0;
/// The colours in the order of the keys 1 to 7, which is that of drawz.
pub const COLOURS: [(&str, u32); 7] =
    [("Red", 0xc8102e), ("White", 0xf6f2ec), ("Black", 0x111111), ("Yellow", 0xffd400), ("Blue", 0x2e7dee), ("Green", 0x22b573), ("Pink", 0xec008c)];
/// What a pen and a highlighter have at first.
pub const FIRST: [u32; 2] = [COLOURS[0].1, COLOURS[3].1];
/// Widths of lines, in thousandths of the width of the picture or page. Letters are five times as large.
pub const SIZES: [f64; 2] = [1.0, 32.0];
pub const SIZE: f64 = 4.0;
pub const LETTERS: f64 = 5.0;

const KEY: f32 = 32.0;
const GAP: f32 = 2.0;
const LINE: f32 = 13.0;
const DOT: f32 = 24.0;
const SLIDER: f32 = 72.0;
const NUMBER: f32 = 26.0;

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
    icon: &'static Icon,
    name: &'static str,
    key: &'static str,
    /// What drawz calls it.
    pub id: &'static str,
}

const fn entry(tool: Tool, icon: &'static Icon, name: &'static str, key: &'static str, id: &'static str) -> Entry {
    Entry { tool, icon, name, key, id }
}

/// The tools of both editors, with the keys of drawz.
pub const TOOLS: [Entry; 10] = [
    entry(Tool::Select, &icons::SELECT, "Select", "V", "select"),
    entry(Tool::Pen, &icons::PEN, "Pen", "P", "pen"),
    entry(Tool::Highlighter, &icons::HIGHLIGHTER, "Highlighter", "H", "highlighter"),
    entry(Tool::Line, &icons::LINE, "Line", "shift+A", "line"),
    entry(Tool::Arrow, &icons::ARROW, "Arrow", "A", "arrow"),
    entry(Tool::Box, &icons::BOX, "Rectangle", "R", "rect"),
    entry(Tool::Ellipse, &icons::ELLIPSE, "Ellipse", "O", "ellipse"),
    entry(Tool::Text, &icons::TEXT, "Text", "T", "text"),
    entry(Tool::Image, &icons::IMAGE, "Picture", "K", "image"),
    entry(Tool::Deleter, &icons::DELETER, "Delete marks", "D", "deleter"),
];

/// A button that only one of the editors has.
#[derive(Clone)]
pub struct Own {
    pub id: &'static str,
    pub icon: &'static Icon,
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
    pub colour: u32,
    pub size: f64,
    /// The range of `size`, and the number beside it.
    pub range: [f64; 2],
    pub number: f64,
}

/// An editor that has the bar.
pub trait Marks: Body {
    fn bar(&mut self) -> &mut Bar;
    fn current(&self) -> Shown;
    fn own(&self) -> Vec<Own>;
    fn take(&mut self, tool: Tool);
    fn colour(&mut self, colour: u32);
    fn size(&mut self, size: f64);
    /// Presses a button of `own`.
    fn press(&mut self, id: &str);
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Open {
    Look,
    More,
}

/// What the bar needs between frames.
pub struct Bar {
    /// Another one for each file, or the bar would not be measured when a file takes the place of another.
    key: u64,
    wide: f32,
    open: Option<Open>,
    /// The colour being picked, which keeps its hue while it is grey.
    hsv: Hsv,
    code: TextEdit,
}

impl Default for Bar {
    fn default() -> Bar {
        Bar { key: next_version(), wide: 0.0, open: None, hsv: hsv(0), code: TextEdit::new("") }
    }
}

/// What fits in the width of a panel.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Fit {
    /// All of `own` has a button, and not only a menu.
    own: bool,
    /// The colours and sizes do, too.
    look: bool,
}

fn fit(wide: f32, own: &[Own]) -> Fit {
    let keys = |n: usize| n as f32 * (KEY + GAP);
    let tools = keys(TOOLS.len()) + 16.0;
    let look = LINE + COLOURS.len() as f32 * DOT + keys(1) + SLIDER + NUMBER + 3.0 * GAP;
    let all = LINE + keys(own.len()) + own.iter().filter(|o| o.apart).count() as f32 * (LINE + GAP);
    Fit { own: tools + look + all <= wide, look: tools + look + LINE + keys(1) <= wide }
}

fn hsv(colour: u32) -> Hsv {
    Hsv::from_srgb8([16, 8, 0].map(|by| (colour >> by) as u8))
}

fn code(hsv: Hsv) -> u32 {
    let [r, g, b] = hsv.to_srgb8().map(u32::from);
    r << 16 | g << 8 | b
}

fn on<M: Marks>(id: PaneId, f: impl Fn(&mut M) + Clone + 'static) -> impl Fn(&mut State) + Clone + 'static {
    move |s| {
        if let Some(m) = s.body_mut::<M>(id) {
            f(m);
        }
    }
}

fn line(k: &Kit) -> El {
    el().w(1.0).h(18.0).mx((LINE - 1.0) / 2.0).shrink_by(0.0).fill(k.c.border_muted)
}

/// The strip for the tools, or for what takes their place for a while.
pub fn strip(key: &str, k: &Kit) -> El {
    row().key(key.to_owned()).role("toolbar").w_full().h(BAR - 1.0).px(8.0).gap(GAP).center_y().scroll_x().fill(k.c.page)
}

pub fn framed(bar: El, k: &Kit) -> El {
    rune::col().key("tools-bar").w_full().h(BAR).shrink_by(0.0).fill(k.c.page).child(bar).child(el().w_full().h(1.0).fill(k.c.border_muted))
}

/// The bar. The tools of both editors start at its left end, so that they are at the same place in both.
pub fn view<M: Marks>(m: &M, bar: &Bar, id: PaneId, k: &Kit) -> El {
    let now = m.current();
    let own = m.own();
    let fits = fit(bar.wide, &own);
    let button = |icon: &'static Icon, name: &str| IconButton::new(icon).variant(IconButtonVariant::Ghost).help(name);
    let mut out = strip(&format!("tools-{}", bar.key), k).label("Tools").on_layout(move |s: &mut State, r| {
        if let Some(m) = s.body_mut::<M>(id) {
            m.bar().wide = r[2];
        }
    });
    for t in &TOOLS {
        let tool = t.tool;
        let b = button(t.icon, t.name).shortcut(t.key).pressed(now.tool == Some(tool));
        out = out.child(b.on_press(on::<M>(id, move |m| m.take(tool))).build(k).key(format!("tool-{}", t.id)));
    }
    out = out.child(line(k));
    let known = COLOURS.iter().any(|c| c.1 == now.colour);
    let open = move |what: Open| {
        on::<M>(id, move |m| {
            let colour = hsv(m.current().colour);
            let bar = m.bar();
            bar.open = if bar.open == Some(what) { None } else { Some(what) };
            bar.hsv = colour;
            ColorPicker::sync_hex(&mut bar.code, colour);
        })
    };
    if fits.look {
        for (i, (name, c)) in COLOURS.into_iter().enumerate() {
            out = out.child(dot(name, c, c == now.colour, k).key(format!("colour-{}", i + 1)).on_press(on::<M>(id, move |m| m.colour(c))));
        }
        let more = button(&icons::PALETTE, "More colours").pressed(!known);
        out = out.child(more.on_press(open(Open::Look)).build(k).key(format!("look-{id}"))).children(sizes::<M>(&now, SLIDER, id, k));
    } else {
        let look = dot("Colour and size", now.colour, true, k).size(KEY, KEY).key(format!("look-{id}"));
        out = out.child(look.on_press(open(Open::Look)));
    }
    if own.is_empty() {
        return framed(out, k);
    }
    out = out.child(line(k));
    if !fits.own {
        // The menu has the icon of its tool that is in use.
        let used = if now.tool.is_none() { own.iter().find(|o| o.on) } else { None };
        let more = button(used.map_or(&icons::MORE, |o| o.icon), used.map_or("More tools", |o| o.name)).pressed(used.is_some());
        let more = more.on_press(open(Open::More)).build(k).key("more");
        return framed(out.child(Menu::new(format!("more-{id}")).trigger(more).build_trigger(k)), k);
    }
    for o in own {
        out = out.children(o.apart.then(|| line(k)));
        let b = button(o.icon, o.name).shortcut(o.key).pressed(o.on);
        out = out.child(b.on_press(on::<M>(id, move |m| m.press(o.id))).build(k).key(format!("own-{}", o.id)));
    }
    framed(out, k)
}

fn dot(name: &str, colour: u32, chosen: bool, k: &Kit) -> El {
    let ring = if chosen { k.c.text_accent } else { k.c.page.alpha(0.0) };
    let fill = el().size(14.0, 14.0).radius(7.0).fill(Color::srgb(colour)).border(1.0, k.c.text_base.alpha(0.25));
    let ring = el().size(DOT - 2.0, DOT - 2.0).radius(DOT / 2.0 - 1.0).center().border(2.0, ring).child(fill);
    el().role("button").label(name).help(name).size(DOT - GAP, DOT).shrink_by(0.0).center().child(ring)
}

fn sizes<M: Marks>(now: &Shown, wide: f32, id: PaneId, k: &Kit) -> [El; 2] {
    let slider = Slider::new(format!("size-{id}"), now.size as f32)
        .range(now.range[0] as f32..=now.range[1] as f32)
        .step(1.0)
        .control_size(ControlSize::Small)
        .width(wide)
        .label("Size")
        .hide_label()
        .value_text(format!("{:.0}", now.number))
        .on_change(move |s: &mut State, v, _| {
            if let Some(m) = s.body_mut::<M>(id) {
                m.size(v.into());
            }
        });
    let number = text(format!("{:.0}", now.number)).key("size-number").font(k.ty.text_xsmall).color(k.c.text_muted).help("Size of lines and text");
    [slider.build(k).ml(6.0).shrink_by(0.0), el().w(NUMBER).shrink_by(0.0).pl(6.0).child(number)]
}

/// The menu and the colours that open from the bar.
pub fn over<M: Marks>(m: &M, bar: &Bar, id: PaneId, k: &Kit, layer: &mut Vec<El>) {
    let close = on::<M>(id, |m| m.bar().open = None);
    match bar.open {
        None => {}
        Some(Open::More) => {
            let mut menu = Menu::new(format!("more-{id}")).label("More tools").open(true).on_close(close);
            for o in m.own() {
                if o.apart {
                    menu = menu.separator();
                }
                let item = MenuItem::new(o.name).key(o.id).icon(o.icon).checked(o.on);
                let item = if o.key.is_empty() { item } else { item.shortcut(Keybind::new(o.key).label()) };
                menu = menu.item(item.on_select(on::<M>(id, move |m| {
                    m.bar().open = None;
                    m.press(o.id);
                })));
            }
            menu.build_overlay(k, layer);
        }
        Some(Open::Look) => {
            let now = m.current();
            let pick = move |s: &mut State, to: Hsv, _: &mut rune::Tx| {
                if let Some(m) = s.body_mut::<M>(id) {
                    m.bar().hsv = to;
                    m.colour(code(to));
                }
            };
            let picker = ColorPicker::new(bar.hsv)
                .size(210.0, 120.0)
                .swatches(COLOURS.map(|c| hsv(c.1)))
                .on_change(pick)
                .hex_field(&bar.code, move |s: &mut State| code_of::<M>(s, id));
            let picker = if fit(bar.wide, &m.own()).look {
                picker
            } else {
                picker.footer(row().key("look-size").w_full().center_y().children(sizes::<M>(&now, 170.0, id, k)))
            };
            Popover::new(format!("look-pop-{id}"))
                .label("Colour")
                .open(true)
                .anchor_key(format!("look-{id}"))
                .on_close(close)
                .child(picker.build(k))
                .build_overlay(k, layer);
        }
    }
}

/// The code of the colour being picked. The field can be typed in for a moment after its editor has gone.
fn code_of<M: Marks>(s: &mut State, id: PaneId) -> &mut TextEdit {
    if s.body::<M>(id).is_some() {
        return &mut s.body_mut::<M>(id).expect("it was there a line before").bar().code;
    }
    &mut s.no_text
}

/// Takes the keys of the bar, and Escape while something of it is open. The page of the picture editor has them itself while it has the keyboard.
pub fn on_key<M: Marks>(m: &mut M, ev: &KeyEvent) -> bool {
    if ev.key == rune::Key::Escape {
        return m.bar().open.take().is_some();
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
            return colour.map(|c| m.colour(c.1)).is_some();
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
        let facts: Vec<Vec<&str>> = include_str!("../draw/tools.txt").lines().map(|l| l.split('\t').collect()).collect();
        let of = |name| &facts.iter().find(|f| f[0] == name).unwrap()[1..];
        let numbers = |name| of(name).iter().map(|n| n.parse().unwrap()).collect::<Vec<f64>>();
        assert_eq!(of("colours"), COLOURS.map(|c| format!("#{:06X}", c.1)));
        assert_eq!(numbers("sizes"), [SIZES[0], SIZES[1], SIZE]);
        assert_eq!(numbers("letters"), [LETTERS]);
        for t in &TOOLS {
            let keys = facts.iter().find(|f| f[0] == "tool" && f[1] == t.id).unwrap_or_else(|| panic!("drawz has no {}", t.id));
            assert!(keys[2..].iter().any(|k| k.eq_ignore_ascii_case(t.key)), "{}: {:?}, not {}", t.id, &keys[2..], t.key);
        }
    }

    #[test]
    fn a_narrow_panel_gets_menus() {
        let own = |id| Own { id, icon: &icons::MORE, name: "", key: "", on: false, apart: id == "a" };
        let all = [own("a"), own("b"), own("c"), own("d"), own("e")];
        assert_eq!(fit(1200.0, &all), Fit { own: true, look: true });
        assert_eq!(fit(740.0, &all), Fit { own: false, look: true });
        assert_eq!(fit(400.0, &all), Fit { own: false, look: false });
    }

    #[test]
    fn colours_survive_the_picker() {
        assert!(COLOURS.iter().all(|c| code(hsv(c.1)) == c.1));
    }
}
