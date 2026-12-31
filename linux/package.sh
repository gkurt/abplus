#!/bin/bash
# Makes dist/abplus_VERSION_ARCH.deb and dist/abplus-VERSION-linux-ARCH.tar.gz. Runs on Debian or Ubuntu, or on a Mac:
# linux/run.sh linux/package.sh. The packages need the glibc of the system that they are made on, or a newer one.
# ABP_BIN names a program that is built already.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(release/version.sh)
arch=$(dpkg --print-architecture)
machine=$(uname -m)
id=local.lab.abplus
if [ -z "${ABP_BIN:-}" ]; then
  cargo build --release ${ABP_JOBS:+-j "$ABP_JOBS"}
  ABP_BIN=${CARGO_TARGET_DIR:-target}/release/abp
fi
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p dist

root=$work/deb
share=$root/usr/share
install -Dm755 "$ABP_BIN" "$root/usr/bin/abp"
strip "$root/usr/bin/abp"
# shellcheck disable=SC2046
cc -O2 -Wall -Wextra src/media/captions.c -o "$root/usr/bin/abp-subtitles" $(pkg-config --cflags --libs libass libavcodec libavutil)
install -Dm644 linux/share/$id.desktop "$share/applications/$id.desktop"
install -Dm644 linux/share/$id.metainfo.xml "$share/metainfo/$id.metainfo.xml"
sed -i "s/@VERSION@/$version/" "$share/metainfo/$id.metainfo.xml"
install -Dm644 linux/share/mime.xml "$share/mime/packages/$id.xml"
for side in 16 24 32 48 64 128 256 512; do
  install -Dm644 icon/built/$side.png "$share/icons/hicolor/${side}x$side/apps/$id.png"
done
install -Dm644 icon/app.svg "$share/icons/hicolor/scalable/apps/$id.svg"
mkdir -p "$share/doc/abplus"
release/licences.py "$machine-unknown-linux-gnu" > "$share/doc/abplus/copyright"
desktop-file-validate "$share/applications/$id.desktop"

# The rest of the libraries is opened by name when AB+ starts, so dpkg-shlibdeps doesn't see it.
mkdir -p "$work/debian"
echo "Source: abplus" > "$work/debian/control"
needs=$(cd "$work" && dpkg-shlibdeps -O --ignore-missing-info deb/usr/bin/abp deb/usr/bin/abp-subtitles 2>/dev/null | sed -n 's/^shlibs:Depends=//p')
mkdir "$root/DEBIAN"
cat > "$root/DEBIAN/control" <<CONTROL
Package: abplus
Version: $version
Architecture: $arch
Maintainer: AB+ <https://github.com/gkurt/abplus>
Section: utils
Priority: optional
Homepage: https://github.com/gkurt/abplus
Installed-Size: $(du -sk --exclude=DEBIAN "$root" | cut -f1)
Depends: $needs, libvulkan1, libwayland-client0, libx11-6, libxcb1, libxkbcommon0, libxkbcommon-x11-0, shared-mime-info, xdg-utils
Recommends: mesa-vulkan-drivers | vulkan-icd, xdg-desktop-portal, libarchive-tools, git, libwebkit2gtk-4.1-0, bubblewrap, xdg-dbus-proxy, gstreamer1.0-plugins-base, gstreamer1.0-plugins-good, gstreamer1.0-libav, libheif1, libheif-plugin-libde265, libheif-plugin-dav1d, ffmpeg
Suggests: libpulse0, libheif-plugin-x265, libheif-plugin-aomenc
Description: Opens any file and shows what is in it
 AB+ shows tables, data, logs, code, documents, PDFs, web pages, pictures,
 videos, archives, Git repositories and the bytes of everything else. It
 converts, compares and edits files, and searches in them.
CONTROL
(cd "$root" && find usr -type f -print0 | sort -z | xargs -0 md5sum > DEBIAN/md5sums)
deb=dist/abplus_${version}_$arch.deb
dpkg-deb --root-owner-group -Zxz --build "$root" "$deb" >/dev/null

name=abplus-$version-linux-$machine
mkdir -p "$work/$name"
cp -r "$root/usr/bin" "$share" "$work/$name/"
cp linux/install.sh LICENSE "$work/$name/"
tar -C "$work" --owner=0 --group=0 --sort=name -czf "dist/$name.tar.gz" "$name"
ls -l "$deb" "dist/$name.tar.gz"
