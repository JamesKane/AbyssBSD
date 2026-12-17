#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# Put a built TextEdit into TextEdit.app, which lsd indexes: its document
# types are how a double-clicked .rtf or .txt finds it (ADR-0006: the
# executable is in Contents/<platform>).
#
#   tools/make-textedit-app.sh BUILD_DIR APPLICATIONS_DIR
#
# prints the executable's path in the bundle.
set -eu
[ $# -eq 2 ] || { echo "usage: make-textedit-app.sh BUILD_DIR APPLICATIONS_DIR" >&2; exit 2; }
platform=$(uname -s)
app=$2/TextEdit.app
mkdir -p "$app/Contents/$platform"
cp "$1/TextEdit" "$app/Contents/$platform/TextEdit"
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
<key>CFBundleIdentifier</key><string>com.otorongo.textedit</string>
<key>CFBundleName</key><string>TextEdit</string>
<key>CFBundleExecutable</key><string>TextEdit</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleDocumentTypes</key><array>
<dict><key>CFBundleTypeName</key><string>Rich Text Format</string>
<key>CFBundleTypeExtensions</key><array><string>rtf</string></array>
<key>CFBundleTypeRole</key><string>Editor</string></dict>
<dict><key>CFBundleTypeName</key><string>Plain Text</string>
<key>CFBundleTypeExtensions</key><array><string>txt</string><string>text</string></array>
<key>CFBundleTypeRole</key><string>Editor</string></dict>
</array>
<key>NSServices</key><array>
<dict><key>NSMenuItem</key><dict><key>default</key><string>TextEdit/New Window Containing Selection</string></dict>
<key>NSMessage</key><string>newWindowContainingSelection</string>
<key>NSSendTypes</key><array><string>public.utf8-plain-text</string></array>
<key>NSTimeout</key><integer>5000</integer></dict>
</array>
</dict></plist>
PLIST
echo "$app/Contents/$platform/TextEdit"
