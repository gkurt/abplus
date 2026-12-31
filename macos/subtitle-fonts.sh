#!/bin/sh
# Build for the app's minimum OS, independently of the system's libass and its font providers.
set -eu
cd "$(dirname "$0")/.."
mkdir -p target/subtitles
cd target/subtitles
export MACOSX_DEPLOYMENT_TARGET=15.0
prefix=$PWD/fonts
export PKG_CONFIG_LIBDIR="$prefix/lib/pkgconfig"
export PKG_CONFIG_PATH=
if [ -f "$prefix/ready" ] && cmp -s "$prefix/ready" ../../macos/subtitle-fonts.sh; then exit; fi
fetch() {
  name=${1##*/}
  if [ ! -f "$name" ]; then
    curl --retry 2 -fsSL "$1" -o "$name.part"
    mv "$name.part" "$name"
  fi
  echo "$2  $name" | shasum -a 256 -c -
  tar xf "$name"
}
fetch https://download.savannah.gnu.org/releases/freetype/freetype-2.15.0.tar.xz 93cd47eb719c325107f2d3cf087d06299e944c3b48a40b55537302304dea1dd5
fetch https://github.com/fribidi/fribidi/releases/download/v1.0.18/fribidi-1.0.18.tar.xz 1de5e8073d035388b71d0b2d452b1da1f8caeea8a7702997b401fe1b6250727f
fetch https://github.com/harfbuzz/harfbuzz/releases/download/15.2.0/harfbuzz-15.2.0.tar.xz e2ec49090744383cdbe7df808c1cedaafba06a97be8dc4211fe546ba585f12cb
fetch https://github.com/libass/libass/releases/download/0.17.5/libass-0.17.5.tar.xz 2dca25c0e0c837ddf00b52011b3f82cac1e4ddd3ad018227806b0c2288864acc
(
  cd freetype-2.15.0
  ac_cv_header_hvf_Scaler_h=no ./configure --prefix="$prefix" --disable-static --with-harfbuzz=no --with-brotli=no --with-png=no --with-bzip2=no --with-zlib=no
  make clean
  make -j6 install
)
(
  cd fribidi-1.0.18
  ./configure --prefix="$prefix" --disable-static
  make -j6 SUBDIRS="gen.tab lib" install
)
cmake -S harfbuzz-15.2.0 -B shaping -DCMAKE_INSTALL_PREFIX="$prefix" -DCMAKE_BUILD_TYPE=Release \
  -DBUILD_SHARED_LIBS=ON -DHB_HAVE_FREETYPE=ON -DFREETYPE_INCLUDE_DIRS="$prefix/include/freetype2" \
  -DFREETYPE_LIBRARY="$prefix/lib/libfreetype.dylib" -DCMAKE_PREFIX_PATH="$prefix" \
  -DHB_BUILD_SUBSET=OFF -DHB_BUILD_VECTOR=OFF -DHB_BUILD_RASTER=OFF -DHB_BUILD_GPU=OFF
cmake --build shaping -j6 --target install
(
  cd libass-0.17.5
  ./configure --prefix="$prefix" --disable-static --disable-fontconfig --disable-asm
  make clean
  make -j6 install
)
cp ../../macos/subtitle-fonts.sh "$prefix/ready"
