//! The colours behind a key of the bar: a ring of hues around a triangle of shades, how clear the colour is, its code, the colours of drawz
//! and those that were kept.

use std::cell::RefCell;
use std::f32::consts::PI;
use std::fs;

use drawz::model::palette::tones_of;
use drawz::toolbar::color::{
    ColorFormat, HUE_NUDGE, Hsv, format_color, hex_to_hsv, hsv_to_hex, nudge_brightness, nudge_opacity, parse_color, shade_at, shade_corners,
    shade_point, working_hue,
};
use rune::{Color, Drag, El, Phase, Pixels, TextEdit, Tx, el, icon, row, text};
use rune_kit::{Kit, SegmentedControl, TextInput};

use super::{COLOURS, Ink, Marks, icons, on};
use crate::State;
use crate::pane::PaneId;
use crate::settings;

/// Inside its edge.
const WIDE: f32 = 232.0;
const PAD: f32 = 8.0;
const RING: f32 = 14.0;
/// The ring's radius, and that of the circle around the triangle.
const OUTER: f32 = 84.0;
const SHADE: f32 = OUTER - RING - 6.0;
const MIDDLE: [f32; 2] = [PAD + WIDE / 2.0, PAD + OUTER];
const ROW: f32 = 28.0;
const OPACITY: f32 = PAD + 2.0 * OUTER + 8.0;
const CODE: f32 = OPACITY + ROW + 8.0;
const FORMAT: f32 = CODE + ROW + 6.0;
const PRESETS: f32 = FORMAT + ROW + 8.0;
const SWATCH: f32 = 20.0;
const STEP: f32 = SWATCH + 4.0;
const DOTS: f32 = PRESETS + 25.0;
/// As many as fit in a line.
const MOST_KEPT: usize = 8;
const FORMATS: [(ColorFormat, &str); 4] =
    [(ColorFormat::Hex, "HEX"), (ColorFormat::Rgb, "RGB"), (ColorFormat::Hsl, "HSL"), (ColorFormat::Hsb, "HSB")];

/// A part that a press belongs to until it is let go.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    Hue,
    Shade,
    Opacity,
    Presets,
    Kept,
}

#[derive(Default)]
pub struct Picker {
    part: Option<Part>,
    /// The hue that the ring was turned to. Greys don't have one.
    hue: Option<f64>,
    /// The code as typed.
    pub code: TextEdit,
    format: usize,
    /// The triangle of a hue.
    drawn: RefCell<Option<(f64, Pixels)>>,
}

impl Picker {
    /// What was open before doesn't matter to what opens now.
    pub fn start(&mut self, ink: Ink) {
        (self.part, self.hue) = (None, None);
        self.write(ink);
    }

    fn write(&mut self, ink: Ink) {
        self.code = TextEdit::new(format_color(FORMATS[self.format].0, &ink.code()));
    }
}

thread_local! {
    static KEPT: RefCell<Option<Vec<Ink>>> = const { RefCell::new(None) };
}

/// The colours that were kept, the oldest first.
fn kept() -> Vec<Ink> {
    let load = || {
        let all = settings::side_file("colours").and_then(|f| fs::read_to_string(f).ok()).unwrap_or_default();
        all.lines().filter_map(Ink::read).take(MOST_KEPT).collect()
    };
    KEPT.with_borrow_mut(|k| k.get_or_insert_with(load).clone())
}

/// Keeps a colour, or lets go of one that is kept.
fn keep(ink: Ink) {
    let mut all = kept();
    match all.iter().position(|k| *k == ink) {
        Some(i) => _ = all.remove(i),
        None => all.push(ink),
    }
    if all.len() > MOST_KEPT {
        all.remove(0);
    }
    if let Some(file) = settings::side_file("colours") {
        // Losing a colour is not worth an error on screen.
        let _ = fs::write(file, all.iter().map(|k| k.code() + "\n").collect::<String>());
    }
    KEPT.set(Some(all));
}

/// The part at a point. The ring and the triangle are where they are drawn, and not in a square around them.
fn part_at([x, y]: [f32; 2], kept: bool) -> Option<Part> {
    let far = (x - MIDDLE[0]).hypot(y - MIDDLE[1]);
    if y < OPACITY - 4.0 {
        // The room between the two goes to the nearer one.
        return (far <= OUTER + 8.0).then_some(if far > OUTER - RING - 3.0 { Part::Hue } else { Part::Shade });
    }
    if y < OPACITY + ROW + 4.0 {
        return Some(Part::Opacity);
    }
    let dots = |top: f32| y >= top - 2.0 && y < top + SWATCH + 2.0;
    if dots(DOTS) {
        return (x < PAD + COLOURS.len() as f32 * STEP).then_some(Part::Presets);
    }
    (kept && dots(DOTS + STEP)).then_some(Part::Kept)
}

/// The dot of a line at a distance from its start.
fn dot_at(x: f32, count: usize) -> Option<usize> {
    let at = ((x - PAD + 2.0) / STEP).floor().max(0.0) as usize;
    count.checked_sub(1).map(|last| at.min(last))
}

/// What a point of a part makes of a colour, and the hue that the ring is turned to by it.
fn pick(part: Part, [x, y]: [f32; 2], now: Ink, marker: bool, hue: Option<f64>, kept: &[Ink]) -> (Ink, Option<f64>) {
    let (hsv, _) = hex_to_hsv(&now.code());
    let turned = working_hue(hue, hsv);
    let made = |h, s, v| Ink::read(&hsv_to_hex(Hsv { h, s, v }, now.alpha)).unwrap_or(now);
    let [dx, dy] = [x - MIDDLE[0], y - MIDDLE[1]];
    match part {
        Part::Hue => {
            let h = f64::from((dy.atan2(dx).to_degrees() + 450.0) % 360.0);
            (made(h, hsv.s, hsv.v), Some(h))
        }
        Part::Shade => {
            let Hsv { s, v, .. } = shade_at(turned, f64::from(dx / SHADE + 1.0) / 2.0, f64::from(dy / SHADE + 1.0) / 2.0);
            (made(turned, s, v), Some(turned))
        }
        Part::Opacity => (Ink { alpha: f64::from(((x - PAD) / WIDE).clamp(0.0, 1.0)), ..now }, hue),
        Part::Presets => {
            let Some(i) = dot_at(x, COLOURS.len()) else { return (now, hue) };
            // A shade of a colour that is in use already stays as it is.
            let rgb = if tone(i, now).is_some() { now.rgb } else { COLOURS[i].1 };
            (Ink { rgb, alpha: if marker { now.alpha } else { 1.0 } }, None)
        }
        Part::Kept => dot_at(x, kept.len()).map_or((now, hue), |i| (kept[i], None)),
    }
}

/// Which shade of a preset a colour is.
fn tone(preset: usize, ink: Ink) -> Option<usize> {
    tones(preset).iter().position(|t| *t == ink.rgb)
}

fn tones(preset: usize) -> Vec<u32> {
    tones_of(&Ink::solid(COLOURS[preset].1).code()).iter().filter_map(|t| Ink::read(t)).map(|t| t.rgb).collect()
}

/// What a step of the wheel over a point makes of a colour.
fn turn(at: [f32; 2], up: bool, now: Ink, hue: Option<f64>) -> (Ink, Option<f64>) {
    let dir = if up { 1 } else { -1 };
    let read = |code: String| Ink::read(&code).unwrap_or(now);
    match part_at(at, true) {
        Some(Part::Hue) => {
            let (hsv, _) = hex_to_hsv(&now.code());
            let h = (working_hue(hue, hsv) + f64::from(dir) * HUE_NUDGE).rem_euclid(360.0);
            (read(hsv_to_hex(Hsv { h, ..hsv }, now.alpha)), Some(h))
        }
        Some(Part::Shade) => (read(nudge_brightness(Some(&now.code()), dir)), hue),
        Some(Part::Presets) => {
            let Some(i) = dot_at(at[0], COLOURS.len()) else { return (now, hue) };
            let all = tones(i);
            let next = tone(i, now).unwrap_or(all.len() / 2) as i32 + dir;
            (Ink { rgb: all[next.clamp(0, all.len() as i32 - 1) as usize], ..now }, None)
        }
        _ => (read(nudge_opacity(Some(&now.code()), dir)), hue),
    }
}

/// Follows a pointer that is held, at a point of the panel. `free` is one that slid here from the key, and belongs to no part.
pub fn slide<M: Marks>(m: &mut M, at: [f32; 2], free: bool) {
    let (now, kept) = (m.current(), kept());
    let picker = &mut m.bar().picker;
    let part = if free { part_at(at, !kept.is_empty()) } else { picker.part };
    let Some(part) = part else { return };
    let (ink, hue) = pick(part, at, now.ink, now.marker, picker.hue, &kept);
    set(m, ink, hue);
}

fn set<M: Marks>(m: &mut M, ink: Ink, hue: Option<f64>) {
    let picker = &mut m.bar().picker;
    picker.hue = hue;
    picker.write(ink);
    m.ink(ink);
}

/// All hues around a middle, from red at the top.
fn hues(size: f32) -> El {
    let stops: Vec<_> = (0..=12u16).map(|i| (f32::from(i) / 12.0, pure(f64::from(i % 12) * 30.0).colour())).collect();
    el().size(size, size).radius(size / 2.0).conic_gradient([0.5, 0.5], 0.0, stops)
}

/// The colour in a small ring of hues, for its key.
pub fn wheel(ink: Ink, k: &Kit) -> El {
    let dot = el().size(12.0, 12.0).radius(6.0).fill(k.c.page).center().child(el().size(10.0, 10.0).radius(5.0).fill(ink.colour()));
    hues(16.0).center().child(dot)
}

/// A colour on squares, which are seen as far as it is clear.
fn patch(size: f32, radius: f32, ink: Ink, k: &Kit) -> El {
    let out = el().size(size, size).radius(radius).clip_rounded(radius).fill(Color::WHITE);
    let dark = || el().size(size / 2.0, size / 2.0).fill(Color::BLACK.alpha(0.3));
    let squares = [dark().absolute(0.0, 0.0), dark().absolute(size / 2.0, size / 2.0)];
    let squares = if ink.alpha < 1.0 { squares.into_iter().collect() } else { Vec::new() };
    let over = el().absolute(0.0, 0.0).size(size, size).radius(radius).fill(ink.colour()).border(1.0, k.c.text_base.alpha(0.18));
    out.children(squares).child(over).inert()
}

/// Where a colour is in the ring or the triangle.
fn thumb([x, y]: [f32; 2], colour: Color) -> El {
    let edge = Color::BLACK.alpha(0.5);
    el().absolute(x - 9.0, y - 9.0)
        .size(18.0, 18.0)
        .radius(9.0)
        .fill(edge)
        .center()
        .inert()
        .child(el().size(16.0, 16.0).radius(8.0).fill(colour).border(2.0, Color::WHITE))
}

/// The shades of a hue: the hue itself, white and black at the corners.
fn triangle(hue: f64) -> Pixels {
    const N: usize = 2 * SHADE as usize * 2;
    let strong = [16, 8, 0].map(|by| f64::from(pure(hue).rgb >> by & 0xff));
    let [a, b, c] = shade_corners(hue).map(|p| [p.x * N as f64, p.y * N as f64]);
    let whole = (b[1] - c[1]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[1] - c[1]);
    // The corners are on a circle, and the middle of each side is half of its radius away.
    let high = N as f64 * 0.75;
    let mut out = Vec::with_capacity(N * N * 4);
    for i in 0..N * N {
        let [x, y] = [(i % N) as f64 + 0.5, (i / N) as f64 + 0.5];
        let wa = ((b[1] - c[1]) * (x - c[0]) + (c[0] - b[0]) * (y - c[1])) / whole;
        let wb = ((c[1] - a[1]) * (x - c[0]) + (a[0] - c[0]) * (y - c[1])) / whole;
        let inside = (wa.min(wb).min(1.0 - wa - wb) * high + 0.5).clamp(0.0, 1.0);
        let (wa, wb) = (wa.clamp(0.0, 1.0), wb.clamp(0.0, 1.0));
        out.extend(strong.map(|p| (wa * p + wb * 255.0).min(255.0) as u8));
        out.push((inside * 255.0) as u8);
    }
    Pixels::from_rgba(N as u32, N as u32, out)
}

/// A hue at its strongest.
fn pure(h: f64) -> Ink {
    Ink::read(&hsv_to_hex(Hsv { h, s: 1.0, v: 1.0 }, 1.0)).unwrap_or(Ink::solid(0xff0000))
}

/// What opens from the key.
pub fn view<M: Marks>(picker: &Picker, now: Ink, marker: bool, id: PaneId, k: &Kit) -> El {
    let (hsv, _) = hex_to_hsv(&now.code());
    let hue = working_hue(picker.hue, hsv);
    let kept = kept();
    let solid = |s, v| Ink::read(&hsv_to_hex(Hsv { h: hue, s, v }, 1.0)).unwrap_or(now).colour();
    let round = (hue as f32) * PI / 180.0;
    let far = OUTER - RING / 2.0;
    let shades = {
        let mut drawn = picker.drawn.borrow_mut();
        if drawn.as_ref().is_none_or(|d| (d.0 - hue).abs() > 0.2) {
            *drawn = Some((hue, triangle(hue)));
        }
        drawn.as_ref().map(|d| el().pixels(&d.1)).unwrap_or_else(el)
    };
    let at = shade_point(Hsv { h: hue, ..hsv });
    let hole = OUTER - RING;
    let ink = k.c.text_base;
    let high = DOTS + SWATCH + PAD + if kept.is_empty() { 0.0 } else { STEP };
    let mut out = el()
        .key("colours")
        .label("Colour")
        .size(WIDE + 2.0 * PAD, high)
        .child(hues(OUTER * 2.0).absolute(MIDDLE[0] - OUTER, MIDDLE[1] - OUTER).inert())
        .child(el().absolute(MIDDLE[0] - hole, MIDDLE[1] - hole).size(hole * 2.0, hole * 2.0).radius(hole).fill(k.c.surface_raised).inert())
        .child(thumb([MIDDLE[0] + round.sin() * far, MIDDLE[1] - round.cos() * far], solid(1.0, 1.0)))
        .child(shades.absolute(MIDDLE[0] - SHADE, MIDDLE[1] - SHADE).size(SHADE * 2.0, SHADE * 2.0).inert())
        .child(thumb([MIDDLE[0] + (at.x as f32 * 2.0 - 1.0) * SHADE, MIDDLE[1] + (at.y as f32 * 2.0 - 1.0) * SHADE], solid(hsv.s, hsv.v)));

    let by = WIDE * now.alpha as f32;
    let words = row().absolute(0.0, 0.0).size(WIDE, ROW).px(10.0).gap(8.0).center_y().font(k.ty.text_xsmall).color(ink);
    let words = words.child(text("Opacity").color(k.c.text_muted)).child(el().grow(1.0)).child(text(format!("{:.0}%", now.alpha * 100.0)));
    let clear = el().absolute(PAD, OPACITY).size(WIDE, ROW).radius(6.0).clip_rounded(6.0).fill(ink.alpha(0.06)).inert();
    out = out.child(
        clear
            .child(el().absolute(0.0, 0.0).size(by, ROW).fill(ink.alpha(0.1)))
            .child(el().absolute((by - 1.0).clamp(0.0, WIDE - 2.0), 6.0).size(2.0, ROW - 12.0).radius(1.0).fill(ink.alpha(0.7)))
            .child(words.child(patch(14.0, 4.0, now, k))),
    );

    let format = FORMATS[picker.format].0;
    let shown = format_color(format, &now.code());
    let code = shown.clone();
    let copy = el().role("button").label("Copy the colour").help("Copy the colour").size(ROW, ROW).child(patch(ROW, 6.0, now, k));
    let copy = copy.on_press(move |_: &mut State, tx: &mut Tx| tx.copy(code.clone()));
    let field = TextInput::new(&picker.code).placeholder(&shown).label("Code of the colour").width(None);
    let field =
        field.on_edit_opt(move |s: &mut State| s.body_mut::<M>(id).map(|m| &mut m.bar().picker.code)).on_change(move |s: &mut State, _: &mut Tx| {
            let Some(m) = s.body_mut::<M>(id) else { return };
            let picker = &mut m.bar().picker;
            if let Some(ink) = parse_color(&picker.code.text).and_then(|c| Ink::read(&c)) {
                picker.hue = None;
                m.ink(ink);
            }
        });
    out = out.child(
        row()
            .absolute(PAD, CODE)
            .size(WIDE, ROW)
            .gap(6.0)
            .center_y()
            .child(copy)
            .child(el().grow(1.0).child(field.build(k).key(format!("colour-code-{id}")))),
    );
    let names = FORMATS.map(|f| f.1);
    let formats = SegmentedControl::new(&names, Some(picker.format)).label("How the code is written").on_pick(move |s: &mut State, i, _| {
        if let Some(m) = s.body_mut::<M>(id) {
            let ink = m.current().ink;
            let picker = &mut m.bar().picker;
            picker.format = i;
            picker.write(ink);
        }
    });
    out = out.child(el().absolute(PAD, FORMAT).size(WIDE, ROW).child(formats.build(k)));

    out = out.child(el().absolute(0.0, PRESETS).size(WIDE + 2.0 * PAD, 1.0).fill(k.c.border_muted).inert());
    out = out.child(text("Presets").font(k.ty.text_xsmall).color(k.c.text_muted).absolute(PAD, PRESETS + 5.0).inert());
    let ring = |chosen: bool, x: f32, y: f32, face: Ink| {
        let edge = if chosen { ink } else { ink.alpha(0.0) };
        el().absolute(x - 3.0, y - 3.0)
            .size(SWATCH + 6.0, SWATCH + 6.0)
            .radius(SWATCH)
            .border(2.0, edge)
            .center()
            .child(patch(SWATCH, SWATCH / 2.0, face, k))
            .inert()
    };
    for (i, (_, rgb)) in COLOURS.into_iter().enumerate() {
        let chosen = tone(i, now).is_some();
        let alpha = if marker || chosen { now.alpha } else { 1.0 };
        out = out.child(ring(chosen, PAD + i as f32 * STEP, DOTS, Ink { rgb: if chosen { now.rgb } else { rgb }, alpha }));
    }
    for (i, c) in kept.iter().enumerate() {
        out = out.child(ring(*c == now, PAD + i as f32 * STEP, DOTS + STEP, *c));
    }
    let is_kept = kept.contains(&now);
    let help = if is_kept { "Stop keeping this colour" } else { "Keep this colour" };
    let more = el().role("button").label(help).help(help).absolute(PAD + COLOURS.len() as f32 * STEP, DOTS).size(SWATCH, SWATCH).radius(6.0).center();
    let more = more.color(k.c.text_muted).hover_fill(k.c.surface_hover).on_press(on::<M>(id, |m| keep(m.current().ink)));
    out.child(more.child(icon(if is_kept { &*icons::MINUS } else { &*icons::PLUS }, 12.0).inert()))
        .on_drag(move |s: &mut State, d: &mut Drag, _: &mut Tx| {
            let Some(m) = s.body_mut::<M>(id) else { return };
            if d.phase == Phase::Down {
                m.bar().picker.part = part_at([d.x, d.y], !kept.is_empty());
            }
            slide(m, [d.x, d.y], false);
        })
        .on_wheel(move |s: &mut State, ev, _| {
            let Some(m) = s.body_mut::<M>(id) else { return false };
            let steps = m.bar().notches(&ev);
            for _ in 0..steps.abs() {
                let (now, hue) = (m.current().ink, m.bar().picker.hue);
                let (ink, hue) = turn([ev.x, ev.y], steps > 0, now, hue);
                set(m, ink, hue);
            }
            true
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Ink = Ink::solid(0xc8102e);

    #[test]
    fn each_part_is_where_it_is_drawn() {
        let [x, y] = MIDDLE;
        let at = |dx: f32, dy: f32| part_at([x + dx, y + dy], false);
        assert_eq!([at(0.0, 0.0), at(80.0, 0.0), at(0.0, -80.0), at(115.0, 0.0)], [Some(Part::Shade), Some(Part::Hue), Some(Part::Hue), None]);
        assert_eq!(part_at([40.0, OPACITY + 9.0], false), Some(Part::Opacity));
        assert_eq!(part_at([PAD + STEP, DOTS + 9.0], false), Some(Part::Presets));
        assert_eq!([false, true].map(|kept| part_at([PAD + 4.0, DOTS + STEP + 9.0], kept)), [None, Some(Part::Kept)]);
    }

    #[test]
    fn points_make_colours() {
        let half = Ink { alpha: 0.5, ..RED };
        // Straight down is the hue across from red, and the opacity stays.
        let (ink, hue) = pick(Part::Hue, [MIDDLE[0], MIDDLE[1] + 77.0], Ink { rgb: 0xff0000, alpha: 0.5 }, false, None, &[]);
        assert!(ink.rgb == 0x00ffff && (ink.alpha - 0.5).abs() < 0.01 && hue == Some(180.0), "{ink:?} {hue:?}");
        // The corner of the triangle at the top is the hue itself.
        let (ink, _) = pick(Part::Shade, [MIDDLE[0], MIDDLE[1] - SHADE], Ink::solid(0x000000), false, Some(0.0), &[]);
        assert_eq!(ink.rgb, 0xff0000);
        assert_eq!(pick(Part::Opacity, [PAD + WIDE / 4.0, 0.0], RED, false, None, &[]).0.alpha, 0.25);
        // Only a highlighter stays as clear as it was.
        let green = [PAD + 5.0 * STEP + 3.0, DOTS];
        assert_eq!(pick(Part::Presets, green, half, false, None, &[]).0, Ink::solid(COLOURS[5].1));
        assert_eq!(pick(Part::Presets, green, half, true, None, &[]).0, Ink { rgb: COLOURS[5].1, alpha: 0.5 });
        assert_eq!(pick(Part::Kept, [PAD, 0.0], RED, false, None, &[half]).0, half);
    }

    #[test]
    fn the_wheel_steps_through_the_shades_of_a_preset() {
        let over = [PAD + 3.0, DOTS + 5.0];
        let (light, _) = turn(over, true, RED, None);
        assert_eq!((tone(0, RED), tone(0, light)), (Some(2), Some(3)));
        assert_eq!(turn(over, false, light, None).0, RED);
        assert!(turn([PAD, OPACITY + 5.0], false, RED, None).0.alpha < 1.0);
    }
}
