#!/bin/bash
# Makes dist/abplus-VERSION-windows-x64-untested.zip on a Mac: package.sh [x64|arm64]. See build.sh for what it needs.
set -euo pipefail
cd "$(dirname "$0")/.."
A=${1:-x64}
case $A in x64) T=x86_64;; arm64) T=aarch64;; *) echo "x64 or arm64" >&2; exit 2;; esac
windows/build.sh "$A"
version=$(release/version.sh)
name=abplus-$version-windows-$A-untested
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
mkdir -p "$work/$name" dist
cp "${CARGO_TARGET_DIR:-target}/$T-pc-windows-msvc/release/"{abp.exe,viewcore.dll} "$work/$name/"
types=$(sed -n '/pub const GROUPS/,/^];/p' src/settings.rs | tr '\n' ' ' | grep -o 'extensions: &\[[^]]*\]' | grep -o '"[a-z0-9]*"' | tr -d '"' | sort -u | tr '\n' ' ' | sed 's/ $//')
[ "$(echo "$types" | wc -w)" -gt 50 ] || { echo "The types are not in settings.rs any more." >&2; exit 1; }
sed "s/@TYPES@/$types/" windows/register.ps1 | sed 's/$/\r/' > "$work/$name/register.ps1"
sed 's/$/\r/' windows/README.txt > "$work/$name/README.txt"
release/licences.py "$T-pc-windows-msvc" > "$work/$name/LICENCES.txt"
rm -f "dist/$name.zip"
(cd "$work" && zip -qr - "$name") > "dist/$name.zip"
ls -l "dist/$name.zip"
