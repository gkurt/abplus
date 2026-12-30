#!/bin/bash
# Builds AB+ for Windows on a Mac: abp.exe and viewcore.dll, which have to stay together. Nobody has run them yet.
# Needs LLVM and lld from Homebrew, zig for its lists of what the DLLs of Windows hold, and Blood. Usage: build.sh [x64|arm64]
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.blood/bin:$PATH"
A=${1:-x64}
case $A in x64) T=x86_64;; arm64) T=aarch64;; esac
T=$T-pc-windows-msvc
windows/make-libs.sh "$A" >/dev/null
export LIB="$PWD/target/windows/lib-$A"
export "CARGO_TARGET_$(echo "$T" | tr a-z- A-Z_)_LINKER=/opt/homebrew/bin/lld-link"
cargo build --release --target "$T"
ls -l "target/$T/release/abp.exe" "target/$T/release/viewcore.dll"
