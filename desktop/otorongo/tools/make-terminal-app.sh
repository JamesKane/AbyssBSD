#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# Put a built Terminal into Terminal.app, which lsd indexes (ADR-0006: the
# executable is in Contents/<platform>). Terminal opens no documents.
#
#   tools/make-terminal-app.sh BUILD_DIR APPLICATIONS_DIR
#
# prints the executable's path in the bundle.
set -eu
[ $# -eq 2 ] || { echo "usage: make-terminal-app.sh BUILD_DIR APPLICATIONS_DIR" >&2; exit 2; }
platform=$(uname -s)
app=$2/Terminal.app
mkdir -p "$app/Contents/$platform"
cp "$1/Terminal" "$app/Contents/$platform/Terminal"
# The packages' resources (the theme, the fonts), where a bundle's program
# looks for them: SwiftPM names them .bundle on FreeBSD, .resources on Linux.
mkdir -p "$app/Contents/Resources"
for resources in "$1"/*_*.bundle "$1"/*_*.resources; do
    [ -d "$resources" ] || continue
    rm -rf "$app/Contents/Resources/${resources##*/}"
    cp -R "$resources" "$app/Contents/Resources/"
done
cat >"$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>com.otorongo.terminal</string>
<key>CFBundleName</key><string>Terminal</string>
<key>CFBundleExecutable</key><string>Terminal</string>
<key>CFBundlePackageType</key><string>APPL</string>
</dict></plist>
PLIST
echo "$app/Contents/$platform/Terminal"
