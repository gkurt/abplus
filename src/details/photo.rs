//! What a picture says about itself: its size and colours, and the facts of EXIF, XMP and IPTC. Everything is read from the bytes with
//! bounds, as any of it can be damaged.

use std::ops::Range;

use super::markup::{plain, value};
use crate::web::archive::latin;

/// Facts in lists longer than this are damage.
const MOST: usize = 1000;

#[derive(Debug, Default)]
pub struct Photo {
    pub size: Option<(u32, u32)>,
    /// Bits of each colour.
    pub depth: Option<u32>,
    pub colours: Option<String>,
    /// The name of the colour profile.
    pub profile: Option<String>,
    /// Pixels in an inch.
    pub dots: Option<(f64, f64)>,
    pub facts: Vec<(&'static str, String)>,
    /// Where it was taken: degrees north and east.
    pub place: Option<(f64, f64)>,
    pub height: Option<f64>,
}

impl Photo {
    /// `None` for a file that isn't a picture of a kind read here.
    pub fn read(b: &[u8]) -> Option<Photo> {
        let mut out = Photo::default();
        match b {
            [0xff, 0xd8, 0xff, ..] => out.jpeg(b),
            [0x89, b'P', b'N', b'G', ..] => out.png(b),
            [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => out.webp(b),
            [b'I', b'I', 42, 0, ..] | [b'M', b'M', 0, 42, ..] => out.tiff(b, true),
            [b'8', b'B', b'P', b'S', ..] => out.photoshop(b),
            [b'G', b'I', b'F', b'8', ..] => {
                out.size = Some((le(b, 6, 2)? as u32, le(b, 8, 2)? as u32));
            }
            [b'B', b'M', ..] => {
                out.size = Some((le(b, 18, 4)? as u32, (le(b, 22, 4)? as u32 as i32).unsigned_abs()));
                out.colours = le(b, 28, 2).map(|n| format!("{n} bits a pixel"));
            }
            _ if b.get(4..8) == Some(b"ftyp") && b.get(8..32).is_some_and(is_heif) => out.heif(b),
            _ => return None,
        }
        Some(out)
    }

    /// Adds a fact, unless a better source had it.
    fn say(&mut self, name: &'static str, what: impl AsRef<str>) {
        let what = crate::media::subtitles::tidy(what.as_ref()).split_whitespace().collect::<Vec<_>>().join(" ");
        if !what.is_empty() && !self.facts.iter().any(|f| f.0 == name) {
            self.facts.push((name, what.chars().take(2000).collect()));
        }
    }

    // Kinds of files.

    fn jpeg(&mut self, b: &[u8]) {
        let (mut at, mut profile) = (2, Vec::new());
        // Better facts come first, so XMP and IPTC wait.
        let (mut xmp, mut iptc) = (None, None);
        while let (Some(0xff), Some(kind)) = (b.get(at), b.get(at + 1).copied()) {
            if kind == 0xff {
                at += 1;
                continue;
            }
            if matches!(kind, 0x01 | 0xd0..=0xd8) {
                at += 2;
                continue;
            }
            let Some(len) = be(b, at + 2, 2).filter(|l| *l >= 2) else { break };
            let Some(part) = b.get(at + 4..at + 2 + len as usize) else { break };
            match kind {
                0xc0..=0xcf if !matches!(kind, 0xc4 | 0xc8 | 0xcc) && part.len() > 5 => {
                    self.depth = Some(part[0].into());
                    self.size = Some((be(part, 3, 2).unwrap_or(0) as u32, be(part, 1, 2).unwrap_or(0) as u32));
                    self.colours = Some(
                        match part[5] {
                            1 => "Grey",
                            4 => "CMYK",
                            _ => "Colour",
                        }
                        .into(),
                    );
                }
                0xe0 if part.starts_with(b"JFIF\0") => {
                    let per = match part.get(7) {
                        Some(1) => 1.0,
                        Some(2) => 2.54,
                        _ => 0.0,
                    };
                    self.dots_of(be(part, 8, 2).unwrap_or(0) as f64 * per, be(part, 10, 2).unwrap_or(0) as f64 * per);
                }
                0xe1 if part.starts_with(b"Exif\0") => self.tiff(part.get(6..).unwrap_or_default(), false),
                0xe1 if part.starts_with(b"http://ns.adobe.com/xap/1.0/\0") => xmp = Some(&part[29..]),
                0xe2 if part.starts_with(b"ICC_PROFILE\0") && profile.len() < 4 << 20 => {
                    profile.extend_from_slice(part.get(14..).unwrap_or_default())
                }
                0xed if part.starts_with(b"Photoshop 3.0\0") => iptc = Some(&part[14..]),
                0xda | 0xd9 => break,
                _ => {}
            }
            at += 2 + len as usize;
        }
        self.profile = icc(&profile).or(self.profile.take());
        if let Some(x) = xmp {
            self.xmp(x);
        }
        if let Some(i) = iptc {
            self.resources(i);
        }
    }

    fn png(&mut self, b: &[u8]) {
        let mut at = 8;
        while let (Some(len), Some(kind)) = (be(b, at, 4), b.get(at + 4..at + 8)) {
            let Some(part) = (at + 8).checked_add(len as usize).and_then(|end| b.get(at + 8..end)) else { break };
            match kind {
                b"IHDR" => {
                    self.size = be(part, 0, 4).zip(be(part, 4, 4)).map(|(w, h)| (w as u32, h as u32));
                    self.depth = part.get(8).map(|d| u32::from(*d));
                    self.colours = part.get(9).map(|c| {
                        match c {
                            0 => "Grey",
                            3 => "A palette",
                            4 => "Grey, transparent",
                            6 => "Colour, transparent",
                            _ => "Colour",
                        }
                        .into()
                    });
                }
                b"pHYs" if part.get(8) == Some(&1) => {
                    self.dots_of(be(part, 0, 4).unwrap_or(0) as f64 * 0.0254, be(part, 4, 4).unwrap_or(0) as f64 * 0.0254);
                }
                b"sRGB" => self.profile = Some("sRGB".into()),
                b"iCCP" => self.profile = part.split(|c| *c == 0).next().map(latin).filter(|n| !n.is_empty()),
                b"eXIf" => self.tiff(part, false),
                b"tEXt" | b"iTXt" => {
                    let (name, rest) = part.split_at(part.iter().position(|c| *c == 0).unwrap_or(part.len()));
                    if name == b"XML:com.adobe.xmp" {
                        self.xmp(rest);
                    } else {
                        let words = if kind == b"tEXt" {
                            latin(rest.get(1..).unwrap_or_default())
                        } else {
                            // After two bytes on compression come a language and a translated name.
                            let words = rest.get(3..).filter(|_| rest.get(1) == Some(&0)).unwrap_or_default().splitn(3, |c| *c == 0).nth(2);
                            String::from_utf8_lossy(words.unwrap_or_default()).into_owned()
                        };
                        match name {
                            b"Title" => self.say("Title", words),
                            b"Author" => self.say("Author", words),
                            b"Description" | b"Comment" => self.say("Description", words),
                            b"Copyright" => self.say("Copyright", words),
                            b"Software" => self.say("Made with", words),
                            b"Creation Time" => self.say("Taken", words),
                            b"parameters" | b"prompt" => self.say("Made from the text", words),
                            _ => {}
                        }
                    }
                }
                b"IEND" => break,
                _ => {}
            }
            at += 12 + len as usize;
        }
    }

    fn webp(&mut self, b: &[u8]) {
        let mut at = 12;
        while let (Some(kind), Some(len)) = (b.get(at..at + 4), le(b, at + 4, 4)) {
            let Some(part) = (at + 8).checked_add(len as usize).and_then(|end| b.get(at + 8..end)) else { break };
            match kind {
                b"VP8X" => self.size = le(part, 4, 3).zip(le(part, 7, 3)).map(|(w, h)| (w as u32 + 1, h as u32 + 1)),
                b"VP8 " if self.size.is_none() => {
                    self.size = le(part, 6, 2).zip(le(part, 8, 2)).map(|(w, h)| (w as u32 & 0x3fff, h as u32 & 0x3fff));
                }
                b"VP8L" => {
                    let bits = le(part, 1, 4).unwrap_or(0) as u32;
                    self.size = self.size.or(Some(((bits & 0x3fff) + 1, (bits >> 14 & 0x3fff) + 1)));
                    self.say("Compression", "Without loss");
                }
                b"EXIF" => self.tiff(part.strip_prefix(b"Exif\0\0").unwrap_or(part), false),
                b"XMP " => self.xmp(part),
                b"ICCP" => self.profile = icc(part),
                _ => {}
            }
            at += 8 + len as usize + (len as usize & 1);
        }
        self.depth = Some(8);
    }

    fn photoshop(&mut self, b: &[u8]) {
        self.size = be(b, 18, 4).zip(be(b, 14, 4)).map(|(w, h)| (w as u32, h as u32));
        self.depth = be(b, 22, 2).map(|d| d as u32);
        self.colours = be(b, 24, 2).map(|m| {
            match m {
                0 => "Black and white",
                1 | 8 => "Grey",
                2 => "A palette",
                4 => "CMYK",
                9 => "Lab",
                _ => "Colour",
            }
            .into()
        });
        let skip = 30 + be(b, 26, 4).unwrap_or(0) as usize;
        let len = be(b, skip, 4).unwrap_or(0) as usize;
        self.resources(b.get(skip + 4..(skip + 4 + len).min(b.len())).unwrap_or_default());
    }

    /// The parts of a Photoshop file that a JPEG can have too.
    fn resources(&mut self, b: &[u8]) {
        let mut at = 0;
        while b.get(at..at + 4) == Some(b"8BIM") {
            let Some(name) = b.get(at + 6).map(|n| (usize::from(*n) + 2) & !1) else { break };
            let (Some(id), Some(len)) = (be(b, at + 4, 2), be(b, at + 6 + name, 4)) else { break };
            let start = at + 10 + name;
            let Some(part) = start.checked_add(len as usize).and_then(|end| b.get(start..end)) else { break };
            match id {
                0x03ed => self.dots_of(be(part, 0, 4).unwrap_or(0) as f64 / 65536.0, be(part, 8, 4).unwrap_or(0) as f64 / 65536.0),
                0x0404 => self.iptc(part),
                0x040f => self.profile = icc(part).or(self.profile.take()),
                0x0422 => self.tiff(part, false),
                0x0424 => self.xmp(part),
                _ => {}
            }
            at = start + ((len as usize + 1) & !1);
        }
    }

    /// HEIC and AVIF: boxes like those of MP4, with a list of where each item is.
    fn heif(&mut self, b: &[u8]) {
        let Some(meta) = boxes(b, 0..b.len()).find(|x| &x.0 == b"meta").map(|x| x.1.start + 4..x.1.end) else { return };
        let mut items: Vec<(u64, [u8; 4], bool)> = Vec::new();
        for (kind, r) in boxes(b, meta.clone()) {
            let wide = b.get(r.start) != Some(&0);
            match &kind {
                b"iprp" => {
                    let Some((_, all)) = boxes(b, r).find(|x| &x.0 == b"ipco") else { continue };
                    for (kind, p) in boxes(b, all).take(MOST) {
                        match &kind {
                            // Tiles and small previews have a size too.
                            b"ispe" => {
                                let new = be(b, p.start + 4, 4).zip(be(b, p.start + 8, 4)).map(|(w, h)| (w as u32, h as u32));
                                let area = |s: Option<(u32, u32)>| s.map_or(0, |(w, h)| u64::from(w) * u64::from(h));
                                if area(new) > area(self.size) {
                                    self.size = new;
                                }
                            }
                            b"pixi" if self.depth.is_none() => self.depth = b.get(p.start + 5).map(|d| u32::from(*d)),
                            b"colr" => match b.get(p.start..p.start + 4) {
                                Some(b"prof" | b"rICC") => self.profile = icc(b.get(p.start + 4..p.end).unwrap_or_default()).or(self.profile.take()),
                                Some(b"nclx") if self.profile.is_none() => {
                                    let n = |i: usize| be(b, p.start + 4 + i, 2).map_or(2, |n| n.min(255) as u8);
                                    self.profile = super::film::colour([n(0), n(2), n(4)]);
                                }
                                _ => {}
                            },
                            _ => {}
                        }
                    }
                }
                b"iinf" => {
                    let start = r.start + if wide { 8 } else { 6 };
                    for (kind, e) in boxes(b, start..r.end.max(start)).take(MOST) {
                        let version = b.get(e.start).copied().unwrap_or(0);
                        if &kind != b"infe" || version < 2 {
                            continue;
                        }
                        let id = if version == 2 { 2 } else { 4 };
                        let Some(name) = b.get(e.start + 6 + id..e.start + 10 + id) else { continue };
                        let words = b.get(e.start + 10 + id..e.end).unwrap_or_default();
                        let xmp = words.windows(19).any(|w| w == b"application/rdf+xml");
                        items.push((be(b, e.start + 4, id).unwrap_or(0), name.try_into().unwrap_or_default(), xmp));
                    }
                }
                _ => {}
            }
        }
        let Some((_, places)) = boxes(b, meta).find(|x| &x.0 == b"iloc") else { return };
        let mut xmp = None;
        for (id, at) in item_places(b, places) {
            let Some((_, kind, is_xmp)) = items.iter().find(|i| i.0 == id) else { continue };
            let Some(part) = b.get(at) else { continue };
            if kind == b"Exif" {
                let skip = be(part, 0, 4).unwrap_or(0) as usize + 4;
                let tiff = part.get(skip..).unwrap_or_default();
                self.tiff(tiff.strip_prefix(b"Exif\0\0").unwrap_or(tiff), false);
            } else if kind == b"mime" && *is_xmp {
                xmp = Some(part);
            }
        }
        if let Some(x) = xmp {
            self.xmp(x);
        }
    }

    // Kinds of facts.

    /// EXIF, which is in the form of a TIFF file. `whole` for a file that is one.
    fn tiff(&mut self, b: &[u8], whole: bool) {
        let big = b.starts_with(b"MM");
        let t = Tiff { b, big };
        let Some(start) = t.number(4, 4) else { return };
        let main = t.list(start as usize);
        let find = |list: &[Entry], tag: u16| list.iter().find(|e| e.tag == tag).cloned();
        let text = |list: &[Entry], tag: u16| find(list, tag).map(|e| t.text(&e)).unwrap_or_default();
        let number = |list: &[Entry], tag: u16| find(list, tag).and_then(|e| t.value(&e, 0));
        let inner = |tag: u16| number(&main, tag).map(|at| t.list(at as usize)).unwrap_or_default();
        let (exif, gps) = (inner(0x8769), inner(0x8825));
        let mut dots = (number(&main, 0x011a).unwrap_or(0.0), number(&main, 0x011b).unwrap_or(0.0));
        match number(&main, 0x0128) {
            Some(3.0) => dots = (dots.0 * 2.54, dots.1 * 2.54),
            Some(1.0) => dots = (0.0, 0.0),
            _ => {}
        }
        self.dots_of(dots.0, dots.1);
        if whole {
            // The largest of all pictures in it is the one that a raw file is for.
            let mut lists = vec![main.clone()];
            let inside = find(&main, 0x014a);
            lists.extend((0..inside.as_ref().map_or(0, |e| e.count.min(20))).filter_map(|i| Some(t.list(t.value(inside.as_ref()?, i)? as usize))));
            let size = |l: &Vec<Entry>| Some((number(l, 0x0100)? as u32, number(l, 0x0101)? as u32));
            let best = lists.iter().max_by_key(|l| size(l).map_or(0, |(w, h)| u64::from(w) * u64::from(h)));
            if let Some(l) = best {
                self.size = size(l);
                self.depth = number(l, 0x0102).map(|d| d as u32);
                self.colours = number(l, 0x0106).map(|c| {
                    match c as u32 {
                        0 | 1 => "Grey",
                        3 => "A palette",
                        5 => "CMYK",
                        8 => "Lab",
                        32803 | 34892 => "Raw",
                        _ => "Colour",
                    }
                    .into()
                });
            }
            for (tag, use_it) in [(0x02bc, Photo::xmp as fn(&mut Photo, &[u8])), (0x83bb, Photo::iptc)] {
                if let Some(e) = find(&main, tag) {
                    use_it(self, t.bytes(&e));
                }
            }
            if let Some(e) = find(&main, 0x8773) {
                self.profile = icc(t.bytes(&e));
            }
        }
        let (make, model) = (text(&main, 0x010f), text(&main, 0x0110));
        let first = make.split_whitespace().next().unwrap_or_default().to_lowercase();
        self.say("Camera", if model.to_lowercase().starts_with(&first) { model } else { format!("{make} {model}") });
        let (maker, lens) = (text(&exif, 0xa433), text(&exif, 0xa434));
        self.say("Lens", if lens.to_lowercase().contains(&maker.to_lowercase()) { lens } else { format!("{maker} {lens}") });
        if let Some(s) = number(&exif, 0x829a).filter(|s| *s > 0.0) {
            self.say("Exposure", if s < 0.3 { format!("1/{} s", (1.0 / s).round()) } else { format!("{} s", short(s)) });
        }
        if let Some(f) = number(&exif, 0x829d).filter(|f| *f > 0.0) {
            self.say("Aperture", format!("f/{}", short(f)));
        }
        if let Some(i) = number(&exif, 0x8827).filter(|i| *i > 0.0) {
            self.say("Sensitivity", format!("ISO {i}"));
        }
        if let Some(f) = number(&exif, 0x920a).filter(|f| *f > 0.0) {
            let film = number(&exif, 0xa405).filter(|f| *f > 0.0).map(|f| format!(" ({f} mm on 35 mm film)")).unwrap_or_default();
            self.say("Focal length", format!("{} mm{film}", short(f)));
        }
        if let Some(v) = number(&exif, 0x9204).filter(|v| *v != 0.0 && v.abs() < 100.0) {
            self.say("Exposure correction", format!("{}{} EV", if v > 0.0 { "+" } else { "" }, short(v)));
        }
        if let Some(f) = number(&exif, 0x9209) {
            self.say("Flash", if f as u32 & 1 == 1 { "On" } else { "Off" });
        }
        let program = number(&exif, 0x8822).and_then(|p| {
            ["Manual", "Automatic", "Chosen aperture", "Chosen exposure time", "Creative", "Action", "Portrait", "Landscape"]
                .get((p as usize).checked_sub(1)?)
        });
        self.say("Program", program.copied().unwrap_or_default());
        // `2026:12:29 14:05:00`, with the difference to UTC apart from it.
        let date = |list: &[Entry], tag: u16| {
            let t = text(list, tag);
            let (day, time) = t.split_once(' ').unwrap_or((&t, ""));
            (day.len() == 10 && !day.starts_with("0000")).then(|| format!("{} {time}", day.replace(':', "-")))
        };
        let zone = Some(text(&exif, 0x9011)).filter(|z| !z.is_empty()).map(|z| format!(" (UTC{z})")).unwrap_or_default();
        self.say("Taken", date(&exif, 0x9003).map(|d| d + &zone).unwrap_or_default());
        self.say("Changed", date(&main, 0x0132).unwrap_or_default());
        self.say("Description", text(&main, 0x010e));
        self.say("Author", text(&main, 0x013b));
        self.say("Copyright", text(&main, 0x8298));
        self.say("Made with", text(&main, 0x0131));
        self.say("Owner of the camera", text(&exif, 0xa430));
        self.say("Number of the camera", text(&exif, 0xa431));
        if let Some(turn) = number(&main, 0x0112).filter(|o| *o > 1.0) {
            let how = [
                "",
                "",
                "Mirrored",
                "Upside down",
                "Upside down and mirrored",
                "Turned and mirrored",
                "Turned to the right",
                "Turned and mirrored",
                "Turned to the left",
            ];
            self.say("Shown", how.get(turn as usize).copied().unwrap_or_default());
        }
        if self.profile.is_none() && number(&exif, 0xa001) == Some(1.0) {
            self.profile = Some("sRGB".into());
        }
        let angle = |tag: u16, side: u16, back: &str| {
            let e = find(&gps, tag)?;
            let v = t.value(&e, 0)? + t.value(&e, 1).unwrap_or(0.0) / 60.0 + t.value(&e, 2).unwrap_or(0.0) / 3600.0;
            Some(if text(&gps, side).eq_ignore_ascii_case(back) { -v } else { v })
        };
        self.found(angle(2, 1, "S").zip(angle(4, 3, "W")));
        if let Some(h) = number(&gps, 6).filter(|_| self.place.is_some() && self.height.is_none()) {
            self.height = Some(if number(&gps, 5) == Some(1.0) { -h } else { h });
        }
    }

    fn found(&mut self, place: Option<(f64, f64)>) {
        // Cameras without a signal write zeros.
        let real = |p: &(f64, f64)| p.0.abs() <= 90.0 && p.1.abs() <= 180.0 && (p.0 != 0.0 || p.1 != 0.0);
        self.place = self.place.or(place.filter(real));
    }

    fn dots_of(&mut self, x: f64, y: f64) {
        if self.dots.is_none() && x > 0.0 && y > 0.0 && x < 1e6 && y < 1e6 {
            self.dots = Some((x, y));
        }
    }

    fn xmp(&mut self, b: &[u8]) {
        let text = String::from_utf8_lossy(&b[..b.len().min(4 << 20)]);
        const NAMES: [(&str, &str); 19] = [
            ("dc:title", "Title"),
            ("photoshop:Headline", "Headline"),
            ("dc:description", "Description"),
            ("dc:creator", "Author"),
            ("dc:rights", "Copyright"),
            ("dc:subject", "Keywords"),
            ("tiff:Model", "Camera"),
            ("exifEX:LensModel", "Lens"),
            ("aux:Lens", "Lens"),
            ("exif:DateTimeOriginal", "Taken"),
            ("photoshop:DateCreated", "Taken"),
            ("xmp:CreateDate", "Taken"),
            ("xmp:ModifyDate", "Changed"),
            ("xmp:CreatorTool", "Made with"),
            ("photoshop:City", "City"),
            ("photoshop:State", "State"),
            ("photoshop:Country", "Country"),
            ("photoshop:Credit", "Credit"),
            ("xmp:Rating", "Rating"),
        ];
        for (name, say) in NAMES {
            if let Some(v) = value(&text, name) {
                let date = matches!(say, "Taken" | "Changed") && v.len() >= 16;
                self.say(say, if date { v.replacen('T', " ", 1) } else { v });
            }
        }
        if value(&text, "Iptc4xmpExt:DigitalSourceType").is_some_and(|v| v.contains("rainedAlgorithmicMedia")) {
            self.say("Source", "Made by artificial intelligence, as the file says");
        }
        // `41,0.5N`, or with seconds.
        let angle = |name: &str| {
            let v = value(&text, name)?;
            let side = v.chars().last()?;
            let parts: Vec<f64> = v.trim_end_matches(char::is_alphabetic).split(',').map(|p| p.trim().parse().ok()).collect::<Option<_>>()?;
            let whole = parts.iter().rev().fold(0.0, |all, p| all / 60.0 + p);
            Some(if matches!(side, 'S' | 'W') { -whole } else { whole })
        };
        self.found(angle("exif:GPSLatitude").zip(angle("exif:GPSLongitude")));
    }

    fn iptc(&mut self, b: &[u8]) {
        let (mut at, mut keywords, mut seen) = (0, Vec::new(), 0);
        while b.get(at) == Some(&0x1c) && seen < MOST {
            let (Some(record), Some(set), Some(len)) = (b.get(at + 1), b.get(at + 2), be(b, at + 3, 2)) else { break };
            let Some(part) = b.get(at + 5..at + 5 + len as usize) else { break };
            at += 5 + len as usize;
            seen += 1;
            if *record != 2 {
                continue;
            }
            let words = String::from_utf8(part.to_vec()).unwrap_or_else(|_| latin(part));
            match set {
                5 => self.say("Title", words),
                25 => keywords.push(words),
                80 => self.say("Author", words),
                90 => self.say("City", words),
                95 => self.say("State", words),
                101 => self.say("Country", words),
                105 => self.say("Headline", words),
                110 => self.say("Credit", words),
                116 => self.say("Copyright", words),
                120 => self.say("Description", words),
                _ => {}
            }
        }
        self.say("Keywords", keywords.join(", "));
    }
}

fn is_heif(brands: &[u8]) -> bool {
    brands.as_chunks::<4>().0.iter().any(|b| matches!(b, b"heic" | b"heix" | b"mif1" | b"msf1" | b"avif" | b"avis" | b"heim" | b"hevc"))
}

/// Without zeros at the end.
fn short(n: f64) -> String {
    let t = format!("{n:.2}");
    t.trim_end_matches('0').trim_end_matches('.').to_owned()
}

pub fn be(b: &[u8], at: usize, count: usize) -> Option<u64> {
    Some(b.get(at..at.checked_add(count)?)?.iter().fold(0, |all, x| all << 8 | u64::from(*x)))
}

pub fn le(b: &[u8], at: usize, count: usize) -> Option<u64> {
    Some(b.get(at..at.checked_add(count)?)?.iter().rev().fold(0, |all, x| all << 8 | u64::from(*x)))
}

fn boxes(b: &[u8], within: Range<usize>) -> impl Iterator<Item = ([u8; 4], Range<usize>)> {
    crate::media::film::boxes(b, within).map(|(kind, _, r)| (kind, r))
}

/// Where the items of a HEIF file are, as far as each is in one piece.
fn item_places(b: &[u8], r: Range<usize>) -> Vec<(u64, Range<usize>)> {
    let read = || -> Option<Vec<(u64, Range<usize>)>> {
        let version = *b.get(r.start)?;
        let (sizes, more) = (*b.get(r.start + 4)?, *b.get(r.start + 5)?);
        let (place, length, base) = (usize::from(sizes >> 4), usize::from(sizes & 15), usize::from(more >> 4));
        let index = if version > 0 { usize::from(more & 15) } else { 0 };
        let wide = if version < 2 { 2 } else { 4 };
        let count = be(b, r.start + 6, wide)?;
        let (mut at, mut out) = (r.start + 6 + wide, Vec::new());
        for _ in 0..count.min(MOST as u64 * 10) {
            let id = be(b, at, wide)?;
            at += wide;
            // Items that are beside the list or made from others are not needed.
            let elsewhere = version > 0 && be(b, at, 2)? & 15 != 0;
            at += if version > 0 { 4 } else { 2 };
            let from = be(b, at, base)?;
            let parts = be(b, at + base, 2)?;
            at += base + 2;
            for _ in 0..parts {
                let start = usize::try_from(from.checked_add(be(b, at + index, place)?)?).ok()?;
                let len = usize::try_from(be(b, at + index + place, length)?).ok()?;
                at += index + place + length;
                if parts == 1 && !elsewhere {
                    out.push((id, start..start.checked_add(len)?));
                }
            }
        }
        Some(out)
    };
    read().unwrap_or_default()
}

/// The name in a colour profile.
fn icc(b: &[u8]) -> Option<String> {
    let count = be(b, 128, 4)?.min(100) as usize;
    let tag = (0..count).map(|i| 132 + i * 12).find(|at| b.get(*at..*at + 4) == Some(b"desc"))?;
    let at = be(b, tag + 4, 4)? as usize;
    let name = match b.get(at..at + 4)? {
        b"mluc" => {
            let (len, from) = (be(b, at + 20, 4)? as usize, be(b, at + 24, 4)? as usize);
            let wide = b.get(at.checked_add(from)?..at.checked_add(from)?.checked_add(len)?)?;
            String::from_utf16_lossy(&wide.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c)).collect::<Vec<_>>())
        }
        _ => latin(b.get(at + 12..at.checked_add(12)?.checked_add(be(b, at + 8, 4)? as usize)?)?),
    };
    let name = plain(name.trim_matches(['\0', ' ']));
    (!name.is_empty()).then(|| if name.starts_with("sRGB") { "sRGB".into() } else { name.chars().take(100).collect() })
}

// TIFF -------------------------------------------------------------------------------------------

struct Tiff<'a> {
    b: &'a [u8],
    big: bool,
}

#[derive(Clone)]
struct Entry {
    tag: u16,
    kind: u16,
    count: usize,
    at: usize,
}

impl Tiff<'_> {
    fn number(&self, at: usize, count: usize) -> Option<u64> {
        if self.big { be(self.b, at, count) } else { le(self.b, at, count) }
    }

    fn list(&self, at: usize) -> Vec<Entry> {
        let count = self.number(at, 2).unwrap_or(0) as usize;
        let one = |i: usize| {
            let at = at + 2 + i * 12;
            let (tag, kind, count) = (self.number(at, 2)? as u16, self.number(at + 2, 2)? as u16, self.number(at + 4, 4)? as usize);
            let fits = count.checked_mul(width(kind))? <= 4;
            Some(Entry { tag, kind, count, at: if fits { at + 8 } else { self.number(at + 8, 4)? as usize } })
        };
        (0..count.min(MOST)).map_while(one).collect()
    }

    fn bytes(&self, e: &Entry) -> &[u8] {
        e.count.checked_mul(width(e.kind)).and_then(|len| self.b.get(e.at..e.at.checked_add(len)?)).unwrap_or_default()
    }

    fn text(&self, e: &Entry) -> String {
        if e.kind != 2 && e.kind != 7 {
            return String::new();
        }
        let b = self.bytes(e);
        let b = &b[..b.iter().position(|c| *c == 0).unwrap_or(b.len()).min(8000)];
        String::from_utf8(b.to_vec()).unwrap_or_else(|_| latin(b)).trim().to_owned()
    }

    fn value(&self, e: &Entry, i: usize) -> Option<f64> {
        if i >= e.count {
            return None;
        }
        let wide = width(e.kind);
        let at = e.at.checked_add(i.checked_mul(wide)?)?;
        let v = match e.kind {
            // Fractions, the second kind with a sign.
            5 => self.number(at, 4)? as f64 / self.number(at + 4, 4)? as f64,
            10 => f64::from(self.number(at, 4)? as u32 as i32) / f64::from(self.number(at + 4, 4)? as u32 as i32),
            9 => f64::from(self.number(at, 4)? as u32 as i32),
            11 => f64::from(f32::from_bits(self.number(at, 4)? as u32)),
            12 => f64::from_bits(self.number(at, 8)?),
            _ => self.number(at, wide)? as f64,
        };
        v.is_finite().then_some(v)
    }
}

fn width(kind: u16) -> usize {
    match kind {
        3 | 8 => 2,
        4 | 9 | 11 | 13 => 4,
        5 | 10 | 12 => 8,
        _ => 1,
    }
}
