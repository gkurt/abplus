//! Choosing a theme in the settings: a small window in the colours of each.

use rune::{Color, El, col, el, row, text};
use rune_kit::syntax::Syntax;
use rune_kit::{Kit, SegmentedControl};

use super::{Theme, hues, syntax};
use crate::State;

const WIDE: f32 = 84.0;
const HIGH: f32 = 56.0;
const SIDE: f32 = 25.0;

pub fn choice(s: &State, k: &Kit) -> El {
    let title = text("Theme").font(k.ty.text_small).color(k.c.text_base);
    let cards =
        row().key("themes").w_full().flex_wrap().gaps(12.0, 13.0).role("radiogroup").label("Theme").children(Theme::ALL.map(|t| card(s, t, k)));
    let pair =
        (s.settings.theme == Theme::System).then(|| col().key("system-themes").w_full().gap(8.0).child(half(s, false, k)).child(half(s, true, k)));
    col().key("theme").w_full().gap(8.0).child(title).child(cards).children(pair)
}

/// What `System` shows while the system is light, or dark.
fn half(s: &State, dark: bool, k: &Kit) -> El {
    let all: Vec<Theme> = Theme::of(dark).collect();
    let names: Vec<&str> = all.iter().map(|t| t.name()).collect();
    let on = all.iter().position(|t| *t == s.settings.system_themes.of(dark));
    let says = if dark { "In dark mode" } else { "In light mode" };
    let pick = SegmentedControl::new(&names, on)
        .key(if dark { "system-dark" } else { "system-light" })
        .label(says)
        .fit()
        .on_pick(move |s: &mut State, i, _| {
            s.settings.system_themes.set(all[i]);
            s.save_settings();
        })
        .build(k);
    row().w_full().gaps(6.0, 12.0).flex_wrap().center_y().child(text(says).font(k.ty.text_small).color(k.c.text_muted).grow(1.0)).child(pick)
}

fn card(s: &State, theme: Theme, k: &Kit) -> El {
    let on = s.settings.theme == theme;
    let small = if theme == Theme::System {
        let (light, dark) = (s.settings.system_themes.light, s.settings.system_themes.dark);
        // The left half of one and the right half of the other.
        el().size(WIDE, HIGH).child(el().key("light").absolute(0.0, 0.0).size(WIDE / 2.0, HIGH).clip_rounded(0.0).child(window(&light.kit()))).child(
            el().key("dark").absolute(WIDE / 2.0, 0.0).size(WIDE / 2.0, HIGH).clip_rounded(0.0).child(window(&dark.kit()).absolute(-WIDE / 2.0, 0.0)),
        )
    } else {
        window(&theme.kit())
    };
    let edge = if on { k.c.border_focus } else { k.c.border_strong };
    let frame = el().size(WIDE, HIGH).radius(7.0).clip_rounded(7.0).child(small).border(1.0, edge);
    let frame = if on { frame.outline(1.5, 0.0, edge) } else { frame };
    let (font, ink) = if on { (k.ty.text_xsmall_medium, k.c.text_base) } else { (k.ty.text_xsmall, k.c.text_muted) };
    col()
        .key(format!("theme-{}", theme.name().to_lowercase()))
        .w(WIDE)
        .shrink_by(0.0)
        .gap(4.0)
        .items_center()
        .radius(7.0)
        .role("radio")
        .checked(on)
        .label(theme.name())
        .focus_ring(2.0, 3.0, k.c.border_focus)
        .child(frame)
        .child(text(theme.name()).font(font).color(ink).nowrap())
        .on_press(move |s: &mut State| s.use_theme(theme))
}

/// A small window: the side panel with a chosen file, a tab, and some code.
fn window(k: &Kit) -> El {
    let h = hues(k);
    let code = syntax(k);
    let bar = |x: f32, y: f32, w: f32, c: Color| el().absolute(x, y).size(w, 2.5).radius(1.25).fill(c).a11y_hidden();
    let mut out = el().size(WIDE, HIGH).fill(k.c.bg_base);
    out = out.child(el().absolute(3.0, 17.5).size(SIDE - 6.0, 7.5).radius(2.0).fill(h.row_chosen));
    let folder = h.folder.unwrap_or(Color::srgb(crate::folder_icons::BLUE));
    for (i, wide) in [10.0, 12.0, 8.0, 11.0].into_iter().enumerate() {
        let y = 12.5 + 7.5 * i as f32;
        let mark = if i < 2 { folder } else { h.row_muted };
        let ink = if i == 1 { k.c.text_base } else { h.row_ink };
        out = out.child(bar(5.0, y, 2.5, mark)).child(bar(9.5, y, wide, ink));
    }
    out = out.child(el().absolute(SIDE, 0.0).size(WIDE - SIDE, 9.0).fill(k.c.page));
    out = out.child(el().absolute(SIDE + 4.0, 3.0).size(14.0, 3.0).radius(1.5).fill(h.row_accent));
    out = out.child(el().absolute(SIDE, 0.0).size(0.75, HIGH).fill(k.c.border_strong));
    let c = |kind: Syntax| code.color(kind);
    let ink = k.c.text_base;
    let lines: [&[(f32, f32, Color)]; 6] = [
        &[(0.0, 9.0, c(Syntax::Keyword)), (11.0, 14.0, c(Syntax::Function)), (27.0, 6.0, ink)],
        &[(4.0, 8.0, c(Syntax::Property)), (14.0, 20.0, c(Syntax::String))],
        &[(4.0, 12.0, ink), (18.0, 6.0, c(Syntax::Number))],
        &[(4.0, 26.0, c(Syntax::Comment))],
        &[(4.0, 7.0, c(Syntax::Keyword)), (13.0, 10.0, c(Syntax::Type)), (25.0, 12.0, ink)],
        &[(0.0, 5.0, ink)],
    ];
    for (i, line) in lines.iter().enumerate() {
        for (x, wide, c) in *line {
            out = out.child(bar(SIDE + 8.0 + x, 14.5 + 6.5 * i as f32, *wide, *c));
        }
    }
    out
}
