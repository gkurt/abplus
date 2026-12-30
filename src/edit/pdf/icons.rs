//! The icons that only the editor of PDFs has.

use rune::Icon;

const fn icon(name: &'static str, body: &'static str) -> Icon {
    Icon { name, view: 16.0, body }
}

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
