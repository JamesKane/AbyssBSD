#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# Stage the SDK (the devel/otorongo-devel port, PHASE7 P7.0b) into DESTDIR from builds already made:
#
#   tools/stage-sdk.sh [-c debug|release] [-p PREFIX] DESTDIR
#
# Needs tools/build-sdk.sh (AppKit built with library evolution in Packages/otorongo-appkit/.build-sdk, and otorongo-bundle). Layout under DESTDIR/PREFIX (default /usr/local):
#   bin/otorongo-bundle                the bundling tool (its resource bundle comes from the runtime package's bin/)
#   lib/otorongo/sdk/Modules/*.swiftinterface   the kits' Swift modules as interfaces: any Swift 6 compiler builds them on use
#   lib/otorongo/sdk/lib/libAppKit.a         AppKit and every kit below it, objects of the C targets included
#   lib/otorongo/sdk/include/          one module.modulemap and the headers of the C modules the kits import
#   lib/otorongo/sdk/plugins/AppKitMacros    the macro plugin (@Responder), for -load-plugin-executable
#   share/doc/otorongo-devel/SDK.md    how to compile and link against it
# and DESTDIR/pkg-plist, the files relative to PREFIX.
#
# The objects in libAppKit.a come from the same build, so they match the interfaces; a client compiles the interfaces
# with its own compiler (the module cache goes under its build directory).
set -eu
CONFIG=debug PREFIX=/usr/local
while getopts c:p: o; do case $o in c) CONFIG=$OPTARG;; p) PREFIX=$OPTARG;; *) exit 2;; esac; done
shift $((OPTIND - 1))
[ $# -eq 1 ] || { echo "usage: stage-sdk.sh [-c debug|release] [-p PREFIX] DESTDIR" >&2; exit 2; }
DEST=$1
HERE=$(cd "$(dirname "$0")/.." && pwd)
P=$HERE/Packages
B=$P/otorongo-appkit/.build-sdk/$CONFIG
ROOT=$DEST$PREFIX
SDK=$ROOT/lib/otorongo/sdk
die() { echo "stage-sdk: $*" >&2; exit 1; }
[ -f "$B/libAppKit.a" ] || die "$B/libAppKit.a is not built (tools/build-sdk.sh -c $CONFIG)"
[ -x "$P/otorongo-devtools/.build/$CONFIG/otorongo-bundle" ] || die "otorongo-bundle is not built"

rm -rf "$DEST"
mkdir -p "$ROOT/bin" "$SDK/Modules" "$SDK/lib" "$SDK/include" "$SDK/plugins" "$ROOT/share/doc/otorongo-devel"
install -m 755 "$P/otorongo-devtools/.build/$CONFIG/otorongo-bundle" "$ROOT/bin/otorongo-bundle"
install -m 644 "$B/libAppKit.a" "$SDK/lib/libAppKit.a"
if [ -x "$B/AppKitMacros-tool" ]; then plugin=$B/AppKitMacros-tool; else plugin=$B/AppKitMacros; fi
install -m 755 "$plugin" "$SDK/plugins/AppKitMacros"

# The kits' Swift modules are the objects in libAppKit.a that have a .swiftinterface in Modules/; the rest are C targets.
MAP=$SDK/include/module.modulemap
printf '// SPDX-License-Identifier: BSD-2-Clause\n// The C modules the kits import (tools/stage-sdk.sh); paths are relative to this file.\n' >"$MAP"
for d in "$B"/*.build; do
    m=${d##*/}; m=${m%.build}
    case $m in *Tests|*-tool|wc-runloop-probe|wc_runloop_probe|AppKitMacros) continue;; esac
    if [ -f "$B/Modules/$m.swiftinterface" ]; then
        cp "$B/Modules/$m.swiftinterface" "$SDK/Modules/$m.swiftinterface"
        continue
    fi
    inc=$(ls -d "$P"/otorongo-*/Sources/"$m"/include 2>/dev/null | head -1) || true
    # A target with neither is an executable or tool of the package (the build covers all of it): not part of the SDK.
    [ -n "$inc" ] || continue
    mkdir -p "$SDK/include/$m"
    cp "$inc"/* "$SDK/include/$m/"
    if [ -f "$inc/$m.h" ]; then
        printf 'module %s {\n    umbrella header "%s/%s.h"\n    export *\n}\n' "$m" "$m" "$m" >>"$MAP"
    else
        printf 'module %s {\n    umbrella "%s"\n    export *\n}\n' "$m" "$m" >>"$MAP"
    fi
done
# System libraries (pkg-config ones): their module maps and shim headers, header paths made relative to the one map.
for dir in "$P"/otorongo-platform "$P"/otorongo-ipc "$P"/otorongo-coregraphics "$P"/otorongo-text "$P"/otorongo-appearance "$P"/otorongo-appkit; do
    for mm in "$dir"/Sources/*/module.modulemap; do
        [ -f "$mm" ] || continue
        m=$(basename "$(dirname "$mm")")
        mkdir -p "$SDK/include/$m"
        cp "$(dirname "$mm")/shim.h" "$SDK/include/$m/shim.h"
        grep -v '^//' "$mm" | sed "s|header \"shim.h\"|header \"$m/shim.h\"|" >>"$MAP"
    done
done

cat >"$ROOT/share/doc/otorongo-devel/SDK.md" <<EOF
<!-- SPDX-License-Identifier: BSD-2-Clause -->
# Compiling against the Otorongo SDK

    SDK=$PREFIX/lib/otorongo/sdk
    swiftc -I \$SDK/Modules -I \$SDK/include \\
        \$(pkg-config --cflags-only-I cairo freetype2 harfbuzz fontconfig libjpeg xkbcommon wayland-client) \\
        -load-plugin-executable \$SDK/plugins/AppKitMacros#AppKitMacros \\
        MyApp.swift -L \$SDK/lib -lAppKit \\
        \$(pkg-config --libs cairo freetype2 harfbuzz fontconfig libjpeg xkbcommon wayland-client) -lepoll-shim

Then \`otorongo-bundle --executable MyApp --name MyApp --identifier org.example.myapp --output .\` makes MyApp.app.
The modules are .swiftinterface files: any Swift 6 compiler compiles them on first use (add -module-cache-path DIR to keep the cache).
EOF

(cd "$ROOT" && find . \( -type f -o -type l \) | sed 's|^\./||' | sort) >"$DEST/pkg-plist"
echo "staged $(wc -l <"$DEST/pkg-plist") files into $ROOT"
