#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# PHASE5 T3/T4 exit: TextEdit opens and saves through the real panels. A real
# (headless) session; the keys are typed through the virtual keyboard. A new
# document is typed into and saved with Command-S (the Save sheet: a name, Return),
# and the file is read back from disk; then Command-O opens the Open panel,
# a path is typed into its Go to: field and Return opens it, which TextEdit's
# trace (OTO_TEXTEDIT_TRACE) reports.
#
#   tools/smoke/textedit-files.sh [tree]     (build the apps, windowserver, shell, services first)
set -u
WT=${1:-$(cd "$(dirname "$0")/../.." && pwd)}
. "$WT/tools/smoke/lib-products.sh"
R=${OTO_SMOKE_DIR:-/var/tmp/oto-tf-$$}; H=$R/home
rm -rf "$R"; mkdir -p "$H" "$R/agents"; chmod 700 "$R"
B=$WT/Packages
LW=$(oto_product otorongo-shell loginwindow)
WS=$(oto_product otorongo-windowserver WindowServer)
BS=$(oto_product otorongo-services bootstrapd)
VK=$(oto_product otorongo-windowserver oto-vkeyboard)
VP=$(oto_product otorongo-windowserver oto-vpointer)
TE=$(oto_product otorongo-apps TextEdit)
printf 'an existing file\n' >"$H/existing.txt"
env -i HOME=$H PATH=/usr/local/bin:/usr/bin:/bin XDG_RUNTIME_DIR=$R \
    "$LW" --autologin --headless --windowserver "$WS" --bootstrapd "$BS" --agents "$R/agents" >"$R/lw.log" 2>&1 &
lw=$!
i=0; while [ $i -lt 50 ] && ! [ -S "$R/otorongo/wayland-0" ]; do sleep 0.2; i=$((i + 1)); done
[ -S "$R/otorongo/wayland-0" ] || { echo "no display"; cat "$R/lw.log"; kill $lw 2>/dev/null; exit 1; }
sleep 1
E="XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY=$R/otorongo/wayland-0"
mkfifo "$R/keys"
env $E "$VK" <"$R/keys" >"$R/vk.out" 2>&1 &
exec 3>"$R/keys"
(cd "$H" && env -i HOME=$H PATH=/usr/local/bin:/usr/bin:/bin $E OTO_TEXTEDIT_TRACE="$R/trace" "$TE" >"$R/te.out" 2>&1) &
te=$(pgrep -n -f "$TE")
sleep ${OTO_SMOKE_WAIT:-4}
# A click in the window gives it the keyboard (it opens centred in 1024 x 768).
click() { { printf 'm %s %s\np\nr\n' "$1" "$2"; sleep 0.5; } | env $E "$VP" 1024 768 >/dev/null 2>&1; }
shot() { [ -n "${OTO_SMOKE_SHOTS:-}" ] && env $E grim "$OTO_SMOKE_SHOTS/$1.png" 2>>"$R/grim.err"; }
[ -n "${OTO_SMOKE_SHOTS:-}" ] && mkdir -p "$OTO_SMOKE_SHOTS"
shot 0-start
click 512 400
{ sleep 1; echo "t hello jaguar"; sleep 1; echo "c 64 31"; sleep 2; shot 1-sheet; echo "t note.txt"; sleep 1; shot 2-typed; echo "k 28"; sleep 2; } >&3
ok=1
saved=$(find "$H" -name 'note*' -type f 2>/dev/null | head -1)
[ -n "$saved" ] || { echo "no saved file under $H"; ok=0; }
if [ -n "$saved" ]; then
    grep -q "hello jaguar" "$saved" || { echo "saved file lacks the text: $(head -c 200 "$saved")"; ok=0; }
fi
click 512 400
{ echo "c 64 24"; sleep 2; shot 3-open; echo "t $H/existing.txt"; sleep 1.5; shot 4-path; echo "k 28"; sleep 2; shot 5-done; } >&3
grep -q "^read $H/existing.txt " "$R/trace" 2>/dev/null || { echo "TextEdit did not open the file: $(cat "$R/trace" 2>/dev/null | tr '\n' '|')"; ok=0; }
# The opened document is edited and closed: "Do you want to save the changes?" is a sheet, whose
# default button (Return) saves, in place, since the document has a file.
click 512 400
{ sleep 1; echo "t MORE"; sleep 1; echo "c 64 17"; sleep 2; echo "k 28"; sleep 2; } >&3
grep -q "MORE" "$H/existing.txt" 2>/dev/null || { echo "closing did not save the change: $(cat "$H/existing.txt" 2>/dev/null)"; ok=0; }
[ -n "${OTO_SMOKE_DEBUG:-}" ] && { echo "trace: $(cat "$R/trace" 2>/dev/null | tr '\n' '|')"; find "$H" -type f; }
exec 3>&-
kill $te 2>/dev/null; kill $lw 2>/dev/null; wait $lw 2>/dev/null
if [ $ok = 1 ]; then echo "textedit files: ok"; exit 0; fi
echo "textedit files: failed"; tail -8 "$R/lw.log" "$R/te.out" "$R/vk.out" 2>/dev/null; exit 1
