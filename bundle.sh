#!/bin/sh
# Builds dist/AB+.app with its Quick Look and Finder extensions, signed for this Mac only.
# ABP_SIGN="Apple Development" signs with a certificate instead. macOS then keeps Full Disk Access when the app is updated.
set -eu
cd "$(dirname "$0")"
# Cargo says where the build script left the core, which the extension links too.
# ABP_CARGO has more options for it.
cargo build --release ${ABP_CARGO:-}
core=$(cargo build --release ${ABP_CARGO:-} --message-format=json-render-diagnostics |
  sed -n '/"static=viewcore"/s/.*"out_dir":"\([^"]*\)".*/\1/p')
app="dist/AB+.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp icon/built/AppIcon.icns icon/built/Assets.car "$app/Contents/Resources/"
target="${CARGO_TARGET_DIR:-target}/release"
cp "$target/abp" "$app/Contents/MacOS/abp"
cat src/draw/page/LICENSES.txt src/rich/page/LICENSES.txt > "$app/Contents/Resources/LICENSES.txt"
macos/subtitles.sh "$app"
quicklook/build.sh "$core/libviewcore.a" "$app/Contents/PlugIns/ABPreview.appex"
finder/build.sh "$app/Contents/PlugIns/ABFinder.appex"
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
  <key>LSMinimumSystemVersion</key><string>15.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <!-- Types that macOS may not know. It can only give a known type a default app. -->
  <key>UTImportedTypeDeclarations</key>
  <array>
    <dict>
      <key>UTTypeIdentifier</key><string>org.khronos.glb</string>
      <key>UTTypeDescription</key><string>glTF model</string>
      <key>UTTypeConformsTo</key><array><string>public.3d-content</string></array>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>glb</string></array></dict>
    </dict>
    <dict>
      <key>UTTypeIdentifier</key><string>org.khronos.gltf</string>
      <key>UTTypeDescription</key><string>glTF model</string>
      <key>UTTypeConformsTo</key><array><string>public.3d-content</string></array>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>gltf</string></array></dict>
    </dict>
    <dict>
      <key>UTTypeIdentifier</key><string>local.lab.abplus.3mf</string>
      <key>UTTypeDescription</key><string>3MF model</string>
      <key>UTTypeConformsTo</key><array><string>public.3d-content</string></array>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>3mf</string></array></dict>
    </dict>
    <dict>
      <key>UTTypeIdentifier</key><string>org.w3.woff</string>
      <key>UTTypeDescription</key><string>Web font</string>
      <key>UTTypeConformsTo</key><array><string>public.font</string></array>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>woff</string></array></dict>
    </dict>
    <dict>
      <key>UTTypeIdentifier</key><string>org.w3.woff2</string>
      <key>UTTypeDescription</key><string>Web font</string>
      <key>UTTypeConformsTo</key><array><string>public.font</string></array>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>woff2</string></array></dict>
    </dict>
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
      <key>UTTypeIdentifier</key><string>org.matroska.mkv</string>
      <key>UTTypeDescription</key><string>Matroska video</string>
      <key>UTTypeConformsTo</key><array><string>public.movie</string></array>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>mkv</string></array></dict>
    </dict>
    <dict>
      <key>UTTypeIdentifier</key><string>org.webmproject.webm</string>
      <key>UTTypeDescription</key><string>WebM video</string>
      <key>UTTypeConformsTo</key><array><string>public.movie</string></array>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>webm</string></array></dict>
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
    <dict>
      <key>UTTypeIdentifier</key><string>local.lab.abplus.json</string>
      <key>UTTypeDescription</key><string>JSON data</string>
      <key>UTTypeConformsTo</key><array><string>public.json</string></array>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>ipynb</string><string>webmanifest</string><string>har</string></array></dict>
    </dict>
    <dict>
      <key>UTTypeIdentifier</key><string>local.lab.abplus.config</string>
      <key>UTTypeDescription</key><string>Settings file</string>
      <key>UTTypeConformsTo</key><array><string>public.plain-text</string></array>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>env</string><string>properties</string><string>editorconfig</string><string>lock</string></array></dict>
    </dict>
    <dict>
      <key>UTTypeIdentifier</key><string>local.lab.abplus.code</string>
      <key>UTTypeDescription</key><string>Source code</string>
      <key>UTTypeConformsTo</key><array><string>public.source-code</string></array>
      <key>UTTypeTagSpecification</key>
      <dict><key>public.filename-extension</key><array><string>cjs</string><string>scss</string><string>sass</string><string>less</string><string>cs</string><string>dart</string><string>ex</string><string>exs</string><string>vue</string><string>svelte</string><string>graphql</string><string>gql</string><string>tf</string><string>hcl</string><string>nix</string><string>cmake</string><string>gradle</string><string>zig</string><string>elm</string><string>clj</string><string>cljs</string><string>hs</string><string>scala</string><string>ps1</string><string>blood</string></array></dict>
    </dict>
  </array>
  <!-- Finder's menu asks with an address like abplus:convert?file=… or abplus:compare?file=…&file=… -->
  <key>CFBundleURLTypes</key>
  <array>
    <dict>
      <key>CFBundleURLName</key><string>local.lab.abplus.convert</string>
      <key>CFBundleURLSchemes</key><array><string>abplus</string></array>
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
        <!-- Finder's menu can only hand over what is listed here. -->
        <string>public.directory</string>
      </array>
    </dict>
  </array>
</dict>
</plist>
PLIST
for bundle in "$app" "$app"/Contents/PlugIns/*.appex; do
  plutil -replace CFBundleShortVersionString -string "$(release/version.sh)" "$bundle/Contents/Info.plist"
  plutil -replace CFBundleVersion -string "$(release/version.sh number)" "$bundle/Contents/Info.plist"
done
./sign.sh "$app"
echo "Built $app"
