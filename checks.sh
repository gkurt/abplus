#!/bin/sh
# Everything that has to pass before a commit: formatting, lints, both test suites, the preview's pages and every conversion.
# `./checks.sh fix` formats and applies lint fixes first.
set -eu
cd "$(dirname "$0")"
PATH="$HOME/.blood/bin:$PATH"
if [ "${1:-}" = fix ]; then
  cargo clippy --release --all-targets --fix --allow-dirty --allow-staged
  cargo fmt
fi
cargo fmt --check
release/notes.sh > /dev/null
# The Blood checks don't touch Cargo's folder, so both run at once.
(cd core && blood check && blood test) &
blood=$!
cargo clippy --release --all-targets -- -D warnings
cargo test --release
wait $blood
core=$(cargo test --release --no-run --message-format=json-render-diagnostics 2>/dev/null |
  sed -n '/"static=viewcore"/s/.*"out_dir":"\([^"]*\)".*/\1/p')
cargo build --release
sh convert-test.sh
./convert.sh &
convert=$!
quicklook/check.sh "$core/libviewcore.a"
wait $convert
