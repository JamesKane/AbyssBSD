#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# A picture of the desktop for the README: a real headless session (menu bar, Dock, Finder's desktop) with
# System Preferences, Terminal, Activity Monitor and TextEdit open, captured by the WindowServer itself.
#
#   tools/screenshot-desktop.sh [OUT.png]     (build everything first; default docs/img/desktop.png)
set -u
WT=$(cd "$(dirname "$0")/.." && pwd)
OUT=${1:-$WT/docs/img/desktop.png}
R=${OTO_SMOKE_DIR:-/run/user/$(id -u)/oto/shot}; H=$R/home
rm -rf "$R"; mkdir -p "$H/.config" "$H/Desktop" "$R/agents"; chmod 700 "$R"
B=$WT/Packages
LW=$B/otorongo-shell/.build/debug/loginwindow
WS=$B/otorongo-windowserver/.build/debug/WindowServer
BS=$B/otorongo-services/.build/debug/bootstrapd
VP=$B/otorongo-windowserver/.build/debug/oto-vpointer
VK=$B/otorongo-windowserver/.build/debug/oto-vkeyboard
BAR=$B/otorongo-shell/.build/debug/SystemUIServer
DOCK=$B/otorongo-shell/.build/debug/Dock
LSD=$B/otorongo-services/.build/debug/lsd
NOTIFYD=$B/otorongo-services/.build/debug/notifyd
PBS=$B/otorongo-services/.build/debug/pbs
BRIDGE=$B/otorongo-services/.build/debug/dbus-bridge
FINDER=$("$WT/tools/make-finder-app.sh" "$B/otorongo-shell/.build/debug" "$R/Applications") || exit 1
mkdir -p "$H/Desktop/Documents" "$H/Desktop/Projects"
printf 'Otorongo\n\nA Mac OS X 10.2 Jaguar work-alike desktop.\n' >"$H/Desktop/Notes.txt"
# The WindowServer, asked to capture the display when it is told to stop.
cat >"$R/ws.sh" <<WRAP
#!/bin/sh
exec "$WS" "\$@" --capture "$R/capture.png"
WRAP
chmod +x "$R/ws.sh"
cat >"$R/agents/org.otorongo.lsd.plist" <<PL
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>Label</key><string>org.otorongo.lsd</string>
<key>ProgramArguments</key><array><string>$LSD</string></array>
<key>MachServices</key><dict><key>com.otorongo.lsd</key><true/></dict></dict></plist>
PL
env -i HOME=$H PATH=/usr/local/bin:/usr/bin:/bin XDG_RUNTIME_DIR=$R OTO_APPLICATION_DIRS="$R/Applications" \
    "$LW" --autologin --headless --windowserver "$R/ws.sh" --bootstrapd "$BS" --agents "$R/agents" \
    --service "com.otorongo.notifyd=$NOTIFYD" --service "com.otorongo.dbus-bridge=$BRIDGE" \
    --shell-service "com.otorongo.pbs=$PBS" --shell-service "com.otorongo.SystemUIServer=$BAR" \
    --shell-service "com.otorongo.Dock=$DOCK" --shell-service "com.otorongo.Finder=$FINDER" >"$R/lw.log" 2>&1 &
lw=$!
i=0; while [ $i -lt 50 ] && ! [ -S "$R/otorongo/wayland-0" ]; do sleep 0.2; i=$((i + 1)); done
[ -S "$R/otorongo/wayland-0" ] || { echo "no display"; cat "$R/lw.log"; kill $lw; exit 1; }
sleep 3
E="XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY=$R/otorongo/wayland-0"
point() { env $E "$VP" 1024 768 >/dev/null 2>&1; }
# Drag the window whose title bar is at (x, y) so that it is at (nx, ny).
drag() { { sleep 0.3; printf 'm %s %s\np\n' "$1" "$2"; sleep 0.3; printf 'm %s %s\n' "$(( ($1 + $3) / 2 ))" "$(( ($2 + $4) / 2 ))"; sleep 0.3; printf 'm %s %s\nr\n' "$3" "$4"; sleep 0.4; } | point; }
start() { env -i HOME=$H PATH=/usr/local/bin:/usr/bin:/bin SHELL=/bin/sh $E "$@" >>"$R/apps.log" 2>&1 & sleep ${OTO_SHOT_WAIT:-3}; }
# Windows land where the WindowServer cascades them; each is dragged by its title bar to where the picture wants it.
start "$B/otorongo-apps/.build/debug/SystemPreferences"
# General: its icon in Show All (the window is at 41,21).
{ sleep 0.3; printf 'm %s %s\np\nr\n' "${OTO_SP_GX:-249}" "${OTO_SP_GY:-143}"; sleep 1; } | point
start "$B/otorongo-apps/.build/debug/ActivityMonitor"
drag ${OTO_AM_FROM:-300 64} ${OTO_AM_TO:-657 70}
start "$B/otorongo-apps/.build/debug/Terminal"
drag ${OTO_TERM_FROM:-300 88} ${OTO_TERM_TO:-274 310}
start "$B/otorongo-apps/.build/debug/TextEdit" "$H/Desktop/Notes.txt"
drag ${OTO_TE_FROM:-300 111} ${OTO_TE_TO:-681 371}
# What is typed goes to the newest window, TextEdit.
{ sleep 0.4; echo 't Otorongo: the Mac OS X 10.2 Jaguar desktop, in Swift, on FreeBSD and Wayland.'; sleep 0.6; } | env $E "$VK" >/dev/null 2>&1
sleep 1
WSPID=$(pgrep -f "WindowServer headless --socket $R" | head -1)
kill -TERM "$WSPID" 2>/dev/null
sleep 2
kill $lw 2>/dev/null; pkill -f "$R/" 2>/dev/null
mkdir -p "$(dirname "$OUT")"
if [ -s "$R/capture.png" ]; then cp "$R/capture.png" "$OUT"; echo "wrote $OUT"; else echo "no capture"; tail "$R/lw.log" "$R/apps.log"; exit 1; fi
