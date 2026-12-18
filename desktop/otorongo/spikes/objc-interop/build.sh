#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Reproduce Phase 0 spike (c): build the AppKit slice natively (Linux/FreeBSD)
# and for Apple triples with ObjC interop, using only open-source parts:
#   - the host Swift compiler (swiftly 6.3.1 on Linux);
#   - the swift.org macOS toolchain package (Apache-2.0), used ONLY as data:
#     its usr/lib/swift/macosx stdlib modules and libswiftCore.dylib;
#   - this directory's clean-room sdk/ headers and overlay/.
# Nothing produced here can run on this host; the evidence is static.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
CACHE=${OTO_SPIKE_CACHE:-$HOME/.cache/otorongo/spike-objc}
OUT=${OTO_SPIKE_OUT:-$CACHE/out}
PKG_URL=https://download.swift.org/swift-6.3.1-release/xcode/swift-6.3.1-RELEASE/swift-6.3.1-RELEASE-osx.pkg
PKG_SHA256=6e31d6696e7a2819f3effa7ccbbca721a45c9e300ae5f5200cb4da8ced2f82c8
TC=$CACHE/macos-toolchain
mkdir -p "$CACHE" "$OUT"

SWIFTC=${SWIFTC:-swiftc}                       # must be 6.3.1 to load the 6.3.1 macOS stdlib modules
CLANG=${CLANG:-$(dirname "$(command -v "$SWIFTC")")/clang}
LD64=${LD64:-/usr/bin/ld64.lld}                # an lld built with Mach-O/macOS support (Fedora lld 22 works;
                                               # the lld shipped in the swiftly 6.3.1 toolchain refuses macOS)
SDK=$HERE/sdk
SW=$TC/usr/lib/swift/macosx

# Run a compile, hiding only the toolchain's SDKSettings noise. Its own exit
# status is the result: `cmd | grep -v ... || true` hid every failed compile,
# which then showed up as a puzzling link error or as stale cached output.
quiet() {
  log=$(mktemp)
  rc=0
  "$@" >"$log" 2>&1 || rc=$?
  grep -v SDKSettings "$log" || true
  rm -f "$log"
  return $rc
}

# 1. Fetch and unpack the macOS stdlib (data only; nothing in it is executed).
if [ ! -f "$SW/libswiftCore.dylib" ]; then
  [ -f "$CACHE/osx.pkg" ] || curl -sSfL -o "$CACHE/osx.pkg" "$PKG_URL"
  echo "$PKG_SHA256  $CACHE/osx.pkg" | sha256sum -c -
  rm -rf "$CACHE/x" && mkdir -p "$CACHE/x" "$TC"
  (cd "$CACHE/x" && 7z x -y ../osx.pkg 'swift-6.3.1-RELEASE-osx-package.pkg/Payload' >/dev/null)
  (cd "$TC" && zcat "$CACHE/x/swift-6.3.1-RELEASE-osx-package.pkg/Payload" \
     | cpio -idm --quiet './usr/lib/swift/macosx/*' './usr/lib/swift/shims/*')
  find "$TC" -name '._*' -delete
fi

# 2. Native build (no ObjC interop): run it.
mkdir -p "$OUT/native"
"$SWIFTC" -swift-version 6 -I "$HERE/Sources/AppKitTypes" \
  "$HERE/Sources/AppKitSlice.swift" "$HERE/native/NativeRuntime.swift" "$HERE/native/main.swift" \
  -o "$OUT/native/slice"
"$OUT/native/slice"

# 3. Apple triples with ObjC interop (option A), and option B.
for ARCH in x86_64 arm64; do
  T=$ARCH-apple-macosx13.0; O=$OUT/$ARCH; mkdir -p "$O"
  SWFLAGS="-swift-version 6 -target $T -resource-dir $TC/usr/lib/swift -sdk $SDK -I $O -parse-as-library"
  # 3a. our clean-room ObjectiveC overlay
  quiet "$SWIFTC" $SWFLAGS -module-name ObjectiveC -emit-module -emit-module-path "$O/ObjectiveC.swiftmodule" \
    -c "$HERE/overlay/ObjectiveC.swift" -o "$O/ObjectiveC.o"
  # 3b. the slice, same source as native, with -DOTO_OBJC
  quiet "$SWIFTC" $SWFLAGS -I "$HERE/Sources/AppKitTypes" -D OTO_OBJC \
    -Xfrontend -disable-objc-attr-requires-foundation-module \
    -module-name AppKitSlice -emit-module -emit-module-path "$O/AppKitSlice.swiftmodule" \
    -emit-objc-header-path "$O/AppKitSlice-Swift.h" \
    -c "$HERE/Sources/AppKitSlice.swift" -o "$O/AppKitSlice.o"
  "$LD64" -dylib -arch "$ARCH" -platform_version macos 13.0 13.0 -install_name @rpath/libAppKitSlice.dylib \
    -o "$O/libAppKitSlice.dylib" "$O/AppKitSlice.o" "$O/ObjectiveC.o" \
    "$SW/libswiftCore.dylib" "$SW/libswift_Concurrency.dylib" "$SDK/usr/lib/libobjc.tbd" "$SDK/usr/lib/libSystem.tbd"
  # 3c. a Mach-O ObjC client
  quiet "$CLANG" -target "$T" -isysroot "$SDK" -fobjc-arc -fobjc-runtime=macosx-13.0 -fmodules \
    -c "$HERE/caller/caller.m" -o "$O/caller.o"
  "$LD64" -execute -arch "$ARCH" -platform_version macos 13.0 13.0 -rpath @executable_path \
    -o "$O/caller" "$O/caller.o" "$O/libAppKitSlice.dylib" "$SDK/usr/lib/libobjc.tbd" "$SDK/usr/lib/libSystem.tbd"
  # 3d. option B: C-ABI facade, no ObjC declarations
  quiet "$SWIFTC" $SWFLAGS -module-name FacadeB -c "$HERE/optionb/Facade.swift" -o "$O/FacadeB.o"
  "$LD64" -dylib -arch "$ARCH" -platform_version macos 13.0 13.0 -install_name @rpath/libFacadeB.dylib \
    -o "$O/libFacadeB.dylib" "$O/FacadeB.o" "$SW/libswiftCore.dylib" "$SDK/usr/lib/libobjc.tbd" "$SDK/usr/lib/libSystem.tbd"
  quiet "$CLANG" -target "$T" -isysroot "$SDK" -ffreestanding -c "$HERE/optionb/facade.c" -o "$O/facade.o"
  "$LD64" -execute -arch "$ARCH" -platform_version macos 13.0 13.0 -rpath @executable_path \
    -o "$O/facade" "$O/facade.o" "$O/libFacadeB.dylib" "$SDK/usr/lib/libSystem.tbd"
  echo "== $ARCH"; file "$O/libAppKitSlice.dylib" "$O/caller" "$O/libFacadeB.dylib" "$O/facade" | sed "s|$O/||"
done

# 4. Evidence (static; nothing here runs on this host).
"$HERE/evidence.sh" "$OUT"
