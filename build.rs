//! Builds the Blood core into a static library and links it.
use std::path::PathBuf;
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
    println!("cargo:rustc-link-lib=static=viewcore");
}
