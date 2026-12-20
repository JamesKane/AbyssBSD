#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# PHASE6 S3: the screen lock in a real (headless) session. oto-lock takes the privileged connection, locks and
# covers the output; a wrong password is refused and the session stays locked (the program keeps running); the
# right one unlocks and the program exits 0. Its fake authenticator stands in for PAM.
#
#   tools/smoke/lock.sh [tree]   (build the shell, windowserver and services first)
set -u
WT=${1:-$(cd "$(dirname "$0")/../.." && pwd)}
. "$WT/tools/smoke/lib-products.sh"
R=${OTO_SMOKE_DIR:-/var/tmp/oto-lock-$$}; H=$R/home
rm -rf "$R"; mkdir -p "$H"; chmod 700 "$R"
B=$WT/Packages
LW=$(oto_product otorongo-shell loginwindow)
LK=$(oto_product otorongo-shell oto-lock)
WS=$(oto_product otorongo-windowserver WindowServer)
VK=$(oto_product otorongo-windowserver oto-vkeyboard)
# The privileged connection is handed to a process loginwindow starts (WAYLAND_SOCKET), so the lock runs as a
# shell component, through a wrapper that gives it the fake authenticator and a trace on a file.
cat >"$R/lock-wrapper.sh" <<WRAP
#!/bin/sh
sleep 2   # the virtual keyboard must be on the seat first (a real seat has its keyboard from the start)
exec env OTO_LOCK_TRACE=1 "$LK" --fake-auth open-sesame >>"$R/lock.out" 2>>"$R/lock.err"
WRAP
chmod +x "$R/lock-wrapper.sh"
: >"$R/lock.out"; : >"$R/lock.err"
mkfifo "$R/keys"
env XDG_RUNTIME_DIR=$R HOME=$H "$LW" --autologin --headless --windowserver "$WS" --no-bootstrapd --shell "$R/lock-wrapper.sh" >"$R/lw.log" 2>&1 &
lw=$!
i=0; while [ $i -lt 50 ] && ! [ -S "$R/otorongo/wayland-0" ]; do sleep 0.2; i=$((i + 1)); done
[ -S "$R/otorongo/wayland-0" ] || { echo "no display"; cat "$R/lw.log"; kill $lw 2>/dev/null; exit 1; }
env XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY=$R/otorongo/wayland-0 "$VK" <"$R/keys" >"$R/vk.out" 2>&1 &
exec 3>"$R/keys"
sleep ${OTO_SMOKE_WAIT:-5}
ok=1
grep -q '^locked' "$R/lock.out" || { echo "the screen did not lock"; ok=0; }
{ echo "t wrong"; sleep 0.3; echo "k 28"; sleep 2; } >&3
grep -q '^refused' "$R/lock.out" || { echo "a wrong password was not refused"; ok=0; }
grep -q '^unlocked' "$R/lock.out" && { echo "a wrong password unlocked"; ok=0; }
{ echo "t open-sesame"; sleep 0.3; echo "k 28"; sleep 2; } >&3
grep -q '^unlocked' "$R/lock.out" || { echo "the right password did not unlock"; ok=0; }
exec 3>&-
kill $lw 2>/dev/null; wait $lw 2>/dev/null
if [ $ok = 1 ]; then echo "lock: ok"; exit 0; fi
echo "lock: failed"; cat "$R/lock.out" "$R/lock.err" | tail -8; tail -5 "$R/lw.log"; exit 1
