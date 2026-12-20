#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# PHASE5 T5, the real-process half of Terminal's exit: the real `Terminal`
# program runs in a real (headless) session. loginwindow starts the
# WindowServer; Terminal opens its window and a shell; the virtual keyboard
# types `touch FILE` and Return; the file appearing is proof that a key went
# through the Wayland seat, AppKit's event, the key encoder, the pty and the
# shell. Then ^D ends the shell, and the window stays ("[Process completed]").
#
#   tools/smoke/terminal-session.sh [tree]     (build first)
set -u
WT=${1:-$(cd "$(dirname "$0")/../.." && pwd)}
. "$WT/tools/smoke/lib-products.sh"
R=${OTO_SMOKE_DIR:-/var/tmp/oto-term-$$}; H=$R/home
rm -rf "$R"; mkdir -p "$H"; chmod 700 "$R"
B=$WT/Packages
LW=$(oto_product otorongo-shell loginwindow)
WS=$(oto_product otorongo-windowserver WindowServer)
BS=$(oto_product otorongo-services bootstrapd)
VK=$(oto_product otorongo-windowserver oto-vkeyboard)
VP=$(oto_product otorongo-windowserver oto-vpointer)
TERMINAL=$(oto_product otorongo-apps Terminal)
env XDG_RUNTIME_DIR=$R HOME=$H "$LW" --autologin --headless --windowserver "$WS" --bootstrapd "$BS" >"$R/lw.log" 2>&1 &
lw=$!
i=0; while [ $i -lt 50 ] && ! [ -S "$R/otorongo/wayland-0" ]; do sleep 0.2; i=$((i + 1)); done
[ -S "$R/otorongo/wayland-0" ] || { echo "no display"; cat "$R/lw.log"; kill $lw 2>/dev/null; exit 1; }
sleep 1
mkfifo "$R/keys"
env XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY=$R/otorongo/wayland-0 "$VK" <"$R/keys" >"$R/vk.out" 2>&1 &
exec 3>"$R/keys"
env XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY=$R/otorongo/wayland-0 HOME=$H SHELL=/bin/sh "$TERMINAL" >"$R/term.out" 2>&1 &
term=$!
sleep ${OTO_SMOKE_WAIT:-4}
# A click in the window gives it the keyboard.
{ printf 'm 200 150\np\nr\n'; sleep 0.5; } | env XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY=$R/otorongo/wayland-0 "$VP" 1024 768 >/dev/null 2>&1
{ sleep 1; echo "t touch $R/typed"; sleep 0.5; echo "k 28"; sleep 2; } >&3
shell=$(ps -o pid= --ppid $term 2>/dev/null || pgrep -P $term)
ok=1
[ -e "$R/typed" ] || { echo "the typed command did not run"; ok=0; }
[ -n "$shell" ] || { echo "Terminal has no shell child"; ok=0; }
# Control-D (xkb mask 4, key 32) ends the shell; the program stays up.
{ echo "c 4 32"; sleep 1.5; } >&3
[ -n "${OTO_SMOKE_DEBUG:-}" ] && { ps -o pid,stat,cmd --ppid $term; tail -3 "$R/term.out"; }
kill -0 $term 2>/dev/null || { echo "Terminal quit when its shell ended"; ok=0; }
[ -n "$shell" ] && kill -0 $shell 2>/dev/null && { echo "the shell did not end on ^D"; ok=0; }
kill $term 2>/dev/null; wait $term 2>/dev/null
kill $lw 2>/dev/null; wait $lw 2>/dev/null
if [ $ok = 1 ]; then echo "terminal session: ok"; exit 0; fi
echo "terminal session: failed"; tail -5 "$R/term.out" "$R/vk.out" 2>/dev/null; exit 1
