#!/bin/sh
# Builds dist/AB+.app, signed for this Mac only.
set -eu
cd "$(dirname "$0")"
cargo build --release
app="dist/AB+.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp icon/built/AppIcon.icns icon/built/Assets.car "$app/Contents/Resources/"
cp target/release/abp "$app/Contents/MacOS/abp"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>AB+</string>
  <key>CFBundleIdentifier</key><string>local.lab.abplus</string>
  <key>CFBundleExecutable</key><string>abp</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundleIconName</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSMinimumSystemVersion</key><string>15.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key><string>Any file</string>
      <key>CFBundleTypeRole</key><string>Viewer</string>
      <!-- Offered under Open With, without taking any type over from another app. -->
      <key>LSHandlerRank</key><string>Alternate</string>
      <key>LSItemContentTypes</key>
      <array>
        <string>public.comma-separated-values-text</string>
        <string>public.tab-separated-values-text</string>
        <string>public.data</string>
        <string>public.content</string>
      </array>
    </dict>
  </array>
</dict>
</plist>
PLIST
codesign --force --sign - "$app"
echo "Built $app"
