#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# PHASE5 T7: Activity Monitor and Preview run in a real (headless) session
# and, left alone for a while, stay up and use next to no CPU (the FreeBSD
# toolchain's run-loop waits and timers have spun a core before). Preview is
# opened on a small GIF; Activity Monitor samples every 20 s.
#
#   tools/smoke/activitymonitor.sh [tree]   (build the apps, windowserver, shell, services first)
set -u
WT=${1:-$(cd "$(dirname "$0")/../.." && pwd)}
. "$WT/tools/smoke/lib-products.sh"
R=${OTO_SMOKE_DIR:-/var/tmp/oto-am-$$}; H=$R/home
rm -rf "$R"; mkdir -p "$H" "$R/agents"; chmod 700 "$R"
B=$WT/Packages
LW=$(oto_product otorongo-shell loginwindow)
WS=$(oto_product otorongo-windowserver WindowServer)
BS=$(oto_product otorongo-services bootstrapd)
AM=$(oto_product otorongo-apps ActivityMonitor)
PV=$(oto_product otorongo-apps Preview)
# An 8 x 6 GIF (the one the decoder tests use).
printf '%s' 'R0lGODlhCAAGAPUAAAAAACAAFAAoFCAoKEAAKGAAPEAoPABQKCBQPAB4PGAoUCB4UEBQUGBQZEB4ZGB4eIAAUKAAZIAoZKAoeMAAeIBQeACgUCCgZECgeADIZCDIeOAAjMAojOAooKBQjIB4jKB4oMBQoOBQtMB4tOB4yGCgjEDIjGDIoICgoKCgtIDItMCgyOCg3KDIyMDI3ODI8AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAACH5BAAAAAAALAAAAAAIAAYAAAYsQECAUIBEKBvBwKCQTDidA4LRqHhCosTC8fiARiTLBVNCpVasjMZ0UrVcryAAOw==' | base64 -d >"$R/p.gif" 2>/dev/null
env -i HOME=$H PATH=/usr/local/bin:/usr/bin:/bin XDG_RUNTIME_DIR=$R \
    "$LW" --autologin --headless --windowserver "$WS" --bootstrapd "$BS" --agents "$R/agents" >"$R/lw.log" 2>&1 &
lw=$!
i=0; while [ $i -lt 50 ] && ! [ -S "$R/otorongo/wayland-0" ]; do sleep 0.2; i=$((i + 1)); done
[ -S "$R/otorongo/wayland-0" ] || { echo "no display"; cat "$R/lw.log"; kill $lw 2>/dev/null; exit 1; }
sleep 1
run() { env -i HOME=$H PATH=/usr/local/bin:/usr/bin:/bin XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY=$R/otorongo/wayland-0 "$@" >>"$R/apps.log" 2>&1 & echo $!; }
am=$(run "$AM"); pv=$(run "$PV" "$R/p.gif")
ok=1
sleep 2
cpu() { ps -o cputime= -p "$1" 2>/dev/null | tr -d ' '; }
secs() { echo "$1" | awk -F'[:.]' '{ if (NF==3) print $1*60+$2; else print $1*3600+$2*60+$3 }'; }
a0=$(secs "$(cpu $am)"); p0=$(secs "$(cpu $pv)")
sleep 6
for p in $am $pv; do kill -0 $p 2>/dev/null || { echo "process $p died"; ok=0; }; done
a1=$(secs "$(cpu $am)"); p1=$(secs "$(cpu $pv)")
# Over six seconds of waiting, more than two of CPU in either is a spinning loop.
[ $((a1 - a0)) -le 2 ] || { echo "Activity Monitor used $((a1 - a0)) s of CPU in 6 s"; ok=0; }
[ $((p1 - p0)) -le 2 ] || { echo "Preview used $((p1 - p0)) s of CPU in 6 s"; ok=0; }
kill $am $pv 2>/dev/null
kill $lw 2>/dev/null; wait $lw 2>/dev/null
if [ $ok = 1 ]; then echo "activitymonitor: ok"; exit 0; fi
echo "activitymonitor: failed"; tail -8 "$R/lw.log" "$R/apps.log" 2>/dev/null; exit 1
