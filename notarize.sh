#!/bin/sh
# Has Apple check a signed app, so that other Macs open it without a warning: notarize.sh AB+.app
# NOTARY_KEY_FILE is a key of App Store Connect, and NOTARY_KEY_ID and NOTARY_ISSUER_ID are its numbers there.
set -eu
app=$1
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
ask() { xcrun notarytool "$@" --key "$NOTARY_KEY_FILE" --key-id "$NOTARY_KEY_ID" --issuer "$NOTARY_ISSUER_ID"; }

ditto -c -k --keepParent "$app" "$tmp/app.zip"
# It ends well for a refused app too, so the answer has to be read.
ask submit "$tmp/app.zip" --wait --timeout 40m --output-format json > "$tmp/answer"
if [ "$(plutil -extract status raw -o - "$tmp/answer")" != Accepted ]; then
  ask log "$(plutil -extract id raw -o - "$tmp/answer")" >&2
  exit 1
fi
xcrun stapler staple "$app"
spctl --assess --type execute --verbose "$app"
