#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Build amd64's libdispatch with 0002-libdispatch-freebsd-timers.patch. amd64's Swift is FreeBSD's lang/swift6, whose
# libdispatch spins while a timer on the uptime or monotonic clock is pending (docs/SWIFT-AARCH64.md, step 5). Only the C
# library is replaced: libswiftDispatch and the rest stay the package's.
#   build-dispatch-amd64.sh       Output: $B/dispatch-amd64/libdispatch.so (needs prepare-sources.sh's checkout)
set -e
. "$(dirname "$0")/env.sh"
src=$B/swift-corelibs-libdispatch
bld=$B/dispatch-amd64
sys=/usr/local/swift6/usr/local/lib/swift/freebsd/libdispatch.so
grep -q "absolute is wall-clock time" "$src/src/event/event_kevent.c" || { echo "$src is not patched (prepare-sources.sh)"; exit 1; }
cmake -S "$src" -B "$bld" -G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_C_COMPILER=clang -DCMAKE_CXX_COMPILER=clang++ \
  -DBUILD_SHARED_LIBS=YES -DENABLE_SWIFT=OFF -DBUILD_TESTING=OFF -DCMAKE_BUILD_WITH_INSTALL_RPATH=ON \
  '-DCMAKE_INSTALL_RPATH=$ORIGIN' > "$bld.cfg.log" 2>&1 || { tail -20 "$bld.cfg.log"; exit 1; }
ninja -C "$bld" dispatch > "$bld.log" 2>&1 || { grep -m6 error "$bld.log"; exit 1; }
lib=$(find "$bld" -name libdispatch.so -type f | head -1)
[ "$lib" = "$bld/libdispatch.so" ] || cp -p "$lib" "$bld/libdispatch.so"
# It takes the package's place, so it must define every symbol the package's does.
syms() { nm -D --defined-only "$1" | awk '{ print $NF }' | sort -u; }
syms "$sys" > "$bld/theirs"; syms "$bld/libdispatch.so" > "$bld/ours"
missing=$(comm -23 "$bld/theirs" "$bld/ours")
[ -z "$missing" ] || { echo "symbols the package's libdispatch has and ours lacks:"; echo "$missing"; exit 1; }
echo "dispatch-amd64 ok"
