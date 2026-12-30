//! Reads the files of models. This runs in the process that is shut in, and still trusts nothing: every count can be a lie.

use std::path::{Component, Path, PathBuf};

use rune::image::{ImageLimits, raster_rgba_contain};

use super::scene::{Hold, Image, Kind, Mesh, Scene, Vertex};
use super::space::V3;

mod gltf;
mod meshopt;
mod obj;
mod ply;
mod stl;
mod threemf;

pub const DAMAGED: &str = "it is damaged";
const TOO_LARGE: &str = "it has too many shapes";
/// More than this isn't read from one list in a file.
const MOST: usize = 100 << 20;
/// Triangles, lines and points of a whole scene, counted as often as they show.
const SHAPES: usize = 24_000_000;
/// Corners and their numbers in one mesh. Graphics cards take no more than 256 MB at once.
const CORNERS: usize = 8_000_000;
const NUMBERS: usize = 60_000_000;
/// Bytes of all pictures of a scene.
const PIXELS: usize = 512 << 20;

/// The file of a model, and what is beside it.
pub struct Files<'a> {
    pub bytes: &'a [u8],
    /// Where the other files of the model are, if it may have any.
    pub folder: Option<&'a Path>,
}

impl Files<'_> {
    /// A file in the same folder or below it.
    fn beside(&self, name: &str) -> Option<Vec<u8>> {
        let path = Path::new(name.trim());
        let mut inside = PathBuf::new();
        for part in path.components() {
            match part {
                Component::Normal(p) => inside.push(p),
                Component::CurDir => {}
                Component::ParentDir if inside.pop() => {}
                _ => return None,
            }
        }
        let whole = self.folder?.join(inside);
        (whole.metadata().ok()?.len() <= super::super::LARGEST).then(|| std::fs::read(whole).ok())?
    }
}

pub fn scene(files: &Files, ext: &str) -> Result<Scene, String> {
    let mut out = match ext {
        "gltf" | "glb" => gltf::read(files)?,
        "3mf" => threemf::read(files.bytes)?,
        "stl" => stl::read(files.bytes),
        "obj" => obj::read(files),
        "ply" => ply::read(files.bytes)?,
        _ => return Err(format!("{} files need macOS", super::super::format(ext).split(' ').next().unwrap_or_default())),
    };
    let count = |n: &super::scene::Node| n.meshes.iter().map(|m| out.meshes[*m as usize].count()).sum::<usize>();
    match out.nodes.iter().map(count).sum::<usize>() {
        0 => return Err("there are no shapes in it".into()),
        n if n > SHAPES => return Err(TOO_LARGE.into()),
        _ => {}
    }
    cut(&mut out);
    Ok(out)
}

/// Makes several meshes of one that is too large.
fn cut(scene: &mut Scene) {
    let whole = scene.meshes.len();
    let mut more: Vec<Vec<u32>> = vec![Vec::new(); whole];
    for (i, more) in more.iter_mut().enumerate() {
        if scene.meshes[i].vertices.len() <= CORNERS && scene.meshes[i].indices.len() <= NUMBERS {
            continue;
        }
        let empty = Mesh { vertices: Vec::new(), indices: Vec::new(), holds: Vec::new(), ..scene.meshes[i] };
        let mesh = std::mem::replace(&mut scene.meshes[i], empty.clone());
        let mut place = vec![u32::MAX; mesh.vertices.len()];
        let mut part = empty.clone();
        let mut used: Vec<u32> = Vec::new();
        for shape in mesh.indices.chunks_exact(mesh.kind.corners()) {
            if part.vertices.len() + 3 > CORNERS || part.indices.len() + 3 > NUMBERS {
                used.drain(..).for_each(|u| place[u as usize] = u32::MAX);
                scene.meshes.push(std::mem::replace(&mut part, empty.clone()));
                more.push(scene.meshes.len() as u32 - 1);
            }
            for corner in shape {
                let at = &mut place[*corner as usize];
                if *at == u32::MAX {
                    *at = part.vertices.len() as u32;
                    used.push(*corner);
                    part.vertices.push(mesh.vertices[*corner as usize]);
                    part.holds.extend(mesh.holds.get(*corner as usize));
                }
                part.indices.push(*at);
            }
        }
        scene.meshes[i] = part;
    }
    for n in &mut scene.nodes {
        let all: Vec<u32> = n.meshes.iter().filter_map(|m| more.get(*m as usize)).flatten().copied().collect();
        n.meshes.extend(all);
    }
}

fn corner(at: V3) -> Vertex {
    Vertex { at: at.map(|v| if v.is_finite() { v } else { 0.0 }), normal: [0, 127, 0, 0], colour: [255; 4], uv: [0.0; 2] }
}

fn triangles(vertices: Vec<Vertex>, indices: Vec<u32>, material: u32) -> Mesh {
    Mesh { kind: Kind::Triangles, flat: false, vertices, indices, material, holds: Vec::<Hold>::new() }
}

/// Finds what has been there before, by its number.
struct Known<const N: usize> {
    keys: Vec<[u32; N]>,
    /// One more than the place in `keys`, or 0.
    table: Vec<u32>,
}

impl<const N: usize> Known<N> {
    fn new(about: usize) -> Known<N> {
        Known { keys: Vec::new(), table: vec![0; (about.max(8) * 2).next_power_of_two()] }
    }

    fn slot(&self, key: &[u32; N]) -> usize {
        let hash = key.iter().fold(0u64, |h, k| (h.rotate_left(5) ^ u64::from(*k)).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let mask = self.table.len() - 1;
        let mut at = (hash >> 32) as usize & mask;
        while self.table[at] != 0 && self.keys[self.table[at] as usize - 1] != *key {
            at = (at + 1) & mask;
        }
        at
    }

    /// Its number, and whether it is new.
    fn find(&mut self, key: [u32; N]) -> (u32, bool) {
        let mut at = self.slot(&key);
        if self.table[at] != 0 {
            return (self.table[at] - 1, false);
        }
        if (self.keys.len() + 1) * 2 > self.table.len() {
            self.table = vec![0; self.table.len() * 2];
            for i in 0..self.keys.len() {
                let at = self.slot(&self.keys[i]);
                self.table[at] = i as u32 + 1;
            }
            at = self.slot(&key);
        }
        self.keys.push(key);
        self.table[at] = self.keys.len() as u32;
        (self.keys.len() as u32 - 1, true)
    }
}

/// Corners that are in the same place become one.
struct Weld {
    known: Known<3>,
    vertices: Vec<Vertex>,
}

impl Weld {
    fn new(about: usize) -> Weld {
        Weld { known: Known::new(about), vertices: Vec::new() }
    }

    fn add(&mut self, at: V3) -> u32 {
        // Minus zero is zero.
        let v = corner(at.map(|v| v + 0.0));
        let (n, new) = self.known.find(v.at.map(f32::to_bits));
        if new {
            self.vertices.push(v);
        }
        n
    }
}

/// The words of a line, and numbers in them.
fn number(word: &[u8]) -> Option<f32> {
    std::str::from_utf8(word).ok()?.parse().ok()
}

fn words(line: &[u8]) -> impl Iterator<Item = &[u8]> + Clone {
    line.split(|b| b.is_ascii_whitespace()).filter(|w| !w.is_empty())
}

/// The pictures of a scene.
struct Pictures {
    room: usize,
}

impl Pictures {
    fn new() -> Pictures {
        Pictures { room: PIXELS }
    }

    fn read(&mut self, bytes: &[u8]) -> Option<Image> {
        let limits = ImageLimits::new().with_first_frame_only(true);
        let (width, height, rgba) = raster_rgba_contain(bytes, super::PICTURE, super::PICTURE, limits).ok()?;
        self.room = self.room.checked_sub(rgba.len())?;
        Some(Image { width, height, rgba })
    }
}
