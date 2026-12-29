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
  <!-- Types that macOS may not know. It can only give a known type a default app. -->
  <key>UTImportedTypeDeclarations</key>
  <array>
    <dict>
      <key>UTTypeIdentifier</key><string>local.lab.abplus.sqlite</string>
      <key>UTTypeDescription</key><string>SQLite database</string>
      <key>UTTypeConformsTo</key><array><string>public.data</string></array>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>sqlite</string><string>sqlite3</string><string>db</string></array></dict>
    </dict>
    <dict>
      <key>UTTypeIdentifier</key><string>local.lab.abplus.parquet</string>
      <key>UTTypeDescription</key><string>Parquet table</string>
      <key>UTTypeConformsTo</key><array><string>public.data</string></array>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>parquet</string></array></dict>
    </dict>
    <dict>
      <key>UTTypeIdentifier</key><string>local.lab.abplus.jsonl</string>
      <key>UTTypeDescription</key><string>JSON Lines</string>
      <key>UTTypeConformsTo</key><array><string>public.plain-text</string></array>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>jsonl</string><string>ndjson</string></array></dict>
    </dict>
    <dict>
      <key>UTTypeIdentifier</key><string>local.lab.abplus.geojson</string>
      <key>UTTypeDescription</key><string>GeoJSON</string>
      <key>UTTypeConformsTo</key><array><string>public.plain-text</string></array>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>geojson</string></array></dict>
    </dict>
    <dict>
      <key>UTTypeIdentifier</key><string>local.lab.abplus.psv</string>
      <key>UTTypeDescription</key><string>Pipe-separated values</string>
      <key>UTTypeConformsTo</key><array><string>public.plain-text</string></array>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>psv</string></array></dict>
    </dict>
    <dict>
      <key>UTTypeIdentifier</key><string>local.lab.abplus.zstd</string>
      <key>UTTypeDescription</key><string>Zstandard archive</string>
      <key>UTTypeConformsTo</key><array><string>public.data</string></array>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>zst</string></array></dict>
    </dict>
    <dict>
      <key>UTTypeIdentifier</key><string>net.daringfireball.markdown</string>
      <key>UTTypeDescription</key><string>Markdown</string>
      <key>UTTypeConformsTo</key><array><string>public.plain-text</string></array>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>md</string></array></dict>
    </dict>
    <dict>
      <key>UTTypeIdentifier</key><string>local.lab.abplus.toml</string>
      <key>UTTypeDescription</key><string>TOML</string>
      <key>UTTypeConformsTo</key><array><string>public.plain-text</string></array>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>toml</string></array></dict>
    </dict>
    <dict>
      <key>UTTypeIdentifier</key><string>local.lab.abplus.ini</string>
      <key>UTTypeDescription</key><string>Settings file</string>
      <key>UTTypeConformsTo</key><array><string>public.plain-text</string></array>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>ini</string><string>conf</string></array></dict>
    </dict>
    <dict>
      <key>UTTypeIdentifier</key><string>local.lab.abplus.rust</string>
      <key>UTTypeDescription</key><string>Rust source</string>
      <key>UTTypeConformsTo</key><array><string>public.plain-text</string></array>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>rs</string></array></dict>
    </dict>
    <dict>
      <key>UTTypeIdentifier</key><string>local.lab.abplus.go</string>
      <key>UTTypeDescription</key><string>Go source</string>
      <key>UTTypeConformsTo</key><array><string>public.plain-text</string></array>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>go</string></array></dict>
    </dict>
    <dict>
      <key>UTTypeIdentifier</key><string>local.lab.abplus.kotlin</string>
      <key>UTTypeDescription</key><string>Kotlin source</string>
      <key>UTTypeConformsTo</key><array><string>public.plain-text</string></array>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>kt</string></array></dict>
    </dict>
    <dict>
      <key>UTTypeIdentifier</key><string>local.lab.abplus.lua</string>
      <key>UTTypeDescription</key><string>Lua source</string>
      <key>UTTypeConformsTo</key><array><string>public.plain-text</string></array>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>lua</string></array></dict>
    </dict>
    <dict>
      <key>UTTypeIdentifier</key><string>local.lab.abplus.sql</string>
      <key>UTTypeDescription</key><string>SQL script</string>
      <key>UTTypeConformsTo</key><array><string>public.plain-text</string></array>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>sql</string></array></dict>
    </dict>
    <dict>
      <key>UTTypeIdentifier</key><string>local.lab.abplus.jsx</string>
      <key>UTTypeDescription</key><string>JSX source</string>
      <key>UTTypeConformsTo</key><array><string>public.plain-text</string></array>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>jsx</string><string>tsx</string></array></dict>
    </dict>
  </array>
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
