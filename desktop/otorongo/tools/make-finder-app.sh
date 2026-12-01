#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# Put a built Finder into Finder.app, which lsd indexes and loginwindow
# starts it from (ADR-0006: the executable is in Contents/<platform>).
#
#   tools/make-finder-app.sh BUILD_DIR APPLICATIONS_DIR
#
# prints the executable's path in the bundle.
set -eu
[ $# -eq 2 ] || { echo "usage: make-finder-app.sh BUILD_DIR APPLICATIONS_DIR" >&2; exit 2; }
platform=$(uname -s)
app=$2/Finder.app
mkdir -p "$app/Contents/$platform"
cp "$1/Finder" "$app/Contents/$platform/Finder"
# The packages' resources (the theme, the fonts), where a bundle's program
# looks for them: SwiftPM names them .bundle on FreeBSD, .resources on Linux.
mkdir -p "$app/Contents/Resources"
for resources in "$1"/*_*.bundle "$1"/*_*.resources; do
    [ -d "$resources" ] || continue
    rm -rf "$app/Contents/Resources/${resources##*/}"
    cp -R "$resources" "$app/Contents/Resources/"
done
cat >"$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>com.otorongo.finder</string>
<key>CFBundleName</key><string>Finder</string>
<key>CFBundleExecutable</key><string>Finder</string>
<key>CFBundlePackageType</key><string>APPL</string>
</dict></plist>
EOF
echo "$app/Contents/$platform/Finder"
