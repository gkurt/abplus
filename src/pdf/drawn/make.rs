//! What conversions, the search in files and the details of a file get from a PDF.

use std::ffi::CStr;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::atomic::Ordering;

use hayro::hayro_interpret::InterpreterCache;
use hayro::hayro_syntax::PdfVersion;
use hayro::hayro_syntax::object::DateTime;

use super::doc::{Doc, LOCKED};
use super::{picture, words};
use crate::convert::{Options, Work, native};
pub use crate::edit::pdf::make::join;
use crate::edit::pdf::make::said;
use crate::logs::parse;
use crate::system::to_local;

fn open(bytes: &[u8]) -> Result<std::sync::Arc<Doc>, String> {
    Doc::open(bytes).map_err(|e| if e == LOCKED { format!("{e}, so it can't be converted") } else { e })
}

/// Writes a picture of each page. `out` has a `%d` where the number goes. Returns how many there are, and what is not right with them.
pub fn pictures(bytes: &[u8], kind: &CStr, out: &Path, o: &Options, work: &Work) -> Result<(usize, Vec<&'static str>), String> {
    let doc = open(bytes)?;
    let count = doc.sheets.len();
    let mut notes = Vec::new();
    for (i, sheet) in doc.sheets.iter().enumerate() {
        work.check()?;
        let [w, h] = sheet.size;
        let scale = o.side.map_or((12_000.0 / w.max(h)).min(2.0), |s| f64::from(s) / w.max(h));
        let size = [w, h].map(|s| ((s * scale).round() as u32).max(1));
        let (rgba, more) = picture(&doc, i, size[0], size[1]).map_err(|why| format!("Page {}: {why}", i + 1))?;
        more.iter().for_each(|n| words::note(&mut notes, n));
        let png = rune::image::encode_png_rgba8(size[0], size[1], &rgba).map_err(|e| e.to_string())?;
        let digits = if count > 99 { 3 } else { usize::from(count > 9) + 1 };
        let name = out.to_string_lossy().replace("%d", &format!("{:0digits$}", i + 1));
        if kind == c"public.png" {
            std::fs::write(&name, png).map_err(|e| format!("The picture can't be written: {e}"))?;
        } else {
            native::picture(
                &png,
                false,
                kind,
                Path::new(&name),
                &Options { side: None, ..o.clone() },
                &Work { stop: work.stop.clone(), ..Work::default() },
            )?;
        }
        work.part((i + 1) as f32 / count as f32);
    }
    Ok((count, notes))
}

/// The words, or with `rich` as RTF with their sizes.
pub fn text(bytes: &[u8], rich: bool, out: &Path, work: &Work) -> Result<(), String> {
    let doc = open(bytes)?;
    let mut all = if rich {
        String::from(
            "{\\rtf1\\ansi\\ansicpg1252\\deff0{\\fonttbl{\\f0\\fswiss Helvetica;}{\\f1\\froman Times New Roman;}{\\f2\\fmodern Courier New;}}\n",
        )
    } else {
        String::new()
    };
    let mut any = false;
    let mut fonts = InterpreterCache::new();
    for i in 0..doc.sheets.len() {
        if i % 100 == 99 {
            fonts = InterpreterCache::new();
        }
        let page = words::read(&doc, i, &fonts, &|| !work.stop.load(Ordering::Relaxed)).ok_or("Stopped")?;
        if i > 0 {
            all.push_str(if rich { "\\page\n" } else { "\n\n" });
        }
        any |= !page.text.trim().is_empty();
        if !rich {
            all.push_str(&page.text);
        } else {
            for row in &page.rows {
                let size = (row.size * 2.0).round().clamp(2.0, 800.0);
                let _ = write!(all, "\\pard\\plain\\f{}\\fs{size}", row.face);
                all.push_str(if row.bold { "\\b" } else { "" });
                all.push_str(if row.italic { "\\i" } else { "" });
                all.push(' ');
                in_rtf(page.said(row.letters.clone()), &mut all);
                all.push_str("\\par\n");
            }
        }
        work.part((i + 1) as f32 / doc.sheets.len() as f32);
    }
    if !any {
        return Err("This PDF has no text, only pictures of it".into());
    }
    if rich {
        all.push('}');
    }
    std::fs::write(out, all).map_err(|e| format!("The file can't be written: {e}"))
}

fn in_rtf(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '\\' | '{' | '}' => out.extend(['\\', c]),
            '\t' => out.push_str("\\tab "),
            ' '..='~' => out.push(c),
            _ => c.encode_utf16(&mut [0; 2]).iter().for_each(|u| _ = write!(out, "\\u{}?", u.cast_signed())),
        }
    }
}

/// Hands the text of each page to `each`, with its number from 1, until that says no.
pub fn each_page(bytes: &[u8], mut each: impl FnMut(u32, &str) -> bool) -> Result<(), String> {
    let doc = open(bytes)?;
    let mut fonts = InterpreterCache::new();
    for i in 0..doc.sheets.len() {
        if i % 100 == 99 {
            fonts = InterpreterCache::new();
        }
        let page = words::read(&doc, i, &fonts, &|| true);
        if !each(i as u32 + 1, page.as_ref().map_or("", |p| &p.text)) {
            break;
        }
    }
    Ok(())
}

/// A PDF with a page for the picture.
pub fn from_picture(bytes: &[u8], svg: bool, out: &Path, o: &Options, _: &Work) -> Result<(), String> {
    crate::edit::pdf::make::from_picture(bytes, svg, o.side, out)
}

fn clock(t: &DateTime) -> String {
    let utc = parse::days(t.year.into(), t.month.into(), t.day.into()) * 86400 + i64::from(t.hour) * 3600 + i64::from(t.minute) * 60;
    let ahead = i64::from(t.utc_offset_hour) * 3600 + i64::from(t.utc_offset_minute) * 60 * if t.utc_offset_hour < 0 { -1 } else { 1 };
    let here = utc - ahead + to_local(utc - ahead);
    let (y, m, d) = parse::date(here.div_euclid(86400));
    let minutes = here.rem_euclid(86400) / 60;
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", minutes / 60, minutes % 60)
}

/// What a PDF says about itself.
pub fn facts(bytes: &[u8]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut say = |name: &str, what: String| {
        let what = what.split(['\r', '\n']).collect::<Vec<_>>().join(" ");
        if !what.trim().is_empty() {
            out.push((name.to_owned(), what));
        }
    };
    let doc = match Doc::open(bytes) {
        Ok(d) => d,
        Err(e) if e == LOCKED => return vec![("Protection".into(), "Needs a password".into())],
        Err(_) => return Vec::new(),
    };
    let about = doc.pdf.metadata();
    let texts = [
        ("Title", &about.title),
        ("Subject", &about.subject),
        ("Author", &about.author),
        ("Keywords", &about.keywords),
        ("Made with", &about.creator),
        ("Written by", &about.producer),
    ];
    for (name, what) in texts {
        say(name, what.as_ref().map(|b| said(b)).unwrap_or_default());
    }
    for (name, when) in [("Made on", &about.creation_date), ("Changed on", &about.modification_date)] {
        say(name, when.as_ref().map(clock).unwrap_or_default());
    }
    say("Pages", doc.sheets.len().to_string());
    let [w, h] = doc.sheets[0].size.map(|s| s * 25.4 / 72.0);
    say("Size of the first page", format!("{w:.0} × {h:.0} mm"));
    let version = match doc.pdf.version() {
        PdfVersion::Pdf20 => "2.0".to_owned(),
        older => format!("1.{}", older as u8),
    };
    say("Version", format!("PDF {version}"));
    if doc.is_encrypted() {
        say("Protection", "Encrypted, and opens without a password".into());
    }
    out
}
