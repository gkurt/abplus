//! Builds the Blood core into a static library and links it.
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

fn main() {
    let core = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("core");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    for entry in fs::read_dir(&core).unwrap() {
        println!("cargo:rerun-if-changed={}", entry.unwrap().path().display());
    }
    println!("cargo:rerun-if-env-changed=BLOOD");
    let blood = env::var("BLOOD").unwrap_or_else(|_| {
        let home = PathBuf::from(env::var("HOME").unwrap()).join(".blood/bin/blood");
        if home.exists() { home.display().to_string() } else { "blood".into() }
    });
    let status = Command::new(&blood)
        .current_dir(&core)
        .args(["build", "viewcore", "--release", "--emit", "staticlib", "-o"])
        .arg(out.join("libviewcore.a"))
        .status()
        .unwrap_or_else(|e| panic!("can't run {blood}: {e}. Install Blood from https://blood-lang.org"));
    assert!(status.success(), "the Blood core did not build");
    println!("cargo:rustc-link-search=native={}", out.display());
    build_objc(&out, "defaults", &["AppKit", "FinderSync", "UniformTypeIdentifiers"]);
    build_objc(&out, "drag", &["AppKit"]);
    build_objc(&out, "fileops", &["AppKit", "QuickLookThumbnailing"]);
    build_objc(&out, "openin", &["AppKit", "UniformTypeIdentifiers"]);
    build_objc(&out, "font", &["AppKit", "CoreText"]);
    build_objc(&out, "media", &["AVFoundation", "AudioToolbox", "CoreMedia", "VideoToolbox"]);
    build_objc(&out, "pdf", &["AppKit", "PDFKit"]);
    build_objc(&out, "web", &["AppKit", "Network", "PDFKit", "WebKit"]);
    build_objc(&out, "model", &["AppKit", "ModelIO", "QuartzCore", "SceneKit"]);
    build_objc(&out, "convert", &["AppKit", "AVFoundation", "AudioToolbox", "CoreText", "ImageIO", "PDFKit", "UniformTypeIdentifiers"]);
    build_objc(&out, "details/words", &["AppKit", "ImageIO", "PDFKit", "Vision"]);
    build_objc(&out, "edit/picture", &["AppKit", "ImageIO", "UniformTypeIdentifiers", "WebKit"]);
    for library in ["compression", "sqlite3", "z"] {
        println!("cargo:rustc-link-lib={library}");
    }
    println!("cargo:rustc-link-lib=icucore");
    println!("cargo:rustc-link-lib=static=viewcore");
}

/// Compiles `src/{name}.m` and links it with the frameworks it uses.
fn build_objc(out: &Path, name: &str, frameworks: &[&str]) {
    let source = format!("src/{name}.m");
    let name = name.replace('/', "-");
    println!("cargo:rerun-if-changed={source}");
    println!("cargo:rerun-if-changed=src/meshopt.h");
    let (object, library) = (out.join(format!("{name}.o")), out.join(format!("lib{name}.a")));
    let clang = Command::new("clang").args(["-c", "-O2", "-fobjc-arc", "-mmacosx-version-min=15.0", &source, "-o"]).arg(&object).status();
    assert!(clang.is_ok_and(|s| s.success()), "{source} did not compile");
    let _ = fs::remove_file(&library);
    let ar = Command::new("ar").arg("rcs").arg(&library).arg(&object).status();
    assert!(ar.is_ok_and(|s| s.success()), "ar failed");
    println!("cargo:rustc-link-lib=static={name}");
    for framework in frameworks {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}
