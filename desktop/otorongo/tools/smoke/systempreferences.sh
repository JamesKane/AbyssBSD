#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# PHASE6 S1: System Preferences runs in a real (headless) session. A click on
# the General icon of Show All shows that pane, and a click on the toolbar's
# Show All returns to the list (the program traces `select general` and
# `showAll`, OTO_PREFS_TRACE); left alone, it uses next to no CPU.
#
#   tools/smoke/systempreferences.sh [tree]   (build the apps, windowserver, shell, services first)
set -u
WT=${1:-$(cd "$(dirname "$0")/../.." && pwd)}
# A short socket directory, on disk (not /tmp, which is memory on the development box).
if [ -n "${OTO_SMOKE_DIR:-}" ]; then R=$OTO_SMOKE_DIR
else mkdir -p "/run/user/$(id -u)/oto" 2>/dev/null && R=/run/user/$(id -u)/oto/sp-$$ || R=/var/tmp/oto-sp-$$; fi
H=$R/home
rm -rf "$R"; mkdir -p "$H" "$R/agents"; chmod 700 "$R"
. "$WT/tools/smoke/lib-products.sh"
LW=$(oto_product otorongo-shell loginwindow)
WS=$(oto_product otorongo-windowserver WindowServer)
BS=$(oto_product otorongo-services bootstrapd)
VP=$(oto_product otorongo-windowserver oto-vpointer)
VK=$(oto_product otorongo-windowserver oto-vkeyboard)
SP=$(oto_product otorongo-apps SystemPreferences)
BAR=$(oto_product otorongo-shell SystemUIServer)
LSD=$(oto_product otorongo-services lsd)
env -i HOME=$H PATH=/usr/local/bin:/usr/bin:/bin XDG_RUNTIME_DIR=$R \
    "$LW" --autologin --headless --windowserver "$WS" --bootstrapd "$BS" --agents "$R/agents" >"$R/lw.log" 2>&1 &
lw=$!
i=0; while [ $i -lt 50 ] && ! [ -S "$R/otorongo/wayland-0" ]; do sleep 0.2; i=$((i + 1)); done
[ -S "$R/otorongo/wayland-0" ] || { echo "no display"; cat "$R/lw.log"; kill $lw 2>/dev/null; exit 1; }
sleep 1
E="XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY=$R/otorongo/wayland-0"
env -i HOME=$H PATH=/usr/local/bin:/usr/bin:/bin $E OTO_PREFS_TRACE="$R/trace" "$SP" >"$R/sp.out" 2>&1 &
sp=$!
sleep ${OTO_SMOKE_WAIT:-4}
# One virtual pointer for the whole run: a click needs the pointer to have entered the window first.
mkfifo "$R/ptr"
env $E "$VP" 1024 768 <"$R/ptr" >"$R/vp.out" 2>&1 &
exec 3>"$R/ptr"
click() { { printf 'm %s %s\n' "$1" "$2"; sleep 0.5; printf 'p\n'; sleep 0.2; printf 'r\n'; sleep 0.5; } >&3; }
ok=1
cpu() { ps -o cputime= -p "$1" 2>/dev/null | tr -d ' '; }
secs() { echo "$1" | awk -F'[:.]' '{ if (NF==3) print $1*60+$2; else print $1*3600+$2*60+$3 }'; }
# The window is 595 x 473 and the WindowServer places it at (41, 21) in 1024 x 768 (found by trying: the
# click that chose General was aimed at those coordinates); Show All's General icon is its third in Personal.
X0=${OTO_SP_X:-41}; Y0=${OTO_SP_Y:-21}
click $((X0 + 208)) $((Y0 + 122))
sleep 1
grep -q "^select general" "$R/trace" 2>/dev/null || { echo "General was not chosen: $(cat "$R/trace" 2>/dev/null | tr '\n' '|')"; ok=0; }
# The toolbar's Show All is its first item.
click $((X0 + 35)) $((Y0 + 45))
sleep 2
grep -q "^showAll" "$R/trace" 2>/dev/null || { echo "Show All did not return: $(cat "$R/trace" 2>/dev/null | tr '\n' '|')"; ok=0; }
a0=$(secs "$(cpu $sp)"); sleep 6; a1=$(secs "$(cpu $sp)")
kill -0 $sp 2>/dev/null || { echo "System Preferences died"; ok=0; }
[ $((a1 - a0)) -le 2 ] || { echo "System Preferences used $((a1 - a0)) s of CPU in 6 s"; ok=0; }
exec 3>&-
kill $sp 2>/dev/null; kill $lw 2>/dev/null; wait $lw 2>/dev/null

echo "--- the system menu: System Preferences…"
# A session of its own: the real menu bar (SystemUIServer) and lsd, with SystemPreferences only as a bundle in
# $R/Applications, so that the menu item is the one thing that can start it.
R2=$R/menu; H2=$R2/home; mkdir -p "$H2" "$R2/agents" "$R2/Applications"; chmod 700 "$R2"
oto_app SystemPreferences "$R2/Applications" make-systempreferences-app.sh otorongo-apps >/dev/null || { echo "no bundle"; ok=0; }
# Installed: the install's bundle, linked in, so that lsd indexes this one only and the process is named by this path.
if [ -n "${OTO_PREFIX:-}" ]; then ln -s "$OTO_PREFIX/Applications/SystemPreferences.app" "$R2/Applications/SystemPreferences.app"; fi
cat >"$R2/agents/org.otorongo.lsd.plist" <<PL
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>Label</key><string>org.otorongo.lsd</string>
<key>ProgramArguments</key><array><string>$LSD</string></array>
<key>MachServices</key><dict><key>com.otorongo.lsd</key><true/></dict></dict></plist>
PL
env -i HOME=$H2 PATH=/usr/local/bin:/usr/bin:/bin XDG_RUNTIME_DIR=$R2 OTO_MENUBAR_TRACE=1 OTO_MENUBAR_EXTRAS= \
    OTO_PREFS_TRACE="$R2/trace" OTO_APPLICATION_DIRS="$R2/Applications" \
    "$LW" --autologin --headless --windowserver "$WS" --bootstrapd "$BS" --agents "$R2/agents" \
    --shell-service "com.otorongo.SystemUIServer=$BAR" >"$R2/lw.log" 2>&1 &
lw=$!
i=0; while [ $i -lt 50 ] && ! grep -q '^menubar: ready' "$R2/lw.log" 2>/dev/null; do sleep 0.2; i=$((i + 1)); done
if grep -q '^menubar: ready' "$R2/lw.log"; then
    started() { pgrep -u "$(id -u)" -f "$(oto_apps_dir "$R2/Applications")/SystemPreferences.app" >/dev/null 2>&1; }
    started && { echo "System Preferences was running before the menu was used"; ok=0; }
    mkfifo "$R2/keys"
    env XDG_RUNTIME_DIR=$R2 WAYLAND_DISPLAY=$R2/otorongo/wayland-0 "$VK" <"$R2/keys" >"$R2/vk.out" 2>&1 &
    exec 4>"$R2/keys"
    sleep 1
    { sleep 0.3; printf 'm 27 10\np\nr\n'; sleep 3; } | env XDG_RUNTIME_DIR=$R2 WAYLAND_DISPLAY=$R2/otorongo/wayland-0 "$VP" 1024 768 >/dev/null 2>&1 &
    POINTER=$!
    # Down selects the first enabled item (About This Computer), Down again the next one: System Preferences….
    { sleep 1; echo "k 108"; sleep 0.2; echo "k 108"; sleep 0.2; echo "k 28"; sleep 0.2; } >&4
    i=0; while [ $i -lt 100 ] && ! grep -q '^menubar: starting System Preferences' "$R2/lw.log"; do sleep 0.1; i=$((i + 1)); done
    grep -q '^menubar: starting System Preferences' "$R2/lw.log" || { echo "the menu item did not ask for System Preferences"; ok=0; }
    i=0; while [ $i -lt 100 ] && ! started; do sleep 0.1; i=$((i + 1)); done
    started || { echo "lsd did not start System Preferences from the menu"; ok=0; }
    wait "$POINTER" 2>/dev/null
    exec 4>&-
    pkill -u "$(id -u)" -f "$(oto_apps_dir "$R2/Applications")/SystemPreferences.app" 2>/dev/null
else
    echo "the menu bar did not start"; tail -8 "$R2/lw.log"; ok=0
fi
kill $lw 2>/dev/null; wait $lw 2>/dev/null
if [ $ok = 1 ]; then echo "systempreferences: ok"; exit 0; fi
echo "systempreferences: failed"; tail -8 "$R/lw.log" "$R/sp.out" 2>/dev/null; exit 1
