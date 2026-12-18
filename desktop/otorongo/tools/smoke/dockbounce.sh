#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# PHASE6 §9, the Jaguar user's checklist, rows 7 and 5, in a real headless session.
#
# Row 7: a click on an application tile that is not running makes the tile hop until the application is up:
# the Dock's trace shows `bounce ID` when the click is taken, `launch NAME` through lsd, and `bounce ends ID`
# only once the WindowServer lists the application (after lsd has started its process).
# Row 5: the Dock follows Dock preferences. It starts with what the pane saved (tile size 48, magnifying,
# the scale effect), and a change posted through notifyd the way the pane does (oto-dockpost) moves it to the
# left edge; the WindowServer is told the minimise effect over otorongo_shell_v1 and says so.
#
#   tools/smoke/dockbounce.sh [tree]      (build loginwindow, Dock, oto-dockpost, WindowServer, bootstrapd,
#                                          notifyd, lsd, CurrencyConverter and oto-vpointer first)
#
# Each product is looked for in $OTO_BUILD/<package>, default Packages/<package>/.build/debug; with
# OTO_SCRATCH=DIR it is DIR/<package>-build/debug (a private --scratch-path per package).
set -u
WT=${1:-$(cd "$(dirname "$0")/../.." && pwd)}
# A short directory: Unix socket paths are limited to about 108 bytes. Not /tmp: memory on the development box.
base=/run/user/$(id -u)/oto
[ -d "/run/user/$(id -u)" ] && mkdir -p "$base" || base=/var/tmp
R=${OTO_SMOKE_DIR:-$base/db-$$}; H=$R/home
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
APP=$(bin otorongo-samples CurrencyConverter)
for f in "$LW" "$DOCK" "$POST" "$WS" "$VP" "$BS" "$NOTIFYD" "$LSD" "$APP"; do
    [ -x "$f" ] || { echo "dockbounce: not built: $f"; exit 2; }
done
# The application: a port's desktop entry, so lsd knows it and starts it. The Dock keeps it, not running.
mkdir -p "$H/.local/share/applications" "$R/agents"
printf '[Desktop Entry]\nType=Application\nName=Smoke Converter\nExec=%s\n' "$APP" \
    >"$H/.local/share/applications/org.otorongo.smoke.desktop"
cat >"$R/agents/org.otorongo.lsd.plist" <<PL
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>Label</key><string>org.otorongo.lsd</string>
<key>ProgramArguments</key><array><string>$LSD</string></array>
<key>MachServices</key><dict><key>com.otorongo.lsd</key><true/></dict></dict></plist>
PL
# What Dock preferences saved before: a smaller, magnifying Dock at the bottom, and the scale effect.
cat >"$H/.config/org.otorongo.dock.plist" <<PL
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>tilesize</key><integer>48</integer><key>magnification</key><true/>
<key>largesize</key><integer>96</integer><key>orientation</key><string>bottom</string>
<key>mineffect</key><string>scale</string><key>persistent-apps</key><array><string>org.otorongo.smoke</string></array></dict></plist>
PL
env -i HOME=$H PATH=/usr/local/bin:/usr/bin:/bin XDG_RUNTIME_DIR=$R OTO_DOCK_TRACE=1 \
    OTO_APPLICATION_DIRS="$R/Applications" "$LW" --autologin --headless \
    --windowserver "$WS" --bootstrapd "$BS" --agents "$R/agents" \
    --service "com.otorongo.notifyd=$NOTIFYD" \
    --shell-service "com.otorongo.Dock=$DOCK" >"$R/lw.log" 2>&1 &
LW_PID=$!
ok=1
fail() { echo "FAIL: $1"; ok=0; }
waitfor() { # PATTERN SECONDS
    i=0; n=$(($2 * 5))
    while [ $i -lt $n ]; do grep -q "$1" "$R/lw.log" && return 0; sleep 0.2; i=$((i + 1)); done
    return 1
}
point() { XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY=$R/otorongo/wayland-0 "$VP" 1024 768 >/dev/null 2>&1; }

waitfor '^dock: ready' 20 || { fail "the Dock did not come up"; tail -20 "$R/lw.log"; kill $LW_PID 2>/dev/null; exit 1; }
sleep 1
echo "--- row 5: the Dock starts with what the pane saved"
grep '^dock: settings ' "$R/lw.log" | head -1
grep -q '^dock: settings tilesize=48;magnification=1;largesize=96;orientation=bottom;.*mineffect=scale' "$R/lw.log" \
    || fail "the Dock did not read its preferences"
grep -q '^WindowServer: minimise effect: scale' "$R/lw.log" || fail "the WindowServer was not told the effect"
# A 48 tile: the shelf is 59 high; the shelf line says how wide, and where each tile is.
shelf=$(grep '^dock: shelf ' "$R/lw.log" | tail -1)
echo "$shelf"
# The first tile (the converter; the Finder is not in this session) is at place 0.
x=$(echo "$shelf" | awk '{ print int((1024 - $3) / 2) + $5 }')

echo "--- row 7: a click on the tile of an application that is not running"
grep -q '^dock: tiles Smoke Converter | Trash' "$R/lw.log" || fail "the tile is not there, or runs already"
{ sleep 0.3; printf 'm %s 745\np\nr\n' "$x"; sleep 0.8; } | point
waitfor '^dock: bounce org.otorongo.smoke$' 5 || fail "the tile did not start to bounce"
waitfor '^dock: bounce ends org.otorongo.smoke$' 15 || fail "the bounce did not end"
grep '^dock: \(launch\|bounce\|tiles\)' "$R/lw.log"
start=$(grep -n '^dock: bounce org.otorongo.smoke$' "$R/lw.log" | head -1 | cut -d: -f1)
end=$(grep -n '^dock: bounce ends org.otorongo.smoke$' "$R/lw.log" | head -1 | cut -d: -f1)
launch=$(grep -n '^dock: launch Smoke Converter$' "$R/lw.log" | head -1 | cut -d: -f1)
started=$(grep -n '^lsd: started pid ' "$R/lw.log" | head -1 | cut -d: -f1)
[ -n "$start" ] && [ -n "$end" ] && [ "$start" -lt "$end" ] || fail "no start before the end"
[ -n "$launch" ] && [ "$launch" -le "$end" ] || fail "no launch before the end"
grep -q '^dock: tiles Smoke Converter\* | Trash' "$R/lw.log" || fail "the application does not show as running"
[ -n "$started" ] && [ "$started" -lt "$end" ] || fail "the bounce ended before lsd had started the application"
[ "$(grep -c '^dock: bounce org.otorongo.smoke$' "$R/lw.log")" = 1 ] || fail "more than one bounce for one click"

echo "--- row 5: a change posted by the pane is followed live"
before=$(grep -c '^dock: settings ' "$R/lw.log")
env -i HOME=$H PATH=/usr/local/bin:/usr/bin:/bin XDG_RUNTIME_DIR=$R "$POST" \
    'tilesize=48;magnification=1;largesize=96;orientation=left;mineffect=genie;launchanim=1;autohide=0'
waitfor '^dock: settings .*orientation=left' 5 || fail "the Dock did not follow the change to the left"
waitfor '^WindowServer: minimise effect: genie' 5 || fail "the WindowServer was not told of genie"
after=$(grep -c '^dock: settings ' "$R/lw.log")
[ "$after" -gt "$before" ] || fail "no settings line after the post"
# Tell it the same again: nothing changes, nothing is said.
env -i HOME=$H PATH=/usr/local/bin:/usr/bin:/bin XDG_RUNTIME_DIR=$R "$POST" \
    'tilesize=48;magnification=1;largesize=96;orientation=left;mineffect=genie;launchanim=1;autohide=0'
sleep 1
[ "$(grep -c '^dock: settings ' "$R/lw.log")" = "$after" ] || fail "an unchanged choice was applied again"
[ "$(grep -c '^WindowServer: minimise effect: genie' "$R/lw.log")" = 1 ] || fail "the effect was told again"
kill $LW_PID 2>/dev/null; wait $LW_PID 2>/dev/null
if [ $ok = 1 ]; then echo "dockbounce: ok"; exit 0; fi
echo "dockbounce: failed"; tail -25 "$R/lw.log"; exit 1
