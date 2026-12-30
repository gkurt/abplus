//! Writes a document as a page, as text, and for other programs.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write;

use super::{Align, Block, Look, Paper, Para, Row};
use crate::convert::pack::Zip;
use crate::convert::page::word_file;
use crate::convert::tree::xml_text;
use crate::html::escape;

fn hex(c: [u8; 3]) -> String {
    format!("{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

/// A name of a font that can't end a style.
fn named(font: &str) -> String {
    font.chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.')).take(80).collect()
}

/// How the text looks, as CSS, which OpenDocument has the names of too.
fn css(l: &Look) -> String {
    let mut out = format!("font-size:{}pt;font-weight:{}", l.size, if l.bold { 700 } else { 400 });
    if let Some(f) = l.font.as_deref().map(named).filter(|f| !f.is_empty()) {
        let _ = write!(out, ";font-family:'{f}',sans-serif");
    }
    if l.italic {
        out += ";font-style:italic";
    }
    if let Some(c) = l.colour {
        let _ = write!(out, ";color:#{}", hex(c));
    }
    if let Some(c) = l.back {
        let _ = write!(out, ";background-color:#{}", hex(c));
    }
    match (l.under, l.strike) {
        (true, true) => out += ";text-decoration:underline line-through",
        (true, false) => out += ";text-decoration:underline",
        (false, true) => out += ";text-decoration:line-through",
        _ => {}
    }
    match l.raised {
        1 => out += ";vertical-align:super;font-size:smaller",
        -1 => out += ";vertical-align:sub;font-size:smaller",
        _ => {}
    }
    out
}

/// Gives each style a name, so that it is written once.
#[derive(Default)]
struct Names {
    all: HashMap<String, usize>,
    list: Vec<String>,
}

impl Names {
    fn of(&mut self, style: String) -> usize {
        let next = self.list.len();
        *self.all.entry(style).or_insert_with_key(|s| {
            self.list.push(s.clone());
            next
        })
    }
}

fn align(a: Align) -> &'static str {
    match a {
        Align::Start => "left",
        Align::Centre => "center",
        Align::End => "right",
        Align::Both => "justify",
    }
}

pub fn html(p: &Paper) -> String {
    let mut names = Names::default();
    let mut body = String::new();
    for b in &p.blocks {
        match b {
            Block::Text(p) => html_para(p, &mut names, &mut body),
            Block::Table(rows) => {
                body += "<div class=wide><table>";
                for r in rows {
                    body += "<tr>";
                    for c in r {
                        body += "<td>";
                        c.iter().for_each(|p| html_para(p, &mut names, &mut body));
                        body += "</td>";
                    }
                    body += "</tr>";
                }
                body += "</table></div>\n";
            }
        }
    }
    let mut css = String::from("    td {border: 1px solid #bbbbbb; padding: 3px 5px 3px 5px}\n");
    for (i, s) in names.list.iter().enumerate() {
        // `old` makes points of these.
        let _ = writeln!(css, "    .t{i} {{{}}}", s.replace("pt", "px"));
    }
    format!("<html><head><style type=\"text/css\">\n{css}</style></head>\n<body>{body}</body></html>\n")
}

fn html_para(p: &Para, names: &mut Names, out: &mut String) {
    let mut style = format!("text-align:{};margin:{}pt {}pt {}pt {}pt;text-indent:{}pt", align(p.align), p.before, p.right, p.after, p.left, p.first);
    // An empty line is as high as its text would be.
    let _ = write!(style, ";min-height:1.2em;white-space:pre-wrap");
    let class = names.of(style);
    let tag = if p.level > 0 { format!("h{}", p.level) } else { "p".into() };
    let _ = write!(out, "<{tag} class=t{class}>");
    if let Some(i) = &p.item {
        let look = p.runs.first().map_or(String::new(), |r| css(&Look { back: None, raised: 0, under: false, strike: false, ..r.look.clone() }));
        let _ = write!(out, "<span class='b t{}'>{}</span>", names.of(format!("{look};min-width:{}pt", (-p.first).max(0.0))), escape(&i.mark));
    }
    for r in &p.runs {
        let text = escape(&r.text).replace('\n', "<br>");
        let span = format!("<span class=t{}>{text}</span>", names.of(css(&r.look)));
        match &r.look.link {
            Some(to) => _ = write!(out, "<a href='{}'>{span}</a>", escape(to)),
            None => *out += &span,
        }
    }
    let _ = writeln!(out, "</{tag}>");
}

pub fn text(p: &Paper) -> String {
    let mut out = String::new();
    let line = |p: &Para, out: &mut String| {
        if let Some(i) = &p.item {
            let _ = write!(out, "\t{}\t", i.mark);
        }
        *out += &p.text();
        out.push('\n');
    };
    for b in &p.blocks {
        match b {
            Block::Text(p) => line(p, &mut out),
            Block::Table(rows) => rows.iter().flatten().flatten().for_each(|p| line(p, &mut out)),
        }
    }
    out
}

/// How wide each column is when they share this much.
fn columns(rows: &[Row], width: usize) -> (usize, usize) {
    let many = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
    (many, width / many)
}

/// Lengths in Word and RTF are twentieths of a point.
fn twips(points: f32) -> i32 {
    (points * 20.0).round() as i32
}

/// Each run of items with numbers counts by itself.
#[derive(Default)]
struct Counted {
    lists: usize,
    /// The number of the item before at each level, or 0.
    last: [usize; 9],
}

impl Counted {
    fn list_of(&mut self, p: &Para) -> usize {
        let Some(i) = &p.item else {
            if p.left <= 0.0 {
                self.last = [0; 9];
            }
            return self.lists;
        };
        let deep = i.deep.min(8);
        if let Some(n) = i.number {
            if self.lists == 0 || deep == 0 && n != self.last[0] + 1 {
                self.lists += 1;
            }
            self.last[deep] = n;
        }
        self.lists
    }
}

pub fn docx(p: &Paper) -> Result<Vec<u8>, String> {
    let mut w = Word::default();
    let mut body = String::new();
    for b in &p.blocks {
        match b {
            Block::Text(p) => w.para(p, &mut body),
            Block::Table(rows) => {
                let (many, wide) = columns(rows, 9000);
                body += "<w:tbl><w:tblPr><w:tblStyle w:val=\"TableGrid\"/><w:tblW w:w=\"0\" w:type=\"auto\"/></w:tblPr><w:tblGrid>";
                body += &format!("<w:gridCol w:w=\"{wide}\"/>").repeat(many);
                body += "</w:tblGrid>";
                for r in rows {
                    body += "<w:tr>";
                    for i in 0..many {
                        let _ = write!(body, "<w:tc><w:tcPr><w:tcW w:w=\"{wide}\" w:type=\"dxa\"/></w:tcPr>");
                        let cell = r.get(i).map_or(&[][..], |c| c);
                        cell.iter().for_each(|p| w.para(p, &mut body));
                        body += if cell.is_empty() { "<w:p/></w:tc>" } else { "</w:tc>" };
                    }
                    body += "</w:tr>";
                }
                body += "</w:tbl><w:p/>";
            }
        }
    }
    word_file(Zip::default(), &body, &w.links, w.counted.lists, "", "")
}

#[derive(Default)]
struct Word {
    links: String,
    next: usize,
    counted: Counted,
}

impl Word {
    fn para(&mut self, p: &Para, out: &mut String) {
        let list = self.counted.list_of(p);
        *out += "<w:p><w:pPr>";
        if p.level > 0 {
            let _ = write!(out, "<w:pStyle w:val=\"Heading{}\"/>", p.level);
        }
        if let Some(i) = &p.item {
            let list = if i.number.is_some() { list + 1 } else { 1 };
            let _ = write!(out, "<w:numPr><w:ilvl w:val=\"{}\"/><w:numId w:val=\"{list}\"/></w:numPr>", i.deep.min(8));
        }
        let (before, after) = (twips(p.before).max(0), twips(p.after).max(0));
        let _ = write!(out, "<w:spacing w:before=\"{before}\" w:after=\"{after}\" w:line=\"240\" w:lineRule=\"auto\"/>");
        let first = twips(p.first);
        let how = if first < 0 { format!("w:hanging=\"{}\"", -first) } else { format!("w:firstLine=\"{first}\"") };
        let _ = write!(out, "<w:ind w:left=\"{}\" w:right=\"{}\" {how}/>", twips(p.left), twips(p.right));
        let align = if p.align == Align::Both { "both" } else { align(p.align) };
        let _ = write!(out, "<w:jc w:val=\"{align}\"/></w:pPr>");
        for r in &p.runs {
            let l = &r.look;
            let mut look = String::new();
            if l.link.is_some() && l.colour.is_none() {
                look += "<w:rStyle w:val=\"Hyperlink\"/>";
            }
            if let Some(f) = l.font.as_deref().map(named).filter(|f| !f.is_empty()) {
                let _ = write!(look, "<w:rFonts w:ascii=\"{f}\" w:hAnsi=\"{f}\" w:cs=\"{f}\"/>");
            }
            let on = |on: bool| if on { "" } else { " w:val=\"0\"" };
            // A heading is heavy unless it says that it isn't.
            if l.bold || p.level > 0 {
                let _ = write!(look, "<w:b{}/>", on(l.bold));
            }
            for (on, what) in [(l.italic, "<w:i/>"), (l.strike, "<w:strike/>")] {
                look += if on { what } else { "" };
            }
            if let Some(c) = l.colour {
                let _ = write!(look, "<w:color w:val=\"{}\"/>", hex(c));
            }
            let _ = write!(look, "<w:sz w:val=\"{}\"/>", (l.size * 2.0).round());
            if l.under {
                look += "<w:u w:val=\"single\"/>";
            }
            if let Some(c) = l.back {
                let _ = write!(look, "<w:shd w:val=\"clear\" w:color=\"auto\" w:fill=\"{}\"/>", hex(c));
            }
            match l.raised {
                1 => look += "<w:vertAlign w:val=\"superscript\"/>",
                -1 => look += "<w:vertAlign w:val=\"subscript\"/>",
                _ => {}
            }
            let text = xml_text(&r.text)
                .replace('\n', "</w:t><w:br/><w:t xml:space=\"preserve\">")
                .replace('\t', "</w:t><w:tab/><w:t xml:space=\"preserve\">");
            let run = format!("<w:r><w:rPr>{look}</w:rPr><w:t xml:space=\"preserve\">{text}</w:t></w:r>");
            let Some(to) = &l.link else {
                *out += &run;
                continue;
            };
            self.next += 1;
            let id = self.next + 10;
            let _ = write!(
                self.links,
                "<Relationship Id=\"rId{id}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink\" Target=\"{}\" TargetMode=\"External\"/>",
                xml_text(to)
            );
            let _ = write!(out, "<w:hyperlink r:id=\"rId{id}\">{run}</w:hyperlink>");
        }
        *out += "</w:p>";
    }
}

pub fn rtf(p: &Paper) -> String {
    let mut w = Rich::default();
    let mut body = String::new();
    for b in &p.blocks {
        match b {
            Block::Text(p) => {
                w.para(p, "", &mut body);
                body += "\\par\n";
            }
            Block::Table(rows) => {
                let (many, wide) = columns(rows, 9000);
                for r in rows {
                    body += "\\trowd\\trgaph108";
                    for i in 1..=many {
                        for side in ["t", "l", "b", "r"] {
                            let _ = write!(body, "\\clbrdr{side}\\brdrs\\brdrw10");
                        }
                        let _ = write!(body, "\\cellx{}", i * wide);
                    }
                    body.push('\n');
                    for i in 0..many {
                        let cell = r.get(i).map_or(&[][..], |c| c);
                        for (k, p) in cell.iter().enumerate() {
                            body += if k > 0 { "\\par\n" } else { "" };
                            w.para(p, "\\intbl", &mut body);
                        }
                        body += if cell.is_empty() { "\\pard\\intbl\\cell\n" } else { "\\cell\n" };
                    }
                    body += "\\row\n";
                }
                body += "\\pard\\par\n";
            }
        }
    }
    let mut out = String::from("{\\rtf1\\ansi\\ansicpg1252\\deff0{\\fonttbl{\\f0 Helvetica;}");
    for (i, f) in w.fonts.list.iter().enumerate() {
        let _ = write!(out, "{{\\f{} {};}}", i + 1, plain(f));
    }
    out += "}{\\colortbl;";
    w.colours.list.iter().for_each(|c| out += c);
    out += "}\n{\\*\\listtable";
    let mut which = String::new();
    for list in 1..=w.counted.lists + 1 {
        let _ = write!(out, "{{\\list\\listtemplateid{list}");
        for level in 0..9 {
            let (kind, mark) =
                if list == 1 { (23, format!("\\'01{}", plain(["•", "◦", "▪"][level % 3]))) } else { (0, format!("\\'02\\'0{level}.")) };
            let places = if list == 1 { "" } else { "\\'01" };
            let _ = write!(
                out,
                "{{\\listlevel\\levelnfc{kind}\\levelnfcn{kind}\\leveljc0\\leveljcn0\\levelfollow0\\levelstartat1{{\\leveltext{mark};}}{{\\levelnumbers{places};}}\\fi-360\\li{}}}",
                (level + 1) * 720
            );
        }
        let _ = write!(out, "\\listid{list}}}");
        let _ = write!(which, "{{\\listoverride\\listid{list}\\listoverridecount0\\ls{list}}}");
    }
    out + "}\n{\\*\\listoverridetable" + &which + "}\n" + &body + "}\n"
}

/// Text in RTF's own letters.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' | '{' | '}' => out.extend(['\\', c]),
            '\n' => out += "\\line ",
            '\t' => out += "\\tab ",
            ' '..='~' => out.push(c),
            '\0'..='\u{1f}' => {}
            c => c.encode_utf16(&mut [0; 2]).iter().for_each(|u| _ = write!(out, "\\u{}?", *u as i16)),
        }
    }
    out
}

#[derive(Default)]
struct Rich {
    fonts: Names,
    colours: Names,
    counted: Counted,
}

impl Rich {
    fn colour(&mut self, c: [u8; 3]) -> usize {
        self.colours.of(format!("\\red{}\\green{}\\blue{};", c[0], c[1], c[2])) + 1
    }

    fn para(&mut self, p: &Para, more: &str, out: &mut String) {
        let how = match p.align {
            Align::Start => "ql",
            Align::Centre => "qc",
            Align::End => "qr",
            Align::Both => "qj",
        };
        let _ = write!(
            out,
            "\\pard{more}\\{how}\\li{}\\ri{}\\fi{}\\sb{}\\sa{}",
            twips(p.left),
            twips(p.right),
            twips(p.first),
            twips(p.before).max(0),
            twips(p.after).max(0)
        );
        if p.level > 0 {
            let _ = write!(out, "\\outlinelevel{}", p.level - 1);
        }
        out.push(' ');
        let list = self.counted.list_of(p);
        if let Some(i) = &p.item {
            // The first list is that with dots.
            let list = if i.number.is_some() { list + 1 } else { 1 };
            let _ = write!(out, "\\ls{list}\\ilvl{}{{\\listtext {}\\tab}}", i.deep.min(8), plain(&i.mark));
        }
        for r in &p.runs {
            let l = &r.look;
            if let Some(to) = &l.link {
                let _ = write!(out, "{{\\field{{\\*\\fldinst HYPERLINK \"{}\"}}{{\\fldrslt ", plain(to));
            }
            let font = l.font.as_deref().map_or(0, |f| self.fonts.of(named(f)) + 1);
            let _ = write!(out, "{{\\f{font}\\fs{}", (l.size * 2.0).round());
            for (on, what) in
                [(l.bold, "\\b"), (l.italic, "\\i"), (l.under, "\\ul"), (l.strike, "\\strike"), (l.raised > 0, "\\super"), (l.raised < 0, "\\sub")]
            {
                *out += if on { what } else { "" };
            }
            if let Some(c) = l.colour {
                let _ = write!(out, "\\cf{}", self.colour(c));
            }
            if let Some(c) = l.back {
                let n = self.colour(c);
                let _ = write!(out, "\\chshdng0\\chcbpat{n}\\cb{n}");
            }
            let _ = write!(out, " {}}}", plain(&r.text));
            if l.link.is_some() {
                *out += "}}";
            }
        }
    }
}

pub fn odt(p: &Paper) -> Result<Vec<u8>, String> {
    const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";
    const NAMES: &str = "xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" xmlns:style=\"urn:oasis:names:tc:opendocument:xmlns:style:1.0\" \
        xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" xmlns:table=\"urn:oasis:names:tc:opendocument:xmlns:table:1.0\" \
        xmlns:fo=\"urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0\" xmlns:svg=\"urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" office:version=\"1.3\"";
    let mut o = Open::default();
    let mut body = String::new();
    for (i, b) in p.blocks.iter().enumerate() {
        match b {
            Block::Text(p) => o.para(p, &mut body),
            Block::Table(rows) => {
                o.end_list(&mut body);
                let (many, _) = columns(rows, 1);
                let _ = write!(body, "<table:table table:name=\"Table{i}\"><table:table-column table:number-columns-repeated=\"{many}\"/>");
                for r in rows {
                    body += "<table:table-row>";
                    for i in 0..many {
                        body += "<table:table-cell table:style-name=\"cell\" office:value-type=\"string\">";
                        let cell = r.get(i).map_or(&[][..], |c| c);
                        cell.iter().for_each(|p| o.para(p, &mut body));
                        o.end_list(&mut body);
                        body += if cell.is_empty() { "<text:p/></table:table-cell>" } else { "</table:table-cell>" };
                    }
                    body += "</table:table-row>";
                }
                body += "</table:table>";
            }
        }
    }
    o.end_list(&mut body);
    let mut styles = String::from(
        "<style:style style:name=\"cell\" style:family=\"table-cell\"><style:table-cell-properties fo:border=\"0.5pt solid #999999\" fo:padding=\"3pt\"/></style:style>",
    );
    for (i, s) in o.paras.list.iter().enumerate() {
        let _ = write!(styles, "<style:style style:name=\"P{i}\" style:family=\"paragraph\"><style:paragraph-properties {s}/></style:style>");
    }
    for (i, s) in o.looks.list.iter().enumerate() {
        let _ = write!(styles, "<style:style style:name=\"T{i}\" style:family=\"text\"><style:text-properties {s}/></style:style>");
    }
    for (name, number) in [("dots", false), ("numbers", true)] {
        let _ = write!(styles, "<text:list-style style:name=\"{name}\">");
        for level in 1..=10 {
            let place = format!(
                "<style:list-level-properties text:list-level-position-and-space-mode=\"label-alignment\"><style:list-level-label-alignment \
                 text:label-followed-by=\"listtab\" fo:text-indent=\"-18pt\" fo:margin-left=\"{}pt\"/></style:list-level-properties>",
                18 * (level + 1)
            );
            let _ = if number {
                write!(
                    styles,
                    "<text:list-level-style-number text:level=\"{level}\" style:num-format=\"1\" style:num-suffix=\".\">{place}</text:list-level-style-number>"
                )
            } else {
                let dot = ["•", "◦", "▪"][(level - 1) % 3];
                write!(
                    styles,
                    "<text:list-level-style-bullet text:level=\"{level}\" text:bullet-char=\"{dot}\">{place}</text:list-level-style-bullet>"
                )
            };
        }
        styles += "</text:list-style>";
    }
    let mut fonts = String::new();
    for f in &o.fonts {
        // What to take when there is no such font.
        let kind = if ["Courier", "Mono", "Consolas", "Menlo"].iter().any(|m| f.contains(m)) {
            "modern"
        } else if ["Times", "Georgia", "Cambria", "Serif", "Garamond"].iter().any(|m| f.contains(m)) {
            "roman"
        } else {
            "swiss"
        };
        let _ = write!(fonts, "<style:font-face style:name=\"{f}\" svg:font-family=\"'{f}'\" style:font-family-generic=\"{kind}\"/>");
    }
    let mut zip = Zip::default();
    const KIND: &str = "application/vnd.oasis.opendocument.text";
    zip.store("mimetype", KIND.as_bytes())?;
    let page = format!(
        "{HEAD}<office:document-content {NAMES}><office:font-face-decls>{fonts}</office:font-face-decls><office:automatic-styles>{styles}</office:automatic-styles><office:body><office:text>{body}</office:text></office:body></office:document-content>"
    );
    zip.add("content.xml", page.as_bytes())?;
    zip.add("styles.xml", format!("{HEAD}<office:document-styles {NAMES}/>").as_bytes())?;
    let files = format!(
        "{HEAD}<manifest:manifest xmlns:manifest=\"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0\" manifest:version=\"1.3\">\
         <manifest:file-entry manifest:full-path=\"/\" manifest:media-type=\"{KIND}\"/><manifest:file-entry manifest:full-path=\"content.xml\" manifest:media-type=\"text/xml\"/>\
         <manifest:file-entry manifest:full-path=\"styles.xml\" manifest:media-type=\"text/xml\"/></manifest:manifest>"
    );
    zip.add("META-INF/manifest.xml", files.as_bytes())?;
    Ok(zip.finish())
}

#[derive(Default)]
struct Open {
    paras: Names,
    looks: Names,
    fonts: BTreeSet<String>,
    /// How many lists are open, each in an item of the one before.
    deep: usize,
    numbers: bool,
}

impl Open {
    fn end_list(&mut self, out: &mut String) {
        *out += &"</text:list-item></text:list>".repeat(std::mem::take(&mut self.deep));
    }

    fn para(&mut self, p: &Para, out: &mut String) {
        match &p.item {
            Some(i) => {
                let want = i.deep.min(8) + 1;
                if want == 1 && self.deep > 0 && self.numbers != i.number.is_some() {
                    self.end_list(out);
                }
                if self.deep >= want {
                    *out += &"</text:list-item></text:list>".repeat(self.deep - want);
                    self.deep = want;
                    *out += "</text:list-item>";
                }
                while self.deep < want {
                    if self.deep == 0 {
                        self.numbers = i.number.is_some();
                    }
                    let _ = write!(out, "<text:list text:style-name=\"{}\">", if i.number.is_some() { "numbers" } else { "dots" });
                    self.deep += 1;
                    if self.deep < want {
                        *out += "<text:list-item>";
                    }
                }
                let start = i.number.filter(|n| *n != 1).map_or(String::new(), |n| format!(" text:start-value=\"{n}\""));
                let _ = write!(out, "<text:list-item{start}>");
            }
            None => self.end_list(out),
        }
        let mut style = format!(
            "fo:text-align=\"{}\" fo:margin-top=\"{}pt\" fo:margin-bottom=\"{}pt\" fo:margin-right=\"{}pt\"",
            align(p.align),
            p.before,
            p.after,
            p.right
        );
        // The list says where its items are.
        if p.item.is_none() {
            let _ = write!(style, " fo:margin-left=\"{}pt\" fo:text-indent=\"{}pt\"", p.left, p.first);
        }
        let name = self.paras.of(style);
        let tag = if p.level > 0 { "text:h" } else { "text:p" };
        let level = if p.level > 0 { format!(" text:outline-level=\"{}\"", p.level) } else { String::new() };
        let _ = write!(out, "<{tag} text:style-name=\"P{name}\"{level}>");
        for r in &p.runs {
            let l = &r.look;
            let mut style = format!("fo:font-size=\"{}pt\"", l.size);
            if let Some(f) = l.font.as_deref().map(named).filter(|f| !f.is_empty()) {
                self.fonts.insert(f.clone());
                let _ = write!(style, " style:font-name=\"{f}\"");
            }
            for (on, what) in [
                (l.bold, " fo:font-weight=\"bold\""),
                (l.italic, " fo:font-style=\"italic\""),
                (l.under, " style:text-underline-style=\"solid\""),
                (l.strike, " style:text-line-through-style=\"solid\""),
                (l.raised > 0, " style:text-position=\"super 58%\""),
                (l.raised < 0, " style:text-position=\"sub 58%\""),
            ] {
                style += if on { what } else { "" };
            }
            for (c, what) in [(l.colour, "color"), (l.back, "background-color")] {
                if let Some(c) = c {
                    let _ = write!(style, " fo:{what}=\"#{}\"", hex(c));
                }
            }
            let mut text = String::new();
            let mut spaces = 0;
            for c in r.text.chars().map(Some).chain([None]) {
                if c == Some(' ') {
                    spaces += 1;
                    continue;
                }
                if spaces == 1 && !text.is_empty() && c.is_some_and(|c| c > ' ') {
                    text.push(' ');
                } else if spaces > 0 {
                    // Of spaces in a row only one counts, and none at the start.
                    let _ = write!(text, "<text:s text:c=\"{spaces}\"/>");
                }
                spaces = 0;
                match c {
                    Some('\n') => text += "<text:line-break/>",
                    Some('\t') => text += "<text:tab/>",
                    Some(c) => text += &xml_text(c.encode_utf8(&mut [0; 4])),
                    None => {}
                }
            }
            let span = format!("<text:span text:style-name=\"T{}\">{text}</text:span>", self.looks.of(style));
            match &l.link {
                Some(to) => _ = write!(out, "<text:a xlink:type=\"simple\" xlink:href=\"{}\">{span}</text:a>", xml_text(to)),
                None => *out += &span,
            }
        }
        let _ = write!(out, "</{tag}>");
    }
}
