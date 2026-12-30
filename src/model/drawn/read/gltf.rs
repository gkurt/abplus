//! glTF 2, as text or with everything in one file.

use std::collections::{HashMap, hash_map::Entry};
use std::ops::{Deref, Range};
use std::rc::Rc;

use rune_json::{Node as Json, parse};

use super::super::scene::{
    Alpha, BASE, Clip, GLOW, Hold, Kind, Material, Mesh, Moves, NORMAL, Node, ROUGH, SHADE, Scene, Skin, Texture, Track, encoded, small,
};
use super::super::space::{Mat, Pose};
use super::{DAMAGED, Files, MOST, Pictures, corner, meshopt};

/// Some bytes of the file, or of one beside it. Many lists share one, so it is not copied.
#[derive(Clone)]
struct Slice<'a> {
    of: Of<'a>,
    range: Range<usize>,
}

#[derive(Clone)]
enum Of<'a> {
    File(&'a [u8]),
    Read(Rc<Vec<u8>>),
}

impl Deref for Slice<'_> {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        let all: &[u8] = match &self.of {
            Of::File(b) => b,
            Of::Read(b) => b,
        };
        all.get(self.range.clone()).unwrap_or_default()
    }
}

struct Gltf<'a> {
    files: &'a Files<'a>,
    top: Json<'a>,
    /// Lists by their names, as going to a place in one takes time.
    lists: HashMap<&'static str, Vec<Json<'a>>>,
    chunk: Option<&'a [u8]>,
    buffers: HashMap<usize, Rc<Vec<u8>>>,
    unpacked: HashMap<usize, Rc<Vec<u8>>>,
}

fn whole(n: Option<Json>) -> Option<usize> {
    let n = n?;
    // Some programs write whole numbers as 1.0.
    n.as_u64().or_else(|| n.as_f64().filter(|f| *f >= 0.0 && *f < 1e15 && f.fract() == 0.0).map(|f| f as u64)).and_then(|n| n.try_into().ok())
}

fn float(n: Option<Json>, otherwise: f32) -> f32 {
    n.and_then(Json::as_f64).map(|f| f as f32).filter(|f| f.is_finite()).unwrap_or(otherwise)
}

fn at(list: Option<Json>, i: usize, otherwise: f32) -> f32 {
    float(list.and_then(|l| l.index(i)), otherwise)
}

fn list(n: Option<Json>) -> impl Iterator<Item = Json> {
    n.and_then(Json::iter_array).into_iter().flatten()
}

fn base64(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut held, mut bits) = (0u32, 0);
    for b in text.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => continue,
        };
        held = held << 6 | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
        }
    }
    out
}

fn unescaped(uri: &str) -> String {
    let mut out = Vec::new();
    let mut rest = uri.as_bytes();
    while let Some((b, more)) = rest.split_first() {
        let code = more.get(..2).filter(|_| *b == b'%').and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        out.push(code.unwrap_or(*b));
        rest = if code.is_some() { &more[2..] } else { more };
    }
    String::from_utf8(out).unwrap_or_else(|_| uri.to_owned())
}

impl<'a> Gltf<'a> {
    fn nth(&mut self, name: &'static str, index: Option<usize>) -> Option<Json<'a>> {
        let top = self.top;
        self.lists.entry(name).or_insert_with(|| list(top.get(name)).collect()).get(index?).copied()
    }

    fn count(&mut self, name: &'static str) -> usize {
        self.nth(name, None);
        self.lists.get(name).map_or(0, Vec::len)
    }

    /// What an address in the file leads to: data in the address itself, or a file in the same folder.
    fn load(&self, uri: &str) -> Option<Vec<u8>> {
        if uri.starts_with("data:") {
            return Some(base64(uri.split_once(',')?.1));
        }
        let path = unescaped(uri);
        if path.contains(':') { None } else { self.files.beside(&path) }
    }

    /// The bytes that a view of a buffer, or its packed form, is about.
    fn slice(&mut self, view: Json) -> Option<Slice<'a>> {
        let which = whole(view.get("buffer"))?;
        let (from, long) = (whole(view.get("byteOffset")).unwrap_or(0), whole(view.get("byteLength"))?);
        let range = from..from.checked_add(long)?;
        let uri = self.nth("buffers", Some(which)).and_then(|b| b.get("uri")).and_then(Json::as_str);
        let Some(uri) = uri else {
            let chunk = self.chunk.filter(|c| which == 0 && range.end <= c.len())?;
            return Some(Slice { of: Of::File(chunk), range });
        };
        if !self.buffers.contains_key(&which) {
            let read = self.load(uri)?;
            self.buffers.insert(which, Rc::new(read));
        }
        let all = self.buffers[&which].clone();
        (range.end <= all.len()).then_some(Slice { of: Of::Read(all), range })
    }

    fn view(&mut self, index: usize) -> Option<Slice<'a>> {
        let view = self.nth("bufferViews", Some(index))?;
        let packed = view.get("extensions").and_then(|e| e.get("EXT_meshopt_compression").or_else(|| e.get("KHR_meshopt_compression")));
        let Some(packed) = packed else { return self.slice(view) };
        if let Some(had) = self.unpacked.get(&index) {
            return Some(Slice { of: Of::Read(had.clone()), range: 0..had.len() });
        }
        let from = self.slice(packed)?;
        let (count, stride) = (whole(packed.get("count"))?, whole(packed.get("byteStride"))?);
        if count == 0 || stride == 0 || stride > 256 || count > MOST * 4 / stride {
            return None;
        }
        let word = |name| packed.get(name).and_then(Json::as_str).unwrap_or_default();
        let out = match word("mode") {
            "ATTRIBUTES" => {
                let mut out = meshopt::attributes(&from, count, stride)?;
                match word("filter") {
                    "OCTAHEDRAL" if stride == 4 || stride == 8 => meshopt::directions(&mut out, stride),
                    "QUATERNION" if stride == 8 => meshopt::turns(&mut out),
                    "EXPONENTIAL" => meshopt::powers(&mut out),
                    _ => {}
                }
                out
            }
            mode => {
                let all = match mode {
                    "TRIANGLES" => meshopt::triangles(&from, count)?,
                    "INDICES" => meshopt::indices(&from, count)?,
                    _ => return None,
                };
                match stride {
                    2 => all.iter().flat_map(|i| (*i as u16).to_le_bytes()).collect(),
                    4 => all.iter().flat_map(|i| i.to_le_bytes()).collect(),
                    _ => return None,
                }
            }
        };
        let (range, out) = (0..out.len(), Rc::new(out));
        self.unpacked.insert(index, out.clone());
        Some(Slice { of: Of::Read(out), range })
    }

    /// Puts the numbers of an accessor through `each`, and says how many there are in one of its values.
    fn numbers(&mut self, index: Option<usize>, mut each: impl FnMut(f64)) -> Option<usize> {
        let a = self.nth("accessors", index)?;
        let count = whole(a.get("count"))?;
        let n = match a.get("type").and_then(Json::as_str)? {
            "SCALAR" => 1,
            "VEC2" => 2,
            "VEC3" => 3,
            "VEC4" => 4,
            "MAT4" => 16,
            _ => return None,
        };
        let kind = whole(a.get("componentType"))?;
        let size = match kind {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            5125 | 5126 => 4,
            _ => return None,
        };
        if count == 0 || count > MOST / n {
            return None;
        }
        let Some(view) = whole(a.get("bufferView")) else {
            (0..count * n).for_each(|_| each(0.0));
            return Some(n);
        };
        let from = self.view(view)?;
        let stride = whole(self.nth("bufferViews", Some(view)).and_then(|v| v.get("byteStride"))).filter(|s| *s > 0).unwrap_or(n * size);
        let start = whole(a.get("byteOffset")).unwrap_or(0);
        if stride > 4096 || start > from.len() || (count - 1) * stride + n * size > from.len() - start {
            return None;
        }
        let shrink = a.get("normalized").and_then(Json::as_bool).unwrap_or(false);
        let one = |p: &[u8]| -> f64 {
            let (v, most) = match kind {
                5120 => (f64::from(p[0] as i8), 127.0),
                5121 => (f64::from(p[0]), 255.0),
                5122 => (f64::from(i16::from_le_bytes([p[0], p[1]])), 32767.0),
                5123 => (f64::from(u16::from_le_bytes([p[0], p[1]])), 65535.0),
                5125 => (f64::from(u32::from_le_bytes([p[0], p[1], p[2], p[3]])), 0.0),
                _ => (f64::from(f32::from_le_bytes([p[0], p[1], p[2], p[3]])), 0.0),
            };
            match v {
                v if !v.is_finite() => 0.0,
                v if shrink && most > 0.0 => (v / most).max(-1.0),
                v => v,
            }
        };
        for i in 0..count {
            from[start + i * stride..][..n * size].chunks_exact(size).for_each(|p| each(one(p)));
        }
        Some(n)
    }

    fn floats(&mut self, index: Option<usize>) -> Option<(Vec<f32>, usize)> {
        let mut out = Vec::new();
        let n = self.numbers(index, |v| out.push(v as f32))?;
        Some((out, n))
    }

    fn texture(&mut self, info: Option<Json>, images: &HashMap<usize, u32>) -> Option<Texture> {
        let info = info?;
        let texture = self.nth("textures", whole(info.get("index")))?;
        // Only one set of places on pictures is kept.
        if whole(info.get("texCoord")).unwrap_or(0) != 0 {
            return None;
        }
        let image = *images.get(&source(texture)?)?;
        let sampler = self.nth("samplers", whole(texture.get("sampler")));
        let wrap = ["wrapS", "wrapT"].map(|n| match whole(sampler.and_then(|s| s.get(n))) {
            Some(33071) => 1,
            Some(33648) => 2,
            _ => 0,
        });
        let nearest = whole(sampler.and_then(|s| s.get("magFilter"))) == Some(9728);
        let mut moved = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        if let Some(m) = info.get("extensions").and_then(|e| e.get("KHR_texture_transform")) {
            let (offset, scale) = (m.get("offset"), m.get("scale"));
            let (sin, cos) = float(m.get("rotation"), 0.0).sin_cos();
            let (x, y) = (at(scale, 0, 1.0), at(scale, 1, 1.0));
            moved = [cos * x, -sin * x, sin * y, cos * y, at(offset, 0, 0.0), at(offset, 1, 0.0)];
        }
        Some(Texture { image, wrap, nearest, moved })
    }

    fn material(&mut self, about: Json, images: &HashMap<usize, u32>) -> Material {
        let pbr = about.get("pbrMetallicRoughness");
        let in_pbr = |n| pbr.and_then(|p| p.get(n));
        let (base, more) = (in_pbr("baseColorFactor"), about.get("extensions"));
        let alpha = match about.get("alphaMode").and_then(Json::as_str) {
            Some("MASK") => Alpha::Cut(float(about.get("alphaCutoff"), 0.5).clamp(0.0, 1.0)),
            Some("BLEND") => Alpha::Blend,
            _ => Alpha::Opaque,
        };
        let glow = about.get("emissiveFactor");
        let strong = more.and_then(|m| m.get("KHR_materials_emissive_strength")).and_then(|e| e.get("emissiveStrength"));
        let strong = float(strong, 1.0).clamp(0.0, 1000.0);
        Material {
            base: [0, 1, 2, 3].map(|i| at(base, i, 1.0).max(0.0)),
            glow: [0, 1, 2].map(|i| at(glow, i, 0.0).max(0.0) * strong),
            metal: float(in_pbr("metallicFactor"), 1.0).clamp(0.0, 1.0),
            rough: float(in_pbr("roughnessFactor"), 1.0).clamp(0.0, 1.0),
            bumps: float(about.get("normalTexture").and_then(|n| n.get("scale")), 1.0),
            unlit: more.is_some_and(|m| m.get("KHR_materials_unlit").is_some()),
            double: about.get("doubleSided").and_then(Json::as_bool).unwrap_or(false),
            alpha,
            textures: {
                let mut out = [None; 5];
                out[BASE] = self.texture(in_pbr("baseColorTexture"), images);
                out[ROUGH] = self.texture(in_pbr("metallicRoughnessTexture"), images);
                out[NORMAL] = self.texture(about.get("normalTexture"), images);
                out[SHADE] = self.texture(about.get("occlusionTexture"), images);
                out[GLOW] = self.texture(about.get("emissiveTexture"), images);
                out
            },
        }
    }

    fn mesh(&mut self, part: Json, material: u32) -> Option<Mesh> {
        let has = part.get("attributes")?;
        let of = |name: &str| whole(has.get(name));
        let (places, 3) = self.floats(of("POSITION"))? else { return None };
        let mut vertices: Vec<_> = places.as_chunks::<3>().0.iter().map(|p| corner(*p)).collect();
        drop(places);
        let count = vertices.len();
        let mut given = Vec::new();
        if part.get("indices").is_some() {
            if self.numbers(whole(part.get("indices")), |v| given.push(v as u32))? != 1 || given.iter().any(|i| *i as usize >= count) {
                return None;
            }
        } else {
            given.extend(0..count as u32);
        }
        let mode = whole(part.get("mode")).unwrap_or(4);
        let kind = match mode {
            0 => Kind::Points,
            1..=3 => Kind::Lines,
            _ => Kind::Triangles,
        };
        let mut indices = match mode {
            2 | 3 => given.windows(2).flatten().copied().collect(),
            5 => given.windows(3).enumerate().flat_map(|(i, t)| if i & 1 == 0 { [t[0], t[1], t[2]] } else { [t[1], t[0], t[2]] }).collect(),
            6 => given.get(1..).unwrap_or_default().windows(2).flat_map(|p| [given[0], p[0], p[1]]).collect(),
            _ => given,
        };
        if let (2, Some(last), Some(first)) = (mode, indices.last().copied(), indices.first().copied()) {
            indices.extend([last, first]);
        }
        indices.truncate(indices.len() / kind.corners() * kind.corners());
        if indices.is_empty() {
            return None;
        }
        let normals = self.floats(of("NORMAL")).filter(|(n, each)| *each == 3 && n.len() == count * 3);
        let flat = normals.is_none();
        if let Some((n, _)) = normals {
            vertices.iter_mut().zip(n.as_chunks::<3>().0).for_each(|(v, n)| v.normal = small(*n));
        }
        if let Some((n, _)) = self.floats(of("TEXCOORD_0")).filter(|(n, each)| *each == 2 && n.len() == count * 2) {
            vertices.iter_mut().zip(n.as_chunks::<2>().0).for_each(|(v, uv)| v.uv = *uv);
        }
        if let Some((n, each)) = self.floats(of("COLOR_0")).filter(|(n, each)| matches!(each, 3 | 4) && n.len() == count * each) {
            for (v, c) in vertices.iter_mut().zip(n.chunks_exact(each)) {
                let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                v.colour = [byte(encoded(c[0])), byte(encoded(c[1])), byte(encoded(c[2])), byte(c.get(3).copied().unwrap_or(1.0))];
            }
        }
        let mut holds = Vec::new();
        if of("WEIGHTS_0").is_some() && of("JOINTS_0").is_some() {
            let (weights, joints) = (self.floats(of("WEIGHTS_0")), self.floats(of("JOINTS_0")));
            if let (Some((w, 4)), Some((j, 4))) = (weights, joints)
                && w.len() == count * 4
                && j.len() == count * 4
            {
                holds =
                    w.as_chunks::<4>().0.iter().zip(j.as_chunks::<4>().0).map(|(w, j)| Hold { joints: j.map(|j| j as u16), weights: *w }).collect();
            }
        }
        Some(Mesh { kind, flat, vertices, indices, material, holds })
    }

    /// Adds a node and those in it. `known` has their new numbers.
    fn node(&mut self, index: usize, parent: Option<u32>, deep: usize, scene: &mut Scene, known: &mut HashMap<usize, u32>) {
        let Some(about) = self.nth("nodes", Some(index)) else { return };
        // A node with two parents, or its own, would never end.
        if known.contains_key(&index) || deep > 200 {
            return;
        }
        let own = scene.nodes.len() as u32;
        known.insert(index, own);
        let m = about.get("matrix").filter(|m| m.len() == 16);
        let (t, r, s) = (about.get("translation"), about.get("rotation"), about.get("scale"));
        let pose = Pose {
            at: [0, 1, 2].map(|i| at(t, i, 0.0)),
            turn: [0, 1, 2, 3].map(|i| at(r, i, Pose::REST.turn[i])),
            size: [0, 1, 2].map(|i| at(s, i, 1.0)),
        };
        let fixed = m.map(|m| Mat(std::array::from_fn(|i| at(Some(m), i, Mat::ONE.0[i]))));
        scene.nodes.push(Node { parent, pose, fixed, meshes: Vec::new(), skin: None });
        for child in list(about.get("children")).filter_map(|c| whole(Some(c))).collect::<Vec<_>>() {
            self.node(child, Some(own), deep + 1, scene, known);
        }
    }

    fn skins(&mut self, scene: &mut Scene, known: &HashMap<usize, u32>) -> HashMap<usize, u32> {
        let mut out = HashMap::new();
        for i in 0..self.count("skins") {
            let Some(about) = self.nth("skins", Some(i)) else { continue };
            let joints: Option<Vec<u32>> = list(about.get("joints")).map(|j| known.get(&whole(Some(j))?).copied()).collect();
            let Some(joints) = joints.filter(|j| !j.is_empty() && j.len() <= 0xffff) else { continue };
            let given = self.floats(whole(about.get("inverseBindMatrices"))).filter(|g| g.1 == 16);
            let given: Vec<Mat> = given.map(|g| g.0.as_chunks::<16>().0.iter().map(|m| Mat(*m)).collect()).unwrap_or_default();
            let inverse = (0..joints.len()).map(|i| given.get(i).copied().unwrap_or(Mat::ONE)).collect();
            out.insert(i, scene.skins.len() as u32);
            scene.skins.push(Skin { joints, inverse });
        }
        out
    }

    fn clip(&mut self, about: Json, known: &HashMap<usize, u32>) -> Option<Clip> {
        let samplers: Vec<Json> = list(about.get("samplers")).collect();
        let name: String =
            about.get("name").and_then(Json::as_str).unwrap_or_default().chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        let mut clip = Clip { name, length: 0.0, tracks: Vec::new() };
        for c in list(about.get("channels")) {
            let one = (|| {
                let (target, sampler) = (c.get("target")?, *samplers.get(whole(c.get("sampler"))?)?);
                let node = *known.get(&whole(target.get("node"))?)?;
                let moves = match target.get("path")?.as_str()? {
                    "translation" => Moves::At,
                    "rotation" => Moves::Turn,
                    "scale" => Moves::Size,
                    _ => return None,
                };
                let wants = if moves == Moves::Turn { 4 } else { 3 };
                let (mut times, 1) = self.floats(whole(sampler.get("input")))? else { return None };
                let (all, each) = self.floats(whole(sampler.get("output")))?;
                let how = sampler.get("interpolation").and_then(Json::as_str).unwrap_or_default();
                // Between two values are how the curve comes and goes there, which straight lines do without.
                let curved = how == "CUBICSPLINE";
                if each != wants || all.len() < times.len() * each * if curved { 3 } else { 1 } {
                    return None;
                }
                let value = |i: usize| &all[if curved { i * 3 + 1 } else { i } * each..][..each];
                let values = (0..times.len()).flat_map(|i| (0..4).map(move |k| value(i).get(k).copied().unwrap_or(0.0))).collect();
                let mut last = 0.0f32;
                for t in &mut times {
                    last = last.max(*t);
                    *t = last;
                }
                Some(Track { node, moves, steps: how == "STEP", times, values })
            })();
            if let Some(track) = one {
                clip.length = clip.length.max(track.times.last().copied().unwrap_or(0.0));
                clip.tracks.push(track);
            }
        }
        (clip.length > 0.0).then_some(clip)
    }
}

fn source(texture: Json) -> Option<usize> {
    let webp = || texture.get("extensions").and_then(|e| e.get("EXT_texture_webp")).and_then(|e| e.get("source"));
    whole(texture.get("source").or_else(webp))
}

/// The text of a file that has everything in it, and its bytes.
fn chunks(bytes: &[u8]) -> Result<(&[u8], Option<&[u8]>), String> {
    let number = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    if bytes.len() <= 20 || !bytes.starts_with(b"glTF") {
        return Ok((bytes, None));
    }
    if number(4) != Some(2) {
        return Err("it is glTF 1, and only version 2 can be shown".into());
    }
    let (mut json, mut chunk) = (None, None);
    let mut at = 12;
    while let (Some(long), Some(kind)) = (number(at), number(at + 4)) {
        let Some(body) = (at + 8).checked_add(long as usize).and_then(|end| bytes.get(at + 8..end)) else { break };
        match kind {
            0x4e4f_534a => json = json.or(Some(body)),
            0x004e_4942 => chunk = chunk.or(Some(body)),
            _ => {}
        }
        at += 8 + body.len();
    }
    Ok((json.ok_or(DAMAGED)?, chunk))
}

pub fn read(files: &Files) -> Result<Scene, String> {
    let (json, chunk) = chunks(files.bytes)?;
    let text = std::str::from_utf8(json).map_err(|_| DAMAGED)?.trim_start_matches('\u{feff}').trim_end_matches(['\0', ' ']);
    let doc = parse(text).map_err(|_| DAMAGED)?;
    let top = doc.root();
    if !top.is_object() {
        return Err(DAMAGED.into());
    }
    if list(top.get("extensionsRequired")).any(|n| n.as_str() == Some("KHR_draco_mesh_compression")) {
        return Err("its shapes are packed in a way that AB+ can't read (KHR_draco_mesh_compression)".into());
    }
    let mut g = Gltf { files, top, lists: HashMap::new(), chunk, buffers: HashMap::new(), unpacked: HashMap::new() };
    let mut scene = Scene { unit: "m".into(), upright: true, ..Scene::default() };
    // Where each node of the file is.
    let mut known = HashMap::new();
    if g.count("nodes") == 0 {
        // Shapes that are meant for another program to place.
        for i in 0..g.count("meshes") {
            known.insert(i, i as u32);
            scene.nodes.push(Node { parent: None, pose: Pose::REST, fixed: None, meshes: Vec::new(), skin: None });
        }
    }
    let placed = g.count("nodes") > 0;
    let chosen = whole(top.get("scene")).unwrap_or(0);
    let mut roots: Vec<usize> =
        g.nth("scenes", Some(chosen)).map(|s| list(s.get("nodes")).filter_map(|n| whole(Some(n))).collect()).unwrap_or_default();
    if roots.is_empty() {
        // Without a scene, everything that no other node holds.
        let mut held = vec![false; g.count("nodes")];
        for i in 0..held.len() {
            for c in list(g.nth("nodes", Some(i)).and_then(|n| n.get("children"))).filter_map(|c| whole(Some(c))) {
                if let Some(h) = held.get_mut(c) {
                    *h = true;
                }
            }
        }
        roots = (0..held.len()).filter(|i| !held[*i]).collect();
    }
    for root in roots.into_iter().filter(|_| placed) {
        g.node(root, None, 0, &mut scene, &mut known);
    }

    let mut images = HashMap::new();
    let mut pictures = Pictures::new();
    for i in 0..g.count("textures") {
        let Some(from) = g.nth("textures", Some(i)).and_then(source).filter(|s| !images.contains_key(s)) else { continue };
        let Some(about) = g.nth("images", Some(from)) else { continue };
        let bytes = match whole(about.get("bufferView")) {
            Some(view) => g.view(view).map(|b| b.to_vec()),
            None => about.get("uri").and_then(Json::as_str).and_then(|u| g.load(u)),
        };
        if let Some(image) = bytes.and_then(|b| pictures.read(&b)) {
            images.insert(from, scene.images.len() as u32);
            scene.images.push(image);
        }
    }
    // The first is for shapes that name none.
    scene.materials.push(Material::white());
    for i in 0..g.count("materials") {
        let about = g.nth("materials", Some(i)).ok_or(DAMAGED)?;
        let m = g.material(about, &images);
        scene.materials.push(m);
    }

    let skins = g.skins(&mut scene, &known);
    let mut made: HashMap<usize, Vec<u32>> = HashMap::new();
    let mut nodes: Vec<(usize, u32)> = known.iter().map(|(a, b)| (*a, *b)).collect();
    nodes.sort_unstable();
    for (from, to) in nodes {
        let about = g.nth("nodes", Some(from));
        let Some(which) = (if placed { whole(about.and_then(|a| a.get("mesh"))) } else { Some(from) }) else { continue };
        if let Entry::Vacant(new) = made.entry(which) {
            let parts: Vec<Json> = list(g.nth("meshes", Some(which)).and_then(|m| m.get("primitives"))).collect();
            let mut all = Vec::new();
            for part in parts {
                let material = whole(part.get("material")).map(|m| m + 1).filter(|m| *m < scene.materials.len()).unwrap_or(0);
                if let Some(mesh) = g.mesh(part, material as u32) {
                    all.push(scene.meshes.len() as u32);
                    scene.meshes.push(mesh);
                }
            }
            new.insert(all);
        }
        let meshes = made[&which].clone();
        let skin = whole(about.and_then(|a| a.get("skin"))).and_then(|s| skins.get(&s)).copied();
        let fits = |s: &u32| {
            let count = scene.skins[*s as usize].joints.len();
            meshes.iter().all(|m| scene.meshes[*m as usize].holds.iter().all(|h| h.joints.iter().all(|j| usize::from(*j) < count)))
        };
        let node = &mut scene.nodes[to as usize];
        node.skin = skin.filter(fits);
        node.meshes = meshes;
    }
    drop(std::mem::take(&mut g.buffers));
    for about in list(top.get("animations")) {
        let clip = g.clip(about, &known);
        scene.clips.extend(clip);
    }
    Ok(scene)
}
