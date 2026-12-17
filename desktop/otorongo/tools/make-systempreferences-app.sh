#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# Put a built SystemPreferences into SystemPreferences.app, which lsd indexes
# (ADR-0006: the executable is in Contents/<platform>).
#
#   tools/make-systempreferences-app.sh BUILD_DIR APPLICATIONS_DIR
#
# prints the executable's path in the bundle.
set -eu
[ $# -eq 2 ] || { echo "usage: make-systempreferences-app.sh BUILD_DIR APPLICATIONS_DIR" >&2; exit 2; }
platform=$(uname -s)
app=$2/SystemPreferences.app
mkdir -p "$app/Contents/$platform"
cp "$1/SystemPreferences" "$app/Contents/$platform/SystemPreferences"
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
<key>CFBundleIdentifier</key><string>com.otorongo.systempreferences</string>
<key>CFBundleName</key><string>SystemPreferences</string>
<key>CFBundleExecutable</key><string>SystemPreferences</string>
<key>CFBundlePackageType</key><string>APPL</string>
</dict></plist>
PLIST
echo "$app/Contents/$platform/SystemPreferences"

