use std::path::PathBuf;

use super::*;

fn sample(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("samples").join(name)).unwrap()
}

fn paras(p: &Paper) -> Vec<&Para> {
    let mut out = Vec::new();
    for b in &p.blocks {
        match b {
            Block::Text(p) => out.push(p),
            Block::Table(rows) => out.extend(rows.iter().flatten().flatten()),
        }
    }
    out
}

/// What `samples/old.rtf` says, which LibreOffice made `old.doc` and `old.odt` of.
fn check(p: &Paper, name: &str) {
    let all = paras(p);
    let of = |said: &str| *all.iter().find(|p| p.text().contains(said)).unwrap_or_else(|| panic!("{name}: no {said}"));
    let look = |said: &str| {
        let found = all.iter().flat_map(|p| &p.runs).find(|r| r.text.contains(said));
        found.unwrap_or_else(|| panic!("{name}: no {said}")).look.clone()
    };
    assert!(all[0].text() == "The old report" && look("The old").size == 18.0 && look("The old").bold, "{name}");
    assert_eq!(look("The old").font.as_deref(), Some("Arial"), "{name}");
    let plain = look("Some");
    assert!(!plain.bold && plain.size == 12.0 && plain.font.as_deref() == Some("Times New Roman"), "{name}: {plain:?}");
    assert!(look("bold").bold && look("slanted").italic && look("underlined").under && look("struck").strike, "{name}");
    assert_eq!((look("red letters").colour, look("yellow").back.is_some()), (Some([200, 30, 30]), true), "{name}");
    assert_eq!(of("H2O and x2.").align, Align::Both, "{name}");
    assert!(of("H2O").runs.iter().any(|r| r.text == "2" && r.look.raised == -1) && of("H2O").runs.iter().any(|r| r.look.raised == 1), "{name}");
    let middle = of("In the middle");
    assert_eq!(middle.text(), "In the middle – café costs 5\u{a0}€, and Türkçe şğİ works. € 😀 stay.", "{name}");
    assert_eq!((middle.align, of("To the right").align), (Align::Centre, Align::End), "{name}");
    assert!(all.iter().any(|p| p.text() == "To the right\non two lines"), "{name}");
    assert_eq!((look("the page").link.as_deref(), look("a file").link), (Some("https://example.com/?a=1&b=2"), None), "{name}");
    let table = p.blocks.iter().find_map(|b| if let Block::Table(t) = b { Some(t) } else { None }).unwrap_or_else(|| panic!("{name}: no table"));
    assert_eq!(table.iter().map(Vec::len).collect::<Vec<_>>(), [2, 2], "{name}");
    assert_eq!(table[1][1].iter().map(Para::text).collect::<Vec<_>>(), ["12", "34"], "{name}");
    assert!(of("The end.").text() == "The end.", "{name}");
    let html = write::html(p);
    assert!(html.contains("&lt;script&gt;alert(1)") && !html.contains("<script") && !html.contains("file:") && !html.contains("left out"), "{name}");
}

fn marks(p: &Paper) -> Vec<(usize, String, String)> {
    paras(p).into_iter().filter_map(|p| p.item.as_ref().map(|i| (i.deep, i.mark.clone(), p.text()))).collect()
}

const MARKS: [(usize, &str, &str); 5] =
    [(0, "•", "First thing"), (1, "◦", "A part of it"), (0, "•", "Second thing"), (0, "1.", "One"), (0, "2.", "Two")];

#[test]
fn old_documents_keep_their_formatting() {
    for name in ["old.rtf", "old.doc", "old.odt"] {
        check(&read(&sample(name)).unwrap(), name);
    }
    let doc = read(&sample("old.doc")).unwrap();
    // LibreOffice put the last one in a list of its own.
    assert_eq!(marks(&doc).iter().map(|m| (m.0, &*m.1, &*m.2)).take(4).collect::<Vec<_>>(), MARKS[..4]);
    let rtf = read(&sample("old.rtf")).unwrap();
    assert_eq!((paras(&rtf)[0].level, paras(&rtf).last().unwrap().text().as_str()), (1, "The end."));
    assert_eq!(marks(&rtf).iter().map(|m| (m.0, &*m.1, &*m.2)).collect::<Vec<_>>(), MARKS);
}

#[test]
fn what_is_written_reads_back_as_the_same() {
    let from = read(&sample("old.rtf")).unwrap();
    for (name, file) in [("rtf", write::rtf(&from).into_bytes()), ("odt", write::odt(&from).unwrap())] {
        let back = read(&file).unwrap();
        check(&back, name);
        assert_eq!(marks(&back), marks(&from), "{name}");
        assert_eq!(paras(&back)[0].level, 1, "{name}");
    }
    let docx = write::docx(&from).unwrap();
    let page = Office::read(&docx, "a.docx").unwrap();
    let html = &page.pages[0].html;
    for part in ["<h1", "The old report", "Türkçe", "<table", "href='https://example.com/?a=1&amp;b=2'", "A part of it"] {
        assert!(html.contains(part), "{part}: {html}");
    }
    let again = read(&docx).unwrap();
    assert_eq!(marks(&again).iter().map(|m| (m.0, &*m.2)).collect::<Vec<_>>(), MARKS.map(|m| (m.0, m.2)));
    assert!(write::text(&again).contains("To the right\non two lines"));
}

#[test]
fn a_word_document_becomes_others() {
    let p = read(&sample("report.docx")).unwrap();
    assert!(paras(&p).iter().any(|p| p.level > 0) && p.blocks.iter().any(|b| matches!(b, Block::Table(_))));
    let odt = read(&write::odt(&p).unwrap()).unwrap();
    let words = |p: &Paper| write::text(p).replace(['◦', '▪'], "•").split_whitespace().map(str::to_owned).collect::<Vec<_>>();
    assert_eq!(words(&odt), words(&p));
}

#[test]
fn lists_count_in_letters_and_roman_numbers() {
    let say = |c: Count| [1, 4, 9, 26, 27, 1994].map(|n| c.say(n)).join(" ").chars().take(26).collect::<String>();
    assert_eq!(say(Count::Roman { large: false }), "i iv ix xxvi xxvii mcmxciv");
    assert!(say(Count::Letters { large: true }).starts_with("A D I Z AA "));
}

#[test]
fn damaged_documents_do_not_crash() {
    for name in ["old.rtf", "old.doc", "old.odt", "letter.rtf", "report.docx"] {
        let whole = sample(name);
        for n in 0..240usize {
            let mut b = whole.clone();
            if n < 20 {
                b.truncate(b.len() * n / 20);
            } else {
                b.iter_mut().skip(n * 7).step_by(131 + n * 37).for_each(|b| *b ^= (n as u8) | 1);
            }
            match read(&b) {
                Ok(p) => _ = (write::html(&p), write::rtf(&p), write::odt(&p).unwrap(), write::docx(&p).unwrap()),
                Err(e) => assert!(!e.is_empty()),
            }
        }
    }
    assert!(read(&[b"{\\rtf1".as_slice(), &b"{".repeat(3_000_000)].concat()).is_ok());
    assert!(read(b"nothing").is_err());
}

/// Writes each document that `ABP_TRY` lists as every type to the folder that `ABP_OUT` names.
#[test]
#[ignore = "needs a list of files"]
fn try_files() {
    let list = std::fs::read_to_string(std::env::var_os("ABP_TRY").unwrap()).unwrap();
    let out = PathBuf::from(std::env::var_os("ABP_OUT").unwrap());
    for path in list.lines() {
        let to = |ending: &str| out.join(format!("{}.{ending}", path.replace('/', "-")));
        match plain_text(Path::new(path)) {
            Ok(text) => std::fs::write(to("txt"), text).unwrap(),
            Err(e) => println!("{path}: {e}"),
        }
        for kind in ["docx", "odt", "rtf"] {
            let _ = rewrite(Path::new(path), kind, &to(kind));
        }
    }
}
