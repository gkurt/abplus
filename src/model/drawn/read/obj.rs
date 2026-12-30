//! Wavefront OBJ, with its materials and their pictures in files beside it.

use std::collections::HashMap;

use super::super::scene::{Alpha, BASE, GLOW, Kind, Material, Mesh, Scene, Texture, linear, small, smooth};
use super::{Files, Known, MOST, Pictures, corner, number, words};

/// A corner has none of these.
const NONE: u32 = u32::MAX;

struct Part {
    known: Known<3>,
    mesh: Mesh,
    /// Some corner has no direction.
    bare: bool,
}

impl Part {
    fn new(kind: Kind, material: u32) -> Part {
        let mesh = Mesh { kind, flat: false, vertices: Vec::new(), indices: Vec::new(), material, holds: Vec::new() };
        Part { known: Known::new(256), mesh, bare: false }
    }
}

struct Lists {
    places: Vec<([f32; 3], [u8; 4])>,
    turns: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
}

/// The place in a list that a number stands for. Numbers begin with 1, or count back from the end.
fn place(word: Option<&[u8]>, count: usize) -> Option<u32> {
    let n: i64 = std::str::from_utf8(word?).ok()?.parse().ok()?;
    let at = if n < 0 { count as i64 + n } else { n - 1 };
    (0..count as i64).contains(&at).then_some(at as u32)
}

impl Lists {
    fn corner(&self, word: &[u8]) -> Option<[u32; 3]> {
        let mut parts = word.split(|b| *b == b'/');
        let at = place(parts.next(), self.places.len())?;
        let uv = place(parts.next(), self.uvs.len()).unwrap_or(NONE);
        Some([at, uv, place(parts.next(), self.turns.len()).unwrap_or(NONE)])
    }

    fn add(&self, part: &mut Part, key: [u32; 3]) -> u32 {
        let (n, new) = part.known.find(key);
        if new {
            let (at, colour) = self.places[key[0] as usize];
            let mut v = corner(at);
            v.colour = colour;
            if let Some(uv) = self.uvs.get(key[1] as usize) {
                // The first row of a picture is at the top here.
                v.uv = [uv[0], 1.0 - uv[1]];
            }
            match self.turns.get(key[2] as usize) {
                Some(n) => v.normal = small(*n),
                None => part.bare = true,
            }
            part.mesh.vertices.push(v);
        }
        n
    }
}

pub fn read(files: &Files) -> Scene {
    let mut scene = Scene { upright: true, materials: vec![Material::plain()], ..Scene::default() };
    let mut lists = Lists { places: Vec::new(), turns: Vec::new(), uvs: Vec::new() };
    let mut names: HashMap<Vec<u8>, u32> = HashMap::new();
    let mut parts: HashMap<(u32, usize), Part> = HashMap::new();
    let mut order = Vec::new();
    let (mut material, mut coloured, mut total) = (0, false, 0);
    let mut joined = Vec::new();
    let mut keys = Vec::new();
    for line in files.bytes.split(|b| *b == b'\n') {
        // A line can go on in the next one.
        let end = line.trim_ascii_end();
        if let Some(start) = end.strip_suffix(b"\\") {
            joined.extend_from_slice(start);
            joined.push(b' ');
            continue;
        }
        let whole;
        let line = if joined.is_empty() {
            line
        } else {
            joined.extend_from_slice(line);
            whole = std::mem::take(&mut joined);
            &whole
        };
        let mut w = words(line);
        let Some(first) = w.next() else { continue };
        match first {
            b"v" => {
                let mut n = [f32::NAN; 7];
                w.zip(&mut n).for_each(|(w, n)| *n = number(w).unwrap_or(0.0));
                let at = [n[0], n[1], n[2]];
                // Colours come after the place, some programs write a weight between.
                let colour = if n[5].is_nan() { None } else { Some(if n[6].is_nan() { [n[3], n[4], n[5]] } else { [n[4], n[5], n[6]] }) };
                coloured |= colour.is_some();
                let [r, g, b] = colour.map_or([255; 3], |c| c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8));
                lists.places.push((at, [r, g, b, 255]));
            }
            b"vn" => {
                let mut n = [0.0; 3];
                w.zip(&mut n).for_each(|(w, n)| *n = number(w).unwrap_or(0.0));
                lists.turns.push(n);
            }
            b"vt" => {
                let mut n = [0.0; 2];
                w.zip(&mut n).for_each(|(w, n)| *n = number(w).unwrap_or(0.0));
                lists.uvs.push(n);
            }
            b"f" | b"l" | b"p" => {
                let kind = if first == b"f" {
                    Kind::Triangles
                } else if first == b"l" {
                    Kind::Lines
                } else {
                    Kind::Points
                };
                keys.clear();
                keys.extend(w.filter_map(|w| lists.corner(w)));
                total += keys.len();
                if keys.len() < kind.corners() || total > MOST {
                    continue;
                }
                let id = (material, kind.corners());
                let part = parts.entry(id).or_insert_with(|| {
                    order.push(id);
                    Part::new(kind, material)
                });
                let at: Vec<u32> = keys.iter().map(|k| lists.add(part, *k)).collect();
                let out = &mut part.mesh.indices;
                match kind {
                    Kind::Triangles => (2..at.len()).for_each(|i| out.extend([at[0], at[i - 1], at[i]])),
                    Kind::Lines => at.windows(2).for_each(|p| out.extend(p)),
                    Kind::Points => out.extend(at),
                }
            }
            b"mtllib" => {
                let name = line.trim_ascii()[6..].trim_ascii();
                if let Some(text) = std::str::from_utf8(name).ok().and_then(|n| files.beside(&n.replace('\\', "/"))) {
                    materials(&text, files, &mut scene, &mut names);
                }
            }
            b"usemtl" => {
                let name = line.trim_ascii()[6..].trim_ascii();
                material = names.get(name).copied().unwrap_or(0);
            }
            _ => {}
        }
    }
    if coloured {
        scene.materials[0] = Material::white();
    }
    for id in order {
        let Some(mut part) = parts.remove(&id) else { continue };
        if part.bare {
            // Corners differ in their direction, which is not known, or on the picture, which edges of it need.
            smooth(&mut part.mesh, true);
        }
        scene.put(part.mesh);
    }
    scene
}

fn materials(text: &[u8], files: &Files, scene: &mut Scene, names: &mut HashMap<Vec<u8>, u32>) {
    let mut pictures = Pictures::new();
    let mut had: HashMap<String, Option<u32>> = HashMap::new();
    let mut current: Option<usize> = None;
    for line in text.split(|b| *b == b'\n') {
        let line = line.trim_ascii();
        let mut w = words(line);
        let Some(first) = w.next() else { continue };
        if first == b"newmtl" {
            names.insert(line[6..].trim_ascii().to_vec(), scene.materials.len() as u32);
            current = Some(scene.materials.len());
            scene.materials.push(Material { rough: 0.7, ..Material::white() });
            continue;
        }
        let Some(m) = current else { continue };
        if first.starts_with(b"map_") {
            let slot = if first.eq_ignore_ascii_case(b"map_kd") {
                BASE
            } else if first.eq_ignore_ascii_case(b"map_ke") {
                GLOW
            } else {
                continue;
            };
            // Options come before the name, which can have spaces.
            let name = String::from_utf8_lossy(if w.clone().next().is_some_and(|w| w.starts_with(b"-")) {
                line.rsplit(|b| b.is_ascii_whitespace()).next().unwrap_or_default()
            } else {
                line[first.len()..].trim_ascii()
            });
            let image = *had.entry(name.replace('\\', "/")).or_insert_with_key(|name| {
                let image = pictures.read(&files.beside(name)?)?;
                scene.images.push(image);
                Some(scene.images.len() as u32 - 1)
            });
            let m = &mut scene.materials[m];
            m.textures[slot] = image.map(|image| Texture { image, wrap: [0; 2], nearest: false, moved: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0] });
            if slot == GLOW && image.is_some() && m.glow == [0.0; 3] {
                m.glow = [1.0; 3];
            }
            continue;
        }
        let all: Vec<f32> = w.filter_map(number).filter(|n| n.is_finite()).collect();
        let m = &mut scene.materials[m];
        let colour = || -> Option<[f32; 3]> { Some([*all.first()?, *all.get(1)?, *all.get(2)?].map(|v| linear(v.clamp(0.0, 1.0)))) };
        match (first, all.first()) {
            (b"Kd", _) => {
                if let Some([r, g, b]) = colour() {
                    m.base = [r, g, b, m.base[3]];
                }
            }
            (b"Ke", _) => m.glow = colour().unwrap_or_default(),
            (b"d", Some(d)) => m.base[3] = d.clamp(0.0, 1.0),
            (b"Tr", Some(t)) => m.base[3] = 1.0 - t.clamp(0.0, 1.0),
            (b"Ns", Some(n)) => m.rough = (2.0 / (n.max(0.0) + 2.0)).powf(0.25).clamp(0.2, 1.0),
            (b"Pr", Some(r)) => m.rough = r.clamp(0.0, 1.0),
            (b"Pm", Some(p)) => m.metal = p.clamp(0.0, 1.0),
            _ => {}
        }
        if matches!(first, b"d" | b"Tr") {
            // Some programs write 0 for shapes that are not to be missing.
            if m.base[3] == 0.0 {
                m.base[3] = 1.0;
            }
            m.alpha = if m.base[3] < 1.0 { Alpha::Blend } else { Alpha::Opaque };
        }
    }
}
