//! The icons that only the editor of PDFs has.

use rune::Icon;

const fn icon(name: &'static str, body: &'static str) -> Icon {
    Icon { name, view: 16.0, body }
}

pub static HIGHLIGHT: Icon = icon(
    "ab-pdf-highlight",
    r#"<rect x="2" y="2" width="12" height="12" rx="2" fill="currentColor" fill-opacity="0.25"/><path d="M5 11.5L8 4L11 11.5M6 9.2H10" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static UNDERLINE: Icon = icon(
    "ab-pdf-underline",
    r#"<path d="M4.5 2.5V7A3.5 3.5 0 0 0 11.5 7V2.5M3.5 13.5H12.5" stroke="currentColor" stroke-linecap="round" fill="none"/>"#,
);
pub static STRIKE: Icon = icon(
    "ab-pdf-strike",
    r#"<path d="M11 4.5C10.6 3.2 9.4 2.5 8 2.5C6.2 2.5 5 3.4 5 4.9C5 6.3 6 7 8 7.5M4.7 11C5 12.6 6.3 13.5 8 13.5C9.9 13.5 11.2 12.5 11.2 11C11.2 10 10.8 9.2 9.8 8.7M2.5 8H13.5" stroke="currentColor" stroke-linecap="round" fill="none"/>"#,
);
pub static NOTE: Icon = icon(
    "ab-pdf-note",
    r#"<path d="M2.5 3.5H13.5V11H8L5 13.5V11H2.5V3.5ZM5 6H11M5 8.5H9" stroke="currentColor" stroke-linejoin="round" stroke-linecap="round" fill="none"/>"#,
);
pub static SIGN: Icon = icon(
    "ab-pdf-sign",
    r#"<path d="M2.5 9.5C5 8 7.2 4.8 6.5 3.2C5.9 2 4.4 3.4 4.6 6.2C4.8 9 5.8 10.4 6.8 9.6C7.8 8.8 7.9 7.6 8.6 7.7C9.3 7.8 8.9 9.4 9.8 9.4C10.7 9.4 11 8.2 13.5 8.4M2.5 13H13.5" stroke="currentColor" stroke-linecap="round" fill="none"/>"#,
);
pub static STRIP: Icon = icon(
    "ab-pdf-strip",
    r#"<rect x="2.5" y="2.5" width="4" height="5" rx="0.8" stroke="currentColor" fill="none"/><rect x="2.5" y="9.5" width="4" height="4" rx="0.8" stroke="currentColor" fill="none"/><path d="M9 4H13.5M9 6.5H12M9 11H13.5" stroke="currentColor" stroke-linecap="round" fill="none"/>"#,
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
pub static WRITE: Icon = icon(
    "ab-pdf-write",
    r#"<path d="M3 13L3.6 10.4L10.8 3.2C11.3 2.7 12.1 2.7 12.6 3.2C13.1 3.7 13.1 4.5 12.6 5L5.4 12.2L3 13Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
