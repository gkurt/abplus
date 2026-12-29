#!/bin/sh
# Everything that has to pass before a commit: formatting, lints and both test suites.
# `./checks.sh fix` formats and applies lint fixes first.
set -eu
cd "$(dirname "$0")"
PATH="$HOME/.blood/bin:$PATH"
if [ "${1:-}" = fix ]; then
  cargo clippy --release --all-targets --fix --allow-dirty --allow-staged
  cargo fmt
fi
cargo fmt --check
# The Blood checks don't touch Cargo's folder, so both run at once.
(cd core && blood check && blood test) &
blood=$!
cargo clippy --release --all-targets -- -D warnings
cargo test --release
wait $blood
