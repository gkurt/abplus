//! Draws a scene on the graphics card and gives the pixels back. It has a device of its own, so that a large model never holds the window
//! up, and works without a window too, for small pictures of files.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use rune::render::{Gpu, Offscreen};
use rune::wgpu;
use wgpu::{BufferUsages, TextureFormat};

use super::scene::{Alpha, BASE, GLOW, Hold, Image, Kind, Material, Mesh, NORMAL, Scene, Texture, Vertex, bytes_of, encoded, held, small};
use super::space::{Mat, V3};

/// How many places each pixel is drawn at.
const SAMPLES: u32 = 4;
/// A shape with fewer corners of triangles is never made rough, and for others this many cubes are on its longest side.
const MANY: usize = 150_000;
const CUBES: usize = 100;
/// Uniforms for one thing begin at a multiple of this.
const STEP: usize = 256;
const COLOUR: TextureFormat = TextureFormat::Rgba8Unorm;
const DEPTH: TextureFormat = TextureFormat::Depth32Float;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub eye: V3,
    /// Of the scene as the viewer sees it, and of what is drawn on the screen.
    pub view: Mat,
    /// What stands the model up.
    pub turn: Mat,
    pub size: [u32; 2],
    /// Pixels of a point.
    pub dots: f32,
    /// Red, green, blue and alpha, in sRGB.
    pub back: [f32; 4],
    /// Of lines on the shape and of the ground.
    pub ink: [f32; 4],
    pub grid: [f32; 4],
    /// 0 for faces, 1 for faces with their edges, 2 for edges alone.
    pub edges: i32,
    /// An animation and the time in it.
    pub clip: Option<(usize, f32)>,
}

struct Engine {
    gpu: Gpu,
    faces: Vec<wgpu::RenderPipeline>,
    lines: wgpu::RenderPipeline,
    overlay: wgpu::RenderPipeline,
    points: wgpu::RenderPipeline,
    places: wgpu::BindGroupLayout,
    materials: wgpu::BindGroupLayout,
    frames: wgpu::BindGroupLayout,
}

/// Which of `faces` draws a material. Faces that are seen from one side only are the other way round in a mirror image.
fn which(blend: bool, one_sided: bool, mirrored: bool) -> usize {
    usize::from(blend) * 3 + if one_sided { 1 + usize::from(mirrored) } else { 0 }
}

fn uniform(binding: u32, dynamic: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: dynamic, min_binding_size: None },
        count: None,
    }
}

impl Engine {
    fn new() -> Result<Engine, String> {
        rune::gpu::register_wgsl_compiler();
        let gpu = Gpu::try_new(Gpu::instance(), None)?;
        let d = &gpu.device;
        let module = d.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("model"),
            source: wgpu::ShaderSource::Wgsl(include_str!("draw.wgsl").into()),
        });
        let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            d.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries })
        };
        let frames = layout("frame", &[uniform(0, false)]);
        let places = layout("place", &[uniform(0, true)]);
        let fragment = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: wgpu::ShaderStages::FRAGMENT, ty, count: None };
        let picture = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let mut entries = vec![uniform(0, false)];
        entries.extend((1..6).map(|i| fragment(i, picture)));
        entries.push(fragment(6, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)));
        let materials = layout("material", &entries);

        let lit = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("faces"),
            bind_group_layouts: &[Some(&frames), Some(&places), Some(&materials)],
            immediate_size: 0,
        });
        let unlit = d.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("lines"),
            bind_group_layouts: &[Some(&frames), Some(&places)],
            immediate_size: 0,
        });
        let attribute = |format, offset, shader_location| wgpu::VertexAttribute { format, offset, shader_location };
        let attributes = [
            attribute(wgpu::VertexFormat::Float32x3, 0, 0),
            attribute(wgpu::VertexFormat::Snorm8x4, 12, 1),
            attribute(wgpu::VertexFormat::Unorm8x4, 16, 2),
            attribute(wgpu::VertexFormat::Float32x2, 20, 3),
        ];
        let make = |stages: [&str; 2], topology, cull: Option<bool>, blend: bool, writes: bool| {
            let points = stages[0] == "point";
            let buffer = wgpu::VertexBufferLayout {
                array_stride: size_of::<Vertex>() as u64,
                step_mode: if points { wgpu::VertexStepMode::Instance } else { wgpu::VertexStepMode::Vertex },
                attributes: &attributes,
            };
            d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(stages[1]),
                layout: Some(if stages[1] == "face" { &lit } else { &unlit }),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some(stages[0]),
                    compilation_options: Default::default(),
                    buffers: &[Some(buffer)],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(stages[1]),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: COLOUR,
                        blend: blend.then_some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    topology,
                    front_face: if cull == Some(true) { wgpu::FrontFace::Cw } else { wgpu::FrontFace::Ccw },
                    cull_mode: cull.map(|_| wgpu::Face::Back),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(writes),
                    depth_compare: Some(wgpu::CompareFunction::LessEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState { count: SAMPLES, ..Default::default() },
                multiview_mask: None,
                cache: None,
            })
        };
        let (triangles, line, strip) =
            (wgpu::PrimitiveTopology::TriangleList, wgpu::PrimitiveTopology::LineList, wgpu::PrimitiveTopology::TriangleStrip);
        let mut faces = Vec::new();
        for blend in [false, true] {
            faces.extend([None, Some(false), Some(true)].map(|cull| make(["corner", "face"], triangles, cull, blend, !blend)));
        }
        let lines = make(["corner", "plain"], line, None, true, true);
        let overlay = make(["edge", "plain"], line, None, true, false);
        let points = make(["point", "round"], strip, None, false, true);
        Ok(Engine { gpu, faces, lines, overlay, points, places, materials, frames })
    }

    /// The one that all models share, made when the first is drawn.
    fn get() -> Result<Arc<Engine>, String> {
        static ENGINE: OnceLock<Result<Arc<Engine>, String>> = OnceLock::new();
        ENGINE.get_or_init(|| Engine::new().map(Arc::new).map_err(|e| format!("The graphics card can't draw models: {e}"))).clone()
    }

    fn buffer(&self, usage: BufferUsages, bytes: &[u8]) -> wgpu::Buffer {
        let size = (bytes.len() as u64).max(4).next_multiple_of(4);
        let usage = usage | BufferUsages::COPY_DST;
        let out = self.gpu.device.create_buffer(&wgpu::BufferDescriptor { label: Some("model"), size, usage, mapped_at_creation: false });
        if !bytes.is_empty() {
            self.gpu.queue.write_buffer(&out, 0, bytes);
        }
        out
    }

    fn picture(&self, image: &Image, light: bool) -> wgpu::TextureView {
        let levels = image.width.max(image.height).ilog2() + 1;
        let size = |w, h| wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
        let texture = self.gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("model picture"),
            size: size(image.width, image.height),
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: if light { TextureFormat::Rgba8UnormSrgb } else { TextureFormat::Rgba8Unorm },
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let (mut w, mut h) = (image.width, image.height);
        let mut smaller: Vec<u8> = Vec::new();
        for level in 0..levels {
            let rgba = if level == 0 { &image.rgba } else { &smaller };
            self.gpu.queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: level, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                rgba,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(w * 4), rows_per_image: Some(h) },
                size(w, h),
            );
            smaller = half(rgba, w as usize, h as usize);
            (w, h) = ((w / 2).max(1), (h / 2).max(1));
        }
        texture.create_view(&Default::default())
    }
}

/// A picture with half as many rows and columns.
fn half(rgba: &[u8], w: usize, h: usize) -> Vec<u8> {
    let (to_w, to_h) = ((w / 2).max(1), (h / 2).max(1));
    let mut out = Vec::with_capacity(to_w * to_h * 4);
    for y in 0..to_h {
        for x in 0..to_w {
            let rows = [y * 2, (y * 2 + 1).min(h - 1)];
            let columns = [x * 2, (x * 2 + 1).min(w - 1)];
            for c in 0..4 {
                let sum: u32 = rows.iter().flat_map(|y| columns.map(|x| u32::from(rgba[(y * w + x) * 4 + c]))).sum();
                out.push(((sum + 2) / 4) as u8);
            }
        }
    }
    out
}

struct Shape {
    vertices: wgpu::Buffer,
    fine: Level,
    /// Fewer triangles, for a large shape that moves. `None` until it is asked for, and `Some(None)` when there is no need.
    rough: Option<Option<Level>>,
}

/// The triangles, lines or points of a shape.
struct Level {
    indices: (wgpu::Buffer, u32),
    /// The lines around its triangles, once they have been asked for, and how many corners they have.
    edges: Option<(wgpu::Buffer, u32)>,
}

impl Level {
    fn new(e: &Engine, indices: &[u32]) -> Level {
        Level { indices: (e.buffer(BufferUsages::INDEX, bytes_of(indices)), indices.len() as u32), edges: None }
    }

    fn find_edges(&mut self, e: &Engine, indices: &[u32]) {
        let mut all: Vec<u64> = Vec::with_capacity(indices.len());
        for [a, b, c] in indices.as_chunks::<3>().0 {
            all.extend([(a, b), (b, c), (c, a)].map(|(a, b)| u64::from(*a.min(b)) << 32 | u64::from(*a.max(b))));
        }
        all.sort_unstable();
        all.dedup();
        // More than fits in one buffer would hide the shape anyway.
        all.truncate(30_000_000);
        let flat: Vec<u32> = all.iter().flat_map(|e| [(e >> 32) as u32, *e as u32]).collect();
        self.edges = Some((e.buffer(BufferUsages::INDEX, bytes_of(&flat)), flat.len() as u32));
    }
}

/// Only the triangles that are left when all corners in a small cube become one of them.
fn fewer(mesh: &Mesh) -> Option<Vec<u32>> {
    if mesh.kind != Kind::Triangles || mesh.indices.len() < MANY {
        return None;
    }
    let room = mesh.room();
    let size = super::space::sub(room.high, room.low);
    let cube = size[0].max(size[1]).max(size[2]) / CUBES as f32;
    if !(cube.is_finite() && cube > 0.0) {
        return None;
    }
    let mut first = vec![u32::MAX; CUBES * CUBES * CUBES];
    let one = |(i, v): (usize, &Vertex)| {
        let at = super::space::sub(v.at, room.low).map(|n| ((n / cube) as usize).min(CUBES - 1));
        let first = &mut first[(at[0] * CUBES + at[1]) * CUBES + at[2]];
        *first = (*first).min(i as u32);
        *first
    };
    let becomes: Vec<u32> = mesh.vertices.iter().enumerate().map(one).collect();
    let moved = mesh.indices.as_chunks::<3>().0.iter().map(|t| t.map(|i| becomes[i as usize]));
    let left: Vec<[u32; 3]> = moved.filter(|[a, b, c]| a != b && b != c && c != a).collect();
    Some(left.into_flattened()).filter(|l| l.len() < mesh.indices.len() / 2)
}

/// What a node's mesh is drawn with. One with a skin has corners of its own.
struct Part {
    node: usize,
    mesh: usize,
    skinned: Option<(wgpu::Buffer, u32)>,
    middle: V3,
}

struct Target {
    size: [u32; 2],
    out: Offscreen,
    colour: wgpu::TextureView,
    depth: wgpu::TextureView,
}

/// A scene that is ready to be drawn.
pub struct Drawing {
    engine: Arc<Engine>,
    scene: Scene,
    shapes: Vec<Shape>,
    parts: Vec<Part>,
    materials: Vec<wgpu::BindGroup>,
    frame: (wgpu::Buffer, wgpu::BindGroup),
    places: (wgpu::Buffer, wgpu::BindGroup),
    ground: Option<(wgpu::Buffer, u32)>,
    target: Option<Target>,
    /// The time that skins were last moved for.
    moved: Option<Option<(usize, f32)>>,
}

fn floats(out: &mut Vec<u8>, all: &[f32]) {
    out.extend(bytes_of(all));
}

impl Drawing {
    pub fn new(scene: Scene) -> Result<Drawing, String> {
        let engine = Engine::get()?;
        let e = &*engine;
        let shapes = scene
            .meshes
            .iter()
            .map(|m| Shape { vertices: e.buffer(BufferUsages::VERTEX, bytes_of(&m.vertices)), fine: Level::new(e, &m.indices), rough: None })
            .collect();
        let mut parts = Vec::new();
        for (node, n) in scene.nodes.iter().enumerate() {
            for m in &n.meshes {
                let mesh = &scene.meshes[*m as usize];
                let skin = n.skin.filter(|_| !mesh.holds.is_empty());
                let skinned = skin.map(|s| (e.buffer(BufferUsages::VERTEX, bytes_of(&mesh.vertices)), s));
                parts.push(Part { node, mesh: *m as usize, skinned, middle: mesh.room().middle() });
            }
        }
        let bind = |layout, label, buffer: &wgpu::Buffer, size: u64| {
            let resource = wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer, offset: 0, size: std::num::NonZeroU64::new(size) });
            let entries = &[wgpu::BindGroupEntry { binding: 0, resource }];
            e.gpu.device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some(label), layout, entries })
        };
        let frame = e.buffer(BufferUsages::UNIFORM, &[0; 96]);
        // One for each part, and one each for its edges and the ground.
        let places = e.buffer(BufferUsages::UNIFORM, &vec![0; (parts.len() * 2 + 1) * STEP]);
        let (frame_group, place_group) = (bind(&e.frames, "frame", &frame, 96), bind(&e.places, "place", &places, 160));
        let materials = materials(e, &scene);
        Ok(Drawing {
            shapes,
            parts,
            materials,
            frame: (frame, frame_group),
            places: (places, place_group),
            ground: None,
            target: None,
            moved: None,
            scene,
            engine,
        })
    }

    /// Lines on the ground, as pairs of places.
    pub fn ground(&mut self, lines: &[V3]) {
        let vertices: Vec<Vertex> =
            lines.iter().map(|at| Vertex { at: *at, normal: small([0.0, 1.0, 0.0]), colour: [255; 4], uv: [0.0; 2] }).collect();
        self.ground = (!vertices.is_empty()).then(|| (self.engine.buffer(BufferUsages::VERTEX, bytes_of(&vertices)), vertices.len() as u32));
    }

    fn move_skins(&mut self, clip: Option<(usize, f32)>, places: &[Mat]) {
        if self.moved == Some(clip) {
            return;
        }
        self.moved = Some(clip);
        let mut joints: HashMap<u32, Vec<Mat>> = HashMap::new();
        for part in &self.parts {
            let Some((buffer, skin)) = &part.skinned else { continue };
            let joints = joints.entry(*skin).or_insert_with(|| self.scene.joints(*skin, places));
            let mesh = &self.scene.meshes[part.mesh];
            let one = |(v, h): (&Vertex, &Hold)| {
                let by = held(h, joints);
                Vertex {
                    at: by.place(v.at),
                    normal: small(by.turn(v.normal.map(|n| f32::from(n) / 127.0).first_chunk::<3>().copied().unwrap_or_default())),
                    ..*v
                }
            };
            let moved: Vec<Vertex> = mesh.vertices.iter().zip(&mesh.holds).map(one).collect();
            self.engine.gpu.queue.write_buffer(buffer, 0, bytes_of(&moved));
        }
    }

    fn target(&mut self, size: [u32; 2]) {
        if self.target.as_ref().is_some_and(|t| t.size == size) {
            return;
        }
        let d = &self.engine.gpu.device;
        let layer = |format| {
            let texture = d.create_texture(&wgpu::TextureDescriptor {
                label: Some("model layer"),
                size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: SAMPLES,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            texture.create_view(&Default::default())
        };
        self.target = Some(Target { size, out: Offscreen::with_format(d, size[0], size[1], COLOUR), colour: layer(COLOUR), depth: layer(DEPTH) });
    }

    /// Makes what this look needs and isn't there yet.
    fn levels(&mut self, look: &Look, rough: bool) {
        let e = &*self.engine;
        for (shape, mesh) in self.shapes.iter_mut().zip(&self.scene.meshes).filter(|(_, m)| m.kind == Kind::Triangles) {
            if rough && shape.rough.is_none() {
                shape.rough = Some(fewer(mesh).map(|indices| {
                    let mut level = Level::new(e, &indices);
                    level.find_edges(e, &indices);
                    level
                }));
            }
            let is_rough = rough && matches!(shape.rough, Some(Some(_)));
            if look.edges > 0 && !is_rough && shape.fine.edges.is_none() {
                shape.fine.find_edges(e, &mesh.indices);
            }
        }
    }

    /// The pixels of a picture: red, green, blue and alpha, which the others have been taken by. `rough` leaves out what is
    /// small in large shapes.
    pub fn draw(&mut self, look: &Look, rough: bool) -> Vec<u8> {
        self.levels(look, rough);
        self.target(look.size);
        let places = self.scene.places(look.clip);
        self.move_skins(look.clip, &places);
        let engine = self.engine.clone();
        let queue = &engine.gpu.queue;

        let mut frame = Vec::with_capacity(96);
        floats(&mut frame, &look.view.0);
        floats(&mut frame, &[look.eye[0], look.eye[1], look.eye[2], 1.0]);
        let dot = 1.75 * look.dots;
        floats(&mut frame, &[dot * 2.0 / look.size[0] as f32, dot * 2.0 / look.size[1] as f32, 0.0, 0.0]);
        queue.write_buffer(&self.frame.0, 0, &frame);

        let mut all = Vec::with_capacity((self.parts.len() * 2 + 1) * STEP);
        let mut place = |at: &Mat, tint: [f32; 4], how: [bool; 3]| {
            floats(&mut all, &at.0);
            floats(&mut all, &at.normals().0);
            floats(&mut all, &tint);
            floats(&mut all, &how.map(|h| f32::from(u8::from(h))));
            all.resize(all.len().next_multiple_of(STEP), 0);
        };
        let mut wheres = Vec::with_capacity(self.parts.len());
        for part in &self.parts {
            let mesh = &self.scene.meshes[part.mesh];
            let at = if part.skinned.is_some() { look.turn } else { look.turn.after(&places[part.node]) };
            let base = self.scene.materials[mesh.material as usize].base;
            let tint = [encoded(base[0].min(1.0)), encoded(base[1].min(1.0)), encoded(base[2].min(1.0)), 1.0];
            place(&at, tint, [mesh.flat, at.volume() < 0.0, true]);
            place(&at, look.ink, [false; 3]);
            wheres.push(at);
        }
        place(&Mat::ONE, look.grid, [false; 3]);
        queue.write_buffer(&self.places.0, 0, &all);

        let mut encoder = engine.gpu.device.create_command_encoder(&Default::default());
        let Some(target) = &self.target else { return Vec::new() };
        {
            let [r, g, b, a] = look.back.map(f64::from);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("model"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.colour,
                    depth_slice: None,
                    resolve_target: Some(&target.out.view),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r: r * a, g: g * a, b: b * a, a }),
                        store: wgpu::StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &target.depth,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Discard }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            self.record(&mut pass, look, &wheres, rough);
        }
        target.out.copy(&mut encoder);
        queue.submit([encoder.finish()]);
        target.out.read(&engine.gpu.device)
    }

    fn record(&self, pass: &mut wgpu::RenderPass, look: &Look, wheres: &[Mat], rough: bool) {
        let e = &*self.engine;
        pass.set_bind_group(0, &self.frame.1, &[]);
        let place = |pass: &mut wgpu::RenderPass, i: usize| pass.set_bind_group(1, &self.places.1, &[(i * STEP) as u32]);
        if let Some((lines, count)) = self.ground.as_ref().filter(|_| look.grid[3] > 0.0) {
            pass.set_pipeline(&e.overlay);
            place(pass, self.parts.len() * 2);
            pass.set_vertex_buffer(0, lines.slice(..));
            pass.draw(0..*count, 0..1);
        }
        let mesh = |p: &Part| &self.scene.meshes[p.mesh];
        let material = |p: &Part| &self.scene.materials[mesh(p).material as usize];
        let blends = |p: &Part| mesh(p).kind == Kind::Triangles && material(p).alpha == Alpha::Blend;
        let mut order: Vec<usize> = (0..self.parts.len()).collect();
        // What light goes through comes last, the furthest first.
        let far = |i: usize| {
            let p = wheres[i].place(self.parts[i].middle);
            super::space::long(super::space::sub(p, look.eye))
        };
        order.sort_by(|a, b| {
            let (x, y) = (blends(&self.parts[*a]), blends(&self.parts[*b]));
            x.cmp(&y).then_with(|| if x && y { far(*b).total_cmp(&far(*a)) } else { a.cmp(b) })
        });
        for i in order {
            let part = &self.parts[i];
            let (mesh, shape, m) = (mesh(part), &self.shapes[part.mesh], material(part));
            let level = shape.rough.as_ref().filter(|_| rough).and_then(|r| r.as_ref()).unwrap_or(&shape.fine);
            let (indices, count) = &level.indices;
            let vertices = part.skinned.as_ref().map_or(&shape.vertices, |s| &s.0);
            pass.set_vertex_buffer(0, vertices.slice(..));
            place(pass, i * 2);
            match mesh.kind {
                Kind::Triangles if look.edges < 2 => {
                    pass.set_pipeline(&e.faces[which(m.alpha == Alpha::Blend, !m.double, wheres[i].volume() < 0.0)]);
                    pass.set_bind_group(2, &self.materials[mesh.material as usize], &[]);
                    pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..*count, 0, 0..1);
                }
                Kind::Triangles => {}
                Kind::Lines => {
                    pass.set_pipeline(&e.lines);
                    pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..*count, 0, 0..1);
                }
                Kind::Points => {
                    pass.set_pipeline(&e.points);
                    pass.draw(0..4, 0..mesh.vertices.len() as u32);
                }
            }
            if let Some((edges, count)) = level.edges.as_ref().filter(|_| look.edges > 0) {
                place(pass, i * 2 + 1);
                pass.set_pipeline(&e.overlay);
                pass.set_index_buffer(edges.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..*count, 0, 0..1);
            }
        }
    }
}

fn materials(e: &Engine, scene: &Scene) -> Vec<wgpu::BindGroup> {
    let d = &e.gpu.device;
    let white = e.picture(&Image { width: 1, height: 1, rgba: vec![255; 4] }, false);
    let mut pictures: HashMap<(u32, bool), wgpu::TextureView> = HashMap::new();
    for m in &scene.materials {
        for (slot, t) in m.textures.iter().enumerate().filter_map(|(i, t)| Some((i, t.as_ref()?))) {
            let light = matches!(slot, BASE | GLOW);
            pictures.entry((t.image, light)).or_insert_with(|| e.picture(&scene.images[t.image as usize], light));
        }
    }
    let one = |m: &Material| {
        let mut u = Vec::with_capacity(240);
        floats(&mut u, &m.base);
        floats(&mut u, &[m.glow[0], m.glow[1], m.glow[2], f32::from(u8::from(m.unlit))]);
        let (alpha, cut) = match m.alpha {
            Alpha::Opaque => (0.0, 0.0),
            Alpha::Cut(c) => (1.0, c),
            Alpha::Blend => (2.0, 0.0),
        };
        floats(&mut u, &[m.metal, m.rough, m.bumps, cut]);
        floats(&mut u, &[alpha, 0.0, 0.0, 0.0]);
        floats(&mut u, &[f32::from(u8::from(m.textures[NORMAL].is_some())), 0.0, 0.0, 0.0]);
        let moved = |t: &Option<Texture>| t.map_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], |t| t.moved);
        m.textures.iter().for_each(|t| floats(&mut u, &moved(t)[..4]));
        m.textures.iter().for_each(|t| floats(&mut u, &[moved(t)[4], moved(t)[5], 0.0, 0.0]));
        let buffer = e.buffer(BufferUsages::UNIFORM, &u);
        // All pictures of a material are laid on it in the same way.
        let first = m.textures.iter().flatten().next();
        let wrap = first.map_or([0; 2], |t| t.wrap).map(|w| match w {
            1 => wgpu::AddressMode::ClampToEdge,
            2 => wgpu::AddressMode::MirrorRepeat,
            _ => wgpu::AddressMode::Repeat,
        });
        let nearest = first.is_some_and(|t| t.nearest);
        let sampler = d.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: wrap[0],
            address_mode_v: wrap[1],
            mag_filter: if nearest { wgpu::FilterMode::Nearest } else { wgpu::FilterMode::Linear },
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: if nearest { 1 } else { 8 },
            ..Default::default()
        });
        let view = |slot: usize| m.textures[slot].and_then(|t| pictures.get(&(t.image, matches!(slot, BASE | GLOW)))).unwrap_or(&white);
        let mut entries = vec![wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() }];
        entries.extend((0..5).map(|i| wgpu::BindGroupEntry { binding: i + 1, resource: wgpu::BindingResource::TextureView(view(i as usize)) }));
        entries.push(wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::Sampler(&sampler) });
        d.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("material"), layout: &e.materials, entries: &entries })
    };
    scene.materials.iter().map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_shape_has_a_rough_one() {
        let side = 300u32;
        let at = |i: u32| [(i % side) as f32, (i / side) as f32, 0.0];
        let vertices = (0..side * side).map(|i| Vertex { at: at(i), normal: [0; 4], colour: [255; 4], uv: [0.0; 2] }).collect();
        let corners = (0..side * side).filter(|i| i % side + 1 < side && i / side + 1 < side);
        let indices = corners.flat_map(|i| [i, i + 1, i + side, i + 1, i + side + 1, i + side]).collect();
        let mut mesh = Mesh { kind: Kind::Triangles, flat: true, vertices, indices, material: 0, holds: Vec::new() };
        let less = fewer(&mesh).unwrap();
        assert!((15_000..25_000).contains(&(less.len() / 3)), "{}", less.len() / 3);
        // It has no holes, so it covers as much.
        let area =
            |t: &[u32; 3]| super::super::space::cross(super::super::space::sub(at(t[1]), at(t[0])), super::super::space::sub(at(t[2]), at(t[0])))[2];
        let all: f32 = less.as_chunks::<3>().0.iter().map(area).sum::<f32>().abs() / 2.0;
        assert!(all > 295.0 * 295.0, "{all}");
        mesh.indices.truncate(3000);
        assert!(fewer(&mesh).is_none());
    }
}
