//! The icons of the editor, and its tools with their keys.

use rune::Icon;

use super::Tool;
use super::marks::Kind;

pub const TOOLS: [(&Icon, &str, &str, Tool); 10] = [
    (&SELECT, "Select text and marks", "V", Tool::Select),
    (&HIGHLIGHT, "Highlight text", "H", Tool::Mark(Kind::Highlight)),
    (&UNDERLINE, "Underline text", "U", Tool::Mark(Kind::Underline)),
    (&STRIKE, "Strike out text", "S", Tool::Mark(Kind::Strike)),
    (&NOTE, "Note", "N", Tool::Mark(Kind::Note)),
    (&TEXT, "Text", "T", Tool::Mark(Kind::Text)),
    (&PEN, "Pen", "P", Tool::Mark(Kind::Ink)),
    (&BOX, "Rectangle", "R", Tool::Mark(Kind::Box)),
    (&ARROW, "Arrow", "A", Tool::Mark(Kind::Arrow)),
    (&SIGN, "Signature", "G", Tool::Sign),
];

const fn icon(name: &'static str, body: &'static str) -> Icon {
    Icon { name, view: 16.0, body }
}

static SELECT: Icon =
    icon("ab-pdf-select", r#"<path d="M3.5 2.5L12.5 7.5L8.4 8.6L6.4 12.5L3.5 2.5Z" stroke="currentColor" stroke-linejoin="round" fill="none"/>"#);
static HIGHLIGHT: Icon = icon(
    "ab-pdf-highlight",
    r#"<path d="M5 9.5L10.5 3L13 5.2L7.5 11.5L4.6 11.9L5 9.5Z" stroke="currentColor" stroke-linejoin="round" fill="none"/><path d="M2.5 14H13.5" stroke="currentColor" stroke-width="2" fill="none"/>"#,
);
static UNDERLINE: Icon = icon(
    "ab-pdf-underline",
    r#"<path d="M4.5 2.5V7A3.5 3.5 0 0 0 11.5 7V2.5M3.5 13.5H12.5" stroke="currentColor" stroke-linecap="round" fill="none"/>"#,
);
static STRIKE: Icon = icon(
    "ab-pdf-strike",
    r#"<path d="M11 4.5C10.6 3.2 9.4 2.5 8 2.5C6.2 2.5 5 3.4 5 4.9C5 6.3 6 7 8 7.5M4.7 11C5 12.6 6.3 13.5 8 13.5C9.9 13.5 11.2 12.5 11.2 11C11.2 10 10.8 9.2 9.8 8.7M2.5 8H13.5" stroke="currentColor" stroke-linecap="round" fill="none"/>"#,
);
static NOTE: Icon = icon(
    "ab-pdf-note",
    r#"<path d="M2.5 3.5H13.5V11H8L5 13.5V11H2.5V3.5ZM5 6H11M5 8.5H9" stroke="currentColor" stroke-linejoin="round" stroke-linecap="round" fill="none"/>"#,
);
static TEXT: Icon = icon(
    "ab-pdf-text",
    r#"<path d="M3.5 4.5V3H12.5V4.5M8 3V13M6.3 13H9.7" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
static PEN: Icon = icon(
    "ab-pdf-pen",
    r#"<path d="M2.5 11.5C4 7 6 3 7.2 3.6C8.8 4.4 4.8 10 6.3 10.8C7.6 11.5 9 7.6 10.2 8.1C11.3 8.6 9.9 11 11 11.4C11.9 11.7 12.8 10.9 13.5 10" stroke="currentColor" stroke-linecap="round" fill="none"/>"#,
);
static BOX: Icon = icon("ab-pdf-box", r#"<rect x="2.5" y="3.5" width="11" height="9" rx="1" stroke="currentColor" fill="none"/>"#);
static ARROW: Icon =
    icon("ab-pdf-arrow", r#"<path d="M3 13L13 3M7 3H13V9" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#);
static SIGN: Icon = icon(
    "ab-pdf-sign",
    r#"<path d="M2.5 9.5C5 8 7.2 4.8 6.5 3.2C5.9 2 4.4 3.4 4.6 6.2C4.8 9 5.8 10.4 6.8 9.6C7.8 8.8 7.9 7.6 8.6 7.7C9.3 7.8 8.9 9.4 9.8 9.4C10.7 9.4 11 8.2 13.5 8.4M2.5 13H13.5" stroke="currentColor" stroke-linecap="round" fill="none"/>"#,
);
pub static STRIP: Icon = icon(
    "ab-pdf-strip",
    r#"<rect x="2.5" y="2.5" width="4" height="5" rx="0.8" stroke="currentColor" fill="none"/><rect x="2.5" y="9.5" width="4" height="4" rx="0.8" stroke="currentColor" fill="none"/><path d="M9 4H13.5M9 6.5H12M9 11H13.5" stroke="currentColor" stroke-linecap="round" fill="none"/>"#,
);
pub static LEFT: Icon = icon(
    "ab-pdf-left",
    r#"<path d="M3 6.5H9.5A3.5 3.5 0 0 1 9.5 13.5H6M5.5 4L3 6.5L5.5 9" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static RIGHT: Icon = icon(
    "ab-pdf-right",
    r#"<path d="M13 6.5H6.5A3.5 3.5 0 0 0 6.5 13.5H10M10.5 4L13 6.5L10.5 9" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static COPY: Icon = icon(
    "ab-pdf-copy",
    r#"<rect x="2.5" y="2.5" width="7.5" height="9" rx="1" stroke="currentColor" fill="none"/><path d="M12.5 5V12.5A1 1 0 0 1 11.5 13.5H5.5" stroke="currentColor" stroke-linecap="round" fill="none"/>"#,
);
pub static BIN: Icon = icon(
    "ab-pdf-bin",
    r#"<path d="M2.5 4.5H13.5M6 4.5V2.5H10V4.5M4 4.5L4.6 13.5H11.4L12 4.5M6.7 7V11M9.3 7V11" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static OUT: Icon = icon(
    "ab-pdf-out",
    r#"<path d="M8 9.5V2.5M5 5L8 2.5L11 5M3 9.5V13.5H13V9.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static PLUS: Icon = icon("ab-pdf-plus", r#"<path d="M8 3V13M3 8H13" stroke="currentColor" stroke-linecap="round" fill="none"/>"#);
pub static SPLIT: Icon = icon(
    "ab-pdf-split",
    r#"<path d="M3.5 5.5V2.5H12.5V5.5M3.5 10.5V13.5H12.5V10.5M2 8H4M6 8H10M12 8H14" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
