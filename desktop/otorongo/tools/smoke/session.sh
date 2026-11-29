#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# A real session, headless: loginwindow starts the real bootstrapd and
# WindowServer, then CurrencyConverter as a login item. Type into it, then
# look its menus up through bootstrapd with otomenu, quit it over MenuWire,
# and log out (PHASE3 §12, exit criterion 7). Takes a few seconds, so it
# is a smoke run, not a test.
#
#   tools/smoke/session.sh [tree]      (default: this checkout; build first)
set -u
WT=${1:-$(cd "$(dirname "$0")/../.." && pwd)}
# A short directory: Unix socket paths are limited to about 108 bytes.
R=${OTO_SMOKE_DIR:-/tmp/oto-ss-$$}; H=$R/home
rm -rf "$R"; mkdir -p "$H/Library/Preferences"; chmod 700 "$R"
LW=$WT/Packages/otorongo-shell/.build/debug/loginwindow
WS=$WT/Packages/otorongo-windowserver/.build/debug/WindowServer
BS=$WT/Packages/otorongo-services/.build/debug/bootstrapd
OM=$WT/Packages/otorongo-services/.build/debug/otomenu
APP=$WT/Packages/otorongo-samples/.build/debug/CurrencyConverter
VK=$WT/Packages/otorongo-windowserver/.build/debug/oto-vkeyboard
cat >"$H/Library/Preferences/loginwindow.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>AutoLaunchedApplicationDictionary</key>
<array><dict><key>Path</key><string>$APP</string></dict></array></dict></plist>
EOF
env -i HOME=$H PATH=/usr/bin:/bin XDG_RUNTIME_DIR=$R "$LW" --autologin --headless \
    --windowserver "$WS" --bootstrapd "$BS" >"$R/lw.log" 2>&1 &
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
echo "--- quit over MenuWire"
XDG_RUNTIME_DIR=$R "$OM" run "$APPNAME" terminate: 2>&1 | head -2
sleep 0.5
kill -TERM "$LW_PID"
sleep 2
echo "--- loginwindow log"; cat "$R/lw.log"
echo "--- left in the runtime dir"; ls -A "$R/otorongo" 2>/dev/null
ok=0
grep -q "^converted 15.00$" "$R/lw.log" || { echo "FAIL: no conversion"; ok=1; }
[ -z "$(ls -A "$R/otorongo" 2>/dev/null)" ] || { echo "FAIL: sockets left behind"; ok=1; }
if ps -p "$LW_PID" >/dev/null; then echo "FAIL: loginwindow still running"; kill -9 "$LW_PID"; ok=1; fi
rm -rf "$R"
[ $ok -eq 0 ] && echo "session smoke: ok"
exit $ok
