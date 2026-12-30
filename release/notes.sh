#!/bin/sh
# The notes of the version that Cargo.toml names, from CHANGELOG.md.
set -eu
here=$(dirname "$0")
version=$("$here/version.sh")
notes=$(awk -v head="## $version" '/^## /{ on = $0 == head; next } on' "$here/../CHANGELOG.md")
[ -n "$notes" ] || { echo "CHANGELOG.md has nothing under \"## $version\"." >&2; exit 1; }
printf '%s\n' "$notes" | sed '/./,$!d'
