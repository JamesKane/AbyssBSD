#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# The whole aarch64 Swift toolchain, from nothing but a FreeBSD 15.2 amd64 build host (D2a M5).
# Needs: pkg install swift6 cmake ninja python312 git rsync pkgconf; doas (fetch-packages.sh); ~60 GB, 20 threads.
# usage: build-all.sh [FROM_STEP]   Each step leaves a stamp in $B/stamps; delete one to rerun it (and later ones).
# Result: $B/swift-aarch64-freebsd15.2.tar and its .sha256 (the toolchain, assemble-toolchain.sh's layout).
set -e
here=$(cd "$(dirname "$0")" && pwd)
. $here/env.sh
mkdir -p $B/stamps
step() { # name command...
  n=$1; shift
  if [ -e $B/stamps/$n ]; then echo "== $n: done already"; return; fi
  echo "== $n"; "$@"; touch $B/stamps/$n
}
nativebuild() { LD_LIBRARY_PATH=$B/build/Ninja-Build/swift-freebsd-x86_64/lib/swift/freebsd/x86_64 ninja -C $B/b3-swift swift-frontend; }
[ -n "$1" ] && for s in $(ls $B/stamps); do [ "$s" \< "$1" ] || rm -f $B/stamps/$s; done
cd $B
step 01-sources   sh $here/prepare-sources.sh
step 02-stdlib    sh $here/build-stdlib.sh                # amd64 compiler and stdlib, plus the aarch64 stdlib (~15 min)
step 03-sdk       sh $here/assemble-sdk.sh $B
step 04-libraries sh $here/build-libraries.sh             # libxml2, curl, dispatch overlay, Foundation, Testing, XCTest
step 05-packages  sh $here/fetch-packages.sh              # aarch64 pkgs: libuuid, sqlite3 (and the Otorongo libraries)
step 06-llvm      sh $here/build-llvm.sh                  # clang and lld for aarch64
step 07-configure sh $here/build-swift-compiler.sh
step 08-compiler  nativebuild
step 09-driver    sh $here/build-driver.sh
step 10-package   sh -c "sh $here/assemble-toolchain.sh && mv $B/toolchain-aarch64.tar $B/swift-aarch64-freebsd15.2.tar && sha256 $B/swift-aarch64-freebsd15.2.tar > $B/swift-aarch64-freebsd15.2.tar.sha256"
cat $B/swift-aarch64-freebsd15.2.tar.sha256
echo "next: smoke-guest.sh in an aarch64 AbyssBSD guest (see docs/SWIFT-AARCH64.md)"
