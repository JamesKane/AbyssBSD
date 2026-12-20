#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# PHASE6 P6.0d: opt-in XWayland in a real (headless) WindowServer with a real X client.
#   on:  an X client (xmessage) opens a window with the Aqua frame; clicking its minimise light puts it away;
#   off: no Xwayland process, no X socket, no DISPLAY file, nothing in the log.
# Needs Xwayland and xmessage; says "skipped" without them. Not a unit test (it starts an X server).
#
#   tools/smoke/xwayland.sh [tree]   (build otorongo-windowserver first)
set -u
WT=${1:-$(cd "$(dirname "$0")/../.." && pwd)}
. "$WT/tools/smoke/lib-products.sh"
WS=$(oto_product otorongo-windowserver WindowServer); VP=$(oto_product otorongo-windowserver oto-vpointer)
command -v Xwayland >/dev/null 2>&1 && command -v xmessage >/dev/null 2>&1 || { echo "xwayland: skipped (no Xwayland or xmessage)"; exit 0; }
R=${OTO_SMOKE_DIR:-/var/tmp/oto-xw-$$}   # a short path: socket paths hold about 100 bytes
mkdir -p "$R" && chmod 700 "$R"
ok=1
W=1024; H=768
# The RGB of pixel (x, y) of the PPM capture, as hex.
px() { f=$1; size=$(wc -c <"$f"); off=$((size - W * H * 3 + (($3 * W + $2) * 3))); dd if="$f" bs=1 skip=$off count=3 2>/dev/null | od -An -tx1 | tr -d ' \n'; }
socks() { ls /tmp/.X11-unix 2>/dev/null | tr '\n' ' '; }

run() { # name, extra env, the x of the traffic light to click (0: none)
    name=$1; envs=$2; click=$3
    env XDG_RUNTIME_DIR=$R $envs "$WS" headless --socket "$R/$name.w" --frames $(oto_scale 380) --x-display-file "$R/$name.x" \
        --capture "$R/$name.ppm" >"$R/$name.out" 2>"$R/$name.err" &
    echo $! >"$R/$name.pid"
    sleep 1.5
    if [ -s "$R/$name.x" ]; then
        D=$(cat "$R/$name.x"); echo "$D" >"$R/$name.seen"
        env DISPLAY="$D" timeout $(oto_scale 12) xmessage -geometry 200x80+300+200 "hello from X" >"$R/$name.xm" 2>&1 &
        echo $! >"$R/$name.xpid"
    fi
    if [ "$click" != 0 ]; then
        sleep 2
        # A light of the first cascaded window: close at 35, minimise at 57.
        { printf 'm %s 41\np\nr\n' "$click"; sleep 0.3; } | env XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY="$R/$name.w" "$VP" $W $H >/dev/null 2>&1
    fi
    wait "$(cat "$R/$name.pid")"
    if [ -f "$R/$name.xpid" ]; then
        kill -0 "$(cat "$R/$name.xpid")" 2>/dev/null && : >"$R/$name.alive"
        kill "$(cat "$R/$name.xpid")" 2>/dev/null
    fi
    return 0
}

before=$(socks)
# On, a window left up.
run on "OTO_XWAYLAND=1" 0
grep -q "XWayland: window mapped" "$R/on.err" || { echo "on: no X window was mapped"; ok=0; }
grep -q "XWayland: DISPLAY=:" "$R/on.err" || { echo "on: no DISPLAY was announced"; ok=0; }
[ -s "$R/on.seen" ] || { echo "on: no DISPLAY was published while it ran"; ok=0; }
bg=$(px "$R/on.ppm" 600 500); bar=$(px "$R/on.ppm" 150 38); body=$(px "$R/on.ppm" 100 90)
[ "$bar" != "$bg" ] || { echo "on: nothing of a title bar at 150,38 ($bar)"; ok=0; }
[ "$body" != "$bg" ] || { echo "on: nothing of a window at 100,90 ($body)"; ok=0; }
# On, minimised by its light.
run min "OTO_XWAYLAND=1" 57
grep -q "XWayland: window minimised" "$R/min.err" || { echo "min: the minimise light did not minimise the X window"; ok=0; }
[ "$(px "$R/min.ppm" 150 38)" = "$(px "$R/min.ppm" 600 500)" ] || { echo "min: the window is still on screen"; ok=0; }
# On, closed by its light: the X client is asked to close and ends.
run close "OTO_XWAYLAND=1" 35
[ -e "$R/close.alive" ] && { echo "close: the X client is still running after its close light"; ok=0; }
# Off: nothing exists, even with an X display in the environment the server was started in.
run off "DISPLAY=:0" 0
[ -e "$R/off.x" ] || [ -e "$R/off.seen" ] && { echo "off: a DISPLAY was published"; ok=0; }
[ -e "$R/on.x" ] && { echo "on: the display file outlived the server"; ok=0; }
grep -qi "xwayland" "$R/off.err" && { echo "off: the log mentions XWayland"; ok=0; }
[ "$(socks)" = "$before" ] || { echo "off/on: an X socket was left ($before -> $(socks))"; ok=0; }
sleep 1
for n in on min close; do
    d=$(cat "$R/$n.seen" 2>/dev/null)
    [ -n "$d" ] && ps -eo args | grep -q "^[^ ]*Xwayland $d " && { echo "$n: its Xwayland ($d) is still running after the server ended"; ok=0; }
done
if [ $ok = 1 ]; then echo "xwayland: ok"; rm -rf "${R:?}"; exit 0; fi
echo "xwayland: failed ($R)"; for f in "$R"/*.err; do echo "-- $f"; tail -n 5 "$f"; done; exit 1
