#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# Regenerate the WindowServer's Wayland protocol code from Protocols/.
#
#   tools/gen-protocols.sh
#
# Protocols/upstream/ holds XML copied from wayland-protocols (the version in
# tools/ci/packages.lock), Protocols/wlr/ from wlr-protocols, and Protocols/
# itself Otorongo's own (MIT; gtk-shell1.xml is BSD-2-Clause, our own
# description of GTK's interface, ADR-0002). All of it is permissively licensed
# (LICENSES.md). The output is committed, so builds need no wayland-scanner.
#
# - Protocols/wlr and Otorongo's own (Protocols/*.xml): a server header in
#   CWlroots/include. wlroots' headers include these by name, and the
#   WindowServer's own protocols need them. Otorongo's own also get their
#   interface tables (private code) in CWlroots, which serves them.
# - Protocols/upstream and Protocols/wlr: client code for the in-process
#   test client the compositor tests drive (CWaylandTestClient). wlroots
#   keeps its own copies of these tables hidden, so the client carries its
#   own. Otorongo's own get a client header there too; their tables are
#   CWlroots's, linked into the same test.
# - Protocols/clients (copied from wayland-protocols 1.50 and wlroots' tree;
#   MIT): client code for the C test clients (COtoTestProtocols:
#   oto-present and friends).
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT=$ROOT/Packages/otorongo-windowserver/Sources/CWlroots/include
CLIENT=$ROOT/Packages/otorongo-windowserver/Sources/CWaylandTestClient
command -v wayland-scanner >/dev/null || { echo "gen-protocols: wayland-scanner not found" >&2; exit 1; }

for xml in "$ROOT"/Protocols/wlr/*.xml "$ROOT"/Protocols/*.xml; do
    [ -f "$xml" ] || continue
    name=$(basename "$xml" .xml)
    wayland-scanner server-header "$xml" "$OUT/$name-protocol.h"
    echo "gen-protocols: $name (server)"
done

for xml in "$ROOT"/Protocols/*.xml; do
    [ -f "$xml" ] || continue
    name=$(basename "$xml" .xml)
    wayland-scanner private-code "$xml" "$OUT/../$name-protocol.c"
    wayland-scanner client-header "$xml" "$CLIENT/include/$name-client-protocol.h"
    echo "gen-protocols: $name (tables, test client header)"
done

for xml in "$ROOT"/Protocols/upstream/*.xml "$ROOT"/Protocols/wlr/*.xml; do
    [ -f "$xml" ] || continue
    name=$(basename "$xml" .xml)
    wayland-scanner client-header "$xml" "$CLIENT/include/$name-client-protocol.h"
    wayland-scanner private-code "$xml" "$CLIENT/$name-protocol.c"
    echo "gen-protocols: $name (test client)"
done

COUT=$ROOT/Packages/otorongo-windowserver/Sources/COtoTestProtocols
mkdir -p "$COUT/include"
for xml in "$ROOT"/Protocols/clients/*.xml; do
    [ -f "$xml" ] || continue
    name=$(basename "$xml" .xml)
    wayland-scanner client-header "$xml" "$COUT/include/$name-client-protocol.h"
    wayland-scanner private-code "$xml" "$COUT/$name-protocol.c"
    echo "gen-protocols: $name (client)"
done

# The pasteboard service's Wayland client (pbs, PHASE4 S4.2).
SOUT=$ROOT/Packages/otorongo-services/Sources/CPasteboardWayland
mkdir -p "$SOUT/include"
xml=$ROOT/Protocols/upstream/ext-data-control-v1.xml
wayland-scanner client-header "$xml" "$SOUT/include/ext-data-control-v1-client-protocol.h"
wayland-scanner private-code "$xml" "$SOUT/ext-data-control-v1-protocol.c"
echo "gen-protocols: ext-data-control-v1 (pbs client)"

# AppKit's Wayland client (WaylandClient, PHASE3 P3.1): client code for the
# upstream protocols it speaks, from Protocols/upstream, plus
# Protocols/appkit (copied from wayland-protocols 1.50; MIT), which only
# AppKit's client uses.
AOUT=$ROOT/Packages/otorongo-appkit/Sources/CWaylandProtocols
mkdir -p "$AOUT/include"
for xml in "$ROOT"/Protocols/upstream/xdg-shell.xml "$ROOT"/Protocols/upstream/xdg-decoration-unstable-v1.xml \
           "$ROOT"/Protocols/upstream/xdg-activation-v1.xml "$ROOT"/Protocols/upstream/text-input-unstable-v3.xml "$ROOT"/Protocols/appkit/*.xml \
           "$ROOT"/Protocols/otorongo-menu-v1.xml "$ROOT"/Protocols/otorongo-application-v1.xml \
           "$ROOT"/Protocols/otorongo-shell-v1.xml "$ROOT"/Protocols/otorongo-workspace-v1.xml "$ROOT"/Protocols/otorongo-window-v1.xml \
           "$ROOT"/Protocols/wlr/wlr-layer-shell-unstable-v1.xml "$ROOT"/Protocols/upstream/ext-session-lock-v1.xml \
           "$ROOT"/Protocols/wlr/wlr-foreign-toplevel-management-unstable-v1.xml; do
    [ -f "$xml" ] || continue
    name=$(basename "$xml" .xml)
    wayland-scanner client-header "$xml" "$AOUT/include/$name-client-protocol.h"
    wayland-scanner private-code "$xml" "$AOUT/$name-protocol.c"
    echo "gen-protocols: $name (AppKit client)"
done
