#!/bin/sh
# Build just the three bitmap subtitle decoders and their runtime. No protocols or demuxers.
set -eu
cd "$(dirname "$0")/.."
mkdir -p target/subtitles
cd target/subtitles
export MACOSX_DEPLOYMENT_TARGET=15.0
file=ffmpeg-9.1.tar.xz
if [ ! -f "$file" ]; then
  curl --retry 3 -fsSL "https://ffmpeg.org/releases/$file" -o "$file.part"
  mv "$file.part" "$file"
fi
echo "1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433  $file" | shasum -a 256 -c -
prefix=$PWD/codecs
if [ ! -f "$prefix/ready" ] || ! cmp -s "$prefix/ready" ../../macos/subtitle-codecs.sh; then
  tar xf "$file"
  (
    cd ffmpeg-9.1
    ./configure --prefix="$prefix" --disable-autodetect --disable-all --disable-static --enable-shared \
      --disable-doc --disable-debug --disable-x86asm --enable-avcodec --enable-avutil \
      --enable-decoder=pgssub,dvdsub,dvbsub --enable-small
    make -j6 install
    cp COPYING.LGPLv2.1 "$prefix/"
  )
  cp ../../macos/subtitle-codecs.sh "$prefix/ready"
fi
