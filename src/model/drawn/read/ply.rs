//! PLY, as text or bytes, of faces or only of points.

use super::super::scene::{Kind, Material, Mesh, Scene, small, smooth};
use super::{DAMAGED, MOST, corner, triangles, words};

#[derive(Clone, Copy, PartialEq)]
enum Form {
    Text,
    Little,
    Big,
}

#[derive(Clone, Copy)]
struct Number {
    size: usize,
    /// `i`, `u` or `f`.
    kind: u8,
}

struct Property {
    name: Vec<u8>,
    /// How its count is written, for a list.
    list: Option<Number>,
    each: Number,
}

struct Element {
    name: Vec<u8>,
    count: usize,
    properties: Vec<Property>,
}

fn named(name: &[u8]) -> Option<Number> {
    let (size, kind) = match name {
        b"char" | b"int8" => (1, b'i'),
        b"uchar" | b"uint8" => (1, b'u'),
        b"short" | b"int16" => (2, b'i'),
        b"ushort" | b"uint16" => (2, b'u'),
        b"int" | b"int32" => (4, b'i'),
        b"uint" | b"uint32" => (4, b'u'),
        b"float" | b"float32" => (4, b'f'),
        b"double" | b"float64" => (8, b'f'),
        _ => return None,
    };
    Some(Number { size, kind })
}

/// What comes after the header, number by number.
struct Body<'a> {
    rest: &'a [u8],
    form: Form,
}

impl Body<'_> {
    fn next(&mut self, n: Number) -> Option<f64> {
        if self.form == Form::Text {
            let start = self.rest.iter().position(|b| !b.is_ascii_whitespace())?;
            let rest = &self.rest[start..];
            let end = rest.iter().position(u8::is_ascii_whitespace).unwrap_or(rest.len());
            self.rest = &rest[end..];
            return std::str::from_utf8(&rest[..end]).ok()?.parse().ok();
        }
        let (own, rest) = self.rest.split_at_checked(n.size)?;
        self.rest = rest;
        let mut b = [0; 8];
        b[..n.size].copy_from_slice(own);
        if self.form == Form::Big {
            b[..n.size].reverse();
        }
        let raw = u64::from_le_bytes(b);
        Some(match (n.kind, n.size) {
            (b'f', 4) => f32::from_bits(raw as u32).into(),
            (b'f', _) => f64::from_bits(raw),
            (b'i', size) => ((raw << (64 - size * 8)) as i64 >> (64 - size * 8)) as f64,
            _ => raw as f64,
        })
    }
}

fn header(bytes: &[u8]) -> Option<(Form, Vec<Element>, &[u8])> {
    let mut rest = bytes;
    let mut form = None;
    let mut all: Vec<Element> = Vec::new();
    loop {
        let end = rest.iter().take(4096).position(|b| *b == b'\n' || *b == b'\r')?;
        let line = &rest[..end];
        let two = rest[end..].starts_with(b"\r\n");
        rest = &rest[end + if two { 2 } else { 1 }..];
        let w: Vec<&[u8]> = words(line).collect();
        match w[..] {
            [b"format", kind, ..] => {
                form = Some(match kind {
                    b"ascii" => Form::Text,
                    b"binary_little_endian" => Form::Little,
                    b"binary_big_endian" => Form::Big,
                    _ => return None,
                })
            }
            [b"element", name, count] => {
                let count = std::str::from_utf8(count).ok()?.parse().ok()?;
                all.push(Element { name: name.to_vec(), count, properties: Vec::new() });
            }
            [b"property", b"list", count, each, name] => {
                all.last_mut()?.properties.push(Property { name: name.to_vec(), list: Some(named(count)?), each: named(each)? })
            }
            [b"property", each, name] => all.last_mut()?.properties.push(Property { name: name.to_vec(), list: None, each: named(each)? }),
            [b"end_header"] => return Some((form?, all, rest)),
            _ => {}
        }
        if all.len() > 100 || all.last().is_some_and(|e| e.properties.len() > 1000) {
            return None;
        }
    }
}

pub fn read(bytes: &[u8]) -> Result<Scene, String> {
    let (form, elements, rest) = header(bytes.strip_prefix(b"ply").ok_or(DAMAGED)?).ok_or(DAMAGED)?;
    let mut body = Body { rest, form };
    let (mut vertices, mut indices) = (Vec::new(), Vec::new());
    let (mut coloured, mut turned) = (false, false);
    'all: for e in &elements {
        // Something without any bytes could be there any number of times.
        if e.properties.is_empty() {
            continue;
        }
        let corners = e.name == b"vertex";
        // What each number of a corner is for.
        let slots: Vec<usize> = e
            .properties
            .iter()
            .map(|p| {
                let names: [&[&[u8]]; 12] = [
                    &[b"x"],
                    &[b"y"],
                    &[b"z"],
                    &[b"nx"],
                    &[b"ny"],
                    &[b"nz"],
                    &[b"red", b"diffuse_red", b"r"],
                    &[b"green", b"diffuse_green", b"g"],
                    &[b"blue", b"diffuse_blue", b"b"],
                    &[b"alpha"],
                    &[b"s", b"u", b"texture_u"],
                    &[b"t", b"v", b"texture_v"],
                ];
                names.iter().position(|n| n.contains(&&*p.name)).unwrap_or(12)
            })
            .collect();
        if corners {
            coloured = slots.contains(&6);
            turned = slots.contains(&3);
            if e.count > MOST / 3 {
                return Err(super::TOO_LARGE.into());
            }
        }
        for _ in 0..e.count {
            let mut said = [0.0f64; 13];
            said[9] = f64::NAN;
            for (p, slot) in e.properties.iter().zip(&slots) {
                let Some(kind) = p.list else {
                    let Some(mut v) = body.next(p.each) else { break 'all };
                    if (6..10).contains(slot) && p.each.kind == b'f' {
                        v *= 255.0;
                    } else if (6..10).contains(slot) && p.each.size == 2 {
                        v /= 257.0;
                    }
                    said[*slot] = v;
                    continue;
                };
                let Some(count) = body.next(kind).filter(|c| *c >= 0.0 && *c < 1e6) else { break 'all };
                let face = e.name == b"face" && matches!(&*p.name, b"vertex_indices" | b"vertex_index");
                let (mut first, mut last) = (None, None);
                for i in 0..count as usize {
                    let Some(v) = body.next(p.each) else { break 'all };
                    if !face {
                        continue;
                    }
                    let v = if v >= 0.0 && v < f64::from(u32::MAX) { v as u32 } else { u32::MAX };
                    if let (Some(a), Some(b), true) = (first, last, i > 1) {
                        indices.push([a, b, v]);
                    }
                    first = first.or(Some(v));
                    last = Some(v);
                }
                if indices.len() > MOST / 3 {
                    return Err(super::TOO_LARGE.into());
                }
            }
            if corners {
                let f = |i: usize| said[i] as f32;
                let mut v = corner([f(0), f(1), f(2)]);
                if turned {
                    v.normal = small([f(3), f(4), f(5)]);
                }
                if coloured {
                    v.colour = [said[6], said[7], said[8], 255.0].map(|c| c.clamp(0.0, 255.0).round() as u8);
                }
                v.uv = [f(10), 1.0 - f(11)];
                vertices.push(v);
            }
        }
    }
    let count = vertices.len() as u32;
    let faces: Vec<u32> = indices.into_iter().filter(|t| t.iter().all(|i| *i < count)).flatten().collect();
    let mut scene = Scene { materials: vec![if coloured { Material::white() } else { Material::plain() }], ..Scene::default() };
    if faces.is_empty() {
        scene.materials[0].unlit = true;
        scene.put(Mesh { kind: Kind::Points, ..triangles(vertices, (0..count).collect(), 0) });
        return Ok(scene);
    }
    let mut mesh = triangles(vertices, faces, 0);
    if !turned {
        smooth(&mut mesh, true);
    }
    scene.put(mesh);
    Ok(scene)
}
