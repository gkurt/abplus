//! A model as AB+ keeps it, whatever file it was in, and that as bytes. The process that reads a model writes them, and the window's
//! reads them, which trusts nothing in them.

use super::space::{Mat, Pose, Room, between, face, unit};

/// Kept in a file as they are in memory, so the two processes have to be the same program.
///
/// # Safety
/// Every pattern of bits is a value, and there are no gaps.
pub unsafe trait Plain: Copy {}
unsafe impl Plain for u8 {}
unsafe impl Plain for u32 {}
unsafe impl Plain for f32 {}
unsafe impl Plain for Vertex {}
unsafe impl Plain for Hold {}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vertex {
    pub at: [f32; 3],
    /// From -127 to 127, and a fourth that says nothing.
    pub normal: [i8; 4],
    /// In sRGB.
    pub colour: [u8; 4],
    pub uv: [f32; 2],
}

/// Which joints move a corner, and how much each.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hold {
    pub joints: [u16; 4],
    pub weights: [f32; 4],
}

pub fn bytes_of<T: Plain>(all: &[T]) -> &[u8] {
    // SAFETY: `Plain` has no gaps.
    unsafe { std::slice::from_raw_parts(all.as_ptr().cast(), size_of_val(all)) }
}

pub fn small(n: [f32; 3]) -> [i8; 4] {
    let [x, y, z] = unit(n).map(|v| (v * 127.0).round() as i8);
    [x, y, z, 0]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Triangles,
    Lines,
    Points,
}

impl Kind {
    pub fn corners(self) -> usize {
        match self {
            Kind::Triangles => 3,
            Kind::Lines => 2,
            Kind::Points => 1,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Mesh {
    pub kind: Kind,
    /// Each face has its own direction, whatever the corners say.
    pub flat: bool,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub material: u32,
    /// One for each corner, or none.
    pub holds: Vec<Hold>,
}

impl Mesh {
    pub fn count(&self) -> usize {
        self.indices.len() / self.kind.corners()
    }

    pub fn room(&self) -> Room {
        let mut out = Room::EMPTY;
        self.vertices.iter().for_each(|v| out.add(v.at));
        out
    }
}

#[derive(Clone, Debug)]
pub struct Node {
    /// One that comes before it.
    pub parent: Option<u32>,
    pub pose: Pose,
    /// In place of the pose, when that can't say it.
    pub fixed: Option<Mat>,
    pub meshes: Vec<u32>,
    pub skin: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct Skin {
    pub joints: Vec<u32>,
    /// One for each joint.
    pub inverse: Vec<Mat>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moves {
    At,
    Turn,
    Size,
}

#[derive(Clone, Debug)]
pub struct Track {
    pub node: u32,
    pub moves: Moves,
    pub steps: bool,
    /// In order, and never empty.
    pub times: Vec<f32>,
    /// Four numbers for each time. Only turns use the last.
    pub values: Vec<f32>,
}

impl Track {
    fn at(&self, time: f32) -> [f32; 4] {
        let value = |i: usize| std::array::from_fn(|k| self.values[i * 4 + k]);
        let next = self.times.partition_point(|t| *t <= time);
        if next == 0 || next == self.times.len() {
            return value(next.saturating_sub(1));
        }
        let (a, b) = (value(next - 1), value(next));
        if self.steps {
            return a;
        }
        let t = (time - self.times[next - 1]) / (self.times[next] - self.times[next - 1]).max(1e-9);
        if self.moves == Moves::Turn { between(a, b, t) } else { std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t) }
    }
}

#[derive(Clone, Debug)]
pub struct Clip {
    pub name: String,
    pub length: f32,
    pub tracks: Vec<Track>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Alpha {
    Opaque,
    /// What is less than this isn't there.
    Cut(f32),
    Blend,
}

/// A picture on a material.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Texture {
    pub image: u32,
    /// For each direction: 0 repeats, 1 stretches the edge, and 2 mirrors.
    pub wrap: [u8; 2],
    pub nearest: bool,
    /// Moves the places on the picture: two columns for turning and size, and one for the start.
    pub moved: [f32; 6],
}

pub const BASE: usize = 0;
pub const ROUGH: usize = 1;
pub const NORMAL: usize = 2;
pub const SHADE: usize = 3;
pub const GLOW: usize = 4;

#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    /// Linear, not sRGB.
    pub base: [f32; 4],
    pub glow: [f32; 3],
    pub metal: f32,
    pub rough: f32,
    pub bumps: f32,
    pub unlit: bool,
    pub double: bool,
    pub alpha: Alpha,
    pub textures: [Option<Texture>; 5],
}

/// What a value in sRGB is in light.
pub fn linear(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

/// The other way.
pub fn encoded(v: f32) -> f32 {
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

impl Material {
    /// For shapes whose file says nothing of what they are made of.
    pub fn plain() -> Material {
        let [r, g, b] = [0.72, 0.74, 0.78].map(linear);
        Material { base: [r, g, b, 1.0], rough: 0.55, double: true, ..Material::white() }
    }

    pub fn white() -> Material {
        Material {
            base: [1.0; 4],
            glow: [0.0; 3],
            metal: 0.0,
            rough: 0.55,
            bumps: 1.0,
            unlit: false,
            double: true,
            alpha: Alpha::Opaque,
            textures: [None; 5],
        }
    }
}

/// Red, green, blue and alpha of each pixel.
#[derive(Clone, Debug)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct Scene {
    /// Empty when the file doesn't say.
    pub unit: String,
    /// Its second axis is up, not its third.
    pub upright: bool,
    pub nodes: Vec<Node>,
    pub meshes: Vec<Mesh>,
    pub skins: Vec<Skin>,
    pub clips: Vec<Clip>,
    pub materials: Vec<Material>,
    pub images: Vec<Image>,
}

impl Scene {
    /// Adds a mesh that stands by itself.
    pub fn put(&mut self, mesh: Mesh) {
        self.meshes.push(mesh);
        let meshes = vec![self.meshes.len() as u32 - 1];
        self.nodes.push(Node { parent: None, pose: Pose::REST, fixed: None, meshes, skin: None });
    }

    /// Where each node is, at a time of an animation.
    pub fn places(&self, now: Option<(usize, f32)>) -> Vec<Mat> {
        let mut poses: Vec<Pose> = self.nodes.iter().map(|n| n.pose).collect();
        if let Some((clip, time)) = now.and_then(|(c, t)| Some((self.clips.get(c)?, t))) {
            for t in &clip.tracks {
                let (v, pose) = (t.at(time), &mut poses[t.node as usize]);
                match t.moves {
                    Moves::At => pose.at = [v[0], v[1], v[2]],
                    Moves::Turn => pose.turn = v,
                    Moves::Size => pose.size = [v[0], v[1], v[2]],
                }
            }
        }
        let mut out: Vec<Mat> = Vec::with_capacity(self.nodes.len());
        for (n, pose) in self.nodes.iter().zip(&poses) {
            let own = n.fixed.unwrap_or_else(|| pose.mat());
            out.push(n.parent.map_or(own, |p| out[p as usize].after(&own)));
        }
        out
    }

    /// What moves the corners of a skinned mesh, one for each joint.
    pub fn joints(&self, skin: u32, places: &[Mat]) -> Vec<Mat> {
        let s = &self.skins[skin as usize];
        s.joints.iter().zip(&s.inverse).map(|(j, m)| places[*j as usize].after(m)).collect()
    }

    /// The box around everything, with each node moved by `turn` last.
    pub fn room(&self, places: &[Mat], turn: &Mat) -> Room {
        let rooms: Vec<Room> = self.meshes.iter().map(Mesh::room).collect();
        let mut out = Room::EMPTY;
        for (n, place) in self.nodes.iter().zip(places) {
            for m in &n.meshes {
                match n.skin.filter(|_| !self.meshes[*m as usize].holds.is_empty()) {
                    Some(skin) => {
                        let (mesh, joints) = (&self.meshes[*m as usize], self.joints(skin, places));
                        for (v, h) in mesh.vertices.iter().zip(&mesh.holds) {
                            out.add(turn.place(held(h, &joints).place(v.at)));
                        }
                    }
                    None => out.join(&rooms[*m as usize].moved(&turn.after(place))),
                }
            }
        }
        out
    }

    /// Whether the parts of a scene that came from elsewhere fit together.
    fn holds(&self) -> bool {
        let skins = self.skins.iter().all(|s| s.joints.len() == s.inverse.len() && s.joints.iter().all(|j| (*j as usize) < self.nodes.len()));
        let nodes = self.nodes.iter().enumerate().all(|(i, n)| {
            let skin = n.skin.map(|s| self.skins.get(s as usize));
            let mesh = |m: &u32| {
                self.meshes.get(*m as usize).is_some_and(|m| {
                    !matches!(skin, Some(None))
                        && skin.flatten().is_none_or(|s| m.holds.iter().all(|h| h.joints.iter().all(|j| usize::from(*j) < s.joints.len())))
                })
            };
            n.parent.is_none_or(|p| (p as usize) < i) && n.meshes.iter().all(mesh)
        });
        let meshes = self.meshes.iter().all(|m| {
            let count = m.vertices.len();
            (m.material as usize) < self.materials.len()
                && m.indices.len().is_multiple_of(m.kind.corners())
                && m.indices.iter().all(|i| (*i as usize) < count)
                && (m.holds.is_empty() || m.holds.len() == count)
        });
        let textures = |m: &Material| m.textures.iter().flatten().all(|t| (t.image as usize) < self.images.len());
        let tracks = |c: &Clip| {
            c.tracks
                .iter()
                .all(|t| (t.node as usize) < self.nodes.len() && !t.times.is_empty() && Some(t.values.len()) == t.times.len().checked_mul(4))
        };
        skins && nodes && meshes && self.materials.iter().all(textures) && self.clips.iter().all(tracks)
    }
}

/// What moves a corner that several joints hold.
pub fn held(h: &Hold, joints: &[Mat]) -> Mat {
    let mut out = [0.0; 16];
    for (j, w) in h.joints.iter().zip(&h.weights).filter(|(_, w)| **w != 0.0) {
        joints[usize::from(*j)].0.iter().zip(&mut out).for_each(|(v, o)| *o += v * w);
    }
    Mat(out)
}

/// Gives corners the mean direction of the faces around them, but keeps an edge where faces meet at more than about 50 degrees when
/// `creases` is set. A corner on such an edge becomes several.
pub fn smooth(mesh: &mut Mesh, creases: bool) {
    const EDGE: f32 = 0.6;
    if mesh.kind != Kind::Triangles {
        return;
    }
    let corner = |m: &Mesh, i: u32| m.vertices[i as usize].at;
    let faces: Vec<[f32; 3]> = mesh.indices.as_chunks::<3>().0.iter().map(|t| face(t.map(|i| corner(mesh, i)))).collect();
    let mut sums = vec![[0.0f32; 3]; mesh.vertices.len()];
    for (t, f) in mesh.indices.as_chunks::<3>().0.iter().zip(&faces) {
        t.iter().for_each(|i| (0..3).for_each(|k| sums[*i as usize][k] += f[k]));
    }
    for (v, s) in mesh.vertices.iter_mut().zip(&sums) {
        v.normal = small(*s);
    }
    if !creases {
        return;
    }
    let apart = |a: [f32; 3], b: [f32; 3]| super::space::dot(unit(a), unit(b)) < EDGE;
    let mut sharp = vec![false; mesh.vertices.len()];
    for (t, f) in mesh.indices.as_chunks::<3>().0.iter().zip(&faces) {
        t.iter().filter(|i| apart(*f, sums[**i as usize])).for_each(|i| sharp[*i as usize] = true);
    }
    // The faces around each corner that is on an edge.
    let mut around: Vec<(u32, u32)> = Vec::new();
    for (n, i) in mesh.indices.iter().enumerate().filter(|(_, i)| sharp[**i as usize]) {
        around.push((*i, n as u32));
    }
    around.sort_unstable();
    for one in around.chunk_by(|a, b| a.0 == b.0) {
        // So many faces around one place are no shape, and would take forever.
        if one.len() > 256 {
            continue;
        }
        let mut made: Vec<([i8; 4], u32)> = Vec::new();
        for (i, n) in one {
            let own = faces[*n as usize / 3];
            let near = one.iter().map(|(_, m)| faces[*m as usize / 3]).filter(|f| !apart(*f, own));
            let normal = small(near.fold([0.0; 3], super::space::add));
            let at = made.iter().find(|m| m.0 == normal).map(|m| m.1).unwrap_or_else(|| {
                let at = if made.is_empty() { *i } else { mesh.vertices.len() as u32 };
                let v = Vertex { normal, ..mesh.vertices[*i as usize] };
                if made.is_empty() {
                    mesh.vertices[at as usize] = v;
                } else {
                    mesh.vertices.push(v);
                    if let Some(h) = mesh.holds.get(*i as usize).copied() {
                        mesh.holds.push(h);
                    }
                }
                made.push((normal, at));
                at
            });
            mesh.indices[*n as usize] = at;
        }
    }
}

// As bytes ----------------------------------------------------------------------------------------

const MARK: &[u8; 8] = b"ABmodel1";

struct Out<'w>(&'w mut dyn std::io::Write);

impl Out<'_> {
    fn list<T: Plain>(&mut self, all: &[T]) -> std::io::Result<()> {
        self.0.write_all(&(all.len() as u64).to_le_bytes())?;
        self.0.write_all(bytes_of(all))
    }

    fn numbers(&mut self, all: &[u32]) -> std::io::Result<()> {
        self.0.write_all(bytes_of(all))
    }

    fn floats(&mut self, all: &[f32]) -> std::io::Result<()> {
        self.0.write_all(bytes_of(all))
    }
}

/// `None` as a number.
const NO: u32 = u32::MAX;

impl Scene {
    pub fn write(&self, to: &mut dyn std::io::Write) -> std::io::Result<()> {
        to.write_all(MARK)?;
        let mut o = Out(to);
        o.list(self.unit.as_bytes())?;
        o.numbers(&[u32::from(self.upright)])?;
        o.numbers(
            &[self.nodes.len(), self.meshes.len(), self.skins.len(), self.clips.len(), self.materials.len(), self.images.len()].map(|n| n as u32),
        )?;
        for n in &self.nodes {
            o.numbers(&[n.parent.unwrap_or(NO), n.skin.unwrap_or(NO), u32::from(n.fixed.is_some())])?;
            let p = &n.pose;
            o.floats(&[p.at[0], p.at[1], p.at[2], p.turn[0], p.turn[1], p.turn[2], p.turn[3], p.size[0], p.size[1], p.size[2]])?;
            o.floats(&n.fixed.unwrap_or(Mat::ONE).0)?;
            o.list(&n.meshes)?;
        }
        for m in &self.meshes {
            o.numbers(&[m.kind.corners() as u32, u32::from(m.flat), m.material])?;
            o.list(&m.vertices)?;
            o.list(&m.indices)?;
            o.list(&m.holds)?;
        }
        for s in &self.skins {
            o.list(&s.joints)?;
            o.list(&s.inverse.iter().flat_map(|m| m.0).collect::<Vec<f32>>())?;
        }
        for c in &self.clips {
            o.list(c.name.as_bytes())?;
            o.floats(&[c.length])?;
            o.numbers(&[c.tracks.len() as u32])?;
            for t in &c.tracks {
                o.numbers(&[t.node, t.moves as u32, u32::from(t.steps)])?;
                o.list(&t.times)?;
                o.list(&t.values)?;
            }
        }
        for m in &self.materials {
            o.floats(&m.base)?;
            o.floats(&m.glow)?;
            o.floats(&[m.metal, m.rough, m.bumps])?;
            let (alpha, cut) = match m.alpha {
                Alpha::Opaque => (0, 0.0),
                Alpha::Cut(c) => (1, c),
                Alpha::Blend => (2, 0.0),
            };
            o.numbers(&[u32::from(m.unlit), u32::from(m.double), alpha])?;
            o.floats(&[cut])?;
            for t in &m.textures {
                let t = t.unwrap_or(Texture { image: NO, wrap: [0; 2], nearest: false, moved: [0.0; 6] });
                o.numbers(&[t.image, t.wrap[0].into(), t.wrap[1].into(), u32::from(t.nearest)])?;
                o.floats(&t.moved)?;
            }
        }
        for i in &self.images {
            o.numbers(&[i.width, i.height])?;
            o.list(&i.rgba)?;
        }
        Ok(())
    }

    /// `None` when anything in the bytes isn't as it has to be.
    pub fn read(bytes: &[u8]) -> Option<Scene> {
        let mut i = In(bytes.strip_prefix(MARK)?);
        let unit = i.text()?;
        let upright = i.number()? != 0;
        let [nodes, meshes, skins, clips, materials, images] = i.numbers::<6>()?;
        let mut out = Scene { unit, upright, ..Scene::default() };
        for _ in 0..nodes {
            let [parent, skin, fixed] = i.numbers()?;
            let [a, b, c, x, y, z, w, p, q, r] = i.floats()?;
            let mat = Mat(i.floats()?);
            let some = |n: u32| (n != NO).then_some(n);
            let pose = Pose { at: [a, b, c], turn: [x, y, z, w], size: [p, q, r] };
            out.nodes.push(Node { parent: some(parent), skin: some(skin), pose, fixed: (fixed != 0).then_some(mat), meshes: i.list()? });
        }
        for _ in 0..meshes {
            let [kind, flat, material] = i.numbers()?;
            let kind = [Kind::Points, Kind::Lines, Kind::Triangles].into_iter().find(|k| k.corners() == kind as usize)?;
            out.meshes.push(Mesh { kind, flat: flat != 0, material, vertices: i.list()?, indices: i.list()?, holds: i.list()? });
        }
        for _ in 0..skins {
            let joints = i.list()?;
            let inverse = i.list::<f32>()?.as_chunks::<16>().0.iter().map(|m| Mat(*m)).collect();
            out.skins.push(Skin { joints, inverse });
        }
        for _ in 0..clips {
            let mut clip = Clip { name: i.text()?, length: i.floats::<1>()?[0], tracks: Vec::new() };
            for _ in 0..i.number()? {
                let [node, moves, steps] = i.numbers()?;
                let moves = [Moves::At, Moves::Turn, Moves::Size].into_iter().find(|m| *m as u32 == moves)?;
                clip.tracks.push(Track { node, moves, steps: steps != 0, times: i.list()?, values: i.list()? });
            }
            out.clips.push(clip);
        }
        for _ in 0..materials {
            let (base, glow, [metal, rough, bumps]) = (i.floats()?, i.floats()?, i.floats()?);
            let [unlit, double, alpha] = i.numbers()?;
            let [cut] = i.floats()?;
            let alpha = [Alpha::Opaque, Alpha::Cut(cut), Alpha::Blend].get(alpha as usize).copied()?;
            let mut m = Material { base, glow, metal, rough, bumps, unlit: unlit != 0, double: double != 0, alpha, textures: [None; 5] };
            for t in &mut m.textures {
                let [image, a, b, nearest] = i.numbers()?;
                let moved = i.floats()?;
                *t = (image != NO).then_some(Texture { image, wrap: [a.min(2) as u8, b.min(2) as u8], nearest: nearest != 0, moved });
            }
            out.materials.push(m);
        }
        for _ in 0..images {
            let [width, height] = i.numbers()?;
            let rgba: Vec<u8> = i.list()?;
            if width == 0 || height == 0 || width > super::PICTURE || height > super::PICTURE || rgba.len() != width as usize * height as usize * 4 {
                return None;
            }
            out.images.push(Image { width, height, rgba });
        }
        out.holds().then_some(out)
    }
}

struct In<'a>(&'a [u8]);

impl In<'_> {
    fn list<T: Plain>(&mut self) -> Option<Vec<T>> {
        let (n, rest) = self.0.split_first_chunk::<8>()?;
        let count = usize::try_from(u64::from_le_bytes(*n)).ok()?;
        let (own, rest) = rest.split_at_checked(count.checked_mul(size_of::<T>())?)?;
        self.0 = rest;
        let mut out: Vec<T> = Vec::with_capacity(count);
        // SAFETY: there is room for `count`, `own` has the bytes of as many, and any bytes are a value of a `Plain`.
        unsafe {
            std::ptr::copy_nonoverlapping(own.as_ptr(), out.as_mut_ptr().cast::<u8>(), own.len());
            out.set_len(count);
        }
        Some(out)
    }

    fn text(&mut self) -> Option<String> {
        self.list().and_then(|b| String::from_utf8(b).ok())
    }

    fn numbers<const N: usize>(&mut self) -> Option<[u32; N]> {
        let mut out = [0; N];
        for v in &mut out {
            let (n, rest) = self.0.split_first_chunk::<4>()?;
            (*v, self.0) = (u32::from_le_bytes(*n), rest);
        }
        Some(out)
    }

    fn number(&mut self) -> Option<u32> {
        self.numbers::<1>().map(|n| n[0])
    }

    fn floats<const N: usize>(&mut self) -> Option<[f32; N]> {
        self.numbers::<N>().map(|n| n.map(f32::from_bits))
    }
}
