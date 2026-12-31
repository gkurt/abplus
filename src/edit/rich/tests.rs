use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::tree::What;
use super::tries::{Dice, change, edited, untouched};
use super::*;
use crate::convert::Folder;

/// One of everything, in several ways of writing it.
const ALL: &str = r#"---
title: Everything
tags: [a, b]
---

Title
=====

A *line* with _two_ kinds of **bold** and __bold__, ~~gone~~, `code`, a [link](https://a.b/c "T"), a [reference][r],
<https://a.b>, https://a.b/bare, a break\
and another  
end. A note[^1], $x^2$ and <kbd>K</kbd> &copy; 1 \* 2.

* star
  goes on
* [ ] open
* [x] done

  more of it

  1) one
  2) two

- dash
    - deep

      ```rust
      let a = 1;
      ```

> A quote
goes on
>
> - with a list

> [!WARNING]
> Careful.

| Name | Size |
|:-----|--:|
| a \| b | **1** |
| c | 2

![A picture](samples/photo.jpg "P")

    old code

***

<!-- a comment -->

<details>
<summary>More</summary>

inside

</details>

$$
a + b
$$

[r]: https://a.b/r  'R'
[^1]: The note.
"#;

fn samples() -> Vec<(String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut out = vec![("all".to_owned(), ALL.to_owned())];
    for name in ["samples/notes.md", "README.md", "AGENTS.md", "CHANGELOG.md"] {
        out.push((name.to_owned(), plain_endings(fs::read_to_string(root.join(name)).unwrap()).0));
    }
    out
}

/// What the page sends for some blocks: a number where the block is as it was.
fn sent(mark: u64, old: &[Block], new: &[Block]) -> Sent {
    let one = |b: &Block| match old.iter().position(|o| o.id == b.id && o == b) {
        Some(n) => n.to_string(),
        None => {
            let doc = wire::document(std::slice::from_ref(b), true);
            doc.strip_prefix(r#"{"type":"doc","content":["#).and_then(|d| d.strip_suffix("]}")).unwrap().to_owned()
        }
    };
    (mark, format!("[{}]", new.iter().map(one).collect::<Vec<_>>().join(",")).into_bytes().into())
}

#[test]
fn an_untouched_file_is_the_same_file() {
    for (name, text) in samples() {
        untouched(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
    for text in
        ["", "\n", "\n\n", "a", "a\n\n\n", "  a  \n", "#", "- ", "-", "> ", "|", "```", "    ", "---", "---\na: b\n---", "[a]: b", "<a", "\t- x"]
    {
        untouched(text).unwrap_or_else(|e| panic!("{text:?}: {e}"));
    }
}

#[test]
fn an_edit_changes_only_what_was_edited() {
    for (n, (name, text)) in samples().into_iter().enumerate() {
        for i in 0..60 {
            let seed = (n * 1000 + i) as u64;
            edited(&text, seed, 1 + i % 3).unwrap_or_else(|e| panic!("{name}, {seed}: {e}"));
        }
    }
}

#[test]
fn a_letter_changes_one_line() {
    let doc = Doc::read(ALL.into());
    let mut blocks = doc.blocks.clone();
    let at = blocks.iter().position(|b| matches!(&b.node, Node::Text(_))).unwrap();
    let Node::Text(line) = &mut blocks[at].node else { unreachable!() };
    let What::Text(first) = &mut line[0].what else { unreachable!() };
    first.insert_str(1, "nother");
    let out = text_of(&doc, &sent(1, &doc.blocks, &blocks)).unwrap();
    assert_eq!(out, ALL.replacen("A *line*", "Another *line*", 1));
}

/// The page can't have a list item or a quote without a text in it, so it has an empty one there.
fn same_page(a: &[Block], b: &[Block], name: &str) {
    assert_eq!(wire::document(a, true), wire::document(b, true), "{name}");
}

#[test]
fn the_page_gets_and_gives_every_block() {
    let mut d = Dice(5);
    for (name, text) in samples() {
        let doc = Doc::read(text);
        let whole = sent(1, &[], &doc.blocks);
        same_page(&wire::read(&whole.1, &[]).unwrap(), &doc.blocks, &name);
        let mut blocks = doc.blocks.clone();
        for _ in 0..50 {
            change(&mut blocks, &mut d);
            let part = sent(1, &doc.blocks, &blocks);
            same_page(&wire::read(&part.1, &doc.blocks).unwrap(), &blocks, &name);
        }
    }
    // Quotes as deep as the parser goes.
    let deep = Doc::read(format!("{} a", ">".repeat(400)));
    assert_eq!(wire::read(&sent(1, &[], &deep.blocks).1, &[]).unwrap(), deep.blocks);
}

#[test]
fn what_makes_no_sense_from_the_page_is_refused() {
    let doc = Doc::read("a\n".into());
    for json in ["", "{}", "[9]", "[-1]", "[1.5]", "[null]", r#"[{"type":"script"}]"#, r#"[{"type":"heading","content":[]}]"#, "[0", r#"["x"]"#] {
        assert!(wire::read(json.as_bytes(), &doc.blocks).is_none(), "{json}");
    }
    let (asks, asked) = channel();
    let inbox = Inbox {
        now: RefCell::default(),
        doc: RefCell::default(),
        saves: RefCell::default(),
        top: Cell::default(),
        open: RefCell::default(),
        asks,
        waker: Arc::new(|| {}),
    };
    for (what, body) in
        [("", ""), ("doc", "[]"), ("save/1/1", ""), ("state", "{}"), ("state", "x"), ("top", r#"{"line":1}"#), ("picture/a", "b"), ("quit", "")]
    {
        assert!(inbox.hear(what, body.as_bytes()).is_none(), "{what}");
    }
    assert!(inbox.hear("open", b"\xff").is_none());
    inbox.hear("picture/3", b"a.png").unwrap();
    assert!(matches!(asked.recv().unwrap(), Ask::Picture(3, link) if link == "a.png"));
    // A save gets the document of its own state, and the first state has none.
    let save = |id| {
        let (send, receive) = channel();
        inbox.saves.borrow_mut().insert(id, send);
        receive
    };
    let first = save(1);
    inbox.hear("save/1/0", b"").unwrap();
    assert_eq!(first.recv().unwrap().0, 0);
    inbox.hear("doc/4", b"[0]").unwrap();
    let old = save(2);
    assert!(inbox.hear("save/2/3", b"").is_none());
    assert!(old.recv().is_err());
    let now = save(3);
    inbox.hear("save/3/4", b"").unwrap();
    assert_eq!(now.recv().unwrap(), (4, b"[0]".as_slice().into()));
}

#[test]
fn only_pictures_in_the_folder_are_given_to_the_page() {
    let f = Folder::new(&std::env::temp_dir()).unwrap();
    let docs = f.path().join("docs");
    fs::create_dir(&docs).unwrap();
    let photo = Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/photo.jpg");
    fs::copy(&photo, docs.join("in.jpg")).unwrap();
    fs::copy(&photo, f.path().join("out.jpg")).unwrap();
    let ((asks, asked), (send, scripts)) = (channel(), channel());
    for (n, link) in ["in.jpg", "../out.jpg", "https://example.com/a.jpg", "/etc/passwd", "file:///etc/passwd"].iter().enumerate() {
        asks.send(Ask::Picture(n, (*link).into())).unwrap();
    }
    asks.send(Ask::Folder(f.path().to_owned())).unwrap();
    asks.send(Ask::Picture(5, "in.jpg".into())).unwrap();
    asks.send(Ask::Picture(6, "out.jpg".into())).unwrap();
    drop(asks);
    let waker: Waker = Arc::new(|| {});
    answer(&asked, &send, docs, &waker);
    let all: Vec<String> = scripts.try_iter().collect();
    assert!(all[0].starts_with("ab.picture(0, \"data:image/jpeg;base64,"));
    assert!(all[1..6].iter().all(|s| s.contains("null")), "{all:?}");
    assert!(all[6].contains("data:image/jpeg;base64,"));
}

#[test]
fn colours_have_the_places_of_javascript() {
    assert_eq!(colours("x", ""), "");
    let one = colours("let a = \"é🎈\"; // b", "rust");
    // The string is six units long with its quotes, though it is eight bytes.
    assert!(one.contains("[8,13,"), "{one}");
    assert!(one.contains("[15,19,"), "{one}");
}

#[test]
fn pasted_markdown_is_known() {
    for text in ["- a\n- b", "| a | b |\n|---|---|\n| 1 | 2 |", "# Title\n\nSome **bold** text with a [link](a).\n"] {
        assert!(pasted(text).is_some(), "{text}");
    }
    for text in ["plain words", "a_b_c", "x = y * 2\nz = 3", "one\n\ntwo"] {
        assert!(pasted(text).is_none(), "{text}");
    }
}

#[test]
fn a_picture_gets_an_address_from_the_folder() {
    let at = |to: &str| address(Path::new("/a/b"), Path::new(to));
    assert_eq!(at("/a/b/c d/e.png"), "c%20d/e.png");
    assert_eq!(at("/a/x#1.png"), "../x%231.png");
}

/// Saves the files of a list untouched, writes all of them anew, and edits them: `ABP_TRY=list cargo test --release -- --ignored edit::rich`.
#[test]
#[ignore = "needs a list of Markdown files"]
fn try_files() {
    let Some(list) = std::env::var_os("ABP_TRY") else { return };
    let all: Vec<String> = fs::read_to_string(list).unwrap().lines().map(str::to_owned).collect();
    let (next, count, bad) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
    let one = |n: usize, path: &str| {
        let Ok((_, text)) = read(Path::new(path), MOST) else { return };
        let text = plain_endings(text).0;
        count.fetch_add(1, Ordering::Relaxed);
        let mut result = untouched(&text);
        for i in 0..5 {
            result = result.and_then(|()| edited(&text, (n * 1000 + i) as u64, 1).map(drop).map_err(|e| format!("seed {}: {e}", n * 1000 + i)));
        }
        if let Err(e) = result {
            bad.fetch_add(1, Ordering::Relaxed);
            println!("{path}: {}", e.lines().next().unwrap_or_default());
        }
    };
    thread::scope(|s| {
        for _ in 0..6 {
            s.spawn(|| {
                while let n = next.fetch_add(1, Ordering::Relaxed)
                    && let Some(path) = all.get(n)
                {
                    one(n, path);
                }
            });
        }
    });
    println!("{} files, {} bad", count.into_inner(), bad.load(Ordering::Relaxed));
    assert_eq!(bad.into_inner(), 0);
}
