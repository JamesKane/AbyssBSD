#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# PHASE6 S3: what starts the screen lock, in a real (headless) session with the real menu bar. loginwindow
# knows the lock program (`--lock`) and starts it with the privileged connection when its control socket is
# asked to `lock`. Two triggers are driven:
#   1. the system menu's Lock Screen, chosen with the virtual pointer and keyboard: the screen locks, a wrong
#      password is refused, the right one unlocks, and the lock is not started again by itself;
#   2. the idle time: Screen Effects' setting (idleTime 3 s, a password asked for) is written to its defaults file
#      while the session runs, SystemUIServer sees the change, and after that long with no input the screen
#      locks; the right password unlocks it.
# The lock's fake authenticator stands in for PAM.
#
#   tools/smoke/lock-trigger.sh [tree]   (build the shell and the windowserver first)
set -u
WT=${1:-$(cd "$(dirname "$0")/../.." && pwd)}
. "$WT/tools/smoke/lib-products.sh"
# A short directory: Unix socket paths are limited to about 108 bytes. Not /tmp: that is memory here.
# A short directory, on disk: /run/user where there is one (Linux), else /var/tmp (FreeBSD).
if [ -n "${OTO_SMOKE_DIR:-}" ]; then R=$OTO_SMOKE_DIR
else mkdir -p "/run/user/$(id -u)/oto" 2>/dev/null && R=/run/user/$(id -u)/oto/lt-$$ || R=/var/tmp/oto-lt-$$; fi
H=$R/home
[ -n "${OTO_SMOKE_DIR:-}" ] || mkdir -p "$(dirname "$R")"
rm -rf "$R"; mkdir -p "$H/.config"; chmod 700 "$R"
B=$WT/Packages
LW=$(oto_product otorongo-shell loginwindow)
LK=$(oto_product otorongo-shell oto-lock)
BAR=$(oto_product otorongo-shell SystemUIServer)
WS=$(oto_product otorongo-windowserver WindowServer)
VK=$(oto_product otorongo-windowserver oto-vkeyboard)
VP=$(oto_product otorongo-windowserver oto-vpointer)
BS=$(oto_product otorongo-services bootstrapd)
cat >"$R/lock-wrapper.sh" <<WRAP
#!/bin/sh
exec env OTO_LOCK_TRACE=1 "$LK" --fake-auth open-sesame >>"$R/lock.out" 2>>"$R/lock.err"
WRAP
chmod +x "$R/lock-wrapper.sh"
: >"$R/lock.out"; : >"$R/lock.err"
mkfifo "$R/keys"
env -i HOME=$H PATH=/usr/local/bin:/usr/bin:/bin XDG_RUNTIME_DIR=$R OTO_MENUBAR_TRACE=1 OTO_MENUBAR_EXTRAS= \
    "$LW" --autologin --headless --windowserver "$WS" --bootstrapd "$BS" --lock "$R/lock-wrapper.sh" \
    --shell-service "com.otorongo.SystemUIServer=$BAR" >"$R/lw.log" 2>&1 &
lw=$!
cleanup() { exec 3>&- 2>/dev/null; kill $lw 2>/dev/null; wait $lw 2>/dev/null; }
i=0; while [ $i -lt 50 ] && ! grep -q '^menubar: ready' "$R/lw.log" 2>/dev/null; do sleep 0.2; i=$((i + 1)); done
grep -q '^menubar: ready' "$R/lw.log" || { echo "the menu bar did not start (kept in $R)"; cat "$R/lw.log"; cleanup; exit 1; }
env XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY=$R/otorongo/wayland-0 "$VK" <"$R/keys" >"$R/vk.out" 2>&1 &
exec 3>"$R/keys"
sleep 1
ok=1
count() { grep -c "^$1" "$R/lock.out"; }
waitfor() {   # waitfor PATTERN FILE SECONDS
    i=0; while [ $i -lt $(($3 * 5)) ] && ! grep -q "$1" "$2"; do sleep 0.2; i=$((i + 1)); done
    grep -q "$1" "$2"
}
fail() { echo "FAIL: $1"; ok=0; }

echo "--- the system menu: Lock Screen"
grep -q '^locked' "$R/lock.out" && fail "the screen was locked before anyone asked"
{ sleep 0.3; printf 'm 27 10\np\nr\n'; sleep 4; } | env XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY=$R/otorongo/wayland-0 "$VP" 1024 768 >/dev/null 2>&1 &
POINTER=$!
# Up selects the last item (Log Out), Up again the one above it (Lock Screen); Return chooses it.
{ sleep 1; echo "k 103"; sleep 0.2; echo "k 103"; sleep 0.2; echo "k 28"; sleep 0.2; } >&3
waitfor '^menubar: locking the screen' "$R/lw.log" 3 || fail "the menu item did not ask for the lock"
waitfor '^locked' "$R/lock.out" 5 || fail "the screen did not lock from the menu"
wait "$POINTER" 2>/dev/null
grep -q 'lock requested' "$R/lw.log" || fail "loginwindow was not asked for the lock"
sleep 1   # the lock surface takes the keyboard
{ echo "t wrong"; sleep 0.3; echo "k 28"; sleep 1.5; } >&3
grep -q '^refused' "$R/lock.out" || fail "a wrong password was not refused"
grep -q '^unlocked' "$R/lock.out" && fail "a wrong password unlocked"
{ echo "t open-sesame"; sleep 0.3; echo "k 28"; } >&3
waitfor '^unlocked' "$R/lock.out" 5 || fail "the right password did not unlock"
sleep 1
[ "$(count locked)" = 1 ] || fail "the lock started again by itself after unlocking ($(count locked) times)"
grep -q '^menubar: idle lock' "$R/lw.log" && fail "an idle lock was armed with no setting"

echo "--- the idle time"
# What the Screen Effects pane writes: 3 s, ask for the password. SystemUIServer sees the file change.
cat >"$H/.config/org.otorongo.screensaver.plist.new" <<PL
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>idleTime</key><integer>3</integer><key>askForPassword</key><integer>1</integer></dict></plist>
PL
mv "$H/.config/org.otorongo.screensaver.plist.new" "$H/.config/org.otorongo.screensaver.plist"
waitfor '^menubar: idle lock after 3 s' "$R/lw.log" 3 || fail "SystemUIServer did not read the new setting"
# No input from here on.
waitfor '^menubar: idle$' "$R/lw.log" 8 || fail "the compositor never said the session was idle"
n=0; while [ "$(count locked)" -lt 2 ] && [ $n -lt 60 ]; do sleep 0.1; n=$((n + 1)); done   # the first `locked` is the menu's
[ "$(count locked)" = 2 ] || fail "the screen did not lock when idle"
sleep 1
{ echo "t open-sesame"; sleep 0.3; echo "k 28"; } >&3
n=0; while [ "$(count unlocked)" -lt 2 ] && [ $n -lt 50 ]; do sleep 0.1; n=$((n + 1)); done
[ "$(count unlocked)" = 2 ] || fail "the right password did not unlock the idle lock"
# Input has returned; with a 3 s time it idles again, which is a third lock: not asked of this run.
exec 3>&-
[ "$(grep -c '^menubar: idle$' "$R/lw.log")" -ge 1 ] || fail "no idle was traced"
kill $lw 2>/dev/null; wait $lw 2>/dev/null
if [ $ok = 1 ]; then [ -n "${OTO_SMOKE_DIR:-}" ] || rm -rf "$R"; echo "lock-trigger: ok"; exit 0; fi
echo "lock-trigger: failed (kept in $R)"; cat "$R/lock.out" "$R/lock.err" | tail -8; tail -12 "$R/lw.log"; exit 1
