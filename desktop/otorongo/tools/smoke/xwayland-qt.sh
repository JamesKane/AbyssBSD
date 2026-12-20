#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# PHASE6 P6.0d: a Qt application's menus through XWayland. Stock `kcalc` on Qt's xcb platform (no KDE integration:
# it names no surface) registers its dbusmenu with com.canonical.AppMenu.Registrar by X11 window id; the WindowServer
# tells dbus-bridge which window that is and whose it claims to be; the bridge pairs them and serves the menus as
# MenuWire. Checked with otomenu: the menus are listed, described, and a toggle chosen through MenuWire switches in
# kcalc. Skipped without Xwayland, kcalc or Qt's xcb plugin. No bar runs: what the bar would read is the service.
#
#   tools/smoke/xwayland-qt.sh [tree]   (build otorongo-windowserver and otorongo-services first)
set -u
WT=${1:-$(cd "$(dirname "$0")/../.." && pwd)}
. "$WT/tools/smoke/lib-products.sh"
WS=$(oto_product otorongo-windowserver WindowServer); BR=$(oto_product otorongo-services dbus-bridge); OM=$(oto_product otorongo-services otomenu)
command -v Xwayland >/dev/null 2>&1 && command -v kcalc >/dev/null 2>&1 || { echo "xwayland-qt: skipped (no Xwayland or kcalc)"; exit 0; }
R=${OTO_SMOKE_DIR:-/var/tmp/oto-xq-$$}   # short: socket paths hold about 100 bytes
mkdir -p "$R/otorongo" "$R/home" "$R/cfg" && chmod 700 "$R"
ok=1
env XDG_RUNTIME_DIR=$R OTO_XWAYLAND=1 "$WS" headless --socket "$R/otorongo/wayland-0" --frames $(oto_scale 1500) \
    --x-display-file "$R/otorongo/x-display" >"$R/ws.out" 2>"$R/ws.err" &
ws=$!
env XDG_RUNTIME_DIR=$R "$BR" >"$R/br.out" 2>"$R/br.err" &
br=$!
i=0; while [ $i -lt 50 ] && ! [ -s "$R/otorongo/x-display" ]; do sleep 0.1; i=$((i + 1)); done
D=$(cat "$R/otorongo/x-display" 2>/dev/null)
[ -n "$D" ] || { echo "no X display"; ok=0; }
env XDG_RUNTIME_DIR=$R DISPLAY="$D" QT_QPA_PLATFORM=xcb HOME="$R/home" XDG_CONFIG_HOME="$R/cfg" \
    DBUS_SESSION_BUS_ADDRESS=unix:path=$R/otorongo/bus timeout $(oto_scale 40) kcalc >"$R/kcalc.out" 2>&1 &
qt=$!
name=""
i=0; while [ $i -lt 100 ] && [ -z "$name" ] && kill -0 $qt 2>/dev/null; do
    sleep 0.2; i=$((i + 1))
    name=$(XDG_RUNTIME_DIR=$R "$OM" list 2>/dev/null | grep '^kcalc' | head -1 | cut -f2)
done
if [ -z "$name" ]; then
    if grep -qi 'platform plugin\|could not load\|xcb' "$R/kcalc.out" && ! kill -0 $qt 2>/dev/null; then
        echo "xwayland-qt: skipped (kcalc cannot use Qt's xcb platform: $(head -2 "$R/kcalc.out" | tr '\n' ' '))"
        kill $ws $br 2>/dev/null; wait 2>/dev/null; rm -rf "${R:?}"; exit 0
    fi
    echo "no menu service for kcalc"; ok=0
else
    echo "service: $name"
    XDG_RUNTIME_DIR=$R "$OM" describe "$name" >"$R/menus.txt" 2>&1
    grep -q '^menu File' "$R/menus.txt" && grep -q 'file.quit' "$R/menus.txt" || { echo "File ▸ Quit missing"; ok=0; }
    grep -q '^menu Edit' "$R/menus.txt" && grep -q 'edit.undo' "$R/menus.txt" || { echo "Edit ▸ Undo missing"; ok=0; }
    grep -q 'settings.science-mode.*checked' "$R/menus.txt" && { echo "setup: Science Mode was on"; ok=0; }
    XDG_RUNTIME_DIR=$R "$OM" run "$name" settings.science-mode >"$R/run.out" 2>&1
    i=0; while [ $i -lt 25 ]; do
        XDG_RUNTIME_DIR=$R "$OM" describe "$name" 2>&1 | grep -q 'settings.science-mode.*checked' && break
        sleep 0.2; i=$((i + 1))
    done
    [ $i -lt 25 ] || { echo "choosing Science Mode through MenuWire did not switch it in kcalc"; ok=0; }
fi
grep -q "XWayland: window mapped (kcalc)" "$R/ws.err" || { echo "the WindowServer did not map kcalc as an X window"; ok=0; }
grep -q "registrar: window" "$R/br.err" || { echo "kcalc never registered with the registrar"; ok=0; }
kill $qt $ws $br 2>/dev/null; wait 2>/dev/null
if [ $ok = 1 ]; then echo "xwayland-qt: ok"; rm -rf "${R:?}"; exit 0; fi
echo "xwayland-qt: failed ($R)"; tail -n 5 "$R/ws.err" "$R/br.err" "$R/kcalc.out" 2>/dev/null; exit 1
