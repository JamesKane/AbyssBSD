#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# Put a built Activity Monitor into Activity Monitor.app, which lsd indexes
# (ADR-0006: the executable is in Contents/<platform>). It has no document
# types: it is opened from the Dock or the Finder.
#
#   tools/make-activitymonitor-app.sh BUILD_DIR APPLICATIONS_DIR
#
# prints the executable's path in the bundle.
set -eu
[ $# -eq 2 ] || { echo "usage: make-activitymonitor-app.sh BUILD_DIR APPLICATIONS_DIR" >&2; exit 2; }
platform=$(uname -s)
app="$2/Activity Monitor.app"
mkdir -p "$app/Contents/$platform"
cp "$1/ActivityMonitor" "$app/Contents/$platform/ActivityMonitor"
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
<key>CFBundleIdentifier</key><string>com.otorongo.activitymonitor</string>
<key>CFBundleName</key><string>Activity Monitor</string>
<key>CFBundleExecutable</key><string>ActivityMonitor</string>
<key>CFBundlePackageType</key><string>APPL</string>
</dict></plist>
PLIST
echo "$app/Contents/$platform/ActivityMonitor"
