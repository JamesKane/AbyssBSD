#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# PHASE1 P1.7: does a kit built with library evolution work as an installed
# library on this system?
#
#  1. Build CoreGraphics as a shared library with -enable-library-evolution,
#     emitting only a .swiftinterface (no .swiftmodule), into a .framework-
#     shaped directory.
#  2. Build a client against the .swiftinterface alone, and run it.
#  3. Rebuild only the library with a different private stored layout for
#     CGContext (-D OTO_LAYOUT_PROBE), and run the *old* client binary again.
#
# Usage: tools/check-library-evolution.sh [workdir]
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
# /var/tmp, not /tmp: that is memory on the Linux development box.
W=${1:-$(mktemp -d "${TMPDIR:-/var/tmp}/oto-abi.XXXXXX")}
PKG=$ROOT/Packages/otorongo-coregraphics
FW=$W/CoreGraphics.framework/Versions/A
mkdir -p "$FW/Modules" "$W/obj" "$W/client"
SWIFTC=${SWIFTC:-swiftc}
CAIRO_CFLAGS=$(pkg-config --cflags cairo)
CAIRO_LIBS=$(pkg-config --libs cairo)

# Private C modules: visible to the library build only.
CC=${CC:-cc}
$CC -c -O2 -fPIC -I"$PKG/Sources/CGBackend/include" "$PKG/Sources/CGBackend/cg_backend.c" -o "$W/obj/cg_backend.o"
$CC -c -O2 -fPIC $(pkg-config --cflags libjpeg) -I"$PKG/Sources/CGJPEG/include" "$PKG/Sources/CGJPEG/cg_jpeg.c" -o "$W/obj/cg_jpeg.o"

build_lib() {   # $1: extra swiftc flags
    # shellcheck disable=SC2086
    $SWIFTC -module-name CoreGraphics -parse-as-library -O -swift-version 6 -suppress-warnings \
        -enable-library-evolution -emit-library -o "$FW/libCoreGraphics.so" \
        -emit-module-interface-path "$FW/Modules/CoreGraphics.swiftinterface" \
        -emit-module-path "$W/obj/CoreGraphics.swiftmodule" \
        -I "$PKG/Sources/CCairo" -I "$PKG/Sources/CGBackend/include" \
        $(for f in $CAIRO_CFLAGS; do printf -- '-Xcc %s ' "$f"; done) \
        $1 "$PKG"/Sources/CoreGraphics/*.swift "$W/obj/cg_backend.o" "$W/obj/cg_jpeg.o" \
        $(for f in $CAIRO_LIBS; do printf -- '-Xlinker %s ' "$f"; done) -Xlinker -lm -Xlinker -ljpeg
    rm -f "$W/obj/CoreGraphics.swiftmodule"   # clients must use the interface
}

# SwiftPM generates CGBackend's module map; outside SwiftPM give it one.
printf 'module CGBackend {\n    header "%s"\n    export *\n}\n' "$PKG/Sources/CGBackend/include/cg_backend.h" > "$W/obj/module.modulemap"

echo "== 1. library (interface only)"
printf 'module CGJPEG {\n    header "%s"\n    export *\n}\n' "$PKG/Sources/CGJPEG/include/cg_jpeg.h" > "$W/obj/jpeg.modulemap"
MM=$W/obj/module.modulemap
MM="$MM -Xcc -fmodule-map-file=$W/obj/jpeg.modulemap"
build_lib "-Xcc -fmodule-map-file=$MM"
test -f "$FW/Modules/CoreGraphics.swiftinterface"

cat > "$W/client/main.swift" <<'SWIFT'
import CoreGraphics
let space = CGColorSpace(name: CGColorSpace.sRGB)!
let c = CGContext(data: nil, width: 8, height: 8, bitsPerComponent: 8, bytesPerRow: 0, space: space,
                  bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
c.setFillColor(red: 0, green: 0, blue: 1, alpha: 1)
c.fill(CGRect(x: 0, y: 0, width: 8, height: 8))
let p = c.data!.load(as: UInt32.self)
let t = CGAffineTransform(translationX: 2, y: 3).scaledBy(x: 2, y: 2)
print(p == 0xFF0000FF && CGPoint(x: 1, y: 1).applying(t) == CGPoint(x: 4, y: 5) ? "client: ok" : "client: WRONG \(String(p, radix: 16))")
SWIFT

echo "== 2. client against the interface alone"
$SWIFTC -O -swift-version 6 -I "$FW/Modules" -L "$FW" -lCoreGraphics -Xlinker -rpath -Xlinker "$FW" \
    "$W/client/main.swift" -o "$W/client/client"
"$W/client/client"

echo "== 3. library rebuilt with a different private layout; old client unchanged"
build_lib "-Xcc -fmodule-map-file=$MM -D OTO_LAYOUT_PROBE"
"$W/client/client"
echo "library evolution: ok ($W)"
