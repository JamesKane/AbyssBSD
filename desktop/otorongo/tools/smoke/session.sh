#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# A real session, headless: loginwindow starts the real bootstrapd and
# WindowServer, then CurrencyConverter as a login item. Type into it, then
# look its menus up through bootstrapd with otomenu, quit it over MenuWire,
# and log out (PHASE3 §12, exit criterion 7). It also starts one process that
# is both a shell client and a service (PHASE4 S1 exit). Takes a few seconds,
# so it is a smoke run, not a test. The menu bar, SystemUIServer, runs in it
# too (PHASE4 S2.5): its menus hide the application, and its Log Out panel
# ends the session. It starts its menu extras, and the clock shows (S2.6).
#
#   tools/smoke/session.sh [tree]      (default: this checkout; build first)
set -u
WT=${1:-$(cd "$(dirname "$0")/../.." && pwd)}
# A short directory: Unix socket paths are limited to about 108 bytes.
# /var/tmp, not /tmp: that is memory on the Linux development box.
R=${OTO_SMOKE_DIR:-/var/tmp/oto-ss-$$}; H=$R/home
rm -rf "$R"; mkdir -p "$H/.config"; chmod 700 "$R"
LW=$WT/Packages/otorongo-shell/.build/debug/loginwindow
WS=$WT/Packages/otorongo-windowserver/.build/debug/WindowServer
BS=$WT/Packages/otorongo-services/.build/debug/bootstrapd
OM=$WT/Packages/otorongo-services/.build/debug/otomenu
APP=$WT/Packages/otorongo-samples/.build/debug/CurrencyConverter
VK=$WT/Packages/otorongo-windowserver/.build/debug/oto-vkeyboard
VP=$WT/Packages/otorongo-windowserver/.build/debug/oto-vpointer
PROBE=$WT/Packages/otorongo-windowserver/.build/debug/oto-shellprobe
BAR=$WT/Packages/otorongo-shell/.build/debug/SystemUIServer
cat >"$H/.config/org.otorongo.loginwindow.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>AutoLaunchedApplicationDictionary</key>
<array><dict><key>Path</key><string>$APP</string></dict></array></dict></plist>
EOF
env -i HOME=$H PATH=/usr/bin:/bin XDG_RUNTIME_DIR=$R OTO_MENUBAR_TRACE=1 "$LW" --autologin --headless \
    --windowserver "$WS" --bootstrapd "$BS" \
    --shell-service "com.otorongo.shellprobe=$PROBE" \
    --shell-service "com.otorongo.SystemUIServer=$BAR" >"$R/lw.log" 2>&1 &
LW_PID=$!
echo "$LW_PID" >"$R/lw.pid"
sleep 2
echo "--- runtime dir"; ls "$R/otorongo"
echo "--- otomenu list (look-up through bootstrapd)"
XDG_RUNTIME_DIR=$R "$OM" list 2>&1
APPNAME=$(XDG_RUNTIME_DIR=$R "$OM" list 2>/dev/null | head -1 | cut -f1 | tr 'A-Z' 'a-z')
echo "--- otomenu describe $APPNAME (first lines)"
XDG_RUNTIME_DIR=$R "$OM" describe "$APPNAME" 2>&1 | head -6
echo "--- type 1.5 Tab 10 Return"
{ sleep 0.4; echo "t 1.5"; sleep 0.2; echo "k 15"; sleep 0.2; echo "t 10"; sleep 0.2; echo "k 28"; sleep 0.5; } |
    XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY=$R/otorongo/wayland-0 "$VK" >/dev/null 2>&1
# The virtual pointer and keys, on the ordinary socket.
point() { XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY=$R/otorongo/wayland-0 "$VP" 1024 768 >/dev/null 2>&1; }
echo "--- the bar: Hide, from the application's menu"
{ sleep 0.3; printf 'm 52 10\np\nr\n'; sleep 0.4; printf 'm 100 66\np\nr\n'; sleep 0.4; } | point
echo "--- quit over MenuWire"
XDG_RUNTIME_DIR=$R "$OM" run "$APPNAME" terminate: 2>&1 | head -2
sleep 0.5
echo "--- the bar: Log Out"
{ sleep 0.3; printf 'm 27 10\np\nr\n'; sleep 2.5; } | point &
POINTER=$!
{ sleep 0.8; echo "k 103"; sleep 0.2; echo "k 28"; sleep 0.8; echo "k 28"; sleep 0.8; } |
    XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY=$R/otorongo/wayland-0 "$VK" >/dev/null 2>&1
wait "$POINTER"
sleep 1.5
left_running=0
ps -p "$LW_PID" >/dev/null && { left_running=1; kill -TERM "$LW_PID"; sleep 2; }
echo "--- loginwindow log"; cat "$R/lw.log"
echo "--- left in the runtime dir"; ls -A "$R/otorongo" 2>/dev/null
ok=0
grep -q "^oto-shellprobe: shell bound and com.otorongo.shellprobe claimed through bootstrapd$" "$R/lw.log" ||
    { echo "FAIL: no process was both a shell client and a service"; ok=1; }
grep -q "is disabled" "$R/lw.log" && { echo "FAIL: a component was disabled"; ok=1; }
grep -q "^converted 15.00$" "$R/lw.log" || { echo "FAIL: no conversion"; ok=1; }
for line in "claimed com.otorongo.SystemUIServer through bootstrapd" "titles CurrencyConverter | Edit | Window" \
            "chose Hide CurrencyConverter" "titles Finder" "key Log Out" "logging out"; do
    grep -qF "menubar: $line" "$R/lw.log" || { echo "FAIL: the bar never said: $line"; ok=1; }
done
grep -Eq "^menubar: extras .*[0-9]:[0-9][0-9] [AP]M$" "$R/lw.log" || { echo "FAIL: no clock in the bar"; ok=1; }
grep -q "log out requested" "$R/lw.log" || { echo "FAIL: loginwindow was not asked to log out"; ok=1; }
[ $left_running -eq 0 ] || { echo "FAIL: logging out from the bar did not end the session"; ok=1; }
[ -z "$(ls -A "$R/otorongo" 2>/dev/null)" ] || { echo "FAIL: sockets left behind"; ok=1; }
if ps -p "$LW_PID" >/dev/null; then echo "FAIL: loginwindow still running"; kill -9 "$LW_PID"; ok=1; fi
rm -rf "$R"
[ $ok -eq 0 ] && echo "session smoke: ok"
exit $ok
