//! PDFs of every build that the editor has to cope with, and what must stay the same in them. PDFKit, or
//! what takes its place elsewhere, draws the pages before and after. `ABP_TRY=folder` keeps the files.

use std::sync::Arc;

use super::draft::Draft;
use super::file::Pdf;
use super::font::FACE;
use super::forms::{Control, Field, Form, look};
use super::marks::{Kind, Look, Mark, corners};
use super::object::Obj;
use super::pages::Picture;
use crate::pdf::{Read, draw};
use crate::viewer::Body;

/// Builds a PDF from the text of its objects, which count from 1.
pub struct Maker {
    objects: Vec<Vec<u8>>,
    pub streams: bool,
}

impl Maker {
    pub fn new(objects: &[&str]) -> Maker {
        Maker { objects: objects.iter().map(|o| o.as_bytes().to_vec()).collect(), streams: false }
    }

    pub fn write(&self) -> Vec<u8> {
        let mut out = b"%PDF-1.5\n%\xe2\xe3\xcf\xd3\n".to_vec();
        let mut at = Vec::new();
        let packed: Vec<bool> = self.objects.iter().map(|o| self.streams && !o.windows(6).any(|w| w == b"stream")).collect();
        for (i, o) in self.objects.iter().enumerate() {
            at.push(out.len());
            if !packed[i] {
                out.extend(format!("{} 0 obj\n", i + 1).bytes().chain(o.iter().copied()).chain(*b"\nendobj\n"));
            }
        }
        let start;
        if self.streams {
            let holder = self.objects.len() + 1;
            let (mut head, mut body) = (String::new(), Vec::new());
            for (i, o) in self.objects.iter().enumerate().filter(|(i, _)| packed[*i]) {
                head += &format!("{} {} ", i + 1, body.len());
                body.extend(o.iter().chain(b" "));
            }
            let z = rune_deflate::compress_zlib(&[head.as_bytes(), &body].concat(), 6);
            at.push(out.len());
            let count = packed.iter().filter(|p| **p).count();
            out.extend(
                format!("{holder} 0 obj\n<</Type/ObjStm/N {count}/First {}/Filter/FlateDecode/Length {}>>stream\n", head.len(), z.len()).bytes(),
            );
            out.extend(z.iter().chain(b"\nendstream\nendobj\n"));
            start = out.len();
            let mut rows = vec![[0, 0, 0, 0, 0]];
            let mut place = 0;
            for (i, at) in at.iter().enumerate() {
                if packed.get(i) == Some(&true) {
                    rows.push([2, 0, 0, holder as u8, place]);
                    place += 1;
                } else {
                    let b = (*at as u32).to_be_bytes();
                    rows.push([1, b[1], b[2], b[3], 0]);
                }
            }
            let b = (start as u32).to_be_bytes();
            rows.push([1, b[1], b[2], b[3], 0]);
            // Packed with a predictor, as most programs do.
            let mut last = [0; 5];
            let mut table = Vec::new();
            for r in &rows {
                table.push(2);
                table.extend((0..5).map(|i| r[i].wrapping_sub(last[i])));
                last = *r;
            }
            let z = rune_deflate::compress_zlib(&table, 6);
            let d = format!(
                "/Type/XRef/Size {}/W[1 3 1]/Root 1 0 R/Filter/FlateDecode/DecodeParms<</Predictor 12/Columns 5>>/Length {}",
                rows.len(),
                z.len()
            );
            out.extend(format!("{} 0 obj\n<<{d}>>stream\n", holder + 1).bytes().chain(z).chain(*b"\nendstream\nendobj\n"));
        } else {
            start = out.len();
            out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", at.len() + 1).bytes());
            at.iter().for_each(|a| out.extend(format!("{a:010} 00000 n \n").bytes()));
            out.extend(format!("trailer\n<</Size {}/Root 1 0 R/Info<</Title(Kept)>>>>\n", at.len() + 1).bytes());
        }
        out.extend(format!("startxref\n{start}\n%%EOF").bytes());
        out
    }
}

fn stream(text: &str) -> String {
    format!("<</Length {}>>\nstream\n{text}\nendstream", text.len())
}

/// Four pages of different sizes in nested nodes, which also hold what the pages have in common.
pub fn four(streams: bool) -> Vec<u8> {
    let page = |n: u8, colour: &str| stream(&format!("{colour} rg 20 20 60 90 re f BT /F1 40 Tf 100 100 Td (Page {n}) Tj ET"));
    let texts = [page(1, "1 0 0"), page(2, "0 0.6 0"), page(3, "0 0 1"), page(4, "0.8 0.5 0")];
    let mut m = Maker::new(&[
        "<</Type/Catalog/Pages 2 0 R/Outlines 13 0 R/PageLabels<</Nums[0<</S/r>>2<</S/D/St 7>>]>>>>",
        "<</Type/Pages/Kids[3 0 R 4 0 R]/Count 4/MediaBox[0 0 300 400]/Resources<</Font<</F1 12 0 R>>>>>>",
        "<</Type/Pages/Parent 2 0 R/Kids[5 0 R 6 0 R]/Count 2/Rotate 90>>",
        "<</Type/Pages/Parent 2 0 R/Kids[7 0 R]/Count 2>>",
        "<</Type/Page/Parent 3 0 R/Contents 8 0 R/Annots[<</Type/Annot/Subtype/Link/Rect[20 20 80 110]/Border[0 0 0]/Dest[15 0 R/Fit]>>]>>",
        "<</Type/Page/Parent 3 0 R/Contents 9 0 R/Rotate 0/CropBox[10 10 290 200]>>",
        "<</Type/Pages/Parent 4 0 R/Kids[15 0 R 16 0 R]/Count 2/MediaBox[-50 -50 350 250]>>",
        &texts[0],
        &texts[1],
        &texts[2],
        &texts[3],
        "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>",
        "<</Type/Outlines/First 14 0 R/Last 14 0 R/Count 1>>",
        "<</Title(Third)/Parent 13 0 R/Dest[15 0 R/Fit]>>",
        "<</Type/Page/Parent 7 0 R/Contents 10 0 R>>",
        "<</Type/Page/Parent 7 0 R/Contents 11 0 R/Rotate 270>>",
    ]);
    m.streams = streams;
    m.write()
}

pub fn draft(bytes: &[u8]) -> Draft {
    Draft::new(Arc::new(Pdf::open(bytes.into()).unwrap())).unwrap()
}

/// Writes a draft, and checks and keeps what comes out.
pub fn written(d: &Draft, name: &str) -> Vec<u8> {
    let bytes = d.write().unwrap();
    d.verify(&bytes).unwrap();
    keep(name, &bytes);
    bytes
}

pub fn keep(name: &str, bytes: &[u8]) {
    if let Some(to) = std::env::var_os("ABP_TRY") {
        std::fs::write(std::path::Path::new(&to).join(name), bytes).unwrap();
    }
}

/// The pages as they are shown, at half their size.
pub fn pictures(bytes: &[u8]) -> Vec<(u32, u32, Vec<u8>)> {
    let (read, count) = Read::new(bytes).unwrap();
    let d = draft(bytes);
    assert_eq!(count, d.pages.len());
    let size = |i| d.size(i).map(|s| (s / 2.0).round() as u32);
    (0..count).map(|i| (size(i)[0], size(i)[1], draw(&read, i, size(i)[0], size(i)[1]).unwrap())).collect()
}

#[test]
fn pages_move_and_look_the_same() {
    for streams in [false, true] {
        let old = four(streams);
        let before = pictures(&old);
        let mut d = draft(&old);
        assert_eq!(d.write().unwrap(), old);
        assert_eq!((0..4).map(|i| d.size(i)).collect::<Vec<_>>(), [[400.0, 300.0], [280.0, 190.0], [400.0, 300.0], [300.0, 400.0]]);
        assert_eq!(d.move_pages(&[0, 2], 4), 2..4);
        let new = written(&d, "moved.pdf");
        let after = pictures(&new);
        assert_eq!([&after[0], &after[1], &after[2], &after[3]], [&before[1], &before[3], &before[0], &before[2]]);
        // The labels go with their pages: i, ii, 7 and 8 before.
        let back = draft(&new);
        let labels = back.dict_of(&back.root(), "PageLabels");
        let starts: Vec<_> =
            back.list_of(&labels, "Nums").chunks(2).map(|c| (c[0].int().unwrap(), c[1].dict().unwrap().get("St").unwrap().int().unwrap())).collect();
        assert_eq!(starts, [(0, 2), (1, 8), (2, 1), (3, 7)]);
        assert!(back.root().has("Outlines"));
        // The same again, on a file that has an update already.
        let mut d = back;
        d.move_pages(&[2, 0], 0);
        d.delete_pages(&[3]);
        assert_eq!(pictures(&written(&d, "twice.pdf")).len(), 3);
    }
}

#[test]
fn pages_turn_copy_and_go() {
    let old = four(true);
    let before = pictures(&old);
    let mut d = draft(&old);
    d.turn_pages(&[1], 1);
    d.turn_pages(&[0], 3);
    d.duplicate_pages(&[2, 3]).unwrap();
    assert_eq!(d.pages.len(), 6);
    d.delete_pages(&[3]);
    let after = pictures(&written(&d, "turned.pdf"));
    assert_eq!((after[0].0, after[0].1, after[1].0, after[1].1), (150, 200, 95, 140));
    assert_eq!([&after[2], &after[3], &after[4]], [&before[2], &before[3], &before[3]]);
    d.turn_pages(&[1], 3);
    d.turn_pages(&[0], 1);
    assert_eq!(pictures(&d.write().unwrap())[..2], before[..2]);
}

#[test]
fn pages_come_and_leave() {
    let (one, two) = (four(false), four(true));
    let before = pictures(&one);
    let mut d = draft(&one);
    d.insert_pages(&draft(&two), &[0, 2], 1).unwrap();
    let rgba: Vec<u8> = (0..60 * 40).flat_map(|i| [(i % 60 * 4) as u8, 80, 160, if i % 60 < 30 { 255 } else { 100 }]).collect();
    d.insert_picture(&Picture::rgba([60, 40], &rgba), 6);
    let new = written(&d, "inserted.pdf");
    let after = pictures(&new);
    assert_eq!([&after[0], &after[1], &after[2], &after[3], &after[5]], [&before[0], &before[0], &before[2], &before[1], &before[3]]);
    assert_eq!((after[6].0, after[6].1), (150, 100));
    let few = draft(&new).extract(&[5, 1]).unwrap();
    keep("few.pdf", &few);
    let shown = pictures(&few);
    assert_eq!([&shown[0], &shown[1]], [&before[3], &before[0]]);
    assert!(few.len() < 3000, "{}", few.len());
    let back = draft(&few);
    assert_eq!(back.dict_of(&back.pdf.trailer, "Info").get("Title"), Some(&Obj::Text(b"Kept".into())));
    // What was added and deleted again is not written.
    let mut d = draft(&one);
    let size = d.write().unwrap().len();
    d.insert_pages(&draft(&two), &[0], 0).unwrap();
    d.delete_pages(&[0]);
    assert_eq!(d.write().unwrap().len(), size);
}

#[test]
fn damaged_files_are_refused() {
    for streams in [false, true] {
        let good = four(streams);
        let open = |b: &[u8]| Pdf::open(b.into()).and_then(|p| Draft::new(Arc::new(p)));
        assert!(open(&good).is_ok());
        for cut in (0..good.len()).step_by(37) {
            assert!(open(&good[..cut]).is_err());
        }
        // Whatever a byte becomes, it ends, and what can be opened can be written or says why not.
        for at in (0..good.len()).step_by(3) {
            let mut bad = good.clone();
            bad[at] ^= 0x15;
            if let Ok(mut d) = open(&bad) {
                d.move_pages(&[0], d.pages.len());
                if let Ok(new) = d.write() {
                    let _ = d.verify(&new);
                }
                let _ = d.extract(&[0]);
            }
        }
        let tail = format!("startxref\n{}", good.len() * 2);
        assert!(open(&[&good[..], tail.as_bytes()].concat()).is_err());
    }
    // A tree of pages that leads back to itself.
    let looped = Maker::new(&["<</Type/Catalog/Pages 2 0 R>>", "<</Type/Pages/Kids[2 0 R]/Count 1>>"]).write();
    assert!(Pdf::open(looped.into()).unwrap().pages().is_none());
}

#[test]
fn something_before_the_pdf_is_fine() {
    let old = [&b"From a mail\r\n"[..], &four(false)].concat();
    let mut d = draft(&old);
    d.move_pages(&[3], 0);
    assert_eq!(pictures(&written(&d, "before.pdf")).len(), 4);
}

#[test]
fn a_jpeg_goes_in_as_it_is() {
    let jpeg = include_bytes!("dot.jpg");
    let mut d = draft(&four(false));
    d.insert_picture(&Picture::jpeg(jpeg).unwrap(), 0);
    let new = written(&d, "jpeg.pdf");
    assert!(new.windows(jpeg.len()).any(|w| w == &jpeg[..]));
    assert!(pictures(&new)[0].2.chunks(4).any(|p| p[0] != p[1]));
    assert!(Picture::jpeg(&jpeg[..20]).is_none() && Picture::jpeg(b"\x89PNG").is_none());
}

/// `ABP_TRY=list` moves a page of each PDF in a list of paths and compares the pages before and after. Nothing is written.
#[test]
#[ignore = "a tool, not a test"]
fn try_files() {
    for (i, name) in std::fs::read_to_string(std::env::var("ABP_TRY").unwrap()).unwrap().lines().enumerate() {
        let Ok(old) = std::fs::read(name) else { continue };
        let said = match Pdf::open(old.clone().into()).and_then(|p| Draft::new(Arc::new(p))) {
            Err(e) => e,
            Ok(mut d) => {
                let count = d.pages.len();
                d.move_pages(&[count - 1], 0);
                let new = d.write().and_then(|new| d.verify(&new).map(|()| new));
                match new {
                    Err(e) => e,
                    Ok(new) => {
                        let (Some((a, n)), Some((b, m))) = (Read::new(&old), Read::new(&new)) else { continue };
                        assert_eq!((n, m), (count, count), "{name}");
                        let page = |r: &Read, i: usize| draw(r, i, 200, 260).unwrap();
                        let same = (0..count.min(12)).filter(|i| page(&a, *i) == page(&b, (i + 1) % count)).count();
                        format!("{count} pages, {same} of {} the same, {} more bytes", count.min(12), new.len() - old.len())
                    }
                }
            }
        };
        println!("{i}: {said}");
    }
}

const RED: [f64; 3] = [0.784, 0.063, 0.18];

/// Draws a page large and keeps it as a picture for a person to look at.
fn look_at(bytes: &[u8], page: usize, name: &str) -> impl Fn(f64, f64) -> [u8; 3] + use<> {
    let (read, _) = Read::new(bytes).unwrap();
    let [w, h] = draft(bytes).size(page).map(|s| (s * 2.0).round() as u32);
    let rgba = draw(&read, page, w, h).unwrap();
    keep(name, &rune::image::encode_png_rgba8(w, h, &rgba).unwrap());
    move |x, y| {
        let at = ((y * 2.0) as usize * w as usize + (x * 2.0) as usize) * 4;
        [rgba[at], rgba[at + 1], rgba[at + 2]]
    }
}

#[test]
fn marks_show_where_they_were_put_however_the_page_is_turned() {
    let old = four(true);
    let mut d = draft(&old);
    d.turn_pages(&[3], 1);
    let before = pictures(&d.write().unwrap());
    for page in 0..4 {
        d.mark_text(page, Kind::Highlight, &[[30.0, 30.0, 100.0, 14.0], [30.0, 46.0, 60.0, 14.0]], ([1.0, 0.83, 0.0], 1.0));
        d.mark_text(page, Kind::Underline, &[[150.0, 30.0, 60.0, 14.0]], (RED, 1.0));
        d.mark_text(page, Kind::Strike, &[[150.0, 50.0, 60.0, 14.0]], (RED, 1.0));
        d.add_note(page, [200.0, 80.0], "Şey: a note", [1.0, 0.83, 0.0]);
        d.add_look(page, &Look::new(Kind::Text, &[[30.0, 70.0]], 14.0, RED), "Merhaba İğne\nπ and Ж");
        d.add_look(page, &Look::new(Kind::Ink, &[[30.0, 130.0], [50.0, 120.0], [70.0, 140.0], [100.0, 125.0]], 3.0, RED), "");
        d.add_look(page, &Look::new(Kind::Box, &corners([120.0, 110.0, 60.0, 30.0]), 2.0, RED), "");
        d.add_look(page, &Look::new(Kind::Arrow, &[[30.0, 150.0], [100.0, 170.0]], 2.0, RED), "");
        let rgba = [255, 0, 0, 255, 0, 0, 255, 255, 0, 0, 0, 0, 0, 255, 0, 255];
        d.add_picture(page, [200.0, 120.0, 40.0, 40.0], &Picture::rgba([2, 2], &rgba), "Signature");
    }
    let new = written(&d, "marks.pdf");
    let back = draft(&new);
    for page in 0..4 {
        let at = look_at(&new, page, &format!("marks-{page}.png"));
        assert_eq!(at(120.0, 37.0), [255, 212, 0], "page {page}");
        assert!(at(120.0, 53.0) != [255, 212, 0]);
        assert_eq!(at(120.0, 125.0 - 14.5)[1], 16);
        assert_eq!([at(205.0, 125.0), at(235.0, 125.0), at(235.0, 155.0)], [[255, 0, 0], [0, 0, 255], [0, 255, 0]]);
        let marks = back.marks(page);
        assert_eq!(marks.iter().map(|m| m.kind).collect::<Vec<_>>(), {
            use Kind::*;
            [Highlight, Underline, Strike, Note, Text, Ink, Box, Arrow, Picture]
        });
        assert_eq!((&*marks[3].text, &*marks[4].text), ("Şey: a note", "Merhaba İğne\nπ and Ж"));
        assert!(marks[3].area.iter().zip([200.0, 80.0, 24.0, 24.0]).all(|(a, b)| (a - b).abs() < 0.01));
    }
    // Moved, changed and removed again in the file that was written.
    let mut d = back;
    for page in 0..4 {
        d.move_mark(page, d.marks(page)[8].index, [-10.0, 20.0]);
        d.move_mark(page, d.marks(page)[5].index, [5.0, 5.0]);
        let text = d.marks(page)[4].clone();
        d.reword(page, &text, "Other");
    }
    let moved = written(&d, "marks-moved.pdf");
    for page in 0..4 {
        let at = look_at(&moved, page, &format!("moved-{page}.png"));
        assert_eq!([at(195.0, 145.0), at(225.0, 145.0)], [[255, 0, 0], [0, 0, 255]]);
    }
    for page in 0..4 {
        while let Some(m) = d.marks(page).first() {
            d.remove_mark(page, m.index);
        }
        assert_eq!(d.annotations(page).len(), usize::from(page == 0));
    }
    assert_eq!(pictures(&d.write().unwrap()), before);
}

/// A form with each kind of field. The radio buttons are kids of one field, and the text is on both pages.
pub fn form(streams: bool) -> Vec<u8> {
    let box_ = |on: &str| format!("/AP<</N<</{on} 20 0 R/Off 21 0 R>>>>/AS/Off/MK<</BC[0]>>");
    let mut objects: Vec<String> = [
        "<</Type/Catalog/Pages 2 0 R/AcroForm<</Fields[5 0 R 7 0 R 8 0 R 11 0 R 12 0 R 13 0 R 14 0 R 15 0 R 16 0 R]/DA(/Helv 0 Tf 0 0 0.5 rg)/DR<</Font<</Helv 19 0 R>>>>>>>>",
        "<</Type/Pages/Kids[3 0 R 4 0 R]/Count 2/MediaBox[0 0 400 300]>>",
        "<</Type/Page/Parent 2 0 R/Annots[6 0 R 7 0 R 9 0 R 10 0 R 11 0 R 12 0 R 13 0 R 14 0 R 15 0 R 16 0 R]>>",
        "<</Type/Page/Parent 2 0 R/Rotate 90/Annots[17 0 R]>>",
        "<</FT/Tx/T(name)/TU(Full name)/Kids[6 0 R 17 0 R]>>",
        "<</Type/Annot/Subtype/Widget/Parent 5 0 R/Rect[20 250 180 270]/MK<</BC[0]/BG[0.95 0.95 1]>>>>",
    ]
    .map(str::to_owned)
    .to_vec();
    objects.push(format!("<</Subtype/Widget/FT/Btn/T(agree)/Rect[200 250 220 270]{}>>", box_("Ja")));
    objects.push("<</FT/Btn/Ff 49152/T(size)/V/Off/Kids[9 0 R 10 0 R]>>".into());
    objects.push(format!("<</Subtype/Widget/Parent 8 0 R/Rect[240 250 260 270]{}>>", box_("S")));
    objects.push(format!("<</Subtype/Widget/Parent 8 0 R/Rect[270 250 290 270]{}>>", box_("L")));
    objects.extend(
        [
            "<</Subtype/Widget/FT/Tx/Ff 4096/T(story)/Rect[20 150 180 230]/DA(/Helv 11 Tf 1 0 0 rg)/MK<</BC[0]>>>>",
            "<</Subtype/Widget/FT/Tx/Ff 16777216/MaxLen 6/T(code)/Rect[200 200 320 225]/MK<</BC[0]>>>>",
            "<</Subtype/Widget/FT/Ch/Ff 131072/T(land)/Opt[[(tr)(T\\374rkiye)][(jp)(Japan)]]/V(jp)/Rect[200 160 320 180]/MK<</BC[0]>>>>",
            "<</Subtype/Widget/FT/Ch/Ff 2097152/T(days)/Opt[(Mon)(Tue)(Wed)(Thu)]/Rect[20 60 120 130]/MK<</BC[0]>>>>",
            "<</Subtype/Widget/FT/Tx/Ff 1/T(fixed)/V(Same)/Rect[200 120 320 140]>>",
            "<</Subtype/Widget/FT/Sig/T(sign)/Rect[200 60 320 100]>>",
            "<</Type/Annot/Subtype/Widget/Parent 5 0 R/Rect[20 250 40 100]/MK<</R 90/BC[0]>>>>",
            "null",
            "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>",
        ]
        .map(str::to_owned),
    );
    let head = "/Type/XObject/Subtype/Form/BBox[0 0 20 20]/Resources<<>>";
    objects.push(format!("<<{head}/Length 23>>\nstream\n0 0.6 0 rg 4 4 12 12 re f\nendstream").replace("/Length 23", "/Length 25"));
    objects.push(format!("<<{head}/Length 0>>\nstream\n\nendstream"));
    let mut m = Maker::new(&objects.iter().map(|o| &**o).collect::<Vec<_>>());
    m.streams = streams;
    m.write()
}

fn field(d: &Draft, page: usize, label: &str) -> Field {
    d.fields(page).into_iter().find(|f| f.label == label).unwrap()
}

#[test]
fn forms_are_filled_in() {
    for streams in [false, true] {
        let old = form(streams);
        let mut d = draft(&old);
        assert_eq!(d.form(), Form { any: true, ..Form::default() });
        d.fill(&field(&d, 0, "Full name"), "Işıl Öğüt");
        d.fill(&field(&d, 0, "story"), "Once upon a time there was a long line.\nAnd another");
        d.fill(&field(&d, 0, "code"), "AB12");
        d.check(&field(&d, 0, "agree"));
        let sizes: Vec<Field> = d.fields(0).into_iter().filter(|f| f.label == "size").collect();
        d.check(&sizes[0]);
        d.check(&sizes[1]);
        d.choose(&field(&d, 0, "land"), &[0]);
        d.choose(&field(&d, 0, "days"), &[1, 3]);
        assert!(field(&d, 0, "fixed").locked && field(&d, 0, "sign").control == Control::Other);
        let new = written(&d, "form.pdf");
        let _ = look_at(&new, 0, "form-shown.png");
        let own = as_pictures(&new);
        let at = look_at(&own, 0, "form-0.png");
        let _ = look_at(&own, 1, "form-1.png");
        assert_eq!([at(210.0, 40.0), at(250.0, 40.0), at(280.0, 40.0)], [[0, 153, 0], [255, 255, 255], [0, 153, 0]]);
        let back = draft(&new);
        assert_eq!((&*field(&back, 0, "Full name").value, &*field(&back, 1, "Full name").value), ("Işıl Öğüt", "Işıl Öğüt"));
        assert_eq!((&*field(&back, 0, "land").value, &*field(&back, 0, "days").value), ("Türkiye", "Tue, Thu"));
        #[cfg(target_os = "macos")]
        assert_eq!(macos_values(&new), ["Işıl Öğüt", "Once upon a time there was a long line.\nAnd another", "AB12", "Türkiye"]);
        // A second click turns a box off, but not a radio button.
        d.check(&field(&d, 0, "agree"));
        d.check(&d.fields(0).into_iter().rfind(|f| f.label == "size").unwrap());
        let on: Vec<bool> = d.fields(0).iter().filter_map(|f| if let Control::Check { on, .. } = f.control { Some(on) } else { None }).collect();
        assert_eq!(on, [false, false, true]);
    }
}

/// macOS draws fields its own way. As pictures it shows them as they are in the file.
fn as_pictures(bytes: &[u8]) -> Vec<u8> {
    let mut d = draft(bytes);
    for page in 0..d.pages.len() {
        for i in 0..d.annotations(page).len() {
            let shown = d.at(&d.annotations(page)[i]).dict().and_then(|m| {
                let look = d.dict_of(m, "AP").get("N").cloned()?;
                let state = d.of(m, "AS");
                state.as_name().and_then(|s| d.at(&look).dict()?.get(std::str::from_utf8(s).ok()?).cloned()).or(Some(look))
            });
            d.edit_mark(page, i, |m| {
                m.set("Subtype", Obj::name("Stamp"));
                m.remove("AS");
                if let Some(o) = shown {
                    m.set("AP", Obj::Dict(super::object::Dict::default().with("N", o)));
                }
            });
        }
    }
    d.write().unwrap()
}

/// The values of the text fields and menus of the first page, as macOS reads them.
#[cfg(target_os = "macos")]
fn macos_values(bytes: &[u8]) -> Vec<String> {
    crate::pdf::values(&Read::new(bytes).unwrap().0, 0)
}

#[test]
fn fields_follow_their_pages() {
    let old = form(true);
    let mut d = draft(&old);
    d.duplicate_pages(&[0]).unwrap();
    d.fill(&field(&d, 1, "Full name"), "Copy");
    assert_eq!((&*field(&d, 0, "Full name").value, &*field(&d, 1, "Full name").value), ("", "Copy"));
    let count = |d: &Draft| d.list_of(&d.dict_of(&d.root(), "AcroForm"), "Fields").len();
    assert_eq!(count(&d), 18);
    d.delete_pages(&[0]);
    let back = draft(&written(&d, "form-copy.pdf"));
    // The name is on the page that is left, too.
    assert_eq!(count(&back), 10);
    let few = draft(&back.extract(&[0]).unwrap());
    assert_eq!((count(&few), &*field(&few, 0, "Full name").value), (9, "Copy"));
    let mut into = draft(&four(false));
    into.insert_pages(&back, &[0, 1], 2).unwrap();
    let new = written(&into, "form-into.pdf");
    let _ = look_at(&new, 2, "form-into.png");
    assert_eq!(count(&draft(&new)), 10);
}

#[test]
fn signed_and_xfa_forms_are_known() {
    let with = |form: &str| {
        let root = format!("<</Type/Catalog/Pages 2 0 R/AcroForm<<{form}>>>>");
        let m =
            Maker::new(&[&root, "<</Type/Pages/Kids[3 0 R]/Count 1>>", "<</Type/Page/Parent 2 0 R>>", "<</FT/Sig/T(s)/V<</Type/Sig/Contents(x)>>>>"]);
        draft(&m.write()).form()
    };
    assert!(with("/SigFlags 3/Fields[4 0 R]").signed && with("/Fields[<</T(a)/Kids[4 0 R]>>]").signed);
    assert!(!with("/SigFlags 1/Fields[]").signed);
    assert!(with("/XFA(x)/Fields[]").xfa && with("/CO[4 0 R]").counts);
}

#[test]
fn the_look_of_a_field_is_read() {
    assert_eq!(look(b"/Helv 12 Tf 0 0 1 rg"), (12.0, [0.0, 0.0, 1.0]));
    assert_eq!(look(b"0.5 g /F(1 0 Tf"), (0.0, [0.5; 3]));
    assert_eq!(look(b"0 1 1 0 k /A 9.5 Tf ))"), (9.5, [1.0, 0.0, 0.0]));
}

#[test]
fn text_is_broken_into_lines() {
    let wide = FACE.wide("one two");
    assert_eq!(FACE.lines("one two three\n\nfourfourfour", wide), ["one two ", "three", "", "fourfou", "rfour"]);
    assert_eq!(FACE.missing("aŞ日").into_iter().collect::<String>(), "日");
}

fn editor(name: &str, bytes: &[u8]) -> (std::path::PathBuf, Box<dyn Body>) {
    let path = std::env::temp_dir().join(format!("abplus-pdf-{}-{name}", std::process::id()));
    std::fs::write(&path, bytes).unwrap();
    let doc = crate::core::Doc::open(crate::core::Bytes::read(&path).unwrap(), name, 0, crate::core::Mode::Hex).unwrap();
    let make = super::prepare(crate::viewer::Source { path: path.clone(), name: name.into(), doc }).unwrap();
    (path, make(Arc::new(|| {})))
}

fn inside(body: &mut Box<dyn Body>) -> &mut super::Editor {
    (body.as_mut() as &mut dyn std::any::Any).downcast_mut().unwrap()
}

#[test]
fn edits_are_undone_and_saved() {
    let first = four(false);
    let (path, mut body) = editor("steps.pdf", &first);
    assert!(!body.unsaved());
    let e = inside(&mut body);
    e.change(|d| d.add_note(0, [10.0, 10.0], "Hello", [1.0, 0.0, 0.0]));
    e.change(|d| d.delete_pages(&[1]));
    assert_eq!(e.draft.pages.len(), 3);
    e.undo();
    assert_eq!((e.draft.pages.len(), e.draft.marks(0).len()), (4, 1));
    e.undo();
    assert!(!e.unsaved());
    e.redo();
    assert!(e.unsaved());
    let done = e.save().unwrap()(false.into()).ok().unwrap();
    e.saved(done);
    assert!(!e.unsaved());
    let now = std::fs::read(&path).unwrap();
    assert!(now.starts_with(&first) && now.len() > first.len());
    assert_eq!(draft(&now).marks(0).len(), 1);
    // Undoing what was saved is an edit too, and gives the first file back byte for byte.
    e.undo();
    assert!(e.unsaved());
    let done = e.save().unwrap()(false.into()).ok().unwrap();
    e.saved(done);
    assert!(std::fs::read(&path).unwrap() == first);
    // Another program's changes are not written over.
    e.redo();
    std::fs::write(&path, b"%PDF-1.4 something else").unwrap();
    assert!(e.save().unwrap()(false.into()).is_err());
    assert!(std::fs::read(&path).unwrap().ends_with(b"something else"));
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_signed_file_is_saved_only_after_a_yes() {
    let root = "<</Type/Catalog/Pages 2 0 R/AcroForm<</SigFlags 3/Fields[4 0 R]>>>>";
    let page = "<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]>>";
    let m = Maker::new(&[root, "<</Type/Pages/Kids[3 0 R]/Count 1>>", page, "<</FT/Sig/T(s)/V<</Type/Sig/Contents(x)>>>>"]);
    let (path, mut body) = editor("signed.pdf", &m.write());
    let e = inside(&mut body);
    // Without changes there is nothing to ask.
    assert!(e.save().is_some() && !e.asks());
    e.change(|d| d.turn_pages(&[0], 1));
    assert!(e.save().is_none() && e.asks());
    (e.asks, e.agreed) = (false, true);
    assert!(e.save().unwrap()(false.into()).is_ok());
    std::fs::remove_file(path).unwrap();
}

/// One of each kind that is drawn with a line, on a page of 300 by 400.
pub fn drawn_marks() -> Draft {
    let mut d = draft(&four(false));
    let yellow = [1.0, 0.83, 0.0];
    let looks = [
        Look::new(Kind::Ink, &[[30.0, 130.0], [50.0, 120.0], [70.0, 140.0], [100.0, 125.0]], 3.0, RED),
        Look::new(Kind::Marker, &[[100.0, 285.0], [170.0, 285.0], [240.0, 283.0]], 18.0, yellow),
        Look::new(Kind::Line, &[[30.0, 150.0], [100.0, 170.0]], 2.0, RED),
        Look::new(Kind::Arrow, &[[30.0, 180.0], [100.0, 200.0]], 2.0, RED),
        Look::new(Kind::Box, &corners([120.0, 110.0, 60.0, 30.0]), 2.0, RED),
        Look::new(Kind::Ellipse, &corners([200.0, 110.0, 60.0, 30.0]), 2.0, RED),
    ];
    looks.iter().for_each(|l| d.add_look(3, l, ""));
    d.add_look(3, &Look::new(Kind::Text, &[[30.0, 70.0]], 14.0, RED), "Written");
    d
}

fn near(a: &Look, b: &Look) -> bool {
    let points = |l: &Look| l.lines.concat().concat();
    let (p, q) = (points(a), points(b));
    let same = |a: f64, b: f64| (a - b).abs() < 0.01;
    let colours = a.colour.iter().zip(b.colour).all(|(a, b)| same(*a, b));
    a.kind == b.kind && same(a.width, b.width) && colours && p.len() == q.len() && p.iter().zip(q).all(|(a, b)| same(*a, b))
}

#[test]
fn marks_are_read_as_they_were_drawn_and_drawn_again() {
    for turn in 0..4 {
        let mut d = drawn_marks();
        d.turn_pages(&[3], turn);
        let before = d.marks(3);
        let mut back = draft(&written(&d, "drawn.pdf"));
        let marks = back.marks(3);
        let kinds = [Kind::Ink, Kind::Marker, Kind::Line, Kind::Arrow, Kind::Box, Kind::Ellipse, Kind::Text];
        assert_eq!(marks.iter().map(|m| m.kind).collect::<Vec<_>>(), kinds);
        for (a, b) in before.iter().zip(&marks) {
            if a.kind == Kind::Text && turn > 0 {
                // It lies on its side now, and drawn again it would stand up.
                assert!(a.look.is_none() && b.look.is_none());
                continue;
            }
            let same = a.look.as_ref().zip(b.look.as_ref()).is_some_and(|(a, b)| near(a, b));
            assert!(same, "{turn}: {a:?} {b:?}");
        }
        // The same look again changes no pixel, and another one all of its own.
        let shown = pictures(&back.write().unwrap());
        let marks: Vec<_> = marks.into_iter().filter(|m| m.look.is_some()).collect();
        for m in &marks {
            back.reshape(3, m.index, m.look.as_ref().unwrap(), &m.text);
        }
        assert_eq!(pictures(&back.write().unwrap()), shown);
        for m in &marks {
            let look = m.look.clone().unwrap();
            let [x, y, w, h] = look.frame();
            let to = Look { colour: [0.0, 0.0, 1.0], width: look.width * 1.5, ..look.fitted([x, y, w, h], [x + 5.0, y, w * 1.2, h]) };
            back.reshape(3, m.index, &to, &m.text);
            let now = back.marks(3)[m.index].look.clone().unwrap();
            assert!((now.width - to.width).abs() < 0.01 && now.colour == to.colour && (now.frame()[0] - x - 5.0).abs() < 0.01, "{now:?}");
        }
        assert!(pictures(&written(&back, "redrawn.pdf"))[3] != shown[3]);
    }
}

/// A page with one mark, from the text of its dictionary.
fn with_mark(more: &str) -> Vec<Mark> {
    let page = format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]/Annots[<</Type/Annot/Rect[20 20 120 80]{more}>>]>>");
    draft(&Maker::new(&["<</Type/Catalog/Pages 2 0 R>>", "<</Type/Pages/Kids[3 0 R]/Count 1>>", &page]).write()).marks(0)
}

#[test]
fn marks_of_other_programs_are_only_drawn_again_when_nothing_is_lost() {
    let look = |more: &str| with_mark(more)[0].look.clone();
    let boxed = look("/Subtype/Square/C[1 0 0]/IC[0 1 0]/BS<</W 4/S/S>>/RD[1 2 3 4]").unwrap();
    assert_eq!((boxed.width, boxed.fill, boxed.frame()), (4.0, Some([0.0, 1.0, 0.0]), [23.0, 124.0, 92.0, 50.0]));
    assert!(look("/Subtype/Circle/C[0.5]").is_some());
    assert_eq!(look("/Subtype/Line/C[1 0 0]/L[20 20 120 80]/LE[/OpenArrow/None]").unwrap().lines, [[[120.0, 120.0], [20.0, 180.0]]]);
    assert_eq!(with_mark("/Subtype/Ink/IT/InkHighlight/C[1 1 0]/InkList[[20 20 120 80]]")[0].kind, Kind::Marker);
    for other in [
        "/Subtype/Square/C[1 0 0]/BS<</W 2/S/D/D[3]>>",
        "/Subtype/Square/C[1 0 0]/Border[0 0 1[3 3]]",
        "/Subtype/Square/C[1 0 0]/BE<</S/C/I 1>>",
        "/Subtype/Square/IC[1 0 0]",
        "/Subtype/Square/C[1 0 0]/BS<</W 90>>",
        "/Subtype/Line/C[1 0 0]/L[20 20 120 80]/LE[/None/Diamond]",
        "/Subtype/Line/C[1 0 0]/L[20 20 120 80]/Cap true",
        "/Subtype/Line/C[1 0 0]/L[20 20 120]",
        "/Subtype/Ink/C[1 0 0]/InkList[]",
        "/Subtype/Ink/C[1 0 0]/InkList[[1 (a)]]",
        "/Subtype/Highlight/C[1 1 0]/QuadPoints[20 80 120 90 20 20 120 30]",
        "/Subtype/FreeText/DA(/Helv 12 Tf 0 g)/Contents(A line that this program would not break here)",
        "/Subtype/Polygon/C[1 0 0]/Vertices[20 20 120 80 50 50]",
    ] {
        let marks = with_mark(other);
        assert!(marks[0].free && marks[0].look.is_none(), "{other}");
    }
}

#[test]
fn a_mark_can_be_copied_and_many_removed() {
    let mut d = drawn_marks();
    d.duplicate_mark(3, 4, [16.0, 16.0]);
    let marks = d.marks(3);
    let (from, to) = (marks[4].look.as_ref().unwrap().frame(), marks[7].look.as_ref().unwrap().frame());
    assert!((to[0] - from[0] - 16.0).abs() < 0.01 && (to[1] - from[1] - 16.0).abs() < 0.01 && marks[7].kind == Kind::Box);
    d.remove_marks(3, &[0, 2, 7]);
    assert_eq!(d.marks(3).iter().map(|m| m.kind).collect::<Vec<_>>(), [Kind::Marker, Kind::Arrow, Kind::Box, Kind::Ellipse, Kind::Text]);
}

#[test]
fn the_bar_changes_the_mark_in_use_or_the_next_one() {
    use crate::edit::tools::{COLOURS, Ink, Marks, SIZE, Tool};
    let (path, mut body) = editor("bar.pdf", &drawn_marks().write().unwrap());
    let e = inside(&mut body);
    e.take(Tool::Highlighter);
    assert_eq!(e.current().ink, Ink::solid(COLOURS[3].1));
    e.ink(Ink::solid(COLOURS[5].1));
    e.take(Tool::Pen);
    assert_eq!((e.current().ink, e.current().size), (Ink::solid(COLOURS[0].1), SIZE));
    e.picked = Some((3, 4));
    // A slider that is dragged is one step to undo.
    for size in [5.0, 6.0, 7.0] {
        e.size(size);
    }
    let half = Ink { rgb: COLOURS[4].1, alpha: 0.5 };
    e.ink(half);
    assert_eq!((e.past.len(), e.current().size.round(), e.current().ink), (1, 7.0, half));
    assert!((e.draft.marks(3)[4].look.as_ref().unwrap().width - 2.1).abs() < 0.01);
    e.nudge([1.0, 0.0]);
    e.nudge([1.0, 0.0]);
    assert_eq!(e.past.len(), 2);
    e.undo();
    e.undo();
    assert!(!e.unsaved());
    assert_eq!(e.current().size, SIZE);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_picture_goes_where_it_was_asked_for() {
    let (path, mut body) = editor("picture.pdf", &four(false));
    let e = inside(&mut body);
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/dot.png");
    e.place_picture(file, 3, [100.0, 100.0]);
    while e.task.is_some() {
        e.take_made();
    }
    let marks = e.draft.marks(3);
    let [x, y, w, h] = marks[0].area;
    assert!(marks[0].kind == Kind::Picture && marks[0].text.is_empty() && e.picked == Some((3, 0)));
    assert!((x + w / 2.0 - 100.0).abs() < 0.01 && (y + h / 2.0 - 100.0).abs() < 0.01, "{:?}", marks[0].area);
    e.place_picture(path.clone(), 3, [100.0, 100.0]);
    while e.task.is_some() {
        e.take_made();
    }
    assert!(e.said.as_ref().is_some_and(|s| s.1.contains("can't read")) && e.draft.marks(3).len() == 1);
    std::fs::remove_file(path).unwrap();
}

#[test]
#[cfg(target_os = "macos")]
fn text_on_a_scanned_page_is_found() {
    let (path, mut body) = editor("scan.pdf", include_bytes!("../../../samples/scan.pdf"));
    let e = inside(&mut body);
    // The first call asks for it.
    assert!(e.text_at(0, [0.0; 2]).is_none());
    let from = std::time::Instant::now();
    // Loading Vision for the first time can take longer when the whole suite runs together.
    while e.worker.is_busy() {
        assert!(from.elapsed().as_secs() < 90, "Timed out waiting for scanned page recognition");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    if let Some(why) = e.worker.recognition_error() {
        panic!("Scanned page recognition failed: {why}");
    }
    let all = e.paragraphs(0);
    let first = all.first().and_then(|block| block.first()).expect("Recognition finished without finding text on scan.pdf");
    let [w, h] = e.draft.size(0);
    assert!(all.len() == 3 && first[2] > first[3] * 3.0, "{all:?}");
    assert_eq!(e.text_at(0, [(first[0] + first[2] / 2.0) * w, (first[1] + first[3] / 2.0) * h]), Some(Some(0)));
    drop(body);
    let _ = std::fs::remove_file(path);
}
