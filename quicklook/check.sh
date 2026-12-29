#!/bin/sh
# Tests the preview's code without Finder: quicklook/check.sh libviewcore.a
# Every sample, whole and cut off, must give a page.
set -eu
library=$1
cd "$(dirname "$0")"
work=$(mktemp -d)
trap 'rm -r "$work"' EXIT
clang -O1 -g -fobjc-arc -Wall -Wextra -Wno-unused-parameter -Werror -fsanitize=undefined -fno-sanitize-recover=undefined -mmacosx-version-min=15.0 \
  check.m page.m colours.m "$library" -o "$work/check" -framework Foundation -lsqlite3 -lcompression
for file in ../samples/*; do
  part="$work/$(basename "$file")"
  size=$(stat -f %z "$file")
  for tenths in 1 3 5 7 9 10; do
    head -c $((size * tenths / 10)) "$file" > "$part"
    "$work/check" "$part" > "$work/page" || { echo "No page for $tenths/10 of $file"; exit 1; }
  done
done

# expect NAME TEXT: the page for the file, written to $work/NAME, has this in it.
expect() {
  "$work/check" "$work/$1" > "$work/page"
  grep -qF -- "$2" "$work/page" || { echo "The page for $1 lacks: $2"; exit 1; }
}
expect people.csv.gz '<td>Ada<td class=r>36'
expect files.tgz '<td>data/a.txt<td class=r>5 bytes'
expect files.zip '<td>data/a.txt<td class=r>5 bytes'
expect shop.sqlite '<h2>orders</h2>'
expect info.plist '<i class=k>CFBundleName</i>'
expect broken.json 'Line 5: Expected a comma'
expect orders.parquet '<th class=r>'
expect tasks.py '<i class=w>def</i>'

# Nothing in a file may become markup.
bad='<script>x</script><img src="http://x">'
for name in a.tsv a.json a.jsonl a.py a.xml a.toml a.patch a; do
  printf '{"%s\t": 1}\n# %s\n<a b="%s">\n+%s\n"%s' "$bad" "$bad" "$bad" "$bad" "$bad" > "$work/$name"
  "$work/check" "$work/$name" > "$work/page"
  ! grep -qE '<(script|img)' "$work/page" || { echo "Markup from $name reached the page"; exit 1; }
done
echo "Quick Look pages are fine"
