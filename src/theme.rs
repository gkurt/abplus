//! The themes, as data, and every colour that follows from one.
//!
//! What Rune's kit has a name for comes from the kit (`k.c.text_muted`). The rest is in `Hues`: colours with a meaning, such as `red` for
//! what is deleted, and those of code, marks and pages. No other file has to ask which theme it is drawn in.

pub mod view;

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::fmt::Write;

use rune::{Color, ColorScheme, HelpLook};
use rune_kit::syntax::{Syntax, SyntaxTheme};
use rune_kit::{DialogMetrics, Kit, KitExt, MarkdownStyle, PaletteFocus, PaletteSeed, PopupBackdrop, SegmentedLook, StateColors, SwitchLook};

use crate::settings::Settings;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
    Blood,
    Plasma,
    Serum,
    Drug,
    Virus,
    Vein,
    Marrow,
    Platelet,
    Donor,
}

/// The colours that a theme sets. The others follow from them.
struct Scheme {
    /// Behind the bars, and behind pages.
    page: u32,
    /// Behind the side panel and what is read.
    base: u32,
    /// Menus, dialogs and buttons.
    raised: u32,
    ink: u32,
    muted: u32,
    faint: u32,
    /// Links, icons that are on, and the ring around what has the keyboard.
    accent: u32,
    /// Behind white: the button that goes on, and switches.
    strong: u32,
    /// Behind a chosen row and selected text, thinned out.
    chosen: u32,
    folder: u32,
    red: u32,
    amber: u32,
    green: u32,
    blue: u32,
    violet: u32,
    teal: u32,
    /// Keywords, strings, numbers, types, functions and names of properties.
    code: [u32; 6],
}

/// Arterial red on black that has dried. Trouble is orange here, brighter than any other red.
const BLOOD: Scheme = Scheme {
    page: 0x0f0607,
    base: 0x180b0c,
    raised: 0x271315,
    ink: 0xf4e8e4,
    muted: 0xbfa19c,
    faint: 0x93756f,
    accent: 0xf28b8b,
    strong: 0xb81f2d,
    chosen: 0xd0323f,
    folder: 0xc9444f,
    red: 0xff6a3d,
    amber: 0xf2b84b,
    green: 0x55cdb4,
    blue: 0x86b8f0,
    violet: 0xd3a2e8,
    teal: 0x6fc7d6,
    code: [0xff8080, 0xe8c08c, 0xf0a35e, 0x7fc9bd, 0xf5d0c5, 0xe0a0b4],
};

/// The straw yellow of plasma in a bag.
const PLASMA: Scheme = Scheme {
    page: 0xf6edd2,
    base: 0xfdf9ea,
    raised: 0xfffdf6,
    ink: 0x2c2411,
    muted: 0x685a33,
    faint: 0x877748,
    accent: 0x8a5800,
    strong: 0x9a6400,
    chosen: 0xe3a617,
    folder: 0xa97200,
    red: 0xb52a12,
    amber: 0x8c5000,
    green: 0x006766,
    blue: 0x1f5da6,
    violet: 0x7a3d94,
    teal: 0x0a6878,
    code: [0x9a4a00, 0x4d6a00, 0xb02a48, 0x006a6a, 0x1f5da6, 0x7a4a86],
};

/// Pale and clinical: glass, steel and one teal.
const SERUM: Scheme = Scheme {
    page: 0xe6f0f2,
    base: 0xf9fcfc,
    raised: 0xffffff,
    ink: 0x13282d,
    muted: 0x4a646b,
    faint: 0x6d868d,
    accent: 0x006e7a,
    strong: 0x007a87,
    chosen: 0x18a3b2,
    folder: 0x2b8795,
    red: 0xbb3014,
    amber: 0x8a5200,
    green: 0x00697a,
    blue: 0x1560b4,
    violet: 0x6c45a6,
    teal: 0x00607e,
    code: [0x006e7a, 0x2b6e3f, 0xa84a1c, 0x5b52a8, 0x1560b4, 0x9a3a66],
};

/// Neon on violet: pink and cyan, late.
const DRUG: Scheme = Scheme {
    page: 0x0e0919,
    base: 0x161027,
    raised: 0x231a3b,
    ink: 0xf0ebff,
    muted: 0xada2cf,
    faint: 0x7f74a3,
    accent: 0xff74cb,
    strong: 0xbd2488,
    chosen: 0xe03aa8,
    folder: 0x9d7bff,
    red: 0xff7059,
    amber: 0xffcf4a,
    green: 0x3fe3b4,
    blue: 0x79b4ff,
    violet: 0xc497ff,
    teal: 0x45dcec,
    code: [0xff74cb, 0x5fe6c0, 0xffcf4a, 0x45dcec, 0x79b4ff, 0xc497ff],
};

/// Toxic green on a dark field, with the magenta that stains the spikes.
const VIRUS: Scheme = Scheme {
    page: 0x060d08,
    base: 0x0b150d,
    raised: 0x142218,
    ink: 0xe3f2e1,
    muted: 0x97b196,
    faint: 0x69836b,
    accent: 0x8ae234,
    strong: 0x37791a,
    chosen: 0x5cb81f,
    folder: 0x6fbf2e,
    red: 0xff8560,
    amber: 0xffc545,
    green: 0x4ddccb,
    blue: 0x74bdff,
    violet: 0xe08cf5,
    teal: 0x4fd6d6,
    code: [0x8ae234, 0xd9e27a, 0xffb454, 0x4fd6d6, 0x74bdff, 0xe08cf5],
};

/// The blue of a vein under the skin.
const VEIN: Scheme = Scheme {
    page: 0x080f1b,
    base: 0x0d1727,
    raised: 0x17243a,
    ink: 0xe6edf8,
    muted: 0x9babc4,
    faint: 0x6d7f9b,
    accent: 0x7db4ff,
    strong: 0x2b61bf,
    chosen: 0x3f82ee,
    folder: 0x5b93e6,
    red: 0xff8c70,
    amber: 0xf2b95c,
    green: 0x4fd6c8,
    blue: 0x7db4ff,
    violet: 0xbba6ff,
    teal: 0x62d0e2,
    code: [0xbba6ff, 0x8fd6b4, 0xf2b98a, 0x62d0e2, 0x7db4ff, 0xf09bb4],
};

/// Bone and the warm brown inside it.
const MARROW: Scheme = Scheme {
    page: 0x17110d,
    base: 0x201914,
    raised: 0x2e241c,
    ink: 0xf2e7d5,
    muted: 0xb9a78f,
    faint: 0x8c7c67,
    accent: 0xe5b073,
    strong: 0x94582a,
    chosen: 0xc7823f,
    folder: 0xc08a55,
    red: 0xff7f5c,
    amber: 0xf3cb52,
    green: 0x72cbbb,
    blue: 0x8cb8e4,
    violet: 0xcfa6d8,
    teal: 0x7fc4c8,
    code: [0xe58f73, 0xb9c27c, 0xe5b073, 0x7fc4c8, 0x8cb8e4, 0xd9a7a0],
};

/// The violet that a stain gives platelets under a microscope.
const PLATELET: Scheme = Scheme {
    page: 0xede7f5,
    base: 0xfbf9fe,
    raised: 0xffffff,
    ink: 0x271b39,
    muted: 0x625477,
    faint: 0x84769a,
    accent: 0x7134b0,
    strong: 0x7c3fbd,
    chosen: 0x9a5fd8,
    folder: 0x8862c6,
    red: 0xb83210,
    amber: 0x885000,
    green: 0x006a68,
    blue: 0x2a5dba,
    violet: 0x8730a6,
    teal: 0x006880,
    code: [0x7134b0, 0x2a6e4a, 0xab4518, 0x006880, 0x2a5dba, 0xa42a68],
};

/// A donor's card: red on white. Trouble is orange here too.
const DONOR: Scheme = Scheme {
    page: 0xfaebe9,
    base: 0xfffbfa,
    raised: 0xffffff,
    ink: 0x2c1214,
    muted: 0x74514f,
    faint: 0x967472,
    accent: 0x9f1239,
    strong: 0xb5152f,
    chosen: 0xe0405a,
    folder: 0xd45566,
    red: 0xba3a00,
    amber: 0x805600,
    green: 0x006873,
    blue: 0x205ca8,
    violet: 0x7c3790,
    teal: 0x086779,
    code: [0x9f1239, 0x3f6a2a, 0xa84a08, 0x086779, 0x205ca8, 0x85406e],
};

impl Theme {
    pub const ALL: [Theme; 12] = [
        Theme::System,
        Theme::Light,
        Theme::Dark,
        Theme::Blood,
        Theme::Plasma,
        Theme::Serum,
        Theme::Drug,
        Theme::Virus,
        Theme::Vein,
        Theme::Marrow,
        Theme::Platelet,
        Theme::Donor,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Theme::System => "System",
            Theme::Light => "Light",
            Theme::Dark => "Dark",
            Theme::Blood => "Blood",
            Theme::Plasma => "Plasma",
            Theme::Serum => "Serum",
            Theme::Drug => "Drug",
            Theme::Virus => "Virus",
            Theme::Vein => "Vein",
            Theme::Marrow => "Marrow",
            Theme::Platelet => "Platelet",
            Theme::Donor => "Donor",
        }
    }

    /// The theme with a name, as the settings file has it. A name that nothing has gives `System`.
    pub fn parse(name: &str) -> Theme {
        Theme::ALL.into_iter().find(|t| t.name().eq_ignore_ascii_case(name)).unwrap_or_default()
    }

    fn scheme(self) -> Option<&'static Scheme> {
        Some(match self {
            Theme::System | Theme::Light | Theme::Dark => return None,
            Theme::Blood => &BLOOD,
            Theme::Plasma => &PLASMA,
            Theme::Serum => &SERUM,
            Theme::Drug => &DRUG,
            Theme::Virus => &VIRUS,
            Theme::Vein => &VEIN,
            Theme::Marrow => &MARROW,
            Theme::Platelet => &PLATELET,
            Theme::Donor => &DONOR,
        })
    }

    pub fn is_dark(self) -> bool {
        self.scheme().map_or(self == Theme::Dark, |s| Color::srgb(s.ink).luminance() > Color::srgb(s.base).luminance())
    }

    /// The themes that are light, or those that are dark.
    pub fn of(dark: bool) -> impl Iterator<Item = Theme> {
        Theme::ALL.into_iter().filter(move |t| *t != Theme::System && t.is_dark() == dark)
    }

    /// The kit of a theme. `System` has none of its own: `Settings::shown` says which one it is now.
    pub fn kit(self) -> Kit {
        thread_local! {
            static MADE: RefCell<[Option<Kit>; Theme::ALL.len()]> = const { RefCell::new([const { None }; Theme::ALL.len()]) };
        }
        let make = || {
            let mut k = self.scheme().map_or_else(|| Kit::neutral(self == Theme::Dark), |s| s.kit(self));
            // Rune's switch is white while it is off, which can't be seen on a white page.
            k.metrics.switch_look = Some(SwitchLook { track_border: 1.0, track_border_off: k.c.text_muted.alpha(0.55), ..SwitchLook::kit(&k) });
            k
        };
        MADE.with_borrow_mut(|made| made[self as usize].get_or_insert_with(make).clone())
    }
}

/// Which theme there is, for a light and for a dark window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Pair {
    pub light: Theme,
    pub dark: Theme,
}

impl Default for Pair {
    fn default() -> Self {
        Pair { light: Theme::Light, dark: Theme::Dark }
    }
}

impl Pair {
    pub fn of(self, dark: bool) -> Theme {
        if dark { self.dark } else { self.light }
    }

    /// Puts a theme where it belongs.
    pub fn set(&mut self, theme: Theme) {
        match theme {
            Theme::System => {}
            t if t.is_dark() => self.dark = t,
            t => self.light = t,
        }
    }

    pub fn print(self) -> String {
        format!("{},{}", self.light.name(), self.dark.name()).to_lowercase()
    }

    pub fn parse(text: &str) -> Pair {
        let mut out = Pair::default();
        text.split(',').for_each(|name| out.set(Theme::parse(name)));
        out
    }
}

impl Settings {
    /// The theme on screen: never `System`.
    pub fn shown(&self, system_dark: bool) -> Theme {
        if self.theme == Theme::System { self.system_themes.of(system_dark) } else { self.theme }
    }

    pub fn use_theme(&mut self, theme: Theme) {
        self.last_themes.set(theme);
        self.theme = theme;
    }

    /// What the button beside the settings goes to: the light or the dark theme that was used last, or that `System` has.
    pub fn other_theme(&self, dark: bool) -> Theme {
        let known = if self.theme == Theme::System { self.system_themes } else { self.last_themes };
        known.of(!dark)
    }

    /// Goes from dark to light or back, so that a second time leads to where the first one started.
    pub fn switch_theme(&mut self, dark: bool) {
        let to = self.other_theme(dark);
        self.last_themes.set(self.shown(dark));
        self.use_theme(to);
    }
}

fn rgb(c: u32) -> Color {
    Color::srgb(c)
}

/// `by` of the way from `a` to `b`, as the eye sees it.
fn between(a: Color, b: Color, by: f32) -> Color {
    let (a, b) = (a.to_oklab(), b.to_oklab());
    Color::from_oklab(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * by))
}

impl Scheme {
    fn kit(&self, theme: Theme) -> Kit {
        let (page, base, raised, ink) = (rgb(self.page), rgb(self.base), rgb(self.raised), rgb(self.ink));
        let (muted, faint, accent, strong) = (rgb(self.muted), rgb(self.faint), rgb(self.accent), rgb(self.strong));
        let white = Color::WHITE;
        let mut k = Kit::from_palette_focus(PaletteSeed { bg: base, fg: ink, accent }, PaletteFocus::Accent);
        let state = |hue: u32| {
            let hue = rgb(hue);
            StateColors { bg: between(base, hue, if k.dark { 0.17 } else { 0.10 }), fg: hue, border: between(base, hue, 0.45), icon: hue }
        };
        let (success, warning, danger, info) = (state(self.green), state(self.amber), state(self.red), state(self.blue));
        let c = &mut k.c;
        (c.page, c.bg_deep, c.layer_01) = (page, page, page);
        (c.surface_raised, c.surface_raised_base, c.bg_button_neutral) = (raised, raised, raised);
        (c.text_muted, c.text_weak, c.icon_muted, c.std_icon) = (muted, muted, muted, muted);
        (c.text_faint, c.icon_faint, c.icon_weaker) = (faint, faint, faint);
        // White is on all of these.
        (c.bg_accent, c.bg_contrast, c.bg_icon_button_contrast) = (strong, strong, strong);
        (c.text_contrast, c.icon_contrast, c.submit_fg, c.submit_icon, c.knob, c.knob_on) = (white, white, white, white, white, white);
        (c.submit_hover, c.contrast_hover, c.contrast_pressed) = (white.alpha(0.12), white.alpha(0.10), white.alpha(0.20));
        (c.success, c.warning, c.danger, c.info) = (success, warning, danger, info);
        // What floats is lighter than what it is over.
        k.metrics.dialog = Some(DialogMetrics { fill: Some(raised), ..DialogMetrics::kit(&k) });
        k.metrics.popup_backdrop = Some(PopupBackdrop { fill: Some(raised), ..PopupBackdrop::NONE });
        k.metrics.segmented_look = Some(SegmentedLook { indicator_fill: raised, ..SegmentedLook::kit(&k) });
        k.set_ext(self.hues(&k, theme));
        k.set_ext(self.syntax(&k));
        k
    }

    fn hues(&self, k: &Kit, theme: Theme) -> Hues {
        let [red, amber, green, blue, violet, teal] = [self.red, self.amber, self.green, self.blue, self.violet, self.teal].map(rgb);
        let chosen = rgb(self.chosen);
        Hues {
            theme,
            red,
            amber,
            green,
            blue,
            violet,
            teal,
            grey: k.c.text_muted,
            edited: amber,
            mark: rgb(if k.dark { 0xf5b83d } else { 0xf0a010 }),
            selection: chosen.alpha(if k.dark { 0.42 } else { 0.26 }),
            row_ink: between(k.c.text_base, k.c.text_muted, 0.45),
            row_muted: between(k.c.text_muted, k.c.text_faint, 0.4),
            row_hover: chosen.alpha(if k.dark { 0.12 } else { 0.08 }),
            row_chosen: chosen.alpha(if k.dark { 0.30 } else { 0.18 }),
            row_accent: rgb(self.accent),
            folder: Some(rgb(self.folder)),
            sheet: k.c.bg_base,
            desk: k.c.page,
            lanes: [rgb(self.accent), blue, amber, green, violet, red, teal, rgb(self.folder)],
        }
    }

    fn syntax(&self, k: &Kit) -> SyntaxTheme {
        let [keyword, string, number, kind, function, property] = self.code.map(rgb);
        let quiet = between(k.c.text_muted, k.c.text_base, 0.4);
        SyntaxTheme::from_kit(k)
            .with(Syntax::Keyword, keyword)
            .with(Syntax::String, string)
            .with(Syntax::Regex, string)
            .with(Syntax::Number, number)
            .with(Syntax::Attribute, number)
            .with(Syntax::Type, kind)
            .with(Syntax::Function, function)
            .with(Syntax::Property, property)
            .with(Syntax::Heading, rgb(self.accent))
            .with(Syntax::Link, rgb(self.blue))
            .with(Syntax::Comment, k.c.text_muted)
            .with(Syntax::Punctuation, k.c.text_muted)
            .with(Syntax::Operator, quiet)
            .with(Syntax::Variable, k.c.text_base)
    }
}

/// Colours that Rune's kit has no name for. `hues` gives those of a kit.
#[derive(Clone, Debug)]
pub struct Hues {
    /// The theme that they are from, for what is only told of a change.
    pub theme: Theme,
    /// Deleted, failed, an error.
    pub red: Color,
    /// Changed, a warning.
    pub amber: Color,
    /// Added, in order.
    pub green: Color,
    /// Moved, a note.
    pub blue: Color,
    pub violet: Color,
    pub teal: Color,
    pub grey: Color,
    /// Bytes that were changed and not saved.
    pub edited: Color,
    /// Behind text that was found. It is thinned out, except behind the match in view.
    pub mark: Color,
    /// Behind selected text.
    pub selection: Color,
    /// The rows of the side panel.
    pub row_ink: Color,
    pub row_muted: Color,
    pub row_hover: Color,
    pub row_chosen: Color,
    pub row_accent: Color,
    /// Folders without a meaning of their own. `None` leaves them blue.
    pub folder: Option<Color>,
    /// Behind text in a page of the web view, such as a notebook or a book.
    pub sheet: Color,
    /// Around the white pages of documents, slides and PDFs.
    pub desk: Color,
    /// The lines in the history of a repository.
    pub lanes: [Color; 8],
}

/// Those of the light and the dark theme.
impl KitExt for Hues {
    fn derive(k: &Kit) -> Self {
        let of = |light: u32, dark: u32| rgb(if k.dark { dark } else { light });
        let accent = rgb(0x009fff);
        Hues {
            theme: if k.dark { Theme::Dark } else { Theme::Light },
            red: of(0xcd2b31, 0xff6369),
            amber: of(0xad5700, 0xf1a10d),
            green: of(0x18794e, 0x4cc38a),
            blue: of(0x006adc, 0x52a9ff),
            violet: of(0x8d3a9c, 0xd19dff),
            teal: of(0x0c7792, 0x3dc7dc),
            grey: of(0x5c5c61, 0xe0e0e4),
            edited: of(0xc2410c, 0xff8a65),
            mark: rgb(0xf5b83d),
            selection: rgb(0x2f7bf6).alpha(0.3),
            row_ink: of(0x5c5c61, 0xadadb1),
            row_muted: rgb(0x84848a),
            row_hover: accent.alpha(if k.dark { 0.10 } else { 0.08 }),
            row_chosen: accent.alpha(if k.dark { 0.18 } else { 0.14 }),
            row_accent: accent,
            folder: None,
            sheet: of(0xffffff, 0x1b1b1d),
            desk: of(0xe8e8ea, 0x1b1b1d),
            lanes: [
                of(0x2f7bf6, 0x52a9ff),
                of(0xc2410c, 0xf59e5b),
                of(0x18794e, 0x4cc38a),
                of(0x8d3a9c, 0xd19dff),
                of(0xcd2b31, 0xff8589),
                of(0x0c7792, 0x3dc7dc),
                of(0x946800, 0xe2b93b),
                of(0x5b5bd6, 0xa5a5ff),
            ],
        }
    }
}

impl Hues {
    /// Red to white, as terminals number them from 1 to 7.
    pub fn terminal(&self, code: u8) -> Color {
        [self.red, self.green, self.amber, self.blue, self.violet, self.teal, self.grey][usize::from(code.clamp(1, 7)) - 1]
    }

    /// Whether this is one of the themes that set every colour.
    pub fn is_own(&self) -> bool {
        self.theme.scheme().is_some()
    }
}

pub fn hues(k: &Kit) -> Cow<'_, Hues> {
    k.ext::<Hues>()
}

/// The colours of code. Rune's own views of code have to be given them.
pub fn syntax(k: &Kit) -> SyntaxTheme {
    k.ext_override::<SyntaxTheme>().copied().unwrap_or_else(|| SyntaxTheme::from_kit(k))
}

/// How Rune draws Markdown.
pub fn markdown(k: &Kit) -> MarkdownStyle {
    MarkdownStyle::from_kit(k).syntax_theme(syntax(k))
}

/// Rune's tooltip in the colours of a kit.
pub fn help(k: &Kit) -> HelpLook {
    let look = HelpLook::system(k.dark);
    if hues(k).is_own() { look.fill(k.c.surface_raised).ink(k.c.text_base).ring(1.0, k.c.border_strong) } else { look }
}

/// The colours for a page that we write, as a JavaScript object of CSS variables. It is empty for the light and the dark theme, which are
/// in the styles of the pages.
pub fn page_colours(k: &Kit) -> String {
    let h = hues(k);
    if !h.is_own() {
        return "{}".into();
    }
    let mut out = String::from("{");
    let mut put = |name: &str, c: Color| _ = write!(out, "'--{name}':'{}',", c.hex());
    put("back", h.sheet);
    put("desk", h.desk);
    put("ink", k.c.text_base);
    put("text", k.c.text_muted);
    put("soft", k.c.text_muted);
    put("line", k.c.border_strong);
    put("box", if k.dark { k.c.surface_raised } else { k.c.page });
    put("mark", k.c.text_accent);
    put("chosen", h.selection);
    put("bad", k.c.danger.bg);
    for n in 1..=7 {
        put(&format!("c{n}"), h.terminal(n));
    }
    let code = syntax(k);
    for kind in crate::html::KINDS {
        put(&format!("s{}", kind as usize), code.color(kind));
    }
    out.push('}');
    out
}

/// The call that gives such a page its colours.
pub fn dress_page(k: &Kit) -> String {
    format!("ab.dress({},{})", page_colours(k), k.dark)
}

/// The colours for a view that macOS draws, as `0xRRGGBB`. They are 0 for the light and the dark theme, which such a view has by itself.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Paint {
    pub dark: bool,
    pub sheet: u32,
    pub desk: u32,
    pub ink: u32,
}

/// For the views that are drawn here outside macOS: a colour of the theme, or the one that they have by themselves.
#[cfg(any(test, not(target_os = "macos")))]
#[cfg_attr(target_os = "macos", allow(dead_code))]
impl Paint {
    fn pick(self, own: u32, light: u32, dark: u32) -> Color {
        let is_own = (self.sheet, self.desk, self.ink) != (0, 0, 0);
        Color::srgb(if is_own {
            own
        } else if self.dark {
            dark
        } else {
            light
        })
    }

    pub fn sheet_or(self, light: u32, dark: u32) -> Color {
        self.pick(self.sheet, light, dark)
    }

    pub fn ink_or(self, light: u32, dark: u32) -> Color {
        self.pick(self.ink, light, dark)
    }

    pub fn desk_or(self, light: [f32; 4], dark: [f32; 4]) -> [f32; 4] {
        if (self.sheet, self.desk, self.ink) == (0, 0, 0) {
            return if self.dark { dark } else { light };
        }
        let part = |shift: u32| (self.desk >> shift & 255) as f32 / 255.0;
        [part(16), part(8), part(0), 1.0]
    }
}

pub fn paint(k: &Kit) -> Paint {
    let h = hues(k);
    if !h.is_own() {
        return Paint { dark: k.dark, ..Paint::default() };
    }
    let packed = |c: Color| u32::from_str_radix(&c.hex()[1..7], 16).unwrap_or_default();
    Paint { dark: k.dark, sheet: packed(h.sheet), desk: packed(h.desk), ink: packed(k.c.text_base) }
}

thread_local! {
    static SELECTION: Cell<Option<Color>> = const { Cell::new(None) };
    static NATIVE: Cell<Option<ColorScheme>> = const { Cell::new(None) };
}

/// Notes that `k` is the kit on screen. Every window has the same.
pub fn show(k: &Kit) {
    SELECTION.set(Some(hues(k).selection));
}

/// The `selection` of the theme on screen, for `view::selection`, which is called without a kit.
pub fn selection() -> Color {
    SELECTION.get().unwrap_or_else(|| Hues::derive(&Kit::neutral(false)).selection)
}

/// Has the system draw its part of the app in the same light: the frames of windows, menus and its dialogs. Returns what to ask for when
/// that is new.
pub fn native(theme: Theme) -> Option<ColorScheme> {
    let now = match theme {
        Theme::System => ColorScheme::System,
        t if t.is_dark() => ColorScheme::Dark,
        _ => ColorScheme::Light,
    };
    (NATIVE.replace(Some(now)) != Some(now)).then_some(now)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn own() -> impl Iterator<Item = (Theme, Kit)> {
        Theme::ALL.into_iter().filter(|t| t.scheme().is_some()).map(|t| (t, t.kit()))
    }

    /// `c` as it shows over `back`.
    fn over(c: Color, back: Color) -> Color {
        let [r, g, b, _] = rune::color::over(c.premul_srgb(1.0), back.premul_srgb(1.0));
        Color::srgb_u8((r * 255.0).round() as u8, (g * 255.0).round() as u8, (b * 255.0).round() as u8)
    }

    /// How two colours differ for someone who sees no red or no green, as OKLab has it (Machado and others, 2009).
    fn differs(a: Color, b: Color) -> f32 {
        const RED: [[f32; 3]; 3] = [[0.152286, 1.052583, -0.204868], [0.114503, 0.786281, 0.099216], [-0.003882, -0.048116, 1.051998]];
        const GREEN: [[f32; 3]; 3] = [[0.367322, 0.860646, -0.227968], [0.280085, 0.672501, 0.047413], [-0.011820, 0.042940, 0.968881]];
        let seen = |m: &[[f32; 3]; 3], c: Color| {
            let [r, g, b] = m.map(|row| (row[0] * c.r + row[1] * c.g + row[2] * c.b).clamp(0.0, 1.0));
            Color { r, g, b, a: 1.0 }.to_oklab()
        };
        [RED, GREEN]
            .iter()
            .map(|m| {
                let (a, b) = (seen(m, a), seen(m, b));
                (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
            })
            .fold(f32::MAX, f32::min)
    }

    #[test]
    fn what_is_read_stands_out_in_every_theme() {
        let mut low = Vec::new();
        for (theme, k) in own() {
            let (c, h, code) = (&k.c, hues(&k), syntax(&k));
            let backs = [("page", c.page), ("base", c.bg_base), ("raised", c.surface_raised)];
            let mut least = [f32::MAX; 4];
            let mut check = |group: usize, what: &str, ink: Color, back: (&str, Color), need: f32| {
                let has = ink.contrast(back.1);
                least[group] = least[group].min(has);
                if has < need {
                    low.push(format!("{} {what} on {}: {has:.2}, needs {need}", theme.name(), back.0));
                }
            };
            for back in backs {
                check(0, "text", c.text_base, back, 7.0);
                check(1, "muted", c.text_muted, back, 4.5);
                check(2, "faint", c.text_faint, back, 3.0);
                check(2, "side", h.row_muted, back, 3.5);
                check(1, "row", h.row_ink, back, 4.5);
                check(2, "folder", h.folder.unwrap(), back, if back.0 == "raised" { 2.5 } else { 3.0 });
                check(1, "accent", c.text_accent, back, 4.5);
                for n in 1..=7 {
                    check(3, &format!("terminal {n}"), h.terminal(n), back, 4.5);
                }
                for (i, lane) in h.lanes.iter().enumerate() {
                    check(2, &format!("lane {i}"), *lane, back, 3.0);
                }
                for kind in crate::html::KINDS {
                    check(3, &format!("{kind:?}"), code.color(kind), back, 4.5);
                }
            }
            check(1, "white", Color::WHITE, ("strong", c.bg_accent), 4.5);
            for s in [c.success, c.warning, c.danger, c.info] {
                check(3, "a note", s.fg, ("its own colour", s.bg), 4.5);
                check(0, "text", c.text_base, ("a note", s.bg), 7.0);
            }
            check(0, "text", c.text_base, ("selection", over(h.selection, c.bg_base)), 5.0);
            check(0, "text", c.text_base, ("chosen row", over(h.row_chosen, c.bg_base)), 7.0);
            check(1, "muted", c.text_muted, ("chosen row", over(h.row_chosen, c.bg_base)), 3.0);
            check(2, "focus", c.border_focus, ("base", c.bg_base), 3.0);
            let found = if k.dark { 0.38 } else { 0.45 };
            check(0, "text", c.text_base, ("a find", over(h.mark.alpha(found), c.bg_base)), 4.5);
            let current = k.find_highlight_colors();
            check(0, "text", c.text_base, ("the match in view", over(current.current_bg, c.bg_base)), 4.5);
            println!(
                "{:9} text {:.1}  muted {:.1}  faint and icons {:.1}  code and signs {:.1}",
                theme.name(),
                least[0],
                least[1],
                least[2],
                least[3]
            );
        }
        assert!(low.is_empty(), "\n{}", low.join("\n"));
    }

    #[test]
    fn added_and_deleted_differ_without_red_and_green() {
        for (theme, k) in own() {
            let (c, h) = (&k.c, hues(&k));
            let apart = differs(h.red, h.green);
            println!("{:9} {apart:.2}", theme.name());
            assert!(apart > 0.1, "{}: {apart}", theme.name());
            // An error isn't taken for a link.
            let (error, link) = (c.danger.fg.to_oklab(), c.text_accent.to_oklab());
            let apart = (0..3).map(|i| (error[i] - link[i]).powi(2)).sum::<f32>().sqrt();
            assert!(apart > 0.07, "{}: errors look like links, {apart}", theme.name());
        }
    }

    #[test]
    fn the_first_themes_are_as_they_were() {
        for (theme, dark) in [(Theme::Light, false), (Theme::Dark, true)] {
            let k = theme.kit();
            assert_eq!(format!("{:?}", k.c), format!("{:?}", Kit::neutral(dark).c));
            assert_eq!(syntax(&k), SyntaxTheme::from_kit(&Kit::neutral(dark)));
            assert_eq!(page_colours(&k), "{}");
            assert_eq!((hues(&k).theme, paint(&k)), (theme, Paint { dark, ..Paint::default() }));
        }
    }

    #[test]
    fn every_theme_sets_every_colour() {
        // What Rune's own colours are, in any token that a theme forgot.
        for (theme, k) in own() {
            assert_eq!((k.dark, hues(&k).theme), (theme.is_dark(), theme));
            let page = page_colours(&k);
            for name in ["back", "desk", "ink", "text", "soft", "line", "box", "mark", "chosen", "bad", "c7", "s0"] {
                assert!(page.contains(&format!("'--{name}':'#")), "{} has no {name}", theme.name());
            }
            let tokens = |c: &rune_kit::Palette| {
                let surfaces = [c.page, c.bg_base, c.bg_deep, c.layer_01, c.layer_02, c.layer_03, c.layer_04, c.bg_button_neutral, c.surface_float];
                let more = [c.surface_base, c.surface_weak, c.surface_hover, c.surface_raised, c.surface_raised_hover, c.surface_disabled, c.hover];
                let texts = [c.text_base, c.text_muted, c.text_faint, c.text_accent, c.text_strong, c.text_weak, c.text_inverse, c.std_text];
                let icons = [c.icon_base, c.icon_muted, c.icon_faint, c.icon_accent, c.icon_weaker, c.std_icon, c.std_icon_strong, c.bg_accent];
                let lines = [c.border_muted, c.border_base, c.border_strong, c.border_focus, c.border_weak, c.border_active, c.std_border];
                let signs = [c.success, c.warning, c.danger, c.info].map(|s| [s.bg, s.fg, s.border, s.icon]).concat();
                [&surfaces[..], &more, &texts, &icons, &lines, &signs].concat()
            };
            // None is left as it was in the light or the dark theme. White can be what a theme wants.
            for (i, (own, usual)) in tokens(&k.c).into_iter().zip(tokens(&Kit::neutral(k.dark).c)).enumerate() {
                assert!(own != usual || own == Color::WHITE, "{}, token {i}", theme.name());
            }
            assert!(k.ext_override::<SyntaxTheme>().is_some() && k.ext_override::<Hues>().is_some());
        }
        assert_eq!((Theme::of(false).count(), Theme::of(true).count()), (5, 6));
    }

    #[test]
    fn a_name_leads_back_to_its_theme() {
        for (i, t) in Theme::ALL.into_iter().enumerate() {
            assert_eq!((Theme::parse(&t.name().to_lowercase()), t as usize), (t, i));
        }
        assert_eq!((Theme::parse("lymph"), Theme::parse("")), (Theme::System, Theme::System));
        assert_eq!(Pair::parse("serum,blood"), Pair { light: Theme::Serum, dark: Theme::Blood });
        assert_eq!(Pair::parse("lymph,"), Pair::default());
    }

    #[test]
    fn the_button_goes_there_and_back() {
        let mut s = Settings::default();
        s.switch_theme(true);
        assert_eq!(s.theme, Theme::Light);
        s.use_theme(Theme::Blood);
        s.switch_theme(true);
        assert_eq!(s.theme, Theme::Light);
        s.use_theme(Theme::Serum);
        s.switch_theme(false);
        assert_eq!(s.theme, Theme::Blood);
        s.switch_theme(true);
        assert_eq!(s.theme, Theme::Serum);
        // Trying a theme leaves `System` as it was.
        s.use_theme(Theme::System);
        assert_eq!((s.shown(false), s.shown(true)), (Theme::Light, Theme::Dark));
        s.system_themes = Pair::parse("plasma,vein");
        s.switch_theme(true);
        assert_eq!(s.theme, Theme::Plasma);
        s.switch_theme(false);
        assert_eq!(s.theme, Theme::Vein);
    }
}
