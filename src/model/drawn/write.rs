//! Writes models as other types. Textures and movement are left out.

use std::collections::HashMap;
use std::fmt::Write as _;

use super::scene::{Alpha, Kind, Scene, bytes_of, encoded, linear};
use super::space::{Mat, V3, cross, long, sub, times};

/// Triangles of one colour, which is in sRGB with an alpha.
struct Piece {
    places: Vec<V3>,
    /// One for each triangle.
    turns: Vec<V3>,
    colour: [f32; 4],
}

fn pieces(scene: &Scene, moved: &Mat) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    let mut known: HashMap<[u32; 4], usize> = HashMap::new();
    let places = scene.places(None);
    for (node, place) in scene.nodes.iter().zip(&places) {
        let joints = node.skin.map(|s| scene.joints(s, &places));
        for m in node.meshes.iter().map(|m| &scene.meshes[*m as usize]).filter(|m| m.kind == Kind::Triangles) {
            let material = &scene.materials[m.material as usize];
            let mut colour = [0.8, 0.8, 0.8, 1.0];
            // The colour under a picture says nothing of how it looks.
            if material.textures[super::scene::BASE].is_none() {
                (0..3).for_each(|i| colour[i] = encoded(material.base[i].clamp(0.0, 1.0)));
            }
            if material.alpha == Alpha::Blend {
                colour[3] = material.base[3].clamp(0.0, 1.0);
            }
            let key = colour.map(|c| (c * 1000.0).round() as u32);
            let at = *known.entry(key).or_insert_with(|| {
                out.push(Piece { places: Vec::new(), turns: Vec::new(), colour });
                out.len() - 1
            });
            let own = moved.after(place);
            let corner = |i: u32| {
                let v = m.vertices[i as usize].at;
                match (&joints, m.holds.get(i as usize)) {
                    (Some(j), Some(h)) => moved.after(&super::scene::held(h, j)).place(v),
                    _ => own.place(v),
                }
            };
            // A mirrored part has its triangles the wrong way round.
            let turned = own.volume() < 0.0;
            for t in m.indices.as_chunks::<3>().0 {
                let [a, b, c] = t.map(corner);
                let t = if turned { [a, c, b] } else { [a, b, c] };
                let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
                let size = long(n);
                if size > 0.0 && size.is_finite() {
                    out[at].places.extend(t);
                    out[at].turns.push(times(n, 1.0 / size));
                }
            }
        }
    }
    out.retain(|p| !p.places.is_empty());
    out
}

/// Corners that are in the same place, as one, and the corner of each triangle.
fn shared(places: &[V3]) -> (Vec<V3>, Vec<u32>) {
    let mut known: HashMap<[u32; 3], u32> = HashMap::new();
    let mut out = Vec::new();
    let order = places
        .iter()
        .map(|p| {
            *known.entry(p.map(f32::to_bits)).or_insert_with(|| {
                out.push(*p);
                out.len() as u32 - 1
            })
        })
        .collect();
    (out, order)
}

fn bytes(colour: [f32; 4]) -> [u8; 4] {
    colour.map(|c| (c * 255.0).round() as u8)
}

fn glb(pieces: &[Piece]) -> Result<Vec<u8>, String> {
    let mut body: Vec<u8> = Vec::new();
    let (mut views, mut lists, mut materials, mut parts) = (String::new(), String::new(), String::new(), String::new());
    for (i, p) in pieces.iter().enumerate() {
        let comma = if i > 0 { "," } else { "" };
        let count = p.places.len();
        let mut room = super::space::Room::EMPTY;
        p.places.iter().for_each(|v| room.add(*v));
        let _ = write!(views, r#"{comma}{{"buffer":0,"byteOffset":{},"byteLength":{},"target":34962}}"#, body.len(), count * 12);
        p.places.iter().for_each(|v| body.extend(bytes_of(v)));
        let _ = write!(views, r#",{{"buffer":0,"byteOffset":{},"byteLength":{},"target":34962}}"#, body.len(), count * 12);
        p.turns.iter().for_each(|n| [n; 3].iter().for_each(|n| body.extend(bytes_of(*n))));
        let _ = write!(
            lists,
            r#"{comma}{{"bufferView":{},"componentType":5126,"count":{count},"type":"VEC3","min":{:?},"max":{:?}}}"#,
            i * 2,
            room.low,
            room.high
        );
        let _ = write!(lists, r#",{{"bufferView":{},"componentType":5126,"count":{count},"type":"VEC3"}}"#, i * 2 + 1);
        let [r, g, b, a] = p.colour;
        let blend = if a < 1.0 { r#","alphaMode":"BLEND""# } else { "" };
        let _ = write!(
            materials,
            r#"{comma}{{"doubleSided":true,"pbrMetallicRoughness":{{"baseColorFactor":{:?},"metallicFactor":0,"roughnessFactor":0.7}}{blend}}}"#,
            [linear(r), linear(g), linear(b), a]
        );
        let _ = write!(parts, r#"{comma}{{"attributes":{{"POSITION":{},"NORMAL":{}}},"material":{i}}}"#, i * 2, i * 2 + 1);
    }
    let mut json = format!(
        r#"{{"asset":{{"version":"2.0","generator":"AB+"}},"scene":0,"scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0}}],"meshes":[{{"primitives":[{parts}]}}],"materials":[{materials}],"accessors":[{lists}],"bufferViews":[{views}],"buffers":[{{"byteLength":{}}}]}}"#,
        body.len()
    );
    while !json.len().is_multiple_of(4) {
        json.push(' ');
    }
    let all = u32::try_from(28 + json.len() + body.len()).map_err(|_| "it is too large for this type")?;
    let mut out = Vec::with_capacity(all as usize);
    out.extend(bytes_of(&[0x4654_6c67, 2, all, json.len() as u32, 0x4e4f_534a]));
    out.extend(json.bytes());
    out.extend(bytes_of(&[body.len() as u32, 0x004e_4942]));
    out.extend(body);
    Ok(out)
}

fn stl(pieces: &[Piece]) -> Vec<u8> {
    let count: usize = pieces.iter().map(|p| p.turns.len()).sum();
    let mut out = vec![0; 80];
    out[..14].copy_from_slice(b"Written by AB+");
    out.extend((count as u32).to_le_bytes());
    for p in pieces {
        for (t, n) in p.places.as_chunks::<3>().0.iter().zip(&p.turns) {
            out.extend(bytes_of(n));
            t.iter().for_each(|v| out.extend(bytes_of(v)));
            out.extend([0, 0]);
        }
    }
    out
}

fn ply(pieces: &[Piece]) -> Vec<u8> {
    let (mut corners, mut faces) = (Vec::<u8>::new(), Vec::<u8>::new());
    let (mut base, mut count) = (0, 0);
    for p in pieces {
        let (places, order) = shared(&p.places);
        for v in &places {
            corners.extend(bytes_of(v));
            corners.extend(&bytes(p.colour)[..3]);
        }
        for t in order.as_chunks::<3>().0 {
            faces.push(3);
            faces.extend(bytes_of(&t.map(|i| i + base)));
            count += 1;
        }
        base += places.len() as u32;
    }
    let mut out = format!(
        "ply\nformat binary_little_endian 1.0\ncomment Written by AB+\nelement vertex {base}\nproperty float x\nproperty float y\nproperty float z\n\
         property uchar red\nproperty uchar green\nproperty uchar blue\nelement face {count}\nproperty list uchar uint vertex_indices\nend_header\n"
    )
    .into_bytes();
    out.extend(corners);
    out.extend(faces);
    out
}

/// Wavefront, whose colours are in a file of their own.
fn obj(pieces: &[Piece], colours: &str) -> (String, String) {
    let mut out = format!("# Written by AB+\nmtllib {colours}\n");
    let mut materials = String::new();
    let mut base = 1;
    for (k, p) in pieces.iter().enumerate() {
        let (k, [r, g, b, a]) = (k + 1, p.colour);
        let _ = write!(materials, "newmtl colour_{k}\nKd {r:.4} {g:.4} {b:.4}\nd {a:.3}\n\n");
        let _ = write!(out, "o part_{k}\nusemtl colour_{k}\n");
        let (places, order) = shared(&p.places);
        for [x, y, z] in &places {
            let _ = writeln!(out, "v {x} {y} {z}");
        }
        for [a, b, c] in order.as_chunks::<3>().0 {
            let _ = writeln!(out, "f {} {} {}", a + base, b + base, c + base);
        }
        base += places.len() as u32;
    }
    (out, materials)
}

/// The part of a 3MF file that has the shapes. The caller puts it in its ZIP.
fn threemf(pieces: &[Piece], unit: &str) -> String {
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<model unit=\"{unit}\" xml:lang=\"en-US\" \
         xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\"><resources><basematerials id=\"1\">"
    );
    for p in pieces {
        let [r, g, b, a] = bytes(p.colour);
        let _ = write!(out, "<base name=\"colour\" displaycolor=\"#{r:02X}{g:02X}{b:02X}{a:02X}\"/>");
    }
    out += "</basematerials>";
    for (k, p) in pieces.iter().enumerate() {
        let (places, order) = shared(&p.places);
        let _ = write!(out, "<object id=\"{}\" type=\"model\" pid=\"1\" pindex=\"{k}\"><mesh><vertices>", k + 2);
        for [x, y, z] in &places {
            let _ = write!(out, "<vertex x=\"{x}\" y=\"{y}\" z=\"{z}\"/>");
        }
        out += "</vertices><triangles>";
        for [a, b, c] in order.as_chunks::<3>().0.iter().filter(|[a, b, c]| a != b && b != c && a != c) {
            let _ = write!(out, "<triangle v1=\"{a}\" v2=\"{b}\" v3=\"{c}\"/>");
        }
        out += "</triangles></mesh></object>";
    }
    out += "</resources><build>";
    for k in 0..pieces.len() {
        let _ = write!(out, "<item objectid=\"{}\"/>", k + 2);
    }
    out + "</build></model>"
}

/// The scene as a file of another type, and for OBJ the file named `colours` with its materials.
pub fn file(scene: &Scene, kind: &str, colours: &str) -> Result<(Vec<u8>, Option<Vec<u8>>), String> {
    // Printers have the third axis up, and everything else the second.
    let third = matches!(kind, "stl" | "3mf" | "ply");
    let quarter = std::f32::consts::FRAC_PI_2;
    let turned = if third != scene.upright { Mat::ONE } else { Mat::tilt(if third { quarter } else { -quarter }) };
    // glTF counts in metres, and programs for printers take STL for millimetres.
    let metres = match &*scene.unit {
        "m" => 1.0,
        "cm" => 0.01,
        "mm" => 0.001,
        "in" => 0.0254,
        "ft" => 0.3048,
        "µm" => 1e-6,
        _ => 0.0,
    };
    let size = match kind {
        _ if metres == 0.0 => 1.0,
        "glb" => metres,
        "stl" => metres * 1000.0,
        _ => 1.0,
    };
    let pieces = pieces(scene, &Mat::scale(size).after(&turned));
    if pieces.is_empty() {
        return Err("it has no surfaces, only points or lines".into());
    }
    let unit = match &*scene.unit {
        "m" => "meter",
        "cm" => "centimeter",
        "in" => "inch",
        "ft" => "foot",
        "µm" => "micron",
        _ => "millimeter",
    };
    Ok(match kind {
        "stl" => (stl(&pieces), None),
        "ply" => (ply(&pieces), None),
        "glb" => (glb(&pieces)?, None),
        "3mf" => (threemf(&pieces, unit).into_bytes(), None),
        "obj" => {
            let (shapes, materials) = obj(&pieces, colours);
            (shapes.into_bytes(), Some(materials.into_bytes()))
        }
        _ => return Err("this type can't be written".into()),
    })
}
