#!/bin/sh
# A failed listing must fail the check even when other samples have conversions.
set -eu
cd "$(dirname "$0")"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp convert.sh "$work/"
cd "$work"
export CARGO_TARGET_DIR="$PWD/target"
mkdir -p target/release samples
touch samples/a samples/b
cat >target/release/abp <<'STUB'
#!/bin/sh
case "$2" in
  types)
    case "$mode:$3" in
      fail:samples/b) exit 1 ;;
      silent:samples/b) exit 0 ;;
      empty:*) echo "$3: " ;;
      *) echo "$3: txt" ;;
    esac ;;
  txt) echo converted >"$4/file.txt" ;;
  *) exit 1 ;;
esac
STUB
chmod +x target/release/abp
for mode in fail silent empty; do
  if mode="$mode" sh convert.sh >log 2>&1; then
    echo "Conversion check accepted $mode discovery" >&2
    exit 1
  fi
done
mode=ok sh convert.sh >/dev/null
