#!/bin/sh
# Builds the Quick Look extension: quicklook/build.sh libviewcore.a ABPreview.appex
set -eu
library=$1 appex=$2 here=$(dirname "$0")
mkdir -p "$appex/Contents/MacOS"
cp "$here/Info.plist" "$appex/Contents/Info.plist"
# An extension has no main function of its own.
clang -O2 -fobjc-arc -fapplication-extension -mmacosx-version-min=15.0 -Wl,-dead_strip -e _NSExtensionMain \
  "$here/Preview.m" "$here/page.m" "$here/colours.m" "$library" -o "$appex/Contents/MacOS/ABPreview" \
  -framework Foundation -framework QuickLookUI -framework UniformTypeIdentifiers -lsqlite3 -lcompression
codesign --force --sign "${ABP_SIGN:--}" --entitlements "$here/entitlements.plist" "$appex"
