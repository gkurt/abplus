#!/bin/sh
# Compiles AppIcon.icon into built/, which bundle.sh copies. Needs the full Xcode.
set -eu
cd "$(dirname "$0")"
mkdir -p built
xcrun actool AppIcon.icon --compile built --app-icon AppIcon --platform macosx --minimum-deployment-target 15.0 \
    --output-partial-info-plist /dev/null --output-format human-readable-text
