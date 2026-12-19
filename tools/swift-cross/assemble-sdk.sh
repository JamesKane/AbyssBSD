#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Assemble the aarch64 FreeBSD SDK from a build-stdlib.sh run: the FreeBSD 15.2
# arm64 sysroot plus the Swift libraries and modules built for aarch64.
# Usage: assemble-sdk.sh SWIFT_BUILD_DIR (default ~/swift-build)
set -e
B=${1:-$HOME/swift-build}
S=$B/build/Ninja-Build/swift-freebsd-x86_64/lib/swift
rm -rf "$B/sdk-aarch64"
cp -R "$B/sysroot-aarch64" "$B/sdk-aarch64"
mkdir -p "$B/sdk-aarch64/usr/lib/swift/freebsd"
cd "$S"
for f in freebsd/*.swiftmodule freebsd/aarch64 shims clang apinotes; do
  [ -e "$f" ] && cp -R "$f" "$B/sdk-aarch64/usr/lib/swift/$(dirname "$f")/"
done
# The resource directory must hold the aarch64 libraries where the driver looks
# first, so they are also placed beside the modules.
cp -R "$B/sdk-aarch64/usr/lib/swift/freebsd/aarch64/." "$B/sdk-aarch64/usr/lib/swift/freebsd/"
# Compile with:
#   swiftc -target aarch64-unknown-freebsd15.2 -sdk $B/sdk-aarch64 \
#     -resource-dir $B/sdk-aarch64/usr/lib/swift ...
# The clang 21 and libc++ wchar.h clash: the importer finds this copy first (as in the FreeBSD port).
cp "$(dirname "$0")/extra-swift-wchar.h" "$B/sdk-aarch64/usr/lib/swift/wchar.h"
# The C++ interop shim modules (CxxStdlibShim): the compiler's own Swift sources import them.
for f in "$S"/freebsd/*.h "$S"/freebsd/*.modulemap; do [ -e "$f" ] && cp "$f" "$B/sdk-aarch64/usr/lib/swift/freebsd/"; done
