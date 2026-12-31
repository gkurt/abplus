#!/bin/sh
# Signs an app that bundle.sh has built: sign.sh AB+.app
# ABP_SIGN names a certificate. Without one the app runs only on the Mac that built it. "Developer ID Application" is for other Macs,
# after notarize.sh.
set -eu
app=$1 here=$(dirname "$0")
case "${ABP_SIGN:--}" in
  -) set -- ;;
  "Developer ID"*) set -- --options runtime --timestamp ;;
  *) set -- --options runtime ;;
esac
sign() { codesign --force --sign "${ABP_SIGN:--}" "$@"; }
for lib in "$app"/Contents/Frameworks/*.dylib; do sign "$@" "$lib"; done
sign "$@" "$app/Contents/MacOS/abp-subtitles"
sign "$@" --entitlements "$here/quicklook/entitlements.plist" "$app/Contents/PlugIns/ABPreview.appex"
sign "$@" --entitlements "$here/finder/entitlements.plist" "$app/Contents/PlugIns/ABFinder.appex"
sign "$@" "$app"
