#!/bin/sh
# Signs an app that bundle.sh has built: sign.sh AB+.app
# ABP_SIGN names a certificate. Without one the app runs only on the Mac that built it.
set -eu
app=$1 here=$(dirname "$0")
codesign --force --sign "${ABP_SIGN:--}" --entitlements "$here/quicklook/entitlements.plist" "$app/Contents/PlugIns/ABPreview.appex"
codesign --force --sign "${ABP_SIGN:--}" --entitlements "$here/finder/entitlements.plist" "$app/Contents/PlugIns/ABFinder.appex"
codesign --force --sign "${ABP_SIGN:--}" "$app"
