#!/bin/sh
# The version of AB+, which only Cargo.toml has. `version.sh number` gives it as one number, 0.2.1 as 2001, for macOS and the updates to compare.
set -eu
version=$(sed -n 's/^version = "\([0-9]*\.[0-9]*\.[0-9]*\)"$/\1/p' "$(dirname "$0")/../Cargo.toml")
[ -n "$version" ] || { echo "Cargo.toml needs a version such as 0.2.1." >&2; exit 1; }
[ "${1:-}" = number ] || { echo "$version"; exit; }
echo "$version" | awk -F. '{ print $1 * 1000000 + $2 * 1000 + $3 }'
