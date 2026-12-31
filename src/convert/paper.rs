//! Whatever has text and pages: documents, slides, books, notebooks, web pages, Markdown and code. All of them are HTML first,
//! which WebKit prints and `page.rs` reads into blocks for the other types.

use std::ffi::OsString;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use std::{env, fs, thread};

use super::page::{self, Block, Document, Picture, Run};
use super::table::Table;
use super::{Class, Folder, Options, Place, Source, Work, put, stem};
use crate::html::{code, colours, escape, markdown};
use crate::viewer::{self, extension};
use crate::web::{self, Part, archive};
use crate::{book, notebook, office};

const CSS: &str = include_str!("page.css");
const OFFICE_PRINT: &str = "html,body{background:#fff!important}";
/// The width of a slide on paper, in points.
const SLIDE: f64 = 960.0;
const EDGES: [f64; 4] = [54.0; 4];
/// A table with more cells takes WebKit minutes to print.
const MOST_CELLS: usize = 400_000;

/// Something that WebKit can lay out.
struct Paper {
    /// The page itself, when it stays where it is.
    file: Option<PathBuf>,
    parts: Vec<Part>,
    css: String,
    /// Width and height, for slides.
    slides: Option<(f64, f64)>,
    /// Wide, for tables of many columns.
    wide: bool,
}

impl Paper {
    fn html(html: String) -> Paper {
        Paper { file: None, parts: vec![office::page(html)], css: String::new(), slides: None, wide: false }
    }

    fn print(&self, out: &Path, work: &Work) -> Result<(), String> {
        let folder = Folder::new(&env::temp_dir())?;
        let mut list = String::new();
        for (i, p) in self.parts.iter().enumerate() {
            put(&folder.path().join(i.to_string()), &p.bytes)?;
            list += &format!("{}\t{}\n", p.url.replace(['\t', '\n'], ""), p.mime.replace(['\t', '\n'], ""));
        }
        put(&folder.path().join("list"), list)?;
        put(&folder.path().join("css"), &self.css)?;
        let me = env::current_exe().map_err(|e| e.to_string())?;
        let (w, h) = self.slides.unwrap_or(if self.wide { (-1.0, 0.0) } else { (0.0, 0.0) });
        let mut child = Command::new(me)
            .arg(PRINTER)
            .arg(folder.path())
            .arg(out)
            .args([w.to_string(), h.to_string()])
            .args(&self.file)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        let done = loop {
            if let Some(done) = child.try_wait().map_err(|e| e.to_string())? {
                break done;
            }
            if let Err(why) = work.check() {
                let _ = child.kill();
                let _ = child.wait();
                return Err(why);
            }
            thread::sleep(Duration::from_millis(30));
        };
        if done.success() && out.exists() {
            return Ok(());
        }
        let mut why = String::new();
        let _ = child.stdout.take().map(|mut o| o.read_to_string(&mut why));
        Err(if why.trim().is_empty() { "The page can't be laid out".into() } else { why.trim().into() })
    }
}

/// The first word for the process that prints. WebKit wants a main thread for that.
pub const PRINTER: &str = "--print-page";

/// `--print-page FOLDER OUT WIDTH HEIGHT [FILE]`, with the parts of the page in the folder.
pub fn print(args: &[OsString]) -> i32 {
    let printed = || -> Result<(), String> {
        let [folder, out, w, h, file @ ..] = args else { return Err("Wrong arguments".into()) };
        let folder = Path::new(folder);
        let read = |name: &str| fs::read(folder.join(name)).map_err(|e| e.to_string());
        let list = String::from_utf8_lossy(&read("list")?).into_owned();
        let parts = list
            .lines()
            .enumerate()
            .filter_map(|(i, l)| Some((i, l.split_once('\t')?)))
            .map(|(i, (url, mime))| Ok(Part { url: url.into(), mime: mime.into(), bytes: read(&i.to_string())? }))
            .collect::<Result<Vec<_>, String>>()?;
        let number = |s: &OsString| s.to_string_lossy().parse::<f64>().map_err(|e| e.to_string());
        let paper = [number(w)?, number(h)?];
        let css = String::from_utf8_lossy(&read("css")?).into_owned();
        web::print(file.first().map(Path::new), &parts, &css, paper, EDGES, paper[0] > 0.0, Path::new(out))
    };
    match printed() {
        Ok(()) => 0,
        Err(why) => {
            println!("{why}");
            1
        }
    }
}

fn whole(title: &str, css: &str, class: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; img-src abplus-part: data:; style-src 'unsafe-inline'\">\
         <title>{}</title><style>\n{CSS}{css}</style></head><body class=\"{class}\">\n{body}</body></html>\n",
        escape(title)
    )
}

pub fn tables(all: &[Table], to: &Place, work: &Work) -> Result<(), String> {
    let pdf = to.format.id == "pdf";
    if to.format.id != "html" && all.iter().map(|t| t.len() * t.columns.len()).sum::<usize>() > MOST_CELLS {
        return Err("This table is too large for this document. Filter it first, or pick another type".into());
    }
    if matches!(to.format.id, "docx" | "epub") {
        let mut doc = Document { title: to.base.clone(), ..Document::default() };
        let cell = |text: &str| vec![Run { text: text.to_owned(), ..Run::default() }];
        for t in all {
            if all.len() > 1 {
                doc.blocks.push(Block::Heading(2, cell(&t.name)));
            }
            let mut rows = vec![t.columns.iter().map(|name| cell(name)).collect()];
            t.each(work, |row| {
                rows.push((0..t.columns.len()).map(|i| cell(row.get(i).map_or("", String::as_str))).collect());
                Ok(())
            })?;
            doc.blocks.push(Block::Table(rows));
        }
        work.check()?;
        return put(&to.file(), if to.format.id == "docx" { doc.word()? } else { doc.epub(&to.base)? });
    }
    let mut body = String::new();
    for t in all {
        if all.len() > 1 {
            body += &format!("<h2>{}</h2>\n", escape(&t.name));
        }
        body += &t.html(work)?;
    }
    let wide = all.iter().any(|t| t.columns.len() > 7);
    let small = if pdf { "body{font-size:11px;margin:0;padding:0}h2:first-child{margin-top:0}" } else { "" };
    let page = whole(&to.base, small, "rows", &body);
    if !pdf {
        return put(&to.file(), page);
    }
    Paper { wide, ..Paper::html(page) }.print(&to.file(), work)
}

fn source(s: &Source) -> viewer::Source {
    viewer::Source { path: s.path.clone(), name: s.name.clone(), doc: s.doc.clone() }
}

/// The parts of a page that is saved in one file, or none when the file is the page.
fn saved(s: &Source) -> Result<Vec<Part>, String> {
    let bytes = s.doc.text()?;
    match &*s.ending {
        "eml" => {
            let (mut parts, mail) = archive::mail(&bytes)?;
            // The page itself doesn't say who wrote it.
            let mut head = format!("<h2>{}</h2>", escape(&mail.subject));
            for (name, value) in &mail.fields {
                head += &format!("<div><b>{name}:</b> {}</div>", escape(value));
            }
            for (name, _) in &mail.attachments {
                head += &format!("<div><b>Attached:</b> {}</div>", escape(name));
            }
            if let Some(p) = parts.first_mut() {
                let html = String::from_utf8_lossy(&p.bytes).into_owned();
                let at = html.to_ascii_lowercase().find("<body").and_then(|b| Some(b + html[b..].find('>')? + 1)).unwrap_or(0);
                p.bytes = format!(
                    "{}<div style=\"font:14px -apple-system, system-ui, sans-serif;margin:0 0 1.5em\">{head}</div><hr>{}",
                    &html[..at],
                    &html[at..]
                )
                .into_bytes();
            }
            Ok(parts)
        }
        "mhtml" | "mht" => archive::mhtml(&bytes),
        "webarchive" => archive::webarchive(&bytes),
        _ => Ok(Vec::new()),
    }
}

/// A picture beside the file. Links can't leave its folder.
pub fn beside(folder: &Path, link: &str) -> Option<Picture> {
    let link = crate::links::decoded(link.split(['?', '#']).next()?);
    if link.contains(':') || link.starts_with('/') {
        return None;
    }
    let (home, path) = (folder.canonicalize().ok()?, folder.join(link).canonicalize().ok()?);
    if !path.starts_with(home) || fs::metadata(&path).ok()?.len() > 64 << 20 {
        return None;
    }
    let mime = kind_of(&path)?;
    Some(Picture { mime: mime.into(), bytes: fs::read(path).ok()? })
}

fn kind_of(path: &Path) -> Option<&'static str> {
    Some(match &*extension(&path.to_string_lossy()) {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        _ => return None,
    })
}

/// A picture that is in its own address.
pub fn inside(link: &str) -> Option<Picture> {
    let (head, data) = link.strip_prefix("data:")?.split_once(',')?;
    let mime = head.split(';').next()?.to_owned();
    let bytes = if head.ends_with(";base64") { notebook::base64(data)? } else { crate::links::decoded(data).into_bytes() };
    mime.starts_with("image/").then_some(Picture { mime, bytes })
}

/// The picture that `link` means in the page at `base`.
fn among(parts: &[Part], base: &str, link: &str) -> Option<Picture> {
    let url = page::resolved(base, link);
    let p = parts.iter().find(|p| p.url == url)?;
    Some(Picture { mime: p.mime.split(';').next()?.into(), bytes: p.bytes.clone() })
}

/// The page of Markdown or code, with its pictures in it.
fn written(s: &Source) -> Result<String, String> {
    let text = s.text()?;
    let folder = s.path.parent().unwrap_or(Path::new("/")).to_owned();
    if s.class == Class::Markdown {
        let body = markdown(&text, &mut |link| inside(link).or_else(|| beside(&folder, link)).map(|p| page::data_url(&p.mime, &p.bytes)));
        return Ok(whole(&stem(&s.name), &colours(), "", &body));
    }
    let lang = crate::code::language(&s.name);
    let class = if lang.is_empty() { "plain" } else { "source" };
    Ok(whole(&s.name, &colours(), "rows", &format!("<pre class={class}>{}</pre>", code(&text, &lang))))
}

/// The document in blocks, with what it leaves out.
pub fn document(s: &Source) -> Result<(Document, String), String> {
    let name = stem(&s.name);
    let mut note = String::new();
    let mut out = match s.class {
        Class::Word | Class::Slides => {
            let read = office::read(&source(s))?;
            if s.class == Class::Word && !read.note.is_empty() {
                note = "Pictures and page headers are left out.".into();
            }
            let (first, pictures) = read.parts.split_first().ok_or("The document is empty")?;
            let html = String::from_utf8_lossy(&first.bytes);
            let mut find = |link: &str| among(pictures, office::HOME, link);
            if s.class == Class::Word {
                page::read(&html, &mut find)
            } else {
                let mut all = Document::default();
                let styles = html.find("<body").map_or("", |b| &html[..b]);
                for (i, one) in html.split("<section class=slide").skip(1).enumerate() {
                    let mut d = page::read(&format!("{styles}<section{one}"), &mut find);
                    let about = read.slides.get(i);
                    let title = about.map(|a| a.title.trim()).filter(|t| !t.is_empty()).map_or(format!("Slide {}", i + 1), str::to_owned);
                    let same = |l: &[Run]| l.iter().map(|r| &*r.text).collect::<String>().split_whitespace().eq(title.split_whitespace());
                    // The title is among the texts of the slide too.
                    if let Some(at) = d.blocks.iter().position(|b| matches!(b, Block::Text(l) | Block::Heading(_, l) if same(l))) {
                        d.blocks.remove(at);
                    }
                    let plain = |t: &str| vec![Run { text: t.to_owned(), ..Run::default() }];
                    d.blocks.insert(0, Block::Heading(2, plain(&title)));
                    if let Some(a) = about.filter(|a| !a.notes.trim().is_empty()) {
                        d.blocks.push(Block::Quote(plain(a.notes.trim())));
                    }
                    all.add(d);
                }
                all
            }
        }
        Class::Book => {
            let book = book::epub::read(s.doc.file())?;
            let mut all = Document { title: book.title.clone(), author: book.author.clone(), ..Document::default() };
            for c in &book.chapters {
                let Some(p) = book.parts.iter().find(|p| p.url == c.url) else { continue };
                all.add(page::read(&book::markup::text(&p.bytes), &mut |link| {
                    inside(link).or_else(|| among(&book.parts, "", &book::epub::beside(&c.url, link)))
                }));
            }
            all
        }
        Class::Notebook => {
            let notebook::Export { text: md, pictures, .. } = notebook::export(&s.doc.text()?, false)?;
            let html = markdown(&md, &mut |link| Some(link.into()));
            let folder = s.path.parent().unwrap_or(Path::new("/"));
            page::read(&html, &mut |link| match link.strip_prefix(notebook::PICTURE).and_then(|n| n.parse::<usize>().ok()) {
                Some(n) => pictures.get(n).map(|(ending, bytes)| Picture {
                    mime: kind_of(Path::new(&format!("a.{ending}"))).unwrap_or("image/png").into(),
                    bytes: bytes.clone(),
                }),
                None => inside(link).or_else(|| beside(folder, link)),
            })
        }
        Class::Web => {
            let parts = saved(s)?;
            let folder = s.path.parent().unwrap_or(Path::new("/"));
            let html = match parts.first() {
                Some(p) => book::markup::text(&p.bytes),
                None => s.text()?,
            };
            page::read(&html, &mut |link| {
                inside(link).or_else(|| if parts.is_empty() { beside(folder, link) } else { among(&parts, &parts[0].url, link) })
            })
        }
        Class::Text | Class::Subtitles if crate::code::language(&s.name).is_empty() => {
            let line = |p: &str| Block::Text(vec![Run { text: p.trim_end().to_owned(), ..Run::default() }]);
            let text = s.text()?.replace("\r\n", "\n");
            Document {
                blocks: text.split("\n\n").filter(|p| !p.trim().is_empty()).map(|p| line(p.trim_matches('\n'))).collect(),
                ..Document::default()
            }
        }
        Class::Text | Class::Subtitles => Document { blocks: vec![Block::Code(s.text()?.trim_end().to_owned())], ..Document::default() },
        _ => page::read(&written(s)?, &mut inside),
    };
    if out.title.is_empty() || matches!(s.class, Class::Markdown) {
        out.title = name;
    }
    Ok((out, note))
}

fn laid_out(s: &Source) -> Result<(Paper, String), String> {
    let mut note = String::new();
    let paper = match s.class {
        Class::Word | Class::Slides => {
            let read = office::read(&source(s))?;
            let mut p = Paper { parts: read.parts, css: OFFICE_PRINT.into(), ..Paper::html(String::new()) };
            if s.class == Class::Slides {
                let html = p.parts.first().map(|p| String::from_utf8_lossy(&p.bytes).into_owned()).unwrap_or_default();
                let number =
                    |name: &str| html.split_once(name).and_then(|(_, r)| r[..r.find([';', '}'])?].trim().parse::<f64>().ok()).filter(|n| *n > 0.0);
                let shape = number("{--w:").zip(number("--h:")).map_or(0.5625, |(w, h)| h / w).clamp(0.1, 10.0);
                let height = (SLIDE * shape).round();
                p.slides = Some((SLIDE, height));
                p.css += &format!(
                    "body.slides{{display:block!important;height:auto!important;overflow:visible!important}}nav{{display:none!important}}\
                     .slides main{{height:auto!important;overflow:visible!important}}\
                     main .slide{{width:{SLIDE}px!important;height:{height}px!important;aspect-ratio:auto!important;margin:0!important;box-shadow:none!important;content-visibility:visible!important}}"
                );
            } else if !read.note.is_empty() {
                note = "Pictures and page headers are left out.".into();
            }
            p
        }
        Class::Notebook => {
            let read = notebook::build(&s.doc.text()?, s.path.parent())?;
            Paper { parts: read.parts, css: "html,body{background:#fff!important}.tall{max-height:none!important;overflow:visible!important}.cell{break-inside:auto}.out>*{break-inside:avoid}pre{white-space:pre-wrap!important}".into(), ..Paper::html(String::new()) }
        }
        Class::Web => {
            let parts = saved(s)?;
            let file = parts.is_empty().then(|| s.path.clone());
            Paper { file, parts, ..Paper::html(String::new()) }
        }
        Class::Book => {
            let (d, _) = document(s)?;
            let title =
                format!("<h1>{}</h1>{}", escape(&d.title), if d.author.is_empty() { String::new() } else { format!("<p>{}</p>", escape(&d.author)) });
            let body = title + &d.html_blocks(&d.blocks, &|p| page::data_url(&d.pictures[p].mime, &d.pictures[p].bytes));
            Paper::html(whole(&d.title, "", "", &body))
        }
        _ => Paper::html(written(s)?),
    };
    Ok((paper, note))
}

pub fn make(s: &Source, to: &Place, o: &Options, work: &Work) -> Result<String, String> {
    let id = to.format.id;
    match id {
        "pdf" => {
            let (mut paper, note) = laid_out(s)?;
            if paper.slides.is_none() && s.class != Class::Notebook && paper.file.is_none() && !matches!(s.class, Class::Word) {
                paper.css += "body{max-width:none!important;margin:0!important;padding:0!important;font-size:12px}";
            }
            paper.print(&to.file(), work)?;
            return Ok(note);
        }
        "png" | "jpg" => {
            let (paper, _) = laid_out(s)?;
            let pdf = to.with("pdf");
            paper.print(&pdf, work)?;
            let folder = to.many()?;
            let kind = super::picture_type(id);
            let (count, _) = crate::pdf::make::pictures(
                &fs::read(&pdf).map_err(|e| e.to_string())?,
                kind,
                &folder.join(format!("{} %d.{id}", to.base.replace("%d", "d"))),
                o,
                work,
            )?;
            fs::remove_file(pdf).map_err(|e| e.to_string())?;
            return Ok(format!("{}, each a picture of its own.", crate::view::count(count, "slide")));
        }
        "html" if s.class != Class::Book => {
            let (paper, note) = laid_out(s)?;
            put(&to.file(), page::single(&paper.parts))?;
            return Ok(note);
        }
        "md" if s.class == Class::Notebook => {
            let notebook::Export { mut text, pictures, .. } = notebook::export(&s.doc.text()?, false)?;
            let folder = format!("{}-pictures", to.base);
            for (i, (ending, bytes)) in pictures.iter().enumerate() {
                let name = format!("picture-{}.{ending}", i + 1);
                fs::create_dir_all(to.folder.join(&folder)).map_err(|e| e.to_string())?;
                put(&to.folder.join(&folder).join(&name), bytes)?;
                text = text.replace(&format!("]({}{i})", notebook::PICTURE), &format!("]({folder}/{name})").replace(' ', "%20"));
            }
            put(&to.file(), text)?;
            return Ok(if pictures.is_empty() { String::new() } else { format!("The pictures are in the folder {folder}.") });
        }
        "script" => {
            let script = notebook::export(&s.doc.text()?, true)?;
            put(&to.with(script.ending), script.text)?;
            return Ok(String::new());
        }
        "odt" | "rtf" | "docx" if matches!(&*s.ending, "doc" | "odt" | "rtf") || (s.ending == "docx" && id != "docx") => {
            office::native::rewrite(&s.path, id, &to.file())?;
            return Ok("Pictures and page headers are left out.".into());
        }
        "txt" if s.class == Class::Text => return put(&to.file(), s.text()?).map(|()| String::new()),
        _ => {}
    }
    let (d, mut note) = document(s)?;
    work.check()?;
    match id {
        "md" => {
            let folder = format!("{}-pictures", to.base);
            put(&to.file(), d.markdown(&folder))?;
            if !d.pictures.is_empty() {
                let at = to.folder.join(&folder);
                fs::create_dir_all(&at).map_err(|e| e.to_string())?;
                for (i, p) in d.pictures.iter().enumerate() {
                    put(&at.join(d.picture_name(i)), &p.bytes)?;
                }
                note = format!("{note} The pictures are in the folder {folder}.").trim().to_owned();
            }
        }
        "txt" => put(&to.file(), d.text())?,
        "epub" => put(&to.file(), d.epub(&to.base)?)?,
        "html" => {
            let body = d.html_blocks(&d.blocks, &|p| page::data_url(&d.pictures[p].mime, &d.pictures[p].bytes));
            put(&to.file(), whole(&d.title, "", "", &body))?;
        }
        "docx" => put(&to.file(), d.word()?)?,
        _ => {
            let word = to.with("docx");
            put(&word, d.word()?)?;
            office::native::rewrite(&word, id, &to.file())?;
            fs::remove_file(word).map_err(|e| e.to_string())?;
            if !d.pictures.is_empty() {
                note = "Without pictures.".into();
            }
        }
    }
    Ok(note)
}
