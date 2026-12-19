#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Assemble the aarch64 toolchain tree $B/toolchain-aarch64 from the M3 build products and tar it up:
#   bin/    swiftc, swift, swift-frontend, swift-driver, clang, clang++, ld.lld   (all aarch64)
#   sdk/    the aarch64 SDK (FreeBSD 15.2 sysroot + Swift libraries); bin/../lib/swift links to sdk/usr/lib/swift
# Extract it at /opt in the guest and compile with: swiftc -sdk /opt/tc/sdk file.swift
set -e
. "$(dirname "$0")/env.sh"
O=$B/toolchain-aarch64
rm -rf $O; mkdir -p $O/bin
cp $B/b3-swift/bin/swift-frontend $B/b3-driver/release/swift-driver $O/bin/
for n in swiftc swift; do ln -s swift-driver $O/bin/$n; done
for n in swift-autolink-extract swift-symbolgraph-extract swift-api-digester; do ln -s swift-frontend $O/bin/$n; done
cp -a $B/tc-aarch64/usr/local/bin/clang-21 $O/bin/
for n in clang clang++ clang-cpp; do ln -s clang-21 $O/bin/$n; done
cp -a $B/tc-aarch64/usr/local/bin/lld $O/bin/; ln -s lld $O/bin/ld.lld; ln -s lld $O/bin/ld
cp -a $B/sdk-aarch64 $O/sdk
mkdir -p $O/sdk/usr/lib/swift/host/compiler
cp $B/b3-swift/lib/swift/host/compiler/*.so $O/sdk/usr/lib/swift/host/compiler/
cp $B/b3-swift/lib/swift/host/*.so $O/sdk/usr/lib/swift/host/ 2>/dev/null || true
cp -a $B/pkgprefix/usr/local/lib/libuuid.so* $B/pkgprefix/usr/local/lib/libsqlite3.so* $O/sdk/usr/lib/swift/freebsd/
mkdir -p $O/lib; ln -s ../sdk/usr/lib/swift $O/lib/swift
tar -C $B -cf $B/toolchain-aarch64.tar toolchain-aarch64
ls -la $B/toolchain-aarch64.tar
