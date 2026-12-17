#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# Put a built Preview into Preview.app, which lsd indexes: its document
# types are how a double-clicked .png, .jpg, .gif or .tif finds it (ADR-0006: the
# executable is in Contents/<platform>).
#
#   tools/make-preview-app.sh BUILD_DIR APPLICATIONS_DIR
#
# prints the executable's path in the bundle.
set -eu
[ $# -eq 2 ] || { echo "usage: make-preview-app.sh BUILD_DIR APPLICATIONS_DIR" >&2; exit 2; }
platform=$(uname -s)
app=$2/Preview.app
mkdir -p "$app/Contents/$platform"
cp "$1/Preview" "$app/Contents/$platform/Preview"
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
<key>CFBundleIdentifier</key><string>com.otorongo.preview</string>
<key>CFBundleName</key><string>Preview</string>
<key>CFBundleExecutable</key><string>Preview</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleDocumentTypes</key><array>
<dict><key>CFBundleTypeName</key><string>PNG image</string>
<key>CFBundleTypeExtensions</key><array><string>png</string></array>
<key>CFBundleTypeRole</key><string>Viewer</string></dict>
<dict><key>CFBundleTypeName</key><string>JPEG image</string>
<key>CFBundleTypeExtensions</key><array><string>jpg</string><string>jpeg</string></array>
<key>CFBundleTypeRole</key><string>Viewer</string></dict>
<dict><key>CFBundleTypeName</key><string>GIF image</string>
<key>CFBundleTypeExtensions</key><array><string>gif</string></array>
<key>CFBundleTypeRole</key><string>Viewer</string></dict>
<dict><key>CFBundleTypeName</key><string>TIFF image</string>
<key>CFBundleTypeExtensions</key><array><string>tif</string><string>tiff</string></array>
<key>CFBundleTypeRole</key><string>Viewer</string></dict>
</array>
</dict></plist>
PLIST
echo "$app/Contents/$platform/Preview"
