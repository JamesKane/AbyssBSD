#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# Build the Currency Converter sample with Apple's toolchain and wrap it in
# an application bundle, for the Mac half of the two-SDK test
# (samples/TWO-SDK.md). Run on a Mac from the repository root:
#
#   samples/make-mac-app.sh            # builds build/CurrencyConverter.app
#   open build/CurrencyConverter.app
#
# A bundle, because macOS gives an unbundled executable no menu bar and no
# Dock icon; Jaguar's apps were bundles too. On Otorongo the same layout
# comes from `otorongo-bundle` (Packages/otorongo-devtools).
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
swift build -c release --package-path "$ROOT/Packages/otorongo-samples" --product CurrencyConverter
BIN=$(swift build -c release --package-path "$ROOT/Packages/otorongo-samples" --show-bin-path)

APP="$ROOT/build/CurrencyConverter.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN/CurrencyConverter" "$APP/Contents/MacOS/CurrencyConverter"
cat > "$APP/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleExecutable</key>
	<string>CurrencyConverter</string>
	<key>CFBundleIdentifier</key>
	<string>org.otorongo.samples.CurrencyConverter</string>
	<key>CFBundleName</key>
	<string>CurrencyConverter</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>1.0</string>
	<key>CFBundleVersion</key>
	<string>1</string>
	<key>NSPrincipalClass</key>
	<string>NSApplication</string>
</dict>
</plist>
PLIST
printf 'APPL????' > "$APP/Contents/PkgInfo"
echo "made $APP"
