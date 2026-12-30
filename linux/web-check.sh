#!/bin/bash
# Checks what pages may do on Linux, with a server of its own that must hear nothing, and what is said when pages can't be shown.
# Runs inside the container, as somebody who isn't root: linux/run.sh linux/web-check.sh
set -euo pipefail
out=$(mktemp -d)
Xvfb :8 -screen 0 1000x800x24 >/dev/null 2>&1 & display=$!
trap 'kill $display 2>/dev/null || true; rm -rf "$out"' EXIT
sleep 1
export DISPLAY=:8 NO_AT_BRIDGE=1
cargo test --release -j 3 -- --ignored --nocapture web::native::tests::pages_are_shut_in
cargo build --release -j 3

print() { "$@" /target/release/abp --convert pdf --to "$out" samples/page.html 2>&1 || true; }
refuses() {
  local why=$1 said; shift
  said=$(print "$@")
  if [[ $said != *"$why"* ]] || compgen -G "$out/*.pdf" >/dev/null; then echo "Expected \"$why\", not: $said"; exit 1; fi
  echo "refused: $why"
}
refuses "none was found" env -u DISPLAY
cc -O1 -o "$out/no-namespaces" linux/no-namespaces.c
refuses "can't be shown safely" "$out/no-namespaces"
library=$(readlink -f "$(ldconfig -p | awk '/libwebkit2gtk-4.1.so.0/ { print $NF; exit }')")
refuses "which isn't installed" bwrap --dev-bind / / --ro-bind /dev/null "$library"
print env >/dev/null
[ "$(pdfinfo "$out/page.pdf" | awk '/^Pages/ { print $2 }')" = 1 ] || { echo "The page wasn't printed"; exit 1; }
/target/release/abp --convert pdf --to "$out" samples/deck.pptx >/dev/null
[ "$(pdfinfo "$out/deck.pdf" | awk '/^Pages/ { print $2 }')" = 5 ] || { echo "The slides aren't one on each page"; exit 1; }
echo "printing works"
