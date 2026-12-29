#!/bin/sh
# Builds the extension for Finder's menu: finder/build.sh ABFinder.appex
set -eu
appex=$1 here=$(dirname "$0")
mkdir -p "$appex/Contents/MacOS"
cp "$here/Info.plist" "$appex/Contents/Info.plist"
clang -O2 -fobjc-arc -fapplication-extension -mmacosx-version-min=15.0 -Wl,-dead_strip -e _NSExtensionMain \
  "$here/FinderMenu.m" -o "$appex/Contents/MacOS/ABFinder" -framework AppKit -framework FinderSync
