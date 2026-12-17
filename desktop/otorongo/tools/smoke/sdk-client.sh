#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# A client built against the staged SDK (devel/otorongo-devel): `import AppKit` and an @Responder class, compiled from the
# .swiftinterface files alone (the SDK must hold no .swiftmodule), linked against libAppKit.a, and run.
#
#   tools/smoke/sdk-client.sh SDKDIR      SDKDIR is DESTDIR/PREFIX/lib/otorongo/sdk (tools/stage-sdk.sh)
set -eu
S=${1:?usage: sdk-client.sh SDKDIR}
[ -d "$S/Modules" ] || { echo "sdk-client: $S/Modules is missing" >&2; exit 1; }
[ -z "$(find "$S" -name '*.swiftmodule' | head -1)" ] || { echo "sdk-client: the SDK holds a .swiftmodule" >&2; exit 1; }
W=${TMPDIR:-/var/tmp}/oto-sdk-client.$$; mkdir -p "$W"; trap 'rm -rf "$W"' EXIT
cat >"$W/App.swift" <<'EOS'
import AppKit
@MainActor final class D: NSObject, NSApplicationDelegate {
    @IBAction func hello(_ sender: Any?) {}
}
@MainActor func go() {
    let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 10, height: 10), styleMask: [.titled], backing: .buffered, defer: true)
    print("sdk-client: ok", w.title.count)
}
go()
EOS
L="cairo freetype2 harfbuzz fontconfig libjpeg xkbcommon wayland-client"
# -Xcc for the include directories only: pkg-config's other flags (-pthread) are not swiftc's.
CC=$(for f in $(pkg-config --cflags-only-I $L); do printf -- '-Xcc %s ' "$f"; done)
# shellcheck disable=SC2086
swiftc -swift-version 6 -module-cache-path "$W/mc" -I "$S/Modules" -I "$S/include" $CC \
    -load-plugin-executable "$S/plugins/AppKitMacros#AppKitMacros" "$W/App.swift" -L "$S/lib" -lAppKit \
    $(pkg-config --libs-only-l --libs-only-L $L) -lm $( [ "$(uname -s)" = FreeBSD ] && echo -lepoll-shim ) -o "$W/app"
XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR:-$W} "$W/app" 2>&1 | grep -a "sdk-client: ok"
