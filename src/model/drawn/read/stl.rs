//! STL. Many files leave the directions of their faces empty, so they are worked out.

use super::super::scene::{Material, Scene};
use super::super::space::V3;
use super::{Weld, number, triangles, words};

pub fn read(bytes: &[u8]) -> Scene {
    let count = bytes.get(80..84).map_or(0, |c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]) as usize);
    let mut binary = bytes.len() >= 84 && 84 + count as u64 * 50 <= bytes.len() as u64;
    // A text can't be this full of zeros, whatever its first word is.
    if !binary && bytes.len() > 134 {
        binary = bytes[..bytes.len().min(400)].contains(&0);
    }
    let mut indices = Vec::new();
    let mut weld;
    if binary {
        let faces = bytes[84..].as_chunks::<50>().0;
        let faces = &faces[..count.min(faces.len())];
        weld = Weld::new(faces.len() / 2);
        indices.reserve(faces.len() * 3);
        for f in faces {
            for c in f[12..48].as_chunks::<12>().0 {
                let v = |i: usize| f32::from_le_bytes([c[i], c[i + 1], c[i + 2], c[i + 3]]);
                indices.push(weld.add([v(0), v(4), v(8)]));
            }
        }
    } else {
        weld = Weld::new(bytes.len() / 500);
        let mut words = words(bytes);
        while let Some(w) = words.next() {
            if w != b"vertex" {
                continue;
            }
            let mut next = || words.next().map(|w| number(w).unwrap_or(0.0));
            let (Some(x), Some(y), Some(z)) = (next(), next(), next()) else { break };
            let at: V3 = [x, y, z];
            indices.push(weld.add(at));
        }
        indices.truncate(indices.len() / 3 * 3);
    }
    let mut scene = Scene { materials: vec![Material::plain()], ..Scene::default() };
    if !indices.is_empty() {
        let mut mesh = triangles(weld.vertices, indices, 0);
        mesh.flat = true;
        scene.put(mesh);
    }
    scene
}
