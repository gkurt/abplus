#!/bin/sh
# Builds dist/Viewer.app, signed for this Mac only.
set -eu
cd "$(dirname "$0")"
cargo build --release
app=dist/Viewer.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
cp target/release/viewer "$app/Contents/MacOS/viewer"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Viewer</string>
  <key>CFBundleIdentifier</key><string>local.lab.viewer</string>
  <key>CFBundleExecutable</key><string>viewer</string>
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
