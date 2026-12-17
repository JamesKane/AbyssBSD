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
R=${OTO_SMOKE_DIR:-/var/tmp/oto-sp-$$}; H=$R/home
rm -rf "$R"; mkdir -p "$H" "$R/agents"; chmod 700 "$R"
B=$WT/Packages
LW=$B/otorongo-shell/.build/debug/loginwindow
WS=$B/otorongo-windowserver/.build/debug/WindowServer
BS=$B/otorongo-services/.build/debug/bootstrapd
VP=$B/otorongo-windowserver/.build/debug/oto-vpointer
SP=$B/otorongo-apps/.build/debug/SystemPreferences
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
if [ $ok = 1 ]; then echo "systempreferences: ok"; exit 0; fi
echo "systempreferences: failed"; tail -8 "$R/lw.log" "$R/sp.out" 2>/dev/null; exit 1
