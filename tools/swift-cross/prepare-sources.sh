#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Fetch the exact source revisions in sources.lock into $B (default ~/swift-build), apply our changes to them, and
# make the aarch64 sysroot from the FreeBSD 15.2 base.txz (checked against base.sha256). Safe to run again.
set -e
here=$(cd "$(dirname "$0")" && pwd)
B=${B:-$HOME/swift-build}
mkdir -p $B/bin $B/dl; cd $B
[ -e bin/python3 ] || ln -s "$(command -v python3.12 || command -v python3)" bin/python3
grep -v '^#' $here/sources.lock | while read name url rev ref; do
  if [ ! -d "$name/.git" ]; then
    mkdir -p "$name"; git -C "$name" init -q; git -C "$name" remote add origin "$url"
    # A commit that no branch tip names cannot be fetched by hash: the optional fourth column gives a tag to fetch.
    if [ -n "$ref" ]; then want=refs/tags/$ref; else want=$rev; fi
    git -C "$name" fetch -q --depth 1 origin "$want"; git -C "$name" checkout -q FETCH_HEAD
  fi
  [ "$(git -C "$name" rev-parse HEAD)" = "$rev" ] || { echo "$name: not at $rev" >&2; exit 1; }
done
# Our changes to the Swift tree (cross-architecture FreeBSD SDK) and the wchar.h workaround for clang 21 with libc++.
if git -C swift apply --check -R $here/0001-freebsd-cross-arch.patch 2>/dev/null; then :; else git -C swift apply $here/0001-freebsd-cross-arch.patch; fi
# libdispatch armed its uptime and monotonic timers with NOTE_ABSTIME, which FreeBSD reads as wall-clock time: every
# pending timer fired at once and was re-armed in a loop, a whole core per process with one pending (2026-12-20).
d=swift-corelibs-libdispatch
if git -C $d apply --check -R $here/0002-libdispatch-freebsd-timers.patch 2>/dev/null; then :; else git -C $d apply $here/0002-libdispatch-freebsd-timers.patch; fi
cp $here/extra-swift-wchar.h extra-swift-wchar.h
cp $here/extra-swift-wchar.h llvm-project/llvm/include/wchar.h
cp $here/extra-swift-wchar.h swift/stdlib/public/SwiftShims/swift/shims/wchar.h
# The sysroot.
if [ ! -d sysroot-aarch64/usr/include ]; then
  [ -e dl/base.txz ] || fetch -o dl/base.txz https://download.freebsd.org/releases/arm64/aarch64/15.2-RELEASE/base.txz
  (cd dl && sha256 -c "$(cut -d' ' -f1 $here/base.sha256)" base.txz >/dev/null) || { echo "base.txz checksum mismatch" >&2; exit 1; }
  mkdir -p sysroot-aarch64 && tar -xf dl/base.txz -C sysroot-aarch64 ./lib ./usr/lib ./usr/include ./libexec
fi
echo "sources ready"
