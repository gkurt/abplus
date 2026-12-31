//! Builds the Blood core into a library and links it.
//!
//! `ABP_CORE` names a core that is there already, for systems without Blood: `libviewcore.a`, or on Windows `viewcore.dll`.
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

fn main() {
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let system = env::var("CARGO_CFG_TARGET_OS").unwrap();
    link_core(&out, system == "windows");
    if matches!(&*system, "macos" | "linux") && env::var("HOST") == env::var("TARGET") {
        build_captions(&out);
    }
    if system == "windows" {
        // The icon. `icon/other.py` makes this file.
        println!("cargo:rerun-if-changed=icon/built/app.res");
        println!("cargo:rustc-link-arg-bins={}/icon/built/app.res", env::var("CARGO_MANIFEST_DIR").unwrap());
    }
    match &*system {
        "macos" => link_macos(&out),
        "linux" => build_web(&out),
        _ => {}
    }
}

/// A static library, or on Windows, where Blood can't make one, a DLL beside the program.
fn link_core(out: &Path, windows: bool) {
    for name in ["ABP_CORE", "BLOOD", "BLOOD_CC", "BLOOD_CPU", "LIB"] {
        println!("cargo:rerun-if-env-changed={name}");
    }
    let file = out.join(if windows { "viewcore.dll" } else { "libviewcore.a" });
    if let Some(ready) = env::var_os("ABP_CORE") {
        println!("cargo:rerun-if-changed={}", Path::new(&ready).display());
        fs::copy(&ready, &file).unwrap_or_else(|e| panic!("the core that ABP_CORE names can't be read: {e}"));
    } else if windows && !cfg!(windows) && env::var_os("LIB").is_none() {
        println!("cargo:warning=The Blood core is left out, so this can be checked but doesn't run. windows/build.sh makes a whole program");
        return;
    } else {
        build_core(&file, if windows { "cdylib" } else { "staticlib" });
    }
    if windows {
        // The program is in the folder that has `build`, which OUT_DIR is inside. `core.rs` names what it takes from the DLL.
        let beside = out.ancestors().find(|p| p.ends_with("build")).unwrap().with_file_name("viewcore.dll");
        fs::copy(&file, beside).unwrap();
        println!("cargo:rustc-link-search=native={}", out.display());
        return;
    }
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=viewcore");
}

fn build_core(to: &Path, kind: &str) {
    let core = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("core");
    for entry in fs::read_dir(&core).unwrap() {
        println!("cargo:rerun-if-changed={}", entry.unwrap().path().display());
    }
    let blood = env::var("BLOOD").unwrap_or_else(|_| {
        let (home, at) = if cfg!(windows) { ("LOCALAPPDATA", "Programs/Blood/bin/blood.exe") } else { ("HOME", ".blood/bin/blood") };
        let installed = env::var(home).map(|h| Path::new(&h).join(at)).ok().filter(|p| p.exists());
        installed.map_or("blood".into(), |p| p.display().to_string())
    });
    let (host, target) = (env::var("HOST").unwrap(), env::var("TARGET").unwrap());
    let mut build = Command::new(&blood);
    build.current_dir(&core).args(["build", "viewcore", "--release", "--emit", kind, "-o"]).arg(to);
    if host != target {
        build.args(["--target", &target]);
    }
    // Otherwise the core needs a processor with AVX2, and ends the app on one without.
    if env::var("CARGO_CFG_TARGET_ARCH").unwrap() == "x86_64" && env::var_os("BLOOD_CPU").is_none() {
        build.env("BLOOD_CPU", "x86-64");
    }
    let status = build
        .status()
        .unwrap_or_else(|e| panic!("can't run {blood}: {e}. Install Blood from https://blood-lang.org, or name a ready core in ABP_CORE"));
    assert!(status.success(), "the Blood core did not build");
}

/// The library for web pages, which `src/web/linux.rs` loads when there is one to show.
fn build_web(out: &Path) {
    const PACKAGES: [&str; 4] = ["webkit2gtk-4.1", "gtk+-3.0", "gtk+-unix-print-3.0", "x11"];
    println!("cargo:rerun-if-changed=src/web/linux.c");
    let flags = Command::new("pkg-config").args(["--cflags", "--libs"]).args(PACKAGES).output();
    let Some(flags) = flags.ok().filter(|f| f.status.success()) else {
        panic!("WebKitGTK's files for developers are missing. Install libwebkit2gtk-4.1-dev, or webkit2gtk4.1-devel on Fedora");
    };
    let mut cc = Command::new("cc");
    cc.args(["-shared", "-fPIC", "-O2", "-Wall", "-Wno-deprecated-declarations", "-Wl,--as-needed,-z,defs", "src/web/linux.c", "-o"]);
    let built = cc.arg(out.join("web.so")).args(String::from_utf8_lossy(&flags.stdout).split_whitespace()).status();
    assert!(built.is_ok_and(|s| s.success()), "src/web/linux.c did not compile");
}

fn link_macos(out: &Path) {
    build_objc(out, "defaults", &["AppKit", "FinderSync", "UniformTypeIdentifiers"]);
    build_objc(out, "drag", &["AppKit"]);
    build_objc(out, "fileops", &["AppKit", "QuickLookThumbnailing"]);
    build_objc(out, "picker", &["AppKit", "ApplicationServices"]);
    build_objc(out, "openin", &["AppKit", "UniformTypeIdentifiers"]);
    build_objc(out, "font", &["AppKit", "CoreText"]);
    build_objc(out, "media", &["AVFoundation", "AudioToolbox", "CoreMedia", "VideoToolbox"]);
    build_objc(out, "pdf", &["AppKit", "PDFKit"]);
    build_objc(out, "web", &["AppKit", "Network", "PDFKit", "WebKit"]);
    build_objc(out, "model", &["AppKit", "ModelIO", "QuartzCore", "SceneKit"]);
    build_objc(out, "convert", &["AppKit", "AVFoundation", "AudioToolbox", "CoreText", "ImageIO", "PDFKit", "UniformTypeIdentifiers"]);
    build_objc(out, "details/words", &["AppKit", "ImageIO", "PDFKit", "Vision"]);
    build_objc(out, "edit/tools/dropper", &["AppKit"]);
    build_objc(out, "edit/picture", &["AppKit", "ImageIO", "UniformTypeIdentifiers", "WebKit"]);
    for library in ["compression", "sqlite3", "z", "icucore"] {
        println!("cargo:rustc-link-lib={library}");
    }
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

/// A separate program so the player also works on systems without these libraries.
fn build_captions(out: &Path) {
    println!("cargo:rerun-if-changed=src/media/captions.c");
    println!("cargo:rerun-if-env-changed=PKG_CONFIG_PATH");
    let flags = Command::new("pkg-config").args(["--cflags", "--libs", "libass", "libavcodec", "libavutil"]).output();
    let Some(flags) = flags.ok().filter(|f| f.status.success()) else {
        println!("cargo:warning=Install libass, libavcodec and libavutil development files for styled and bitmap subtitles");
        return;
    };
    let helper = out.join("abp-subtitles");
    let status = Command::new("cc")
        .args(["-Wall", "-Wextra", "-O2", "src/media/captions.c", "-o"])
        .arg(&helper)
        .args(String::from_utf8_lossy(&flags.stdout).split_whitespace())
        .status();
    assert!(status.is_ok_and(|s| s.success()), "src/media/captions.c did not compile");
    println!("cargo:rustc-env=ABP_CAPTIONS={}", helper.display());
}
