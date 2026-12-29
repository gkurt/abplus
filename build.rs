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
    build_defaults(&out);
    println!("cargo:rustc-link-lib=static=viewcore");
}

/// The Objective-C that asks AppKit about default apps.
fn build_defaults(out: &Path) {
    println!("cargo:rerun-if-changed=src/defaults.m");
    let (object, library) = (out.join("defaults.o"), out.join("libdefaults.a"));
    let clang = Command::new("clang").args(["-c", "-O2", "-fobjc-arc", "-mmacosx-version-min=15.0", "src/defaults.m", "-o"]).arg(&object).status();
    assert!(clang.is_ok_and(|s| s.success()), "src/defaults.m did not compile");
    let _ = fs::remove_file(&library);
    let ar = Command::new("ar").arg("rcs").arg(&library).arg(&object).status();
    assert!(ar.is_ok_and(|s| s.success()), "ar failed");
    println!("cargo:rustc-link-lib=static=defaults");
    println!("cargo:rustc-link-lib=framework=AppKit");
    println!("cargo:rustc-link-lib=framework=UniformTypeIdentifiers");
}
