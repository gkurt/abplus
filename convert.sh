#!/bin/sh
# Converts every sample to every type that it can become, through the command line, as printing needs a process of its own.
# `./convert.sh FOLDER` keeps the new files in FOLDER.
set -eu
cd "$(dirname "$0")"
abp="${CARGO_TARGET_DIR:-$PWD/target}/release/abp"
[ -x "$abp" ] || { echo "Run cargo build --release first." >&2; exit 1; }
out="${1:-}"
if [ -z "$out" ]; then
  out=$(mktemp -d "${TMPDIR:-/tmp}/abplus-convert.XXXXXX")
  trap 'rm -rf "$out"' EXIT
fi
export abp out

for f in samples/*; do
  # A damaged file, a locked one, and bytes without a type.
  case "$f" in
    */broken.json | */locked.zip | */raw.bin) continue ;;
  esac
  if ! line=$("$abp" --convert types "$f"); then
    echo "Cannot list conversion types for $f" >&2
    exit 1
  fi
  case "$line" in
    "$f: "*) types=${line#"$f: "} ;;
    *) echo "Missing conversion list for $f" >&2; exit 1 ;;
  esac
  for type in $types; do printf '%s\0%s\0' "$f" "$type"; done
done >"$out/jobs"
[ -s "$out/jobs" ] || { echo "No conversions to test" >&2; exit 1; }

# shellcheck disable=SC2016
xargs -0 -n 2 -P 6 sh -c '
  dir="$out/$(basename "$0")/$1"
  mkdir -p "$dir"
  if ! said=$("$abp" --convert "$1" --to "$dir" "$0" 2>&1 >/dev/null); then echo "$0 to $1: $said"; fi
  if [ -z "$(find "$dir" -type f)" ] || [ -n "$(find "$dir" -type f -empty)" ]; then echo "$0 to $1: a file is missing or empty"; fi
' <"$out/jobs" >"$out/failed"
if [ -s "$out/failed" ]; then
  cat "$out/failed"
  exit 1
fi
echo "Every sample converts to every type it can become."
