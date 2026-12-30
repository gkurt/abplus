use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use hayro::hayro_interpret::InterpreterCache;

use super::doc::{Doc, Goal};
use super::view::View;
use super::words::{Words, needle, read};
use super::{Read, make};
use crate::convert::{Folder, Options, Work};
use crate::edit::pdf::tests::{Maker, four};
use crate::pdf::Spot;

fn sample(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("samples").join(name)).unwrap()
}

fn words(doc: &Doc, page: usize) -> std::sync::Arc<Words> {
    read(doc, page, &InterpreterCache::new(), &|| true).unwrap()
}

/// How different two pictures are, from 0 to 255, when both are a little blurred. Edges of letters always differ.
#[cfg(target_os = "macos")]
fn apart(w: usize, a: &[u8], b: &[u8]) -> f64 {
    let small = |p: &[u8]| -> Vec<f64> {
        let rows: Vec<&[u8]> = p.chunks(w * 4).collect();
        let cell = |rows: &[&[u8]], x: usize| {
            let mut sum = [0.0; 3];
            for r in rows {
                for px in r[x * 4..].chunks(4).take(4) {
                    (0..3).for_each(|c| sum[c] += f64::from(px[c]) / 16.0);
                }
            }
            sum
        };
        rows.chunks(4).filter(|r| r.len() == 4).flat_map(|r| (0..w / 4).flat_map(move |x| cell(r, x * 4))).collect()
    };
    let (a, b) = (small(a), small(b));
    a.iter().zip(&b).map(|(x, y)| (x - y).abs()).sum::<f64>() / a.len().max(1) as f64
}

/// The part of the words of `a` that `b` has too.
#[cfg(target_os = "macos")]
fn alike(a: &str, b: &str) -> f64 {
    let count = |t: &str| {
        let mut all: HashMap<String, i32> = HashMap::new();
        t.split_whitespace().for_each(|w| *all.entry(w.to_owned()).or_default() += 1);
        all
    };
    let (a, b) = (count(a), count(b));
    let all: i32 = a.values().sum();
    if all == 0 {
        return 1.0;
    }
    f64::from(a.iter().map(|(w, n)| (*n).min(*b.get(w).unwrap_or(&0))).sum::<i32>()) / f64::from(all)
}

/// `ABP_TRY=list` compares how the first pages of each PDF in a list of paths look and read with PDFKit. It says no names, only numbers.
#[test]
#[ignore = "a tool, not a test"]
#[cfg(target_os = "macos")]
fn try_files() {
    let keep = std::env::var_os("ABP_KEEP");
    let list = std::fs::read_to_string(std::env::var("ABP_TRY").unwrap()).unwrap();
    for (i, name) in list.lines().enumerate() {
        let Ok(bytes) = std::fs::read(name) else { continue };
        let from = Instant::now();
        let doc = Doc::open(&bytes);
        let opened = from.elapsed();
        let theirs = crate::pdf::Read::new(&bytes);
        let (doc, (read, count)) = match (doc, theirs) {
            (Ok(d), Some(r)) => (d, r),
            (d, r) => {
                println!("{i}: ours {:?}, theirs {:?}", d.map(|d| d.sheets.len()), r.map(|r| r.1));
                continue;
            }
        };
        let mut texts = Vec::new();
        let _ = crate::pdf::make::each_page(&bytes, |n, t| {
            texts.push(t.to_owned());
            n < 12
        });
        let (cache, fonts) = (hayro::RenderCache::new(), InterpreterCache::new());
        let (mut far, mut same, mut slow, mut slowest) = (Vec::new(), Vec::new(), Duration::ZERO, Duration::ZERO);
        let mut said = Vec::new();
        for p in 0..doc.sheets.len().min(12) {
            let from = Instant::now();
            let words = super::words::read(&doc, p, &fonts, &|| true).unwrap();
            slow = slow.max(from.elapsed());
            let [w, h] = doc.sheets[p].size.map(|s| (s.min(3000.0) * 1.5).round() as u32);
            let from = Instant::now();
            let ours = if let Some(why) = words.trouble { Err(why) } else { super::draw::part(&doc, p, &cache, [w, h], [0; 2], [w, h]) };
            slowest = slowest.max(from.elapsed());
            let theirs = crate::pdf::draw(&read, p, w, h).unwrap();
            match ours {
                Ok((rgba, notes)) => {
                    said.extend(notes);
                    let d = apart(w as usize, &rgba, &theirs);
                    if let Some(to) = keep.as_ref().filter(|_| d > 2.0) {
                        for (who, px) in [("ours", &rgba), ("theirs", &theirs)] {
                            let png = rune::image::encode_png_rgba8(w, h, px).unwrap();
                            std::fs::write(Path::new(to).join(format!("{i}-{p}-{who}.png")), png).unwrap();
                        }
                    }
                    far.push(d);
                }
                Err(why) => said.push(why),
            }
            said.extend(&words.notes);
            same.push(alike(texts.get(p).map_or("", |t| t), &words.text));
        }
        said.sort_unstable();
        said.dedup();
        let show = |v: &[f64]| v.iter().map(|d| format!("{d:.1}")).collect::<Vec<_>>().join(" ");
        println!(
            "{i}: {} KB, {} of {count} pages, open {} ms, text {} ms, draw {} ms, apart {}, words {} {said:?}",
            bytes.len() / 1024,
            doc.sheets.len(),
            opened.as_millis(),
            slow.as_millis(),
            slowest.as_millis(),
            show(&far),
            show(&same)
        );
    }
}

/// Draws every page both ways.
#[cfg(target_os = "macos")]
fn looks_as_in_pdfkit(name: &str, bytes: &[u8], most: f64) {
    let doc = Doc::open(bytes).unwrap();
    let (theirs, count) = crate::pdf::Read::new(bytes).unwrap();
    assert_eq!(doc.sheets.len(), count);
    for (i, s) in doc.sheets.iter().enumerate() {
        let [w, h] = s.size.map(|v| v.round() as u32);
        let (ours, notes) = super::picture(&doc, i, w, h).unwrap();
        assert!(notes.is_empty(), "{name} {i}: {notes:?}");
        let far = apart(w as usize, &ours, &crate::pdf::draw(&theirs, i, w, h).unwrap());
        assert!(far < most, "{name} {i}: {far}");
    }
}

#[test]
#[cfg(target_os = "macos")]
fn pages_look_as_macos_draws_them() {
    for name in ["page.pdf", "scan.pdf"] {
        looks_as_in_pdfkit(name, &sample(name), 1.0);
    }
    for streams in [false, true] {
        looks_as_in_pdfkit("four", &four(streams), 2.0);
    }
}

#[test]
#[cfg(target_os = "macos")]
fn marks_look_as_in_pdfkit() {
    let bytes = crate::edit::pdf::tests::drawn_marks().write().unwrap();
    looks_as_in_pdfkit("marks", &bytes, 3.0);
}

#[test]
fn a_highlight_darkens_the_text_under_it() {
    use crate::edit::pdf::{marks::Kind, tests::draft};
    let mut d = draft(&four(true));
    d.mark_text(1, Kind::Highlight, &[[90.0, 60.0, 130.0, 50.0]], ([1.0, 0.83, 0.0], 1.0));
    let doc = Doc::open(&d.write().unwrap()).unwrap();
    let (rgba, notes) = super::picture(&doc, 1, 560, 380).unwrap();
    assert!(notes.is_empty(), "{notes:?}");
    let area = (130..200).flat_map(|y| (200..400).map(move |x| (y * 560 + x) * 4)).map(|i| [rgba[i], rgba[i + 1], rgba[i + 2]]);
    // The letters are green, and the marker yellow.
    let (dark, yellow) = area.fold((0, 0), |(d, y), p| (d + i32::from(p[0] < 40 && p[1] < 160), y + i32::from(p == [255, 212, 0])));
    assert!(dark > 300 && yellow > 3000, "{dark} {yellow}");
}

#[test]
#[cfg(target_os = "macos")]
fn text_reads_as_in_pdfkit() {
    for bytes in [sample("page.pdf"), sample("scan.pdf"), four(false), crate::edit::pdf::tests::form(true)] {
        let (mut ours, mut theirs) = (Vec::new(), Vec::new());
        make::each_page(&bytes, |_, t| {
            ours.push(t.split_whitespace().map(str::to_owned).collect::<Vec<_>>());
            true
        })
        .unwrap();
        crate::pdf::make::each_page(&bytes, |_, t| {
            theirs.push(t.split_whitespace().map(str::to_owned).collect::<Vec<_>>());
            true
        })
        .unwrap();
        assert_eq!(ours, theirs);
    }
}

/// A page with these operators, and Helvetica as F1.
fn page_of(content: &str, more: &str) -> Vec<u8> {
    let stream = format!("<</Length {}>>\nstream\n{content}\nendstream", content.len());
    let page = format!(
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 400]/Contents 4 0 R/Resources<</Font<</F1 <</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>>>>>{more}>>"
    );
    Maker::new(&["<</Type/Catalog/Pages 2 0 R/Dests<</there[3 0 R/XYZ 0 300 0]>>>>", "<</Type/Pages/Kids[3 0 R]/Count 1>>", &page, &stream]).write()
}

#[test]
fn letters_become_words_and_rows() {
    let text = "BT /F1 20 Tf 20 350 Td [(Hel)-20(lo)-400(wide)] TJ (  will) Tj 0 -30 Td (Second \\(row\\)) Tj ET \
                BT /F1 20 Tf 8 Tc 20 250 Td (TITLE) Tj ET BT /F1 20 Tf 0 1 -1 0 250 50 Tm (Up the page) Tj ET \
                BT /F1 20 Tf 0 Tc 20 150 Td (Bold) Tj ET BT /F1 20 Tf 20.3 150 Td (Bold) Tj ET BT /F1 20 Tf 900 150 Td (Away) Tj ET";
    let doc = Doc::open(&page_of(text, "")).unwrap();
    let w = words(&doc, 0);
    assert_eq!(w.text, "Hello wide will\nSecond (row)\nTITLE\nUp the page\nBold");
    assert_eq!((w.rows.len(), w.letters.len(), &w.trouble, &w.notes[..]), (5, 42, &None, &[][..]));
    // A row that goes up is high and narrow.
    let [l, t, r, b] = w.rows[3].place;
    assert!(b - t > 90.0 && r - l < 25.0 && (l - 234.0).abs() < 3.0, "{:?}", w.rows[3].place);
    let find = |t: &str| w.find(&needle(t), 10).into_iter().map(|l| w.said(l)).collect::<Vec<_>>();
    assert_eq!(find("LO WIDE"), ["lo wide"]);
    assert_eq!(find("will  second"), ["will\nSecond"]);
    assert_eq!(find("l").len(), 6);
    assert!(find("").is_empty() && find("nowhere").is_empty());
    let on = w.letters[w.find(&needle("row"), 1)[0].start].place;
    let p = [(on[0] + on[2]) / 2.0, (on[1] + on[3]) / 2.0];
    assert_eq!((w.said(w.piece(p, 2)), w.said(w.piece(p, 3))), ("row", "Second (row)"));
    let (a, b) = (w.caret([0.0, 40.0]), w.caret([299.0, 75.0]));
    assert_eq!((w.said(a..b), w.areas(a..b).len()), ("Hello wide will\nSecond (row)", 2));
}

#[test]
fn accents_and_case_make_no_difference() {
    assert_eq!(needle("  İŞIK  ﬁl É "), "isik fil e".chars().collect::<Vec<_>>());
    let doc = Doc::open(&page_of("BT /F1 20 Tf 20 350 Td (Caf\\351 cr\\350me) Tj ET", "")).unwrap();
    assert_eq!(words(&doc, 0).find(&needle("CAFE CREME"), 9).len(), 1);
}

#[test]
fn links_lead_to_pages_and_places() {
    let link = |to: &str| format!("<</Subtype/Link/Rect[10 10 50 30]{to}>>");
    let all = [
        link("/A<</S/URI/URI(https://example.org/a)>>"),
        link("/Dest[3 0 R/XYZ null 100 null]"),
        link("/A<</S/GoTo/D/there>>"),
        link("/Dest[0/FitH 400]"),
        link("/Dest(nothing)"),
        link("/A<</S/Launch/F(/bin/sh)>>"),
        link("/A<</S/GoToR/F(other.pdf)/D[0/Fit]>>"),
    ];
    for (turn, place, down) in [(0, [10.0, 370.0, 50.0, 390.0], 300.0), (90, [10.0, 10.0, 30.0, 50.0], 0.0)] {
        let doc = Doc::open(&page_of("", &format!("/Rotate {turn}/Annots[{}]", all.join(" ")))).unwrap();
        let links = &words(&doc, 0).links;
        assert_eq!(links.len(), 4);
        assert_eq!((links[0].place, &links[0].goal), (place, &Goal::Web("https://example.org/a".into())));
        assert_eq!(links[1].goal, Goal::Page(0, down));
        if turn == 0 {
            assert_eq!([&links[2].goal, &links[3].goal], [&Goal::Page(0, 100.0), &Goal::Page(0, 0.0)]);
        }
    }
}

#[test]
fn damaged_and_hostile_files_end_in_a_message() {
    let good = four(true);
    for cut in (0..good.len()).step_by(53) {
        let _ = Doc::open(&good[..cut]).map(|d| words(&d, 0));
    }
    for at in (0..good.len()).step_by(7) {
        let mut bad = good.clone();
        bad[at] ^= 0x15;
        if let Ok(d) = Doc::open(&bad) {
            (0..d.sheets.len().min(4)).for_each(|p| _ = super::picture(&d, p, 60, 80));
        }
    }
    assert!(Doc::open(b"").is_err() && Doc::open(b"%PDF-1.4 nothing").is_err());
    // A form that draws itself, twice.
    let own = "<</Subtype/Form/BBox[0 0 9 9]/Resources<</XObject<</X 4 0 R>>>>/Length 12>>\nstream\n/X Do /X Do \nendstream";
    let page = "<</Type/Page/Parent 2 0 R/MediaBox[0 0 90 90]/Contents 4 0 R/Resources<</XObject<</X 4 0 R>>>>>>";
    let looped = Maker::new(&["<</Type/Catalog/Pages 2 0 R>>", "<</Type/Pages/Kids[3 0 R]/Count 1>>", page, own]).write();
    let from = Instant::now();
    let _ = super::picture(&Doc::open(&looped).unwrap(), 0, 90, 90);
    assert!(from.elapsed() < Duration::from_secs(30), "{:?}", from.elapsed());
}

#[test]
fn a_page_with_too_much_is_not_drawn() {
    let zeros = rune_deflate::compress_zlib(&vec![b' '; 300 << 20], 6);
    let mut bomb = b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj 2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj \
        3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 9 9]/Contents 4 0 R>>endobj 4 0 obj"
        .to_vec();
    bomb.extend(
        format!("<</Filter/FlateDecode/Length {}>>stream\n", zeros.len()).bytes().chain(zeros).chain(*b"\nendstream endobj trailer<</Root 1 0 R>>"),
    );
    assert_eq!(words(&Doc::open(&bomb).unwrap(), 0).trouble, Some(super::guard::TOO_MUCH));
    let picture = "/Resources<</XObject<</I 1 0 R/J<</Subtype/Image/Width 60000/Height 60000/BitsPerComponent 1/ColorSpace/DeviceGray>>>>>>";
    let _ = Doc::open(&page_of("/J Do", picture)).map(|d| words(&d, 0));
}

#[test]
fn a_locked_file_says_so() {
    let mut locked = four(false);
    let at = locked.windows(11).rposition(|w| w == b"/Root 1 0 R").unwrap();
    let zeros = "00".repeat(32);
    let how = format!("/ID[<00><00>]/Encrypt<</Filter/Standard/V 1/R 2/P -4/O<{zeros}>/U<{zeros}>>>");
    locked.splice(at..at, how.bytes());
    let Err(why) = Doc::open(&locked) else { panic!("it opened") };
    assert_eq!(why, "This PDF needs a password");
    assert_eq!(make::each_page(&locked, |_, _| true).unwrap_err(), "This PDF needs a password, so it can't be converted");
    assert_eq!(make::facts(&locked), [("Protection".to_owned(), "Needs a password".to_owned())]);
}

fn view(bytes: &[u8]) -> View {
    let read = Read::open(bytes).unwrap().0;
    View::new(&rune::NativeView::new(), read, std::sync::Arc::new(|| {})).unwrap()
}

/// Looks until the view has done what it was asked.
fn settled(v: &View) -> crate::pdf::Now {
    v.now();
    v.wait();
    v.now()
}

#[test]
fn matches_are_counted_and_gone_through() {
    let v = view(&four(false));
    v.sized([416.0, 300.0]);
    v.find("PAGE");
    let now = settled(&v);
    assert_eq!((&*now.matches(), now.page), ("1 of 4", 1));
    v.step(false);
    v.step(false);
    assert_eq!((&*v.now().matches(), v.now().page), ("3 of 4", 3));
    v.step(true);
    v.step(true);
    v.step(true);
    assert_eq!(v.now().matches(), "4 of 4");
    // From a search in files: the first match on the third page.
    v.find("a");
    v.want(3, 0);
    assert_eq!(&*settled(&v).matches(), "3 of 4");
    v.find("a");
    v.want(4, 1);
    assert_eq!(&*settled(&v).matches(), "1 of 4");
    v.find("nothing here");
    assert_eq!(settled(&v).matches(), "No matches");
    v.find("");
    assert_eq!(settled(&v).matches(), "No matches");
}

#[test]
fn pages_keep_their_place() {
    let v = view(&four(false));
    v.go(3, 0.0);
    v.sized([416.0, 300.0]);
    // The widest page is 400 points, so they are as large as they are.
    let places = v.places();
    assert_eq!((places[0].page, places[0].x, places[0].y, places[0].w, places[0].h), (2, 8.0, 8.0, 400.0, 300.0));
    assert_eq!((v.now().page, v.now().zoom), (3, 0.0));
    // What is under the pointer stays there.
    v.magnify(2.0, 108.0, 108.0);
    let p = v.places()[0];
    assert_eq!((p.x, p.y, p.w), (108.0 - 200.0, 108.0 - 200.0, 800.0));
    v.command('0');
    assert_eq!((v.now().zoom, v.places()[0].w), (0.0, 400.0));
    v.scroll(0.0, -1e9, false);
    assert_eq!(v.now().page, 4);
    v.scroll(0.0, 1e9, false);
    assert_eq!((v.places()[0].page, v.places()[0].y), (0, 8.0));
    // The tools of the editor cover the top, and the first page can be scrolled out from under them.
    v.follow(40.0);
    assert_eq!(v.places()[0].y, 48.0);
    let other = view(&four(false));
    other.go_back(Spot { x: 0.0, y: 500.0, zoom: 1.0 });
    other.sized([416.0, 300.0]);
    assert_eq!(other.spot(), Spot { x: 0.0, y: 500.0, zoom: 1.0 });
    // Fitting the width again keeps the page.
    let page = other.now().page;
    other.command('0');
    other.sized([816.0, 300.0]);
    assert_eq!(other.now().page, page);
}

#[test]
fn text_is_selected_across_pages_in_their_own_space() {
    let v = view(&four(false));
    v.sized([416.0, 2000.0]);
    let whole = |v: &View| v.select((0, [90.0, 110.0]), (1, [290.0, 110.0]), 1);
    // The text is read when it is first wanted.
    whole(&v);
    v.wait();
    let lines = whole(&v);
    assert_eq!(lines.iter().map(|l| l.page).collect::<Vec<_>>(), [0, 1]);
    // "Page 1" stands at 100, 100 with letters of 40 points, on a page that is turned.
    let [l, b, r, t] = lines[0].area;
    assert!((l - 100.0).abs() < 4.0 && r > 210.0 && r < 240.0 && b > 85.0 && b < 100.0 && t > 125.0 && t < 140.0, "{lines:?}");
    assert_eq!(v.select((1, [110.0, 110.0]), (1, [110.0, 110.0]), 2).len(), 1);
    assert!(v.on_text(0, [150.0, 110.0]) && !v.on_text(0, [150.0, 300.0]) && !v.on_text(9, [0.0; 2]));
    v.select_none();
    assert!(v.select((9, [0.0; 2]), (9, [1.0; 2]), 1).is_empty());
}

#[test]
fn a_file_becomes_text_pictures_and_other_files() {
    let f = Folder::new(&std::env::temp_dir()).unwrap();
    let at = |n: &str| f.path().join(n);
    let (o, work) = (Options::default(), Work::default());
    make::text(&four(false), false, &at("a.txt"), &work).unwrap();
    assert_eq!(std::fs::read_to_string(at("a.txt")).unwrap(), "Page 1\n\nPage 2\n\nPage 3\n\nPage 4");
    make::text(&four(false), true, &at("a.rtf"), &work).unwrap();
    assert!(std::fs::read_to_string(at("a.rtf")).unwrap().contains("\\fs80 Page 2\\par"));
    let (count, notes) = make::pictures(&four(false), c"public.png", &at("p %d.png"), &Options { side: Some(200), ..o.clone() }, &work).unwrap();
    assert_eq!((count, notes.len()), (4, 0));
    let png = std::fs::read(at("p 1.png")).unwrap();
    assert_eq!(png[16..24], [0, 0, 0, 200, 0, 0, 0, 150]);
    std::fs::write(at("4.pdf"), four(true)).unwrap();
    make::from_picture(include_bytes!("../../edit/pdf/dot.jpg"), false, &at("dot.pdf"), &o, &work).unwrap();
    make::join(&[at("4.pdf"), at("dot.pdf"), at("4.pdf")], &at("all.pdf")).unwrap();
    assert_eq!(Read::open(&std::fs::read(at("all.pdf")).unwrap()).unwrap().1, 9);
    std::fs::write(at("bad.pdf"), "%PDF").unwrap();
    assert!(make::join(&[at("bad.pdf")], &at("no.pdf")).unwrap_err().starts_with("bad.pdf can't be added"));
}

#[test]
fn a_file_says_what_it_is() {
    let facts: HashMap<String, String> = make::facts(&sample("scan.pdf")).into_iter().collect();
    for (name, what) in [("Title", "A scanned page"), ("Author", "AB+"), ("Made with", "AB+ samples"), ("Pages", "1")] {
        assert_eq!(facts[name], what);
    }
    assert!(facts["Version"].starts_with("PDF 1.") && facts["Size of the first page"].ends_with("mm"));
}

/// `ABP_TRY=file.pdf`, or a book of 5,000 pages that is made here.
#[test]
#[ignore = "a tool, not a test"]
fn measure() {
    let line = "BT /F1 11 Tf 40 {y} Td (The quick brown fox jumps over the lazy dog, again and again and again.) Tj ET ";
    let content: String = (0..50).map(|i| line.replace("{y}", &(740 - i * 14).to_string())).collect();
    let mut objects = vec!["<</Type/Catalog/Pages 2 0 R>>".to_owned(), String::new()];
    objects.push("<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".into());
    let mut kids = String::new();
    for _ in 0..5000 {
        let n = objects.len() + 1;
        kids += &format!("{n} 0 R ");
        objects.push(format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]/Contents {} 0 R/Resources<</Font<</F1 3 0 R>>>>>>", n + 1));
        objects.push(format!("<</Length {}>>\nstream\n{content}\nendstream", content.len()));
    }
    objects[1] = format!("<</Type/Pages/Kids[{kids}]/Count 5000>>");
    let made = || Maker::new(&objects.iter().map(|o| &**o).collect::<Vec<_>>()).write();
    let bytes = std::env::var("ABP_TRY").map_or_else(|_| made(), |f| std::fs::read(f).unwrap());
    let from = Instant::now();
    let v = view(&bytes);
    println!("{} MB opened in {} ms", bytes.len() >> 20, from.elapsed().as_millis());
    v.sized([1000.0, 1200.0]);
    v.look(2.0);
    v.wait();
    println!("first pages at {} ms", from.elapsed().as_millis());
    let count = v.places().len();
    // Pages in view until all of them are drawn, a screen at a time.
    let (scroll, mut longest, mut screens) = (Instant::now(), Duration::ZERO, 0);
    while scroll.elapsed() < Duration::from_secs(3) {
        v.scroll(0.0, -1000.0, false);
        let one = Instant::now();
        v.look(2.0);
        longest = longest.max(one.elapsed());
        v.wait();
        screens += 1;
    }
    println!("{count} pages in view, {screens} screens in 3 s, longest answer {} us", longest.as_micros());
    let find = Instant::now();
    v.find("lazy dog");
    v.wait();
    println!("found {} in {} ms", v.now().matches(), find.elapsed().as_millis());
    v.find("not there at all");
    let find = Instant::now();
    while v.now().matches() == "Searching…" {
        std::thread::sleep(Duration::from_millis(5));
    }
    println!("all pages gone through in {} ms", find.elapsed().as_millis());
    if cfg!(target_os = "linux") {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        status.lines().filter(|l| l.starts_with("VmRSS") || l.starts_with("VmHWM")).for_each(|l| println!("{l}"));
    }
}
