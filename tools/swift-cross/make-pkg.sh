#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Make a FreeBSD package (pkg(8) format) of the aarch64 Swift toolchain from the tar that assemble-toolchain.sh made.
# Runs on the (amd64) build server: `pkg create` only packs a tree, so the architecture is what the manifest says.
#   make-pkg.sh [OUTDIR]     -> OUTDIR/swift-aarch64-<version>.pkg   (default $B)
# The package installs under /usr/local/swift6-aarch64 and conflicts with nothing: bin/swiftc there, no files in /usr/local/bin.
set -e
. "$(dirname "$0")/env.sh"
out=${1:-$B}
ver=6.4.4      # the pinned source release (sources.lock)
prefix=/usr/local/swift6-aarch64
w=$B/pkgwork
rm -rf "$w"; mkdir -p "$w/root$prefix" "$w/meta" "$out"
tar -xf "$B/swift-aarch64-freebsd15.2.tar" -C "$w/root$prefix" --strip-components 1
( cd "$w/root" && find .$prefix \( -type f -o -type l \) | sed 's|^\.||' | sort ) > "$w/plist"
size=$(du -sk "$w/root" | cut -f1)
cat > "$w/meta/+MANIFEST" <<M
name: swift-aarch64
version: "$ver"
origin: lang/swift-aarch64
comment: "Swift $ver compiler, driver, clang, lld and SDK for aarch64 (cross-built by the AbyssBSD project)"
maintainer: abyssbsd@localhost
www: https://github.com/swiftlang/swift
abi: "FreeBSD:15:aarch64"
arch: "freebsd:15:aarch64:64"
prefix: $prefix
licenselogic: multi
licenses: ["APACHE20"]
flatsize: $((size * 1024))
desc: <<EOD
The Swift $ver toolchain for aarch64 FreeBSD and AbyssBSD, built by tools/swift-cross from pinned sources.
Use: $prefix/bin/swiftc -sdk $prefix/sdk file.swift  (set LD_LIBRARY_PATH=$prefix/sdk/usr/lib/swift/freebsd to run it)
EOD
M
pkg create -M "$w/meta/+MANIFEST" -r "$w/root" -p "$w/plist" -f txz -o "$out" 2>&1 | tail -5
ls -la "$out"/swift-aarch64-*.pkg
