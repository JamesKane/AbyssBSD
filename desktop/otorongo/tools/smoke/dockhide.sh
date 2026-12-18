#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# PHASE7 S7, the Dock's auto-hide, in a real headless session.
#
# The Dock starts with what the pane saved (autohide on, tile size 48, at the bottom): its trace says it holds
# no exclusive zone (`placement bottom zone 0`) and is `hidden`. A virtual pointer is moved to the bottom edge
# of the display: the Dock says `revealed`; moved away, and after the hide delay it says `hidden` again. Then
# the pane's change is posted through notifyd (oto-dockpost): hiding off brings the Dock in view and gives it
# its zone back (`zone 59`), hiding on again, and a move to the left edge ends with the Dock there, hidden,
# and the pointer at the left edge revealing it. No pixels are compared (the Dock shown is the Dock as it was).
#
#   tools/smoke/dockhide.sh [tree]   (build loginwindow, Dock, oto-dockpost, WindowServer, oto-vpointer,
#                                     bootstrapd, notifyd and lsd first)
#
# Each product is looked for in $OTO_BUILD/<package>, default Packages/<package>/.build/debug; with
# OTO_SCRATCH=DIR it is DIR/<package>-build/debug.
set -u
WT=${1:-$(cd "$(dirname "$0")/../.." && pwd)}
base=/run/user/$(id -u)/oto
[ -d "/run/user/$(id -u)" ] && mkdir -p "$base" || base=/var/tmp
R=${OTO_SMOKE_DIR:-$base/dh-$$}; H=$R/home
rm -rf "$R"; mkdir -p "$H/.config"; chmod 700 "$R"
bin() { # PACKAGE PRODUCT
    if [ -n "${OTO_SCRATCH:-}" ]; then echo "$OTO_SCRATCH/$1-build/debug/$2"; else echo "$WT/Packages/$1/.build/debug/$2"; fi
}
LW=$(bin otorongo-shell loginwindow)
DOCK=$(bin otorongo-shell Dock)
POST=$(bin otorongo-shell oto-dockpost)
WS=$(bin otorongo-windowserver WindowServer)
VP=$(bin otorongo-windowserver oto-vpointer)
BS=$(bin otorongo-services bootstrapd)
NOTIFYD=$(bin otorongo-services notifyd)
LSD=$(bin otorongo-services lsd)
for f in "$LW" "$DOCK" "$POST" "$WS" "$VP" "$BS" "$NOTIFYD" "$LSD"; do
    [ -x "$f" ] || { echo "dockhide: not built: $f"; exit 2; }
done
mkdir -p "$R/agents"
cat >"$R/agents/org.otorongo.lsd.plist" <<PL
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>Label</key><string>org.otorongo.lsd</string>
<key>ProgramArguments</key><array><string>$LSD</string></array>
<key>MachServices</key><dict><key>com.otorongo.lsd</key><true/></dict></dict></plist>
PL
cat >"$H/.config/org.otorongo.dock.plist" <<PL
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>tilesize</key><integer>48</integer><key>orientation</key><string>bottom</string>
<key>autohide</key><true/></dict></plist>
PL
env -i HOME=$H PATH=/usr/local/bin:/usr/bin:/bin XDG_RUNTIME_DIR=$R OTO_DOCK_TRACE=1 \
    "$LW" --autologin --headless \
    --windowserver "$WS" --bootstrapd "$BS" --agents "$R/agents" \
    --service "com.otorongo.notifyd=$NOTIFYD" \
    --shell-service "com.otorongo.Dock=$DOCK" >"$R/lw.log" 2>&1 &
LW_PID=$!
ok=1
fail() { echo "FAIL: $1"; ok=0; }
waitfor() { # PATTERN SECONDS [AFTER-LINE]
    i=0; tries=$(($2 * 5))
    while [ $i -lt $tries ]; do
        tail -n +"${3:-1}" "$R/lw.log" | grep -q "$1" && return 0; sleep 0.2; i=$((i + 1))
    done
    return 1
}
lines() { wc -l <"$R/lw.log" | tr -d ' '; }
point() { XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY=$R/otorongo/wayland-0 "$VP" 1024 768 >/dev/null 2>&1; }

waitfor '^dock: ready' 20 || { fail "the Dock did not come up"; tail -20 "$R/lw.log"; kill $LW_PID 2>/dev/null; exit 1; }
sleep 1
echo "--- starts hidden, holding no exclusive zone"
grep -q '^dock: settings .*autohide=1' "$R/lw.log" || fail "the Dock did not read autohide"
grep -q '^dock: placement bottom zone 0$' "$R/lw.log" || fail "the Dock holds an exclusive zone while hiding"
grep -q '^dock: hidden$' "$R/lw.log" || fail "the Dock did not start hidden"
grep -q '^dock: revealed$' "$R/lw.log" && fail "the Dock showed before the pointer came"

echo "--- the pointer at the bottom edge reveals it, and leaving hides it after a delay"
n=$(($(lines) + 1))
{ sleep 0.3; printf 'm 512 400\n'; sleep 0.4; printf 'm 512 767\n'; sleep 1.5; printf 'm 512 300\n'; sleep 2; } | point &
VPID=$!
waitfor '^dock: revealed$' 8 "$n" || fail "the pointer at the bottom edge did not bring the Dock"
n2=$(($(lines) + 1))
waitfor '^dock: hidden$' 8 "$n2" || fail "the Dock did not hide after the pointer left"
wait $VPID

echo "--- the pane turns hiding off, then on, live"
n=$(($(lines) + 1))
env -i HOME=$H PATH=/usr/local/bin:/usr/bin:/bin XDG_RUNTIME_DIR=$R "$POST" \
    'tilesize=48;orientation=bottom;autohide=0'
waitfor '^dock: placement bottom zone 59$' 5 "$n" || fail "the zone was not given back"
waitfor '^dock: revealed$' 5 "$n" || fail "the Dock was not brought in view"
n=$(($(lines) + 1))
env -i HOME=$H PATH=/usr/local/bin:/usr/bin:/bin XDG_RUNTIME_DIR=$R "$POST" \
    'tilesize=48;orientation=left;autohide=1'
waitfor '^dock: placement left zone 0$' 5 "$n" || fail "the Dock did not go to the left with no zone"
waitfor '^dock: hidden$' 5 "$n" || fail "the Dock at the left did not hide"
echo "--- the pointer at the left edge reveals it"
n=$(($(lines) + 1))
{ sleep 0.3; printf 'm 500 384\n'; sleep 0.4; printf 'm 0 384\n'; sleep 1; printf 'm 500 384\n'; sleep 0.5; } | point
waitfor '^dock: revealed$' 8 "$n" || fail "the pointer at the left edge did not bring the Dock"
grep '^dock: \(settings\|placement\|hidden\|revealed\)' "$R/lw.log"
kill $LW_PID 2>/dev/null; wait $LW_PID 2>/dev/null
if [ $ok = 1 ]; then echo "dockhide: ok"; exit 0; fi
echo "dockhide: failed"; tail -25 "$R/lw.log"; exit 1
