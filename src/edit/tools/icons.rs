//! The icons of the bar of tools. Those of the tools are the ones of drawz. The others are from Lucide too (ISC, lucide.dev), so that all
//! have the same lines: two wide in a square of 24.

use std::sync::LazyLock;

use rune::Icon;

/// The buttons that drawz has no icon for.
const OWN: [(&str, &str); 12] = [
    ("crop", r#"<path d="M6 2v14a2 2 0 0 0 2 2h14"/><path d="M18 22V8a2 2 0 0 0-2-2H2"/>"#),
    ("turn-left", r#"<path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/>"#),
    ("turn-right", r#"<path d="M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/>"#),
    (
        "flip-x",
        r#"<path d="M12 14v2"/><path d="M12 20v2"/><path d="M12 2v2"/><path d="M12 8v2"/><path d="M20.288 16.703A1 1 0 0 0 22 16V8a1 1 0 0 0-1.712-.703l-3.99 3.991a1 1 0 0 0-.001 1.424z"/><path d="M3.712 16.703A1 1 0 0 1 2 16V8a1 1 0 0 1 1.712-.703l3.99 3.991a1 1 0 0 1 .001 1.424z"/>"#,
    ),
    (
        "flip-y",
        r#"<path d="M10 12H8"/><path d="M16 12h-2"/><path d="M22 12h-2"/><path d="M4 12H2"/><path d="M7.298 20.288A1 1 0 0 0 8 22h8a1 1 0 0 0 .703-1.712l-3.991-3.99a1 1 0 0 0-1.424-.001z"/><path d="M7.298 3.712A1 1 0 0 1 8 2h8a1 1 0 0 1 .703 1.712l-3.991 3.99a1 1 0 0 1-1.424.001z"/>"#,
    ),
    (
        "resize",
        r#"<path d="M12 3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7"/><path d="M14 15H9v-5"/><path d="M16 3h5v5"/><path d="M21 3 9 15"/>"#,
    ),
    ("pages", r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="M9 3v18"/>"#),
    ("mark", r#"<path d="M4 20h16"/><path d="m6 16 6-12 6 12"/><path d="M8 12h8"/>"#),
    ("underline", r#"<path d="M6 4v6a6 6 0 0 0 12 0V4"/><line x1="4" x2="20" y1="20" y2="20"/>"#),
    ("strike", r#"<path d="M16 4H9a3 3 0 0 0-2.83 4"/><path d="M14 12a4 4 0 0 1 0 8H6"/><line x1="4" x2="20" y1="12" y2="12"/>"#),
    (
        "note",
        r#"<path d="M21 9a2.4 2.4 0 0 0-.706-1.706l-3.588-3.588A2.4 2.4 0 0 0 15 3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2z"/><path d="M15 3v5a1 1 0 0 0 1 1h5"/>"#,
    ),
    (
        "sign",
        r#"<path d="M14.364 13.634a2 2 0 0 0-.506.854l-.837 2.87a.5.5 0 0 0 .62.62l2.87-.837a2 2 0 0 0 .854-.506l4.013-4.009a1 1 0 0 0-3.004-3.004z"/><path d="M14.487 7.858A1 1 0 0 1 14 7V2"/><path d="M20 19.645V20a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l2.516 2.516"/><path d="M8 18h1"/>"#,
    ),
];

/// `name` goes with the lines, as Rune keeps what it has drawn by it.
fn lined(name: &str, lines: &str) -> Icon {
    let body = format!(r#"<g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{lines}</g>"#);
    // There are a few dozen, each made once.
    Icon { name: format!("ab-tool-{name}").leak(), view: 24.0, body: body.leak() }
}

static ALL: LazyLock<Vec<(&str, Icon)>> = LazyLock::new(|| {
    let tools = drawz::toolbar::tools::TOOLS.iter().map(|t| (t.id, t.glyph));
    tools.chain(OWN).map(|(id, lines)| (id, lined(id, lines))).collect()
});

/// The icon of a tool or button, by its name.
pub fn of(id: &str) -> &'static Icon {
    ALL.iter().find(|i| i.0 == id).map_or(&*MORE, |i| &i.1)
}

/// More than fits.
pub static MORE: LazyLock<Icon> =
    LazyLock::new(|| lined("more", r#"<circle cx="12" cy="12" r="1"/><circle cx="19" cy="12" r="1"/><circle cx="5" cy="12" r="1"/>"#));
pub static PLUS: LazyLock<Icon> = LazyLock::new(|| lined("plus", r#"<path d="M5 12h14"/><path d="M12 5v14"/>"#));
pub static DROPPER: LazyLock<Icon> = LazyLock::new(|| {
    lined(
        "dropper",
        r#"<path d="m12 9-8.414 8.414A2 2 0 0 0 3 18.828v1.344a2 2 0 0 1-.586 1.414A2 2 0 0 1 3.828 21h1.344a2 2 0 0 0 1.414-.586L15 12"/><path d="m18 9 .4.4a1 1 0 1 1-3 3l-3.8-3.8a1 1 0 1 1 3-3l.4.4 3.4-3.4a1 1 0 1 1 3 3z"/><path d="m2 22 .414-.414"/>"#,
    )
});
pub static MINUS: LazyLock<Icon> = LazyLock::new(|| lined("minus", r#"<path d="M5 12h14"/>"#));
pub static SIZE: LazyLock<Icon> = LazyLock::new(|| {
    lined(
        "size",
        r#"<path d="m21 17-2.156-1.868A.5.5 0 0 0 18 15.5v.5a1 1 0 0 1-1 1h-2a1 1 0 0 1-1-1c0-2.545-3.991-3.97-8.5-4a1 1 0 0 0 0 5c4.153 0 4.745-11.295 5.708-13.5a2.5 2.5 0 1 1 3.31 3.284"/><path d="M3 21h18"/>"#,
    )
});
pub static LETTERS: LazyLock<Icon> = LazyLock::new(|| {
    lined(
        "letters",
        r#"<path d="m2 16 4.039-9.69a.5.5 0 0 1 .923 0L11 16"/><path d="M22 9v7"/><path d="M3.304 13h6.392"/><circle cx="18.5" cy="12.5" r="3.5"/>"#,
    )
});
/// The corner of a key that has more behind it.
pub static NOTCH: Icon = Icon { name: "ab-tool-notch", view: 10.0, body: r#"<path d="M0 0H4A6 6 0 0 1 10 6V10Z" fill="currentColor"/>"# };
/// From a thin line to a thick one, along the slider for the size.
pub static WEDGE: Icon = Icon {
    name: "ab-tool-wedge",
    view: 132.0,
    body: r#"<path d="M1.5 64.5L123 57A9 9 0 0 1 123 75L1.5 67.5A1.5 1.5 0 0 1 1.5 64.5Z" fill="currentColor"/>"#,
};
