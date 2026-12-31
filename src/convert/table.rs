//! Tables of any origin, and the files that they can become.

use std::ffi::{CString, c_char, c_int, c_void};
use std::fmt::Write as _;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::Arc;

use super::Work;
use super::pack::Zip;
use super::tree::{Value, xml_text};
use crate::core::Doc;
use crate::data::is_json_number;
use crate::html::escape;

/// Rows that are read at once.
const STEP: usize = 2_000;
const EXCEL_ROWS: usize = 1_048_575;
const EXCEL_COLUMNS: usize = 16_384;
const EXCEL_CELL: usize = 32_767;

/// What a whole column is.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Type {
    Whole,
    Real,
    Bool,
    /// `2024-01-31`, also with a time.
    Date,
    Text,
}

enum Rows {
    Doc(Arc<Doc>, usize),
    Own(Vec<Vec<String>>),
}

pub struct Table {
    pub name: String,
    pub columns: Vec<String>,
    /// The names are from the file, not letters that it was given.
    pub named: bool,
    pub types: Vec<Type>,
    rows: Rows,
}

fn type_of(v: &str) -> Type {
    if is_json_number(v) {
        // Longer numbers are codes, and lose their end as numbers.
        let digits = v.bytes().filter(u8::is_ascii_digit).count();
        return if v.contains(['.', 'e', 'E']) {
            if digits <= 17 { Type::Real } else { Type::Text }
        } else if v.parse::<i64>().is_ok() {
            Type::Whole
        } else {
            Type::Text
        };
    }
    match v {
        "true" | "false" => Type::Bool,
        v if serial(v).is_some() => Type::Date,
        _ => Type::Text,
    }
}

/// Days since the start of a spreadsheet's calendar, and whether the text has a time.
fn serial(v: &str) -> Option<(f64, bool)> {
    let b = v.as_bytes();
    let n = |from: usize, to: usize| {
        b.get(from..to).filter(|s| s.iter().all(u8::is_ascii_digit)).and_then(|s| std::str::from_utf8(s).ok()?.parse::<i64>().ok())
    };
    if !matches!(b.len(), 10 | 19) || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let (y, m, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    let long = [31, if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    // Excel counts a day in 1900 that never was.
    if !(1901..=9999).contains(&y) || !(1..=12).contains(&m) || d < 1 || d > long[m as usize - 1] {
        return None;
    }
    let days = (y - 1900) * 365 + (y - 1901) / 4 - (y - 1901) / 100 + (y - 1601) / 400 + long[..m as usize - 1].iter().sum::<i64>() + d + 1;
    if b.len() == 10 {
        return Some((days as f64, false));
    }
    if !matches!(b[10], b' ' | b'T') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let (h, min, s) = (n(11, 13)?, n(14, 16)?, n(17, 19)?);
    (h < 24 && min < 60 && s < 60).then(|| (days as f64 + (h * 3600 + min * 60 + s) as f64 / 86400.0, true))
}

impl Table {
    /// The table of a document as it is listed now.
    pub fn of(doc: Arc<Doc>, total: usize, name: &str, work: &Work) -> Result<Table, String> {
        let info = doc.info()?;
        let columns = info.columns.iter().map(|c| c.name.clone()).collect();
        let mut t = Table { name: name.into(), columns, named: info.header, types: Vec::new(), rows: Rows::Doc(doc, total) };
        t.look(work)?;
        Ok(t)
    }

    pub fn new(name: &str, columns: Vec<String>, rows: Vec<Vec<String>>, work: &Work) -> Result<Table, String> {
        let mut t = Table { name: name.into(), columns, named: true, types: Vec::new(), rows: Rows::Own(rows) };
        t.look(work)?;
        Ok(t)
    }

    pub fn len(&self) -> usize {
        match &self.rows {
            Rows::Doc(_, n) => *n,
            Rows::Own(r) => r.len(),
        }
    }

    /// Finds what each column holds, which needs all its cells.
    fn look(&mut self, work: &Work) -> Result<(), String> {
        let mut types: Vec<Option<Type>> = vec![None; self.columns.len()];
        let mut most = self.columns.len();
        self.each(work, |row| {
            most = most.max(row.len());
            types.resize(most, None);
            for (t, cell) in types.iter_mut().zip(row).filter(|(t, c)| !c.is_empty() && **t != Some(Type::Text)) {
                let now = type_of(cell);
                *t = Some(match *t {
                    None => now,
                    Some(was) if was == now => now,
                    Some(Type::Whole | Type::Real) if matches!(now, Type::Whole | Type::Real) => Type::Real,
                    _ => Type::Text,
                });
            }
            Ok(())
        })?;
        // Some rows can be longer than the first.
        for i in self.columns.len()..most {
            self.columns.push(format!("Column {}", i + 1));
        }
        self.types = types.into_iter().map(|t| t.unwrap_or(Type::Text)).collect();
        Ok(())
    }

    pub(super) fn each(&self, work: &Work, mut f: impl FnMut(&[String]) -> Result<(), String>) -> Result<(), String> {
        match &self.rows {
            Rows::Own(rows) => rows.iter().try_for_each(|r| f(r)),
            Rows::Doc(doc, total) => {
                let mut at = 0;
                while at < *total {
                    work.check()?;
                    let rows = doc.whole_rows(at, STEP)?;
                    if rows.is_empty() {
                        break;
                    }
                    at += rows.len();
                    rows.iter().try_for_each(|r| f(&r.cells))?;
                    work.part(at as f32 / *total as f32);
                }
                Ok(())
            }
        }
    }

    /// The names of the columns, each only once, as databases want them.
    fn names(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for (i, c) in self.columns.iter().enumerate() {
            let c = if c.trim().is_empty() { format!("column_{}", i + 1) } else { c.clone() };
            let taken = |n: &str, out: &[String]| out.iter().any(|o| o.eq_ignore_ascii_case(n));
            let mut name = c.clone();
            for n in 2.. {
                if !taken(&name, &out) {
                    break;
                }
                name = format!("{c}_{n}");
            }
            out.push(name);
        }
        out
    }

    fn cell(&self, i: usize, text: &str) -> Value {
        match self.types.get(i) {
            _ if text.is_empty() => {
                if self.types.get(i) == Some(&Type::Text) {
                    Value::Text(String::new())
                } else {
                    Value::Null
                }
            }
            Some(Type::Whole | Type::Real) => Value::Number(text.into()),
            Some(Type::Bool) => Value::Bool(text == "true"),
            _ => Value::Text(text.into()),
        }
    }

    fn record(&self, names: &[String], row: &[String]) -> Value {
        Value::Map(names.iter().enumerate().map(|(i, n)| (n.clone(), self.cell(i, row.get(i).map_or("", |c| c)))).collect())
    }

    pub fn value(&self, work: &Work) -> Result<Value, String> {
        let names = self.names();
        let mut out = Vec::with_capacity(self.len());
        self.each(work, |row| {
            out.push(self.record(&names, row));
            Ok(())
        })?;
        Ok(Value::List(out))
    }

    pub fn delimited(&self, to: &Path, by: char, work: &Work) -> Result<(), String> {
        let mut out = create(to)?;
        let width = self.columns.len();
        let mut line = |cells: &[String]| -> Result<(), String> {
            let mut text = String::new();
            for i in 0..width {
                if i > 0 {
                    text.push(by);
                }
                let c = cells.get(i).map_or("", |c| c);
                // An empty line would be no row at all.
                if c.contains([by, '"', '\n', '\r']) || (width == 1 && c.is_empty()) || c.starts_with(' ') || c.ends_with(' ') {
                    let _ = write!(text, "\"{}\"", c.replace('"', "\"\""));
                } else {
                    text.push_str(c);
                }
            }
            text.push('\n');
            out.write_all(text.as_bytes()).map_err(no_room)
        };
        if self.named {
            line(&self.columns)?;
        }
        self.each(work, &mut line)?;
        out.flush().map_err(no_room)
    }

    /// JSON, or with `lines` a value on each line.
    pub fn json(&self, to: &Path, lines: bool, work: &Work) -> Result<(), String> {
        let mut out = create(to)?;
        let names = self.names();
        let mut first = true;
        self.each(work, |row| {
            let one = self.record(&names, row).json_line();
            let before = if lines {
                ""
            } else if first {
                "[\n  "
            } else {
                ",\n  "
            };
            first = false;
            write!(out, "{before}{one}{}", if lines { "\n" } else { "" }).map_err(no_room)
        })?;
        if !lines {
            out.write_all(if first { b"[]\n" } else { b"\n]\n" }).map_err(no_room)?;
        }
        out.flush().map_err(no_room)
    }

    pub fn markdown(&self, to: &Path, work: &Work) -> Result<(), String> {
        let mut out = create(to)?;
        let line = |cells: &[String]| {
            let all: Vec<String> = (0..self.columns.len()).map(|i| cells.get(i).map_or(String::new(), |c| markdown_cell(c))).collect();
            format!("| {} |\n", all.join(" | "))
        };
        let marks: Vec<&str> = self.types.iter().map(|t| if matches!(t, Type::Whole | Type::Real) { "---:" } else { "---" }).collect();
        writeln!(out, "{}| {} |", line(&self.columns), marks.join(" | ")).map_err(no_room)?;
        self.each(work, |row| out.write_all(line(row).as_bytes()).map_err(no_room))?;
        out.flush().map_err(no_room)
    }

    pub fn html(&self, work: &Work) -> Result<String, String> {
        let number = |i: usize| if matches!(self.types.get(i), Some(Type::Whole | Type::Real)) { " class=n" } else { "" };
        let mut out = String::from("<table>\n<thead><tr>");
        for (i, c) in self.columns.iter().enumerate() {
            let _ = write!(out, "<th{}>{}</th>", number(i), escape(c));
        }
        out += "</tr></thead>\n<tbody>\n";
        self.each(work, |row| {
            out += "<tr>";
            for i in 0..self.columns.len() {
                let _ = write!(out, "<td{}>{}</td>", number(i), escape(row.get(i).map_or("", |c| c)));
            }
            out += "</tr>\n";
            Ok(())
        })?;
        Ok(out + "</tbody></table>\n")
    }

    pub fn sql(&self, out: &mut impl Write, work: &Work) -> Result<(), String> {
        let names: Vec<String> = self.names().iter().map(|n| quoted(n)).collect();
        let table = quoted(&self.name);
        let columns: Vec<String> = names.iter().zip(&self.types).map(|(n, t)| format!("  {n} {}", sql_type(*t))).collect();
        write!(out, "CREATE TABLE {table} (\n{}\n);\n", columns.join(",\n")).map_err(no_room)?;
        let mut at = 0;
        self.each(work, |row| {
            let cells: Vec<String> = (0..names.len())
                .map(|i| match (self.types[i], row.get(i).map_or("", |c| c)) {
                    (Type::Text, "") => "''".into(),
                    (_, "") => "NULL".into(),
                    (Type::Whole | Type::Real, c) => c.to_owned(),
                    (Type::Bool, c) => c.to_uppercase(),
                    (_, c) => format!("'{}'", c.replace('\'', "''")),
                })
                .collect();
            // Databases limit how long one command may be.
            let before = if at % 200 == 0 {
                format!("{}INSERT INTO {table} ({}) VALUES\n", if at > 0 { ";\n" } else { "" }, names.join(", "))
            } else {
                ",\n".into()
            };
            at += 1;
            write!(out, "{before}  ({})", cells.join(", ")).map_err(no_room)
        })?;
        out.write_all(if at > 0 { b";\n\n" } else { b"\n" }).map_err(no_room)
    }
}

fn markdown_cell(c: &str) -> String {
    c.replace('\\', "\\\\").replace('|', "\\|").replace(['\n', '\r'], " ").replace('<', "&lt;")
}

fn sql_type(t: Type) -> &'static str {
    match t {
        Type::Whole => "INTEGER",
        Type::Real => "REAL",
        Type::Bool => "BOOLEAN",
        Type::Date | Type::Text => "TEXT",
    }
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

pub fn no_room(e: std::io::Error) -> String {
    format!("The file can't be written: {e}")
}

pub fn create(to: &Path) -> Result<BufWriter<File>, String> {
    File::create(to).map(BufWriter::new).map_err(no_room)
}

/// Names for sheets: short, without what Excel forbids, and each only once.
fn sheet_names(tables: &[Table]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for t in tables {
        let clean: String = t.name.chars().map(|c| if "[]:*?/\\".contains(c) || c.is_control() { ' ' } else { c }).collect();
        let clean = clean.trim().trim_matches('\'');
        let clean = if clean.is_empty() { "Sheet" } else { clean };
        // Excel counts in UTF-16.
        let cut = |most: usize| {
            let mut n = 0;
            clean
                .chars()
                .take_while(|c| {
                    n += c.len_utf16();
                    n <= most
                })
                .collect::<String>()
        };
        let mut name = cut(31);
        for n in 2.. {
            if !out.iter().any(|o| o.to_lowercase() == name.to_lowercase()) {
                break;
            }
            name = format!("{} {n}", cut(27));
        }
        out.push(name);
    }
    out
}

fn letters(mut i: usize) -> String {
    let mut out = Vec::new();
    loop {
        out.insert(0, b'A' + (i % 26) as u8);
        if i < 26 {
            return String::from_utf8(out).unwrap_or_default();
        }
        i = i / 26 - 1;
    }
}

const XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";

/// Tables as an Excel workbook. Returns how many texts were too long for it.
pub fn excel(tables: &[Table], to: &Path, work: &Work) -> Result<usize, String> {
    const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006";
    let mut zip = Zip::default();
    let mut cut = 0;
    let (mut types, mut sheets, mut links) = (String::new(), String::new(), String::new());
    for (n, (t, name)) in tables.iter().zip(sheet_names(tables)).enumerate() {
        if t.len() > EXCEL_ROWS || t.columns.len() > EXCEL_COLUMNS {
            return Err("Excel can't hold more than 1,048,576 rows and 16,384 columns. CSV, Parquet and SQLite can".into());
        }
        let n = n + 1;
        let _ = write!(
            types,
            "<Override PartName=\"/xl/worksheets/sheet{n}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>"
        );
        let _ = write!(sheets, "<sheet name=\"{}\" sheetId=\"{n}\" r:id=\"rId{n}\"/>", xml_text(&name));
        let _ = write!(links, "<Relationship Id=\"rId{n}\" Type=\"{OFFICE}/worksheet\" Target=\"worksheets/sheet{n}.xml\"/>");
        let mut widths: Vec<usize> = t.columns.iter().map(|c| c.chars().count()).collect();
        let mut body = String::new();
        let mut text = |body: &mut String, at: &str, style: &str, v: &str| {
            let short = if v.len() > EXCEL_CELL && v.encode_utf16().count() > EXCEL_CELL {
                cut += 1;
                let mut n = 0;
                v.chars()
                    .take_while(|c| {
                        n += c.len_utf16();
                        n <= EXCEL_CELL
                    })
                    .collect::<String>()
            } else {
                v.to_owned()
            };
            let _ = write!(body, "<c r=\"{at}\"{style} t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>", xml_text(&short));
        };
        let places: Vec<String> = (0..t.columns.len()).map(letters).collect();
        let mut row = 1;
        if t.named {
            body += "<row r=\"1\">";
            for (c, p) in t.columns.iter().zip(&places) {
                text(&mut body, &format!("{p}1"), " s=\"1\"", c);
            }
            body += "</row>";
            row = 2;
        }
        t.each(work, |cells| {
            let _ = write!(body, "<row r=\"{row}\">");
            for (i, v) in cells.iter().enumerate().filter(|(_, v)| !v.is_empty()) {
                let at = format!("{}{row}", places[i]);
                if row < 200 {
                    widths[i] = widths[i].max(v.chars().take(60).take_while(|c| *c != '\n').count());
                }
                match t.types[i] {
                    // Excel keeps fifteen digits.
                    Type::Whole | Type::Real if v.bytes().filter(u8::is_ascii_digit).count() <= 15 => {
                        _ = write!(body, "<c r=\"{at}\"><v>{v}</v></c>")
                    }
                    Type::Bool => _ = write!(body, "<c r=\"{at}\" t=\"b\"><v>{}</v></c>", u8::from(v == "true")),
                    Type::Date => {
                        let (day, time) = serial(v).unwrap_or_default();
                        let _ = write!(body, "<c r=\"{at}\" s=\"{}\"><v>{day}</v></c>", if time { 3 } else { 2 });
                    }
                    _ => text(&mut body, &at, "", v),
                }
            }
            body += "</row>";
            row += 1;
            Ok(())
        })?;
        let mut sheet = format!("{XML}<worksheet xmlns=\"{MAIN}\">");
        if t.named {
            sheet += "<sheetViews><sheetView workbookViewId=\"0\"><pane ySplit=\"1\" topLeftCell=\"A2\" activePane=\"bottomLeft\" state=\"frozen\"/></sheetView></sheetViews>";
        }
        if !widths.is_empty() {
            sheet += "<cols>";
            for (i, w) in widths.iter().enumerate() {
                let _ = write!(sheet, "<col min=\"{0}\" max=\"{0}\" width=\"{1}\" customWidth=\"1\"/>", i + 1, (w + 2).clamp(8, 60));
            }
            sheet += "</cols>";
        }
        sheet += "<sheetData>";
        sheet += &body;
        sheet += "</sheetData></worksheet>";
        zip.add(&format!("xl/worksheets/sheet{n}.xml"), sheet.as_bytes())?;
    }
    let count = tables.len() + 1;
    let _ = write!(links, "<Relationship Id=\"rId{count}\" Type=\"{OFFICE}/styles\" Target=\"styles.xml\"/>");
    zip.add("[Content_Types].xml", format!(
        "{XML}<Types xmlns=\"{PACKAGE}/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
         <Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>\
         <Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>{types}</Types>").as_bytes())?;
    zip.add("_rels/.rels", format!("{XML}<Relationships xmlns=\"{PACKAGE}/relationships\"><Relationship Id=\"rId1\" Type=\"{OFFICE}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>").as_bytes())?;
    zip.add("xl/workbook.xml", format!("{XML}<workbook xmlns=\"{MAIN}\" xmlns:r=\"{OFFICE}\"><sheets>{sheets}</sheets></workbook>").as_bytes())?;
    zip.add("xl/_rels/workbook.xml.rels", format!("{XML}<Relationships xmlns=\"{PACKAGE}/relationships\">{links}</Relationships>").as_bytes())?;
    zip.add("xl/styles.xml", format!(
        "{XML}<styleSheet xmlns=\"{MAIN}\"><numFmts count=\"2\"><numFmt numFmtId=\"164\" formatCode=\"yyyy\\-mm\\-dd\"/><numFmt numFmtId=\"165\" formatCode=\"yyyy\\-mm\\-dd\\ hh:mm:ss\"/></numFmts>\
         <fonts count=\"2\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font><font><b/><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts>\
         <fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills>\
         <borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>\
         <cellXfs count=\"4\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/><xf numFmtId=\"0\" fontId=\"1\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyFont=\"1\"/>\
         <xf numFmtId=\"164\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\"/><xf numFmtId=\"165\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\"/></cellXfs></styleSheet>").as_bytes())?;
    std::fs::write(to, zip.finish()).map_err(no_room)?;
    Ok(cut)
}

/// Tables as an OpenDocument spreadsheet.
pub fn open_document(tables: &[Table], to: &Path, work: &Work) -> Result<(), String> {
    const MIME: &str = "application/vnd.oasis.opendocument.spreadsheet";
    let mut body = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<office:document-content xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" \
         xmlns:table=\"urn:oasis:names:tc:opendocument:xmlns:table:1.0\" xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" \
         xmlns:style=\"urn:oasis:names:tc:opendocument:xmlns:style:1.0\" xmlns:fo=\"urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0\" office:version=\"1.2\">\
         <office:automatic-styles><style:style style:name=\"h\" style:family=\"table-cell\"><style:text-properties fo:font-weight=\"bold\"/></style:style></office:automatic-styles>\
         <office:body><office:spreadsheet>",
    );
    let text = |v: &str| {
        v.split('\n')
            .map(|l| {
                // Spaces in a row count as one unless they are named.
                let mut out = String::new();
                let mut spaces = 0;
                for c in xml_text(l).chars() {
                    if c == ' ' {
                        spaces += 1;
                        if spaces > 1 { out += "<text:s/>" } else { out.push(' ') }
                    } else {
                        spaces = 0;
                        if c == '\t' { out += "<text:tab/>" } else { out.push(c) }
                    }
                }
                format!("<text:p>{out}</text:p>")
            })
            .collect::<String>()
    };
    for (t, name) in tables.iter().zip(sheet_names(tables)) {
        let _ = write!(
            body,
            "<table:table table:name=\"{}\"><table:table-column table:number-columns-repeated=\"{}\"/>",
            xml_text(&name),
            t.columns.len().max(1)
        );
        if t.named {
            body += "<table:table-row>";
            for c in &t.columns {
                let _ = write!(body, "<table:table-cell table:style-name=\"h\" office:value-type=\"string\">{}</table:table-cell>", text(c));
            }
            body += "</table:table-row>";
        }
        t.each(work, |cells| {
            body += "<table:table-row>";
            for (i, v) in cells.iter().enumerate() {
                let kind = match t.types[i] {
                    _ if v.is_empty() => {
                        body += "<table:table-cell/>";
                        continue;
                    }
                    Type::Whole | Type::Real => format!("float\" office:value=\"{v}"),
                    Type::Bool => format!("boolean\" office:boolean-value=\"{v}"),
                    Type::Date => format!("date\" office:date-value=\"{}", v.replace(' ', "T")),
                    Type::Text => "string".into(),
                };
                let _ = write!(body, "<table:table-cell office:value-type=\"{kind}\">{}</table:table-cell>", text(v));
            }
            body += "</table:table-row>";
            Ok(())
        })?;
        body += "</table:table>";
    }
    body += "</office:spreadsheet></office:body></office:document-content>";
    let mut zip = Zip::default();
    zip.store("mimetype", MIME.as_bytes())?;
    zip.add("content.xml", body.as_bytes())?;
    zip.add("META-INF/manifest.xml", format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<manifest:manifest xmlns:manifest=\"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0\" manifest:version=\"1.2\">\
         <manifest:file-entry manifest:full-path=\"/\" manifest:media-type=\"{MIME}\"/><manifest:file-entry manifest:full-path=\"content.xml\" manifest:media-type=\"text/xml\"/></manifest:manifest>").as_bytes())?;
    std::fs::write(to, zip.finish()).map_err(no_room)
}

// Linked, though only the functions below are used.
#[cfg(target_os = "linux")]
use libsqlite3_sys as _;

// Windows comes with a copy of SQLite under this name.
#[cfg_attr(windows, link(name = "winsqlite3", kind = "raw-dylib"))]
unsafe extern "C" {
    fn sqlite3_open(path: *const c_char, db: *mut *mut c_void) -> c_int;
    fn sqlite3_close(db: *mut c_void) -> c_int;
    fn sqlite3_exec(db: *mut c_void, sql: *const c_char, each: *const c_void, context: *const c_void, error: *mut *mut c_char) -> c_int;
    fn sqlite3_prepare_v2(db: *mut c_void, sql: *const c_char, length: c_int, out: *mut *mut c_void, rest: *mut *const c_char) -> c_int;
    fn sqlite3_bind_text(s: *mut c_void, at: c_int, text: *const c_char, length: c_int, free: isize) -> c_int;
    fn sqlite3_bind_null(s: *mut c_void, at: c_int) -> c_int;
    fn sqlite3_step(s: *mut c_void) -> c_int;
    fn sqlite3_reset(s: *mut c_void) -> c_int;
    fn sqlite3_finalize(s: *mut c_void) -> c_int;
    fn sqlite3_errmsg(db: *mut c_void) -> *const c_char;
}

struct Database(*mut c_void);

impl Drop for Database {
    fn drop(&mut self) {
        unsafe { sqlite3_close(self.0) };
    }
}

impl Database {
    fn why(&self) -> String {
        // SAFETY: SQLite's text lives until its next call.
        format!("The database can't be written: {}", unsafe { std::ffi::CStr::from_ptr(sqlite3_errmsg(self.0)) }.to_string_lossy())
    }

    fn run(&self, sql: &str) -> Result<(), String> {
        let sql = CString::new(sql.replace('\0', "")).map_err(|e| e.to_string())?;
        let done = unsafe { sqlite3_exec(self.0, sql.as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null_mut()) };
        if done == 0 { Ok(()) } else { Err(self.why()) }
    }
}

pub fn sqlite(tables: &[Table], to: &Path, work: &Work) -> Result<(), String> {
    let path = crate::system::c_path(to)?;
    let mut db = Database(std::ptr::null_mut());
    if unsafe { sqlite3_open(path.as_ptr(), &mut db.0) } != 0 {
        return Err(db.why());
    }
    // The file is new and nobody else has it.
    db.run("PRAGMA journal_mode=OFF; PRAGMA synchronous=OFF; BEGIN")?;
    for (t, name) in tables.iter().zip(sheet_names(tables)) {
        if t.columns.len() > 2000 {
            return Err("SQLite can't hold more than 2,000 columns".into());
        }
        // SQLite keeps names that start like this for itself.
        let name = if name.to_lowercase().starts_with("sqlite_") { format!("_{name}") } else { name };
        let columns: Vec<String> = t.names().iter().zip(&t.types).map(|(n, k)| format!("{} {}", quoted(n), sql_type(*k))).collect();
        db.run(&format!("CREATE TABLE {} ({})", quoted(&name), columns.join(", ")))?;
        let sql = format!("INSERT INTO {} VALUES ({})", quoted(&name), vec!["?"; columns.len()].join(","));
        let sql = CString::new(sql.replace('\0', "")).map_err(|e| e.to_string())?;
        let mut s = std::ptr::null_mut();
        if unsafe { sqlite3_prepare_v2(db.0, sql.as_ptr(), -1, &mut s, std::ptr::null_mut()) } != 0 {
            return Err(db.why());
        }
        let done = t.each(work, |row| {
            for (i, kind) in t.types.iter().enumerate() {
                let v = row.get(i).map_or("", |c| c);
                let v = if *kind == Type::Bool && !v.is_empty() { if v == "true" { "1" } else { "0" } } else { v };
                // SAFETY: the texts outlive the step. A column's type turns them into numbers.
                unsafe {
                    if v.is_empty() && *kind != Type::Text {
                        sqlite3_bind_null(s, i as c_int + 1)
                    } else {
                        sqlite3_bind_text(s, i as c_int + 1, v.as_ptr().cast(), v.len() as c_int, 0)
                    }
                };
            }
            let ok = unsafe { sqlite3_step(s) } == 101;
            unsafe { sqlite3_reset(s) };
            if ok { Ok(()) } else { Err(db.why()) }
        });
        unsafe { sqlite3_finalize(s) };
        done?;
    }
    db.run("COMMIT")
}

// Parquet ------------------------------------------------------------------------------------------------------------

/// Thrift's compact form, which Parquet describes itself in.
#[derive(Default)]
struct Thrift {
    out: Vec<u8>,
    last: Vec<i16>,
    now: i16,
}

impl Thrift {
    fn number(&mut self, mut n: u64) {
        while n >= 0x80 {
            self.out.push(n as u8 | 0x80);
            n >>= 7;
        }
        self.out.push(n as u8);
    }
    fn signed(&mut self, n: i64) {
        self.number(((n << 1) ^ (n >> 63)) as u64);
    }
    fn field(&mut self, id: i16, kind: u8) {
        self.out.push(((id - self.now) as u8) << 4 | kind);
        self.now = id;
    }
    fn int(&mut self, id: i16, n: i64) {
        self.field(id, 5);
        self.signed(n);
    }
    fn long(&mut self, id: i16, n: i64) {
        self.field(id, 6);
        self.signed(n);
    }
    fn text(&mut self, id: i16, t: &str) {
        self.field(id, 8);
        self.bytes(t);
    }
    fn bytes(&mut self, t: &str) {
        self.number(t.len() as u64);
        self.out.extend(t.as_bytes());
    }
    fn list(&mut self, id: i16, count: usize, kind: u8) {
        self.field(id, 9);
        if count < 15 {
            self.out.push((count as u8) << 4 | kind)
        } else {
            self.out.push(0xf0 | kind);
            self.number(count as u64)
        }
    }
    fn begin(&mut self) {
        self.last.push(std::mem::take(&mut self.now));
    }
    fn begin_at(&mut self, id: i16) {
        self.field(id, 12);
        self.begin();
    }
    fn end(&mut self) {
        self.out.push(0);
        self.now = self.last.pop().unwrap_or(0);
    }
}

fn parquet_type(t: Type) -> i64 {
    match t {
        Type::Bool => 0,
        Type::Whole => 2,
        Type::Real => 5,
        Type::Date | Type::Text => 6,
    }
}

pub fn parquet(t: &Table, to: &Path, work: &Work) -> Result<(), String> {
    const GROUP: usize = 100_000;
    struct Chunk {
        at: u64,
        packed: usize,
        whole: usize,
        count: usize,
    }
    if t.columns.is_empty() {
        return Err("There are no columns in this table".into());
    }
    let mut out = create(to)?;
    out.write_all(b"PAR1").map_err(no_room)?;
    let mut at = 4u64;
    let mut groups: Vec<(usize, Vec<Chunk>)> = Vec::new();
    let mut columns: Vec<Vec<String>> = vec![Vec::new(); t.columns.len()];
    let mut write = |columns: &mut Vec<Vec<String>>| -> Result<(), String> {
        let rows = columns[0].len();
        let mut chunks = Vec::new();
        for (cells, kind) in columns.iter_mut().zip(&t.types) {
            let there = |c: &str| !c.is_empty() || *kind == Type::Text;
            // Which cells have a value: one bit each, in groups of eight.
            let mut levels = Thrift::default();
            levels.number((rows.div_ceil(8) as u64) << 1 | 1);
            let mut bits = vec![0u8; rows.div_ceil(8)];
            cells.iter().enumerate().filter(|(_, c)| there(c)).for_each(|(i, _)| bits[i / 8] |= 1 << (i % 8));
            levels.out.extend(bits);
            let mut page = (levels.out.len() as u32).to_le_bytes().to_vec();
            page.extend(&levels.out);
            let mut flags: Vec<bool> = Vec::new();
            for c in cells.iter().filter(|c| there(c)) {
                match kind {
                    Type::Bool => flags.push(c == "true"),
                    Type::Whole => page.extend(c.parse::<i64>().unwrap_or(0).to_le_bytes()),
                    Type::Real => page.extend(c.parse::<f64>().unwrap_or(f64::NAN).to_le_bytes()),
                    _ => {
                        page.extend((c.len() as u32).to_le_bytes());
                        page.extend(c.as_bytes())
                    }
                }
            }
            page.extend(flags.chunks(8).map(|f| f.iter().enumerate().fold(0, |b, (i, on)| b | u8::from(*on) << i)));
            cells.clear();
            if page.len() > i32::MAX as usize {
                return Err("The cells of this table are too long for Parquet".into());
            }
            let packed = super::pack::gzip(&page).ok_or("The table can't be compressed")?;
            let mut h = Thrift::default();
            h.begin();
            h.int(1, 0);
            h.int(2, page.len() as i64);
            h.int(3, packed.len() as i64);
            h.begin_at(5);
            h.int(1, rows as i64);
            h.int(2, 0);
            h.int(3, 3);
            h.int(4, 3);
            h.end();
            h.end();
            out.write_all(&h.out).and_then(|()| out.write_all(&packed)).map_err(no_room)?;
            let size = h.out.len() + packed.len();
            chunks.push(Chunk { at, packed: size, whole: h.out.len() + page.len(), count: rows });
            at += size as u64;
        }
        groups.push((rows, chunks));
        Ok(())
    };
    t.each(work, |row| {
        for (i, c) in columns.iter_mut().enumerate() {
            c.push(row.get(i).cloned().unwrap_or_default());
        }
        if columns[0].len() == GROUP { write(&mut columns) } else { Ok(()) }
    })?;
    if !columns[0].is_empty() {
        write(&mut columns)?;
    }
    let names = t.names();
    let mut f = Thrift::default();
    f.begin();
    f.int(1, 1);
    f.list(2, names.len() + 1, 12);
    f.begin();
    f.text(4, "schema");
    f.int(5, names.len() as i64);
    f.end();
    for (name, kind) in names.iter().zip(&t.types) {
        f.begin();
        f.int(1, parquet_type(*kind));
        f.int(3, 1);
        f.text(4, name);
        if parquet_type(*kind) == 6 {
            f.int(6, 0);
        }
        f.end();
    }
    f.long(3, groups.iter().map(|g| g.0 as i64).sum());
    f.list(4, groups.len(), 12);
    for (rows, chunks) in &groups {
        f.begin();
        f.list(1, chunks.len(), 12);
        for ((c, name), kind) in chunks.iter().zip(&names).zip(&t.types) {
            f.begin();
            f.long(2, c.at as i64);
            f.begin_at(3);
            f.int(1, parquet_type(*kind));
            f.list(2, 2, 5);
            f.signed(0);
            f.signed(3);
            f.list(3, 1, 8);
            f.bytes(name);
            f.int(4, 2);
            f.long(5, c.count as i64);
            f.long(6, c.whole as i64);
            f.long(7, c.packed as i64);
            f.long(9, c.at as i64);
            f.end();
            f.end();
        }
        f.long(2, chunks.iter().map(|c| c.whole as i64).sum());
        f.long(3, *rows as i64);
        f.end();
    }
    f.text(6, "AB+");
    f.end();
    out.write_all(&f.out).and_then(|()| out.write_all(&(f.out.len() as u32).to_le_bytes())).and_then(|()| out.write_all(b"PAR1")).map_err(no_room)?;
    out.flush().map_err(no_room)
}
