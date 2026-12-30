//! 3D models on systems without a viewer of their own. `read.rs` and the files in its folder read them, in a process that is shut in, and
//! hand a `Scene` over as bytes. `draw.rs` draws that on the graphics card, `view.rs` is what the panel shows, and `write.rs` makes other
//! types.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

use memmap2::Mmap;

use super::{About, Facts};

mod draw;
mod read;
mod scene;
mod space;
#[cfg(test)]
mod tests;
pub mod view;
mod write;

pub use scene::Scene;

/// Pictures on models get no wider or higher than this.
const PICTURE: u32 = 2048;

impl Scene {
    /// The scene that the reader wrote to `path`.
    pub fn open(path: &Path) -> Option<Scene> {
        let file = File::open(path).ok()?;
        // SAFETY: the file is ours, and its reader has ended.
        Scene::read(&unsafe { Mmap::map(&file) }.ok()?)
    }

    pub fn about(&self) -> About {
        let room = self.room(&self.places(None), &space::Mat::ONE);
        let (mut triangles, mut vertices) = (0, 0);
        let mut materials: Vec<u32> = Vec::new();
        for m in self.nodes.iter().flat_map(|n| &n.meshes).map(|m| &self.meshes[*m as usize]) {
            triangles += if m.kind == scene::Kind::Triangles { m.count() } else { 0 };
            vertices += m.vertices.len();
            materials.push(m.material);
        }
        materials.sort_unstable();
        materials.dedup();
        let small = |n: usize| n.min(i32::MAX as usize) as i32;
        About {
            facts: Facts {
                size: room.size(),
                triangles: small(triangles),
                polygons: 0,
                vertices: small(vertices),
                materials: small(materials.len()),
                clips: small(self.clips.len()),
            },
            unit: self.unit.clone(),
            upright: self.upright,
            clips: self.clips.iter().map(|c| c.name.clone()).collect(),
        }
    }
}

/// Reads the model at `path` and writes it to `out`, as a scene for the window, or with `write` as the type that the ending of `out` says.
fn work(path: &Path, ext: &str, out: &Path, write: bool) -> Result<(), String> {
    let said = |e: std::io::Error| e.to_string();
    #[cfg(not(any(test, target_os = "macos")))]
    super::native::close_others();
    let file = File::open(path).map_err(said)?;
    if !file.metadata().map_err(said)?.is_file() {
        return Err("it is not a file".into());
    }
    let kind = out.extension().unwrap_or_default().to_string_lossy().into_owned();
    let beside = out.with_extension("mtl");
    let materials = if write && kind == "obj" { Some(File::create(&beside).map_err(said)?) } else { None };
    let mut out = BufWriter::with_capacity(1 << 20, File::create(out).map_err(said)?);
    // SAFETY: when another program cuts the file short, only this process ends.
    let bytes = unsafe { Mmap::map(&file) }.map_err(|_| read::DAMAGED)?;
    // A name alone has an empty one.
    let folder = path.parent().map(|p| if p.as_os_str().is_empty() { Path::new(".") } else { p }).filter(|_| matches!(ext, "gltf" | "glb" | "obj"));
    // Everything is open that has to be. In the tests this is no process of its own.
    #[cfg(not(any(test, target_os = "macos")))]
    super::native::shut_in(folder)?;
    let scene = read::scene(&read::Files { bytes: &bytes, folder }, ext)?;
    if !write {
        scene.write(&mut out).map_err(said)?;
        return out.flush().map_err(said);
    }
    let name = beside.file_name().unwrap_or_default().to_string_lossy();
    let (shapes, colours) = write::file(&scene, &kind, &name)?;
    if let (Some(mut to), Some(colours)) = (materials, colours) {
        to.write_all(&colours).map_err(said)?;
    }
    out.write_all(&shapes).map_err(said)?;
    out.flush().map_err(said)
}

pub fn convert(path: &Path, ext: &str, out: &Path) -> Result<(), String> {
    work(path, ext, out, false)
}

pub fn rewrite(path: &Path, ext: &str, out: &Path) -> Result<(), String> {
    work(path, ext, out, true)
}
