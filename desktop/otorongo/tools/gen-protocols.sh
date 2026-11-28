#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# Regenerate the WindowServer's Wayland protocol code from Protocols/.
#
#   tools/gen-protocols.sh
#
# Protocols/upstream/ holds XML copied from wayland-protocols (the version in
# tools/ci/packages.lock), Protocols/wlr/ from wlr-protocols, and Protocols/
# itself Otorongo's own (MIT). All of it is permissively licensed
# (LICENSES.md). The output is committed, so builds need no wayland-scanner.
#
# Protocols/wlr and Otorongo's own: a server header in CWlroots/include
# (wlroots' headers include these by name; the WindowServer's own protocols
# need them). Protocols/upstream: client code for the WindowServer's test
# client (CWaylandTestClient), which speaks them as an application would.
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

for xml in "$ROOT"/Protocols/upstream/*.xml; do
    [ -f "$xml" ] || continue
    name=$(basename "$xml" .xml)
    wayland-scanner client-header "$xml" "$CLIENT/include/$name-client-protocol.h"
    wayland-scanner private-code "$xml" "$CLIENT/$name-protocol.c"
    echo "gen-protocols: $name (test client)"
done
