#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Cross-build a SwiftPM package for aarch64 FreeBSD with the Swift SDK from make-swift-sdk.sh (host tools such
# Uses the native build system: the default one (swift-build) could not find swift-syntax modules when building
# the AppKit macros for the host ("no such module SwiftCompilerPlugin").
# as macros are built for the host). usage: build-package.sh PACKAGE_DIR SCRATCH_DIR [swift build arguments]
. "$(dirname "$0")/env.sh"
d=$1; s=$2; shift 2
# FreeBSD aarch64 packages (wayland, cairo, freetype, ...), extracted by fetch-packages.sh.
PK=${PK:-$B/pkgprefix}
export PKG_CONFIG_SYSROOT_DIR=$PK
export PKG_CONFIG_LIBDIR=$PK/usr/local/libdata/pkgconfig:$PK/usr/local/lib/pkgconfig:$PK/usr/local/share/pkgconfig
export OTO_VENDORED_SYNTAX_DIR=${OTO_VENDORED_SYNTAX_DIR:-$B/syntax604/swift-syntax}
# -fPIC: the kits are shared libraries, and clang does not make position-independent code for aarch64 FreeBSD by default.
# -L: a program that links a kit library also names the libraries the kit needs (-lxkbcommon, ...), which pkg-config no longer finds for it.
cd "$d" && swift build --build-system native --swift-sdk aarch64-freebsd15.2 --scratch-path "$s" -Xcc -fPIC -Xlinker -L$PK/usr/local/lib -Xlinker --rpath-link=$PK/usr/local/lib "$@"
