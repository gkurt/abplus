//! The icons of the bar of tools. All are drawn for a square of 16 points with lines of one.

use rune::Icon;

const fn icon(name: &'static str, body: &'static str) -> Icon {
    Icon { name, view: 16.0, body }
}

pub static SELECT: Icon =
    icon("ab-tool-select", r#"<path d="M3.5 2.5L12.5 7.5L8.4 8.6L6.4 12.5L3.5 2.5Z" stroke="currentColor" stroke-linejoin="round" fill="none"/>"#);
pub static PEN: Icon = icon(
    "ab-tool-pen",
    r#"<path d="M2.5 11.5C4 7 6 3 7.2 3.6C8.8 4.4 4.8 10 6.3 10.8C7.6 11.5 9 7.6 10.2 8.1C11.3 8.6 9.9 11 11 11.4C11.9 11.7 12.8 10.9 13.5 10" stroke="currentColor" stroke-linecap="round" fill="none"/>"#,
);
pub static BOX: Icon = icon("ab-tool-box", r#"<rect x="2.5" y="3.5" width="11" height="9" rx="1" stroke="currentColor" fill="none"/>"#);
pub static ARROW: Icon =
    icon("ab-tool-arrow", r#"<path d="M3 13L13 3M7 3H13V9" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#);
pub static TEXT: Icon = icon(
    "ab-tool-text",
    r#"<path d="M3.5 4.5V3H12.5V4.5M8 3V13M6.3 13H9.7" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static LEFT: Icon = icon(
    "ab-tool-left",
    r#"<path d="M3 2.5V6H6.5M3.2 6A5.4 5.4 0 1 1 2.8 9.6" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static RIGHT: Icon = icon(
    "ab-tool-right",
    r#"<path d="M13 2.5V6H9.5M12.8 6A5.4 5.4 0 1 0 13.2 9.6" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static HIGHLIGHTER: Icon = icon(
    "ab-tool-highlighter",
    r#"<path d="M5 9.5L10.5 3L13 5.2L7.5 11.5L4.6 11.9L5 9.5Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/><path d="M2.5 14H13.5" stroke="currentColor" stroke-width="2" fill="none"/>"#,
);
pub static LINE: Icon =
    icon("ab-tool-line", r#"<path d="M3 13L13 3" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#);
pub static ELLIPSE: Icon = icon("ab-tool-ellipse", r#"<ellipse cx="8" cy="8" rx="5.8" ry="4.8" stroke="currentColor" fill="none"/>"#);
pub static IMAGE: Icon = icon(
    "ab-tool-image",
    r#"<rect x="2.5" y="3" width="11" height="10" rx="1" stroke="currentColor" fill="none"/><path d="M2.8 11.2L6 8L8.6 10.6L10.4 8.9L13.2 11.6M10.6 6V6.01" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static DELETER: Icon = icon(
    "ab-tool-deleter",
    r#"<rect x="2.5" y="2.5" width="11" height="11" rx="1.5" stroke="currentColor" fill="none"/><path d="M6 6L10 10M10 6L6 10" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static PALETTE: Icon = icon(
    "ab-tool-palette",
    r#"<circle cx="8" cy="8" r="5.8" stroke="currentColor" fill="none"/><path d="M8 5V11M5 8H11" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static MORE: Icon = icon(
    "ab-tool-more",
    r#"<path d="M3.5 8V8.01M8 8V8.01M12.5 8V8.01" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" fill="none"/>"#,
);
pub static BRUSH: Icon = icon(
    "ab-tool-brush",
    r#"<path d="M7 9L12.2 3C13 2.2 14 3.2 13.2 4L7.6 9.6M7 9C5.4 8.4 4.2 9.4 4 11C3.9 12.2 3.4 12.8 2.5 13.2C5 14 8 13.2 8 10.9C8 10.3 7.8 9.8 7 9Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static CALLOUT: Icon = icon(
    "ab-tool-callout",
    r#"<path d="M2.5 3.5H13.5V11H7.5L4.5 13.8V11H2.5V3.5ZM8 5.3V9.2M6.3 5.3H9.7" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static COUNTER: Icon = icon(
    "ab-tool-counter",
    r#"<circle cx="8" cy="8" r="5.8" stroke="currentColor" fill="none"/><path d="M6.8 6.4L8.2 5.4V10.8" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static STAMP: Icon = icon(
    "ab-tool-stamp",
    r#"<path d="M6.8 8.5C6.8 7 5.6 6 5.6 4.6A2.4 2.4 0 0 1 10.4 4.6C10.4 6 9.2 7 9.2 8.5H11.5A1.5 1.5 0 0 1 13 10V11H3V10A1.5 1.5 0 0 1 4.5 8.5H6.8ZM3.5 13.5H12.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static BLUR: Icon = icon(
    "ab-tool-blur",
    r#"<rect x="2.5" y="2.5" width="11" height="11" rx="1" stroke="currentColor" fill="none"/><path d="M6.2 2.5V13.5M9.8 2.5V13.5M2.5 6.2H13.5M2.5 9.8H13.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static SPOTLIGHT: Icon = icon(
    "ab-tool-spotlight",
    r#"<circle cx="8" cy="8" r="2.6" stroke="currentColor" fill="none"/><path d="M8 1.8V3.2M8 12.8V14.2M1.8 8H3.2M12.8 8H14.2M3.6 3.6L4.6 4.6M11.4 11.4L12.4 12.4M12.4 3.6L11.4 4.6M4.6 11.4L3.6 12.4" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static MAGNIFIER: Icon = icon(
    "ab-tool-magnifier",
    r#"<circle cx="7" cy="7" r="4.5" stroke="currentColor" fill="none"/><path d="M10.3 10.3L13.7 13.7M7 5.2V8.8M5.2 7H8.8" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static ERASER: Icon = icon(
    "ab-tool-eraser",
    r#"<path d="M8.5 13.5L3 9.6C2.4 9.1 2.4 8.3 2.8 7.8L7.6 2.9C8 2.4 8.8 2.4 9.3 2.9L13.1 6.7C13.6 7.2 13.6 8 13.1 8.4L8.5 13.5ZM5.3 5.4L10.8 11M5.5 13.5H13.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static CROP: Icon = icon(
    "ab-tool-crop",
    r#"<path d="M4.5 1.8V11.5H14.2M1.8 4.5H11.5V14.2" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static FLIP_X: Icon = icon(
    "ab-tool-flip-x",
    r#"<path d="M8 2V3.4M8 5.5V6.9M8 9.1V10.5M8 12.6V14M5.8 4.5V11.5L2 11.5L5.8 4.5ZM10.2 4.5V11.5L14 11.5L10.2 4.5Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static FLIP_Y: Icon = icon(
    "ab-tool-flip-y",
    r#"<path d="M2 8H3.4M5.5 8H6.9M9.1 8H10.5M12.6 8H14M4.5 5.8H11.5V2L4.5 5.8ZM4.5 10.2H11.5V14L4.5 10.2Z" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
pub static RESIZE: Icon = icon(
    "ab-tool-resize",
    r#"<path d="M7 2.5H3.5A1 1 0 0 0 2.5 3.5V12.5A1 1 0 0 0 3.5 13.5H12.5A1 1 0 0 0 13.5 12.5V9M9.5 2.5H13.5V6.5M13.5 2.5L7.5 8.5" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
);
