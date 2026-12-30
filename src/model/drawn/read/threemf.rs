//! 3MF, a ZIP file with XML in it.

use std::collections::HashMap;

use super::super::scene::{Material, Mesh, Node, Scene, linear};
use super::super::space::{Mat, Pose};
use super::{DAMAGED, corner, triangles};
use crate::book::markup::{Piece, pieces};
use crate::core::{Listing, MemberKind, unpack};

/// A thing by its file and its number.
type Key = (String, String);

struct Part {
    of: Key,
    moved: Mat,
}

#[derive(Default)]
struct Model {
    shapes: HashMap<Key, u32>,
    made: HashMap<Key, Vec<Part>>,
    colours: HashMap<Key, Vec<[f32; 3]>>,
    build: Vec<Part>,
    unit: Option<String>,
}

/// The attributes of a tag, with their names as they are written.
fn attributes(mut text: &str) -> impl Iterator<Item = (&str, &str)> {
    std::iter::from_fn(move || {
        let (name, rest) = text.split_once('=')?;
        let rest = rest.trim_start();
        let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (value, rest) = rest[1..].split_once(quote)?;
        text = rest;
        Some((name.trim(), value))
    })
}

fn one<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    attributes(text).find(|a| a.0 == name).map(|a| a.1)
}

fn bare(path: &str) -> String {
    path.trim_start_matches('/').to_owned()
}

fn moved(text: Option<&str>) -> Mat {
    let all: Vec<f32> = text.unwrap_or_default().split_whitespace().map(|n| n.parse().ok().filter(|n: &f32| n.is_finite()).unwrap_or(0.0)).collect();
    let mut out = Mat::ONE;
    if all.len() == 12 {
        all.iter().enumerate().for_each(|(i, v)| out.0[i / 3 * 4 + i % 3] = *v);
    }
    out
}

fn hex(text: &str) -> Option<[f32; 3]> {
    let n = u32::from_str_radix(text.strip_prefix('#')?.get(..6)?, 16).ok()?;
    Some([n >> 16, n >> 8 & 255, n & 255].map(|v| linear(v as f32 / 255.0)))
}

impl Model {
    fn read(&mut self, file: &str, text: &str, scene: &mut Scene) {
        let key = |id: Option<&str>| (file.to_owned(), id.unwrap_or_default().to_owned());
        let part = |a: &str| {
            let path = attributes(a).find(|(n, _)| n.ends_with(":path")).map_or(file.to_owned(), |(_, p)| bare(p));
            Part { of: (path, one(a, "objectid").unwrap_or_default().to_owned()), moved: moved(one(a, "transform")) }
        };
        let mut object: Option<Key> = None;
        let mut group: Option<(Key, Vec<[f32; 3]>)> = None;
        let mut colour = None;
        let (mut places, mut corners) = (Vec::new(), Vec::new());
        for piece in pieces(text) {
            match piece {
                Piece::Open("vertex", a, _) => {
                    let mut at = [0.0f32; 3];
                    for (n, v) in attributes(a) {
                        if let Some(i) = ["x", "y", "z"].iter().position(|x| *x == n) {
                            at[i] = v.trim().parse().unwrap_or(0.0);
                        }
                    }
                    places.push(corner(at));
                }
                Piece::Open("triangle", a, _) => {
                    let mut t = [u32::MAX; 3];
                    for (n, v) in attributes(a) {
                        if let Some(i) = ["v1", "v2", "v3"].iter().position(|x| *x == n) {
                            t[i] = v.trim().parse().unwrap_or(u32::MAX);
                        }
                    }
                    if t.iter().all(|i| (*i as usize) < places.len()) {
                        corners.extend(t);
                    }
                }
                Piece::Open("model", a, _) => self.unit = self.unit.take().or_else(|| one(a, "unit").map(str::to_owned)),
                Piece::Open("object", a, _) => {
                    object = Some(key(one(a, "id")));
                    let from = one(a, "pid").and_then(|p| self.colours.get(&key(Some(p))));
                    let at: usize = one(a, "pindex").and_then(|i| i.parse().ok()).unwrap_or(0);
                    colour = from.and_then(|c| c.get(at)).copied();
                }
                Piece::Open("mesh", ..) => {
                    places.clear();
                    corners.clear();
                }
                Piece::Open("component", a, _) => {
                    if let Some(o) = &object {
                        self.made.entry(o.clone()).or_default().push(part(a));
                    }
                }
                Piece::Open("item", a, _) => self.build.push(part(a)),
                Piece::Open("basematerials" | "colorgroup", a, _) => group = Some((key(one(a, "id")), Vec::new())),
                Piece::Open("base" | "color", a, _) => {
                    if let Some((_, all)) = &mut group {
                        all.push(one(a, "displaycolor").or(one(a, "color")).and_then(hex).unwrap_or([0.4; 3]));
                    }
                }
                Piece::Close("basematerials" | "colorgroup") => self.colours.extend(group.take()),
                Piece::Close("mesh") => {
                    let (Some(o), false) = (&object, corners.is_empty()) else { continue };
                    let material = colour.map_or(0, |[r, g, b]| {
                        scene.materials.push(Material { base: [r, g, b, 1.0], ..Material::plain() });
                        scene.materials.len() as u32 - 1
                    });
                    self.shapes.insert(o.clone(), scene.meshes.len() as u32);
                    let mesh = triangles(std::mem::take(&mut places), std::mem::take(&mut corners), material);
                    scene.meshes.push(Mesh { flat: true, ..mesh });
                }
                _ => {}
            }
        }
    }

    fn place(&self, part: &Part, parent: Option<u32>, deep: usize, scene: &mut Scene) {
        // A thing can be made of itself, or of so many copies that nothing could draw them.
        if deep > 16 || scene.nodes.len() >= 100_000 {
            return;
        }
        let own = scene.nodes.len() as u32;
        let meshes = self.shapes.get(&part.of).copied().into_iter().collect();
        scene.nodes.push(Node { parent, pose: Pose::REST, fixed: Some(part.moved), meshes, skin: None });
        self.made.get(&part.of).into_iter().flatten().for_each(|p| self.place(p, Some(own), deep + 1, scene));
    }
}

pub fn read(bytes: &[u8]) -> Result<Scene, String> {
    let list = Listing::read(bytes)?;
    let mut room = super::super::super::LARGEST;
    let mut parts: Vec<_> = list.members.iter().filter(|m| m.kind == MemberKind::File && m.path.to_ascii_lowercase().ends_with(".model")).collect();
    // The main one names the unit.
    parts.sort_by_key(|m| !m.path.ends_with("3dmodel.model"));
    let mut model = Model::default();
    let mut scene = Scene { materials: vec![Material::plain()], ..Scene::default() };
    for m in parts {
        room = room.checked_sub(m.size).ok_or("it is too large")?;
        let mut text = Vec::new();
        unpack(bytes, list.zip, m, &mut text)?;
        let text = String::from_utf8(text).map_err(|_| DAMAGED)?;
        model.read(&bare(&m.path), &text, &mut scene);
    }
    let units = [("micron", "µm"), ("centimeter", "cm"), ("inch", "in"), ("foot", "ft"), ("meter", "m")];
    scene.unit = units.iter().find(|u| Some(u.0) == model.unit.as_deref()).map_or("mm", |u| u.1).into();
    for part in &model.build {
        model.place(part, None, 0, &mut scene);
    }
    Ok(scene)
}
