use std::path::PathBuf;

use moxcms::{ColorProfile, ProfileText};

use super::*;

fn sample(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("samples").join(name)).unwrap()
}

fn p3() -> Space {
    Space(Some(ColorProfile::new_display_p3().encode().unwrap()))
}

/// Gives a PNG file the colours of Display P3 and 144 pixels to an inch.
pub fn in_p3(path: &Path) {
    let mut i = decode::main(&std::fs::read(path).unwrap()).unwrap();
    colours::convert(&mut i.px, &Space(None), &p3()).unwrap();
    i.space = p3();
    let facts = facts::Facts { dpi: Some([144.0; 2]), ..Default::default() };
    std::fs::write(path, encode::png(&[i], &facts, &Vec::new()).unwrap()).unwrap();
}

/// Its profile and its resolution.
pub fn described(path: &Path) -> String {
    let b = std::fs::read(path).unwrap();
    let icc = decode::main(&b).unwrap().space.0.unwrap_or_default();
    let name = match ColorProfile::new_from_slice(&icc).ok().and_then(|p| p.description) {
        Some(ProfileText::Localizable(all)) => all.into_iter().map(|t| t.value).collect::<String>(),
        Some(ProfileText::PlainString(t)) => t,
        _ => String::new(),
    };
    format!("{name} {:?}", decode::facts(&b).dpi)
}

/// Every pixel has another colour, and the left half can be seen through when `clear`.
fn shades(w: usize, h: usize, clear: bool) -> Image {
    let one = |i: usize| {
        let (x, y) = (i % w, i / w);
        let a = if clear && x < w / 2 { 20_000 + (y * 257) as u16 } else { u16::MAX };
        [(x * 65535 / w) as u16, (y * 65535 / h) as u16, ((x + y) * 65535 / (w + h)) as u16, a]
    };
    Image { clear, ..Image::new(Pixels::Sixteen(Raster { w, h, px: (0..w * h).map(one).collect() })) }
}

fn deep(i: &Image) -> &Raster<u16> {
    let Pixels::Sixteen(p) = &i.px else { panic!("it has eight bits") };
    p
}

/// How far two pictures are from each other on average, in steps of eight bits.
fn off(a: &Image, b: &Image) -> f64 {
    let (a, b) = (a.clone().in_srgb().px.eighted(), b.clone().in_srgb().px.eighted());
    assert_eq!((a.w, a.h), (b.w, b.h));
    // What can't be seen has no colour.
    let far = |a: &[u8; 4], b: &[u8; 4]| if a[3] == 0 && b[3] == 0 { 0 } else { (0..4).map(|k| u64::from(a[k].abs_diff(b[k]))).sum() };
    let all: u64 = a.px.iter().zip(&b.px).map(|(a, b)| far(a, b)).sum();
    all as f64 / (a.px.len() * 4) as f64
}

fn some_facts() -> facts::Facts {
    let text = |tag, t: &str| facts::Entry { tag, kind: 2, count: t.len() as u32, bytes: t.as_bytes().to_vec() };
    let exif = facts::block(&[text(0x10f, "Camera maker\0")], &[text(0x9003, "2026:12:30 10:00:00\0")], &[text(1, "N\0")]);
    facts::Facts {
        exif: Some(exif),
        xmp: Some(b"<x:xmpmeta xmlns:x='adobe:ns:meta/'/>".to_vec()),
        iptc: Some(vec![0x1c, 2, 0, 0, 2, 0, 4]),
        dpi: Some([300.0; 2]),
    }
}

#[test]
fn depth_profile_and_facts_go_along() {
    for clear in [false, true] {
        let i = Image { space: p3(), ..shades(61, 47, clear) };
        let facts = some_facts();
        for (name, file, iptc) in [
            ("PNG", encode::png(std::slice::from_ref(&i), &facts, &Vec::new()).unwrap(), false),
            ("TIFF", encode::tiff(std::slice::from_ref(&i), &facts, true).unwrap(), true),
            ("plain TIFF", encode::tiff(std::slice::from_ref(&i), &facts, false).unwrap(), true),
            ("Photoshop", encode::psd(&i, &facts).unwrap(), true),
        ] {
            let read = decode::main(&file).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!((read.space == i.space, read.clear), (true, clear), "{name}");
            if name == "Photoshop" && clear {
                assert!(off(&read, &i) < 0.02, "{name}: {}", off(&read, &i));
            } else {
                assert!(deep(&read).px == deep(&i).px, "{name}");
            }
            let found = decode::facts(&file);
            let all = facts::lists(found.exif.as_ref().unwrap()).unwrap();
            assert!(all.main.iter().any(|e| e.bytes == b"Camera maker\0") && all.camera.len() == 1 && all.place.len() == 1, "{name}");
            assert_eq!((&found.xmp, found.dpi), (&facts.xmp, facts.dpi), "{name}");
            assert_eq!(found.iptc.is_some(), iptc, "{name}");
        }
        let eight = i.clone().eighted();
        if !clear {
            let jpeg = encode::jpeg(&eight, &facts, 0.95, None, &[]).unwrap();
            let read = decode::main(&jpeg).unwrap();
            assert!(read.space == i.space && off(&read, &eight) < 2.0, "{}", off(&read, &eight));
            let found = decode::facts(&jpeg);
            assert_eq!((found.exif.is_some(), found.xmp.is_some(), &found.iptc, found.dpi), (true, true, &facts.iptc, facts.dpi));
        }
        for kind in [Kind::Heic, Kind::Avif] {
            if cfg!(windows) {
                continue;
            }
            let file = heif::write(&i, kind, 0.95, &facts).unwrap();
            let read = decode::main(&file).unwrap();
            assert!(matches!(read.px, Pixels::Sixteen(_)) && read.space == i.space && read.clear == clear, "{kind:?}");
            assert!(off(&read, &i) < 3.0, "{kind:?}: {}", off(&read, &i));
            let found = decode::facts(&file);
            assert_eq!((found.exif.is_some(), found.xmp), (true, facts.xmp.clone()), "{kind:?}");
        }
    }
}

#[test]
fn what_takes_no_profile_gets_srgb() {
    let wide = Image { space: p3(), ..shades(60, 40, true).eighted() };
    let plain = wide.clone().in_srgb();
    let opaque = Image { px: plain.px.clone().on_white(), clear: false, ..plain.clone() };
    #[track_caller]
    fn same(file: Vec<u8>, i: &Image, most: f64) {
        let read = decode::main(&file).unwrap();
        assert!(read.space.0.is_none() && off(&read, i) <= most, "{}", off(&read, i));
    }
    same(encode::bmp(&opaque, &some_facts()).unwrap(), &opaque, 0.0);
    same(encode::bmp(&plain, &some_facts()).unwrap(), &plain, 0.0);
    assert!((decode::facts(&encode::bmp(&opaque, &some_facts()).unwrap()).dpi.unwrap()[0] - 300.0).abs() < 1.0);
    // Too many colours for a GIF, whose pixels are only seen through or not.
    same(encode::gif(std::slice::from_ref(&opaque)).unwrap(), &opaque, 9.0);
    // A square picture fills an icon.
    let i = Image { ..shades(256, 256, true).eighted() };
    same(encode::ico(&i).unwrap(), &i, 0.0);
    same(encode::icns(&i).unwrap(), &i, 0.0);
    let small = Image { ..shades(48, 48, true).eighted() };
    same(encode::ico(&small).unwrap(), &small, 0.0);
    let tga = encode::tga(&plain).unwrap();
    assert_eq!(tga.len(), 18 + 60 * 40 * 4 + 26);
    let exr = encode::exr(&wide).unwrap();
    assert!(exr.starts_with(b"\x76\x2f\x31\x01"));
    assert_eq!([0.0, 0.5, 1.0, 0.00001].map(encode::half), [0, 0x3800, 0x3c00, 168]);
}

#[test]
fn animations_and_pages_stay() {
    let all: Vec<Image> = (0..3)
        .map(|n| {
            let mut i = shades(16, 12, false).eighted();
            let Pixels::Eight(p) = &mut i.px else { panic!() };
            p.px.iter_mut().for_each(|p| p[2] = n * 100);
            Image { stays: f64::from(n + 1) / 10.0, ..i }
        })
        .collect();
    for (name, file, moves) in [
        ("GIF", encode::gif(&all).unwrap(), true),
        ("PNG", encode::png(&all, &some_facts(), &Vec::new()).unwrap(), true),
        ("TIFF", encode::tiff(&all, &some_facts(), true).unwrap(), false),
    ] {
        assert!(decode::head(&file).unwrap().many, "{name}");
        let read = decode::frames(&file, 10).unwrap();
        assert_eq!(read.len(), 3, "{name}");
        for (a, b) in read.iter().zip(&all) {
            assert_eq!(off(a, b), 0.0, "{name}");
            assert!(!moves || (a.stays - b.stays).abs() < 0.001, "{name}: {}", a.stays);
        }
        assert_eq!(decode::frames(&file, 2).unwrap().len(), 2);
    }
}

#[test]
fn samples_are_read() {
    for (name, kind, size, clear) in [
        ("dot.heic", Kind::Heic, None, false),
        ("photo.heic", Kind::Heic, None, false),
        ("dot.tiff", Kind::Tiff, None, false),
        ("photo.jpg", Kind::Jpeg, None, false),
        ("dot.png", Kind::Png, Some((160, 100)), false),
    ] {
        let b = sample(name);
        if cfg!(windows) && kind == Kind::Heic {
            continue;
        }
        let head = decode::head(&b).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(head.kind, kind);
        assert!(size.is_none_or(|s| s == (head.w, head.h)), "{name}: {} × {}", head.w, head.h);
        let i = decode::main(&b).unwrap();
        assert_eq!((i.px.size(), i.clear), ((head.w, head.h), clear || head.clear), "{name}");
    }
}

/// All of them were made of `dot.png`, by macOS but for `dot.jxl`.
#[test]
fn every_type_shows_the_same_picture() {
    let dot = decode::main(&sample("dot.png")).unwrap();
    for name in ["dot.tiff", "dot.jp2", "dot.jxl", "dot.psd", "dot.heic", "dot.avif"] {
        let read = decode::main(&sample(name));
        if cfg!(windows) && read.is_err() {
            continue;
        }
        let off = off(&read.unwrap_or_else(|e| panic!("{name}: {e}")), &dot);
        assert!(off < 3.0, "{name}: {off}");
    }
    assert_eq!(decode::main(&sample("dot.icns")).unwrap().px.size(), (128, 128));
}

#[test]
fn an_svg_is_drawn_at_the_size_that_is_asked_for() {
    let svg = b"<svg xmlns='http://www.w3.org/2000/svg' width='40' height='20'><rect width='20' height='20' fill='#f00'/></svg>";
    assert_eq!(drawn(svg, 0).unwrap().px.size(), (80, 40));
    let i = drawn(svg, 400).unwrap();
    let Pixels::Eight(p) = i.px else { panic!() };
    assert_eq!((p.w, p.h, p.px[100 * 400 + 50], p.px[100 * 400 + 350][3]), (400, 200, [255, 0, 0, 255], 0));
}

#[test]
fn damaged_pictures_do_not_crash() {
    let i = shades(23, 17, true);
    let eight = i.clone().eighted();
    let all = [
        encode::png(std::slice::from_ref(&i), &some_facts(), &Vec::new()).unwrap(),
        encode::tiff(std::slice::from_ref(&i), &some_facts(), true).unwrap(),
        encode::psd(&eight, &some_facts()).unwrap(),
        encode::jpeg(&eight, &some_facts(), 0.8, None, &[]).unwrap(),
        encode::gif(&[eight.clone(), eight.clone()]).unwrap(),
        encode::bmp(&eight, &some_facts()).unwrap(),
        encode::ico(&eight).unwrap(),
        encode::icns(&eight).unwrap(),
        b"P3 2 1 255 1 2 3 4 5 6".to_vec(),
        crate::convert::webp::write(23, 17, eight.px.clone().eighted().px.as_flattened()).unwrap(),
        sample("dot.heic"),
        sample("dot.tiff"),
        sample("dot.jp2"),
        sample("dot.jxl"),
        sample("dot.avif"),
    ];
    for (n, whole) in all.iter().enumerate() {
        let look = |b: &[u8]| {
            let _ = (decode::head(b).is_ok(), decode::main(b).is_ok(), decode::frames(b, 5).is_ok(), decode::facts(b), turned(b, 6));
        };
        assert!(decode::main(whole).is_ok() || cfg!(windows), "{n}");
        for k in 0..24 {
            look(&whole[..whole.len() * k / 24]);
        }
        for k in 0..300usize {
            let mut bad = whole.clone();
            // Most of what leads somewhere is at the start.
            let at = if k % 3 == 0 { k * 7919 % bad.len() } else { k * 31 % bad.len().min(400) };
            bad[at] ^= (k as u8) | 0x81;
            look(&bad);
        }
    }
}

/// Reads every picture that `ABP_TRY` lists, and writes a PNG of each in the folder that `ABP_OUT` names.
#[test]
#[ignore = "needs a list of files"]
fn try_files() {
    let list = std::fs::read_to_string(std::env::var_os("ABP_TRY").unwrap()).unwrap();
    let out = std::env::var_os("ABP_OUT").map(PathBuf::from);
    for path in list.lines() {
        let b = std::fs::read(path).unwrap();
        match (decode::head(&b), as_png(Path::new(path))) {
            (Ok(h), Ok(png)) => {
                println!("{path}: {h:?}");
                if let Some(out) = &out {
                    std::fs::write(out.join(format!("{}.png", crate::load::file_name(Path::new(path)))), png).unwrap();
                }
            }
            (h, p) => println!("{path}: {:?} {:?}", h.err(), p.err()),
        }
    }
}
