#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Cross-build swift-driver (swiftc, swift-build-sdk-interfaces) for aarch64 FreeBSD with SwiftPM, from the local
# sibling checkouts (llbuild, swift-tools-support-core, swift-argument-parser). llbuild's manifest hard-codes
# /usr/local/include and /usr/local/lib for FreeBSD (the host's, x86_64); patched to read CROSS_PREFIX instead.
# Result: $B/b3-driver/release/swift-driver.
set -e
. "$(dirname "$0")/env.sh"
[ -f $B/llbuild/Package.swift.orig ] || cp $B/llbuild/Package.swift $B/llbuild/Package.swift.orig
sed -i '' \
  -e 's|\["-I/usr/local/include"\]|["-I" + (ProcessInfo.processInfo.environment["CROSS_PREFIX"] ?? "/usr/local") + "/include"]|' \
  -e 's|\.unsafeFlags(\["-L/usr/local/lib"\])|.unsafeFlags(["-L" + (ProcessInfo.processInfo.environment["CROSS_PREFIX"] ?? "/usr/local") + "/lib"])|' \
  $B/llbuild/Package.swift
grep -q '^import Foundation' $B/llbuild/Package.swift || { { head -1 $B/llbuild/Package.swift; echo 'import Foundation'; tail -n +2 $B/llbuild/Package.swift; } > $B/llbuild/Package.swift.new; mv $B/llbuild/Package.swift.new $B/llbuild/Package.swift; }
export SWIFTCI_USE_LOCAL_DEPS=1 CROSS_PREFIX=$B/pkgprefix/usr/local
sh "$(dirname "$0")/build-package.sh" $B/swift-driver $B/b3-driver -c release
