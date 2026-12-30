use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
use std::{env, fs};

use rune::NativeView;

use super::scene::{Kind, Scene};
use super::view::View;
use super::{convert, rewrite};
use crate::convert::Folder;
use crate::theme::Paint;
use crate::viewer::extension;

fn samples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("samples")
}

fn folder() -> Folder {
    Folder::new(&env::temp_dir()).unwrap()
}

fn read(path: &Path) -> Result<Scene, String> {
    let f = folder();
    let out = f.path().join("scene");
    convert(path, &extension(&path.to_string_lossy()), &out)?;
    Ok(Scene::open(&out).expect("what was written can be read"))
}

fn shown(scene: Scene, dark: bool) -> View {
    let third = !scene.upright;
    let v = View::new(&NativeView::new(), scene, Arc::new(|| {})).unwrap();
    v.stand(third, dark);
    v.show(true, Paint { dark, ..Paint::default() }, true, 0);
    v.sized(480.0, 360.0);
    v
}

fn difference(a: &[u8], b: &[u8]) -> f64 {
    a.iter().zip(b).map(|(a, b)| f64::from(a.abs_diff(*b))).sum::<f64>() / a.len() as f64
}

#[test]
fn models_have_their_shapes() {
    for (name, triangles, size, unit, upright) in [
        ("cube.stl", 12, [20.0, 20.0, 20.0], "", false),
        ("cube.obj", 12, [2.0, 2.0, 2.0], "", true),
        ("cube.ply", 12, [2.0, 2.0, 2.0], "", false),
        ("cube.3mf", 24, [50.0, 20.0, 20.0], "mm", false),
        ("robot.glb", 36, [1.0, 2.0, 1.0], "m", true),
    ] {
        let a = read(&samples().join(name)).unwrap().about();
        assert_eq!((a.facts.triangles, &*a.unit, a.upright), (triangles, unit, upright), "{name}");
        for (is, wants) in a.facts.size.iter().zip(size) {
            assert!((is - wants).abs() < 0.01, "{name}: {:?}", a.facts.size);
        }
    }
    let robot = read(&samples().join("robot.glb")).unwrap().about();
    assert_eq!((robot.clips, robot.facts.materials), (vec!["Wave".to_owned(), "Turn".to_owned()], 2));
}

#[test]
fn a_model_stays_the_same_as_another_type() {
    let f = folder();
    for name in ["cube.stl", "cube.obj", "cube.ply", "cube.3mf", "robot.glb"] {
        let from = read(&samples().join(name)).unwrap().about();
        for kind in ["stl", "obj", "ply", "glb"] {
            let out = f.path().join(format!("made.{kind}"));
            rewrite(&samples().join(name), &extension(name), &out).unwrap();
            let to = read(&out).unwrap().about();
            assert_eq!(to.facts.triangles, from.facts.triangles, "{name} as {kind}");
            assert_eq!(to.upright, matches!(kind, "obj" | "glb"));
            // Upright or not, the model is as high as it was, in units that the new type has.
            let high = |a: &crate::model::About| if a.upright { a.facts.size[1] } else { a.facts.size[2] };
            let by = match (&*from.unit, kind) {
                ("mm", "glb") => 0.001,
                ("m", "stl") => 1000.0,
                _ => 1.0,
            };
            assert!((high(&to) / high(&from) / by - 1.0).abs() < 1e-4, "{name} as {kind}: {} {}", high(&to), high(&from));
        }
    }
    let obj = fs::read_to_string(f.path().join("made.obj")).unwrap();
    assert!(obj.contains("mtllib made.mtl") && fs::read_to_string(f.path().join("made.mtl")).unwrap().contains("newmtl colour_2"));
}

#[test]
fn odd_files_are_read_or_refused() {
    let f = folder();
    let of = |name: &str, bytes: &[u8]| {
        let path = f.path().join(name);
        fs::write(&path, bytes).unwrap();
        read(&path)
    };
    // Materials, a picture, corners from the end, four corners in a face, and a line that goes on.
    let png = rune::image::encode_png_rgba8(2, 2, &[200; 16]).unwrap();
    fs::write(f.path().join("a b.png"), png).unwrap();
    fs::write(f.path().join("m.mtl"), "newmtl red one\nKd 1 0 0\nd 0.5\nnewmtl seen\nmap_Kd a b.png\nnewmtl out\nmap_Kd ../a.png").unwrap();
    let text = "mtllib m.mtl\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nusemtl red one\nf -4 -3 \\\n-2 -1\nvt 0 0\nusemtl seen\nf 1/1 2/1 3/1\nusemtl out\nf 1 2 4\nl 1 2 3\nf 1 2 9\nf 1";
    let s = of("a.obj", text.as_bytes()).unwrap();
    assert_eq!((s.about().facts.triangles, s.images.len(), s.meshes.len()), (4, 1, 4));
    assert!(s.materials.iter().any(|m| m.base == [1.0, 0.0, 0.0, 0.5]));

    // Only points, and numbers with the large end first.
    let mut big = b"ply\nformat binary_big_endian 1.0\nelement vertex 2\nproperty double x\nproperty float y\nproperty short z\nproperty uchar red\nproperty uchar green\nproperty uchar blue\nend_header\n".to_vec();
    for x in [1.0f64, 2.0] {
        big.extend(x.to_be_bytes());
        big.extend(3.0f32.to_be_bytes());
        big.extend((-4i16).to_be_bytes());
        big.extend([1, 2, 3]);
    }
    let s = of("a.ply", &big).unwrap();
    let v = &s.meshes[0].vertices;
    assert_eq!((s.meshes[0].kind, v.len(), v[1].at, v[1].colour), (Kind::Points, 2, [2.0, 3.0, -4.0], [1, 2, 3, 255]));

    // A model in a folder above, and an endless count.
    let many = "ply\nformat ascii 1.0\nelement vertex 99999999999\nproperty float x\nend_header\n1";
    assert!(of("b.ply", many.as_bytes()).is_err());
    let none = "ply\nformat ascii 1.0\nelement nothing 18446744073709551615\nelement vertex 1\nproperty float x\nend_header\n1";
    assert_eq!(of("c.ply", none.as_bytes()).unwrap().about().facts.vertices, 1);
    assert_eq!(of("d.usda", b"#usda 1.0").unwrap_err(), "USD files need macOS");
}

#[test]
fn damaged_models_end_in_a_message() {
    let f = folder();
    for name in ["robot.glb", "cube.3mf", "cube.stl", "cube.obj", "cube.ply"] {
        let whole = fs::read(samples().join(name)).unwrap();
        for n in 0..200 {
            let mut bad = whole.clone();
            if n < 20 {
                bad.truncate(whole.len() * n / 20);
            } else {
                bad.iter_mut().skip(n).step_by(61 + n * 13).for_each(|b| *b ^= (n as u8) | 1);
            }
            let path = f.path().join(name);
            fs::write(&path, bad).unwrap();
            let _ = read(&path);
        }
    }
}

#[test]
fn a_damaged_scene_is_refused() {
    let f = folder();
    let out = f.path().join("scene");
    convert(&samples().join("robot.glb"), "glb", &out).unwrap();
    let whole = fs::read(&out).unwrap();
    assert!(Scene::read(&whole).is_some());
    for n in 0..whole.len().min(4000) {
        assert!(Scene::read(&whole[..n]).is_none());
        let mut bad = whole.clone();
        bad[n] ^= 0xff;
        // Numbers can be other ones, but none may lead to a place that isn't there.
        if let Some(s) = Scene::read(&bad) {
            let places = s.places(Some((0, 0.5)));
            s.room(&places, &super::space::Mat::ONE);
        }
    }
}

#[test]
fn models_are_drawn() {
    if !rune::render::Gpu::test_adapter_available() {
        return;
    }
    for name in ["cube.stl", "cube.obj", "cube.ply", "cube.3mf", "robot.glb"] {
        let v = shown(read(&samples().join(name)).unwrap(), true);
        let (w, h, first) = v.picture().unwrap();
        assert_eq!((w, h), (480, 360));
        let middle = ((h / 2 * w + w / 2) * 4) as usize;
        assert_ne!(first[middle..middle + 3], first[..3], "{name}: something is in the middle");
        let lit = first[middle..middle + 3].iter().max().unwrap();
        assert!(*lit > 90, "{name}: light falls on it, {lit}");
        v.drags(120.0, 30.0);
        let turned = v.picture().unwrap().2;
        assert!(difference(&first, &turned) > 1.0, "{name}");
        v.show(true, Paint::default(), true, 0);
        assert!(v.picture().unwrap().2[0] > 200, "{name}: a light page");
    }
    let small = super::view::small(read(&samples().join("robot.glb")).unwrap(), 96).unwrap();
    assert_eq!((small.len(), small[3]), (96 * 96 * 4, 0));
}

/// `ABP_TRY=list ABP_OUT=folder` draws each file in a list of paths, and says how long that takes.
#[test]
#[ignore = "a tool, not a test"]
fn try_files() {
    let out = PathBuf::from(env::var("ABP_OUT").unwrap());
    for line in fs::read_to_string(env::var("ABP_TRY").unwrap()).unwrap().lines() {
        let (path, start) = (Path::new(line), Instant::now());
        let name = path.file_name().unwrap().to_string_lossy();
        let scene = match read(path) {
            Ok(s) => s,
            Err(why) => {
                println!("{name}: {why}");
                continue;
            }
        };
        let (took, about) = (start.elapsed(), scene.about());
        let clips = !scene.clips.is_empty();
        let v = shown(scene, true);
        v.sized(1400.0, 900.0);
        let start = Instant::now();
        let first = v.picture();
        let ready = start.elapsed();
        let start = Instant::now();
        for _ in 0..20 {
            v.drags(10.0, 3.0);
            v.picture().unwrap();
        }
        let whole = start.elapsed() / 20;
        v.moves(true);
        v.picture().unwrap();
        let start = Instant::now();
        for _ in 0..20 {
            v.drags(10.0, 3.0);
            v.picture().unwrap();
        }
        let moving = start.elapsed() / 20;
        println!("{name}: read {took:?}, first {ready:?}, whole {whole:?}, moving {moving:?}, {:?} {:?}", about.facts, about.clips);
        let keep = |what: &str, p: (u32, u32, Vec<u8>)| {
            fs::write(out.join(format!("{name}-{what}.png")), rune::image::encode_png_rgba8(p.0, p.1, &p.2).unwrap()).unwrap()
        };
        keep("start", first.unwrap());
        keep("moving", v.picture().unwrap());
        v.moves(false);
        keep("turned", v.picture().unwrap());
        v.show(true, Paint::default(), true, 1);
        if clips {
            v.at(0.4);
        }
        keep("edges", v.picture().unwrap());
        v.show(true, Paint { dark: true, ..Paint::default() }, false, 2);
        keep("bare", v.picture().unwrap());
    }
}
