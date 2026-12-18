#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# Build the Currency Converter sample with Apple's toolchain and wrap it in
# an application bundle, for the Mac half of the two-SDK test
# (samples/TWO-SDK.md). Run on a Mac from the repository root:
#
#   samples/make-mac-app.sh [APP]      # builds build/APP.app (default CurrencyConverter)
#   open build/CurrencyConverter.app
#
# APP is any product of Packages/otorongo-samples: CurrencyConverter, Tally,
# Scribble or TextTools. Those with a Packages/otorongo-samples/Support/APP/Info.plist
# start from it (document types, services), as `otorongo-bundle --info-plist` does.
#
# A bundle, because macOS gives an unbundled executable no menu bar and no
# Dock icon; Jaguar's apps were bundles too. On Otorongo the same layout
# comes from `otorongo-bundle` (Packages/otorongo-devtools).
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
NAME=${1:-CurrencyConverter}
swift build -c release --package-path "$ROOT/Packages/otorongo-samples" --product "$NAME"
BIN=$(swift build -c release --package-path "$ROOT/Packages/otorongo-samples" --show-bin-path)

APP="$ROOT/build/$NAME.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN/$NAME" "$APP/Contents/MacOS/$NAME"
TEMPLATE="$ROOT/Packages/otorongo-samples/Support/$NAME/Info.plist"
if [ -f "$TEMPLATE" ]; then
    cp "$TEMPLATE" "$APP/Contents/Info.plist"
else
    printf '<?xml version="1.0" encoding="UTF-8"?>\n<plist version="1.0"><dict/></plist>\n' > "$APP/Contents/Info.plist"
fi
PB=/usr/libexec/PlistBuddy
for kv in "CFBundleExecutable:$NAME" "CFBundleIdentifier:org.otorongo.samples.$NAME" "CFBundleName:$NAME" \
          "CFBundlePackageType:APPL" "CFBundleShortVersionString:1.0" "CFBundleVersion:1" \
          "NSPrincipalClass:NSApplication"; do
    "$PB" -c "Add :${kv%%:*} string ${kv#*:}" "$APP/Contents/Info.plist"
done
printf 'APPL????' > "$APP/Contents/PkgInfo"
echo "made $APP"
