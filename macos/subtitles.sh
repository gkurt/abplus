#!/bin/sh
# Build a self-contained helper. Only this executable loads the subtitle libraries.
set -eu
cd "$(dirname "$0")/.."
macos/subtitle-codecs.sh
macos/subtitle-fonts.sh
base=$PWD/target/subtitles
app=$1/Contents
libs=$app/Frameworks
helper=$app/MacOS/abp-subtitles
mkdir -p "$libs"
export PKG_CONFIG_LIBDIR="$base/fonts/lib/pkgconfig:$base/codecs/lib/pkgconfig"
export PKG_CONFIG_PATH=
# shellcheck disable=SC2046
clang -mmacosx-version-min=15.0 -O2 -Wall -Wextra src/media/captions.c -o "$helper" \
  $(pkg-config --cflags --libs libass libavcodec libavutil)
for lib in "$base"/fonts/lib/libass.9.dylib "$base"/fonts/lib/libharfbuzz.dylib "$base"/fonts/lib/libfribidi.0.dylib \
           "$base"/fonts/lib/libfreetype.6.dylib "$base"/codecs/lib/libavcodec.63.dylib "$base"/codecs/lib/libavutil.61.dylib; do
  cp -L "$lib" "$libs/"
done
for file in "$helper" "$libs"/*.dylib; do
  set --
  if [ "$file" != "$helper" ]; then
    set -- -id "@loader_path/${file##*/}"
  fi
  deps=$(otool -L "$file" | sed -n '2,$s/^[[:space:]]*\(.*\) (compatibility version.*/\1/p')
  while IFS= read -r dep; do
    case "$dep" in
      /usr/lib/*|/System/*) ;;
      "$base"/*|@rpath/*)
        name=${dep##*/}
        [ -f "$libs/$name" ] || { echo "Missing library $name" >&2; exit 1; }
        if [ "$name" != "${file##*/}" ]; then
          if [ "$file" = "$helper" ]; then
            set -- "$@" -change "$dep" "@executable_path/../Frameworks/$name"
          else
            set -- "$@" -change "$dep" "@loader_path/$name"
          fi
        fi ;;
      *) echo "Unexpected dependency $dep" >&2; exit 1 ;;
    esac
  done <<DEPS
$deps
DEPS
  install_name_tool "$@" "$file"
done
{
  echo "Subtitle rendering uses libass, HarfBuzz, FreeType, FriBidi and FFmpeg (libavcodec and libavutil)."
  echo "Portions of this software are copyright © The FreeType Project (www.freetype.org). All rights reserved."
  echo "The original sources and build instructions are listed below."
  cat macos/subtitle-codecs.sh macos/subtitle-fonts.sh
  for license in libass-0.17.5/COPYING harfbuzz-15.2.0/COPYING freetype-2.15.0/docs/FTL.TXT fribidi-1.0.18/COPYING ffmpeg-9.1/COPYING.LGPLv2.1; do
    printf '\n%s\n' "$license"
    cat "$base/$license"
  done
} >> "$app/Resources/LICENSES.txt"
