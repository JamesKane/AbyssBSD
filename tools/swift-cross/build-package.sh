#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Cross-build a SwiftPM package for aarch64 FreeBSD against the SDK from assemble-sdk.sh and build-libraries.sh.
# usage: build-package.sh PACKAGE_DIR SCRATCH_DIR [swift build arguments, e.g. --build-tests]
# The default build system wants a registered Swift SDK; the native one takes --sdk.
. "$(dirname "$0")/env.sh"
d=$1; s=$2; shift 2
cd "$d" && swift build --build-system native --triple $T --sdk $SDK --toolchain /usr/local/swift6/usr/local \
  -Xswiftc -sdk -Xswiftc $SDK -Xswiftc -resource-dir -Xswiftc $SDK/usr/lib/swift \
  -Xswiftc -plugin-path -Xswiftc /usr/local/swift6/usr/local/lib/swift/host/plugins \
  -Xcc --sysroot=$SDK -Xlinker --sysroot=$SDK --scratch-path "$s" "$@"
