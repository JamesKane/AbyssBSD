#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# PHASE7 S7: hot corners, in a real (headless) session. Screen Effects' Hot Corners tab stores what each corner
# does; the WindowServer watches the pointer and, when it has rested in a corner for 0.3 s, acts: the screen
# effect (the screen lock, since the effects are not built, asked for only with a password) through loginwindow,
# or Exposé. Driven with the virtual pointer, the settings written as the pane writes them:
#   top left   1  start the effect      -> the lock starts after the dwell, not before
#   top right  3  Exposé (by hand)      -> the WindowServer traces it
#   bottom left 2 never                 -> a rest there does nothing
#   a pass through the top right corner shorter than the dwell does nothing.
#
#   tools/smoke/hotcorner.sh [tree]   (build the shell, services and windowserver first; OTO_WS_BUILD,
#                                      OTO_SHELL_BUILD and OTO_SERVICES_BUILD name private scratch directories)
set -u
WT=${1:-$(cd "$(dirname "$0")/../.." && pwd)}
# A short directory, on disk: /run/user where there is one (Linux), else /var/tmp (FreeBSD).
if [ -n "${OTO_SMOKE_DIR:-}" ]; then R=$OTO_SMOKE_DIR
else mkdir -p "/run/user/$(id -u)/oto" 2>/dev/null && R=/run/user/$(id -u)/oto/hc-$$ || R=/var/tmp/oto-hc-$$; fi
H=$R/home
[ -n "${OTO_SMOKE_DIR:-}" ] || mkdir -p "$(dirname "$R")"
rm -rf "$R"; mkdir -p "$H/.config"; chmod 700 "$R"
. "$WT/tools/smoke/lib-products.sh"
LW=$(oto_product otorongo-shell loginwindow); LK=$(oto_product otorongo-shell oto-lock)
WS=$(oto_product otorongo-windowserver WindowServer); VP=$(oto_product otorongo-windowserver oto-vpointer)
BS=$(oto_product otorongo-services bootstrapd)
cat >"$R/lock-wrapper.sh" <<WRAP
#!/bin/sh
exec env OTO_LOCK_TRACE=1 "$LK" --fake-auth open-sesame >>"$R/lock.out" 2>>"$R/lock.err"
WRAP
chmod +x "$R/lock-wrapper.sh"
: >"$R/lock.out"; : >"$R/lock.err"
# What the Screen Effects pane writes: ask for the password; top left 1, top right 3, bottom left 2.
cat >"$H/.config/org.otorongo.screensaver.plist" <<PL
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>askForPassword</key><integer>1</integer><key>cornerTopLeft</key><integer>1</integer>
<key>cornerTopRight</key><integer>3</integer><key>cornerBottomLeft</key><integer>2</integer></dict></plist>
PL
env -i HOME=$H PATH=/usr/local/bin:/usr/bin:/bin XDG_RUNTIME_DIR=$R OTO_WS_TRACE=1 \
    "$LW" --autologin --headless --windowserver "$WS" --bootstrapd "$BS" --lock "$R/lock-wrapper.sh" >"$R/lw.log" 2>&1 &
lw=$!
cleanup() { kill $lw 2>/dev/null; wait $lw 2>/dev/null; }
ok=1
fail() { echo "FAIL: $1"; ok=0; }
waitfor() {   # waitfor PATTERN FILE SECONDS
    i=0; while [ $i -lt $(($3 * 5)) ] && ! grep -q "$1" "$2"; do sleep 0.2; i=$((i + 1)); done
    grep -q "$1" "$2"
}
waitfor 'WindowServer' "$R/lw.log" 10 || true
i=0; while [ $i -lt 50 ] && [ ! -S "$R/otorongo/wayland-0" ]; do sleep 0.2; i=$((i + 1)); done
[ -S "$R/otorongo/wayland-0" ] || { echo "the WindowServer did not start (kept in $R)"; cat "$R/lw.log"; cleanup; exit 1; }
count() { grep -c "$1" "$R/lw.log"; }

# The pointer: pass through the top right (0.1 s, under the dwell), rest in the bottom left (never, 1 s), rest in
# the top right (Exposé, 1 s), then rest in the top left (the effect, until the lock is seen).
{ sleep 1; printf 'm 600 400\n'; sleep 0.3
  printf 'm 1023 0\n'; sleep 0.1; printf 'm 600 400\n'; sleep 1
  printf 'm 0 767\n'; sleep 1; printf 'm 600 400\n'; sleep 0.3
  printf 'm 1023 0\n'; sleep 1; printf 'm 600 400\n'; sleep 0.3
  printf 'm 0 0\n'; sleep 4; } | env XDG_RUNTIME_DIR=$R WAYLAND_DISPLAY=$R/otorongo/wayland-0 "$VP" 1024 768 >"$R/vp.out" 2>&1 &
POINTER=$!
waitfor 'hotcorner topRight expose' "$R/lw.log" 8 || fail "the top right corner did not open Exposé"
[ "$(count 'hotcorner topRight')" = 1 ] || fail "the top right acted $(count 'hotcorner topRight') times (a pass of 0.1 s must not)"
grep -q 'hotcorner bottomLeft' "$R/lw.log" && fail "a corner set to never acted"
grep -q '^locked' "$R/lock.out" && fail "the screen was locked before the top left was reached"
waitfor 'hotcorner topLeft screenEffect' "$R/lw.log" 8 || fail "the top left corner did not start the effect"
waitfor '^locked' "$R/lock.out" 5 || fail "the screen did not lock from the corner"
grep -q 'lock requested' "$R/lw.log" || fail "loginwindow was not asked for the lock"
wait "$POINTER" 2>/dev/null
[ "$(grep -c '^locked' "$R/lock.out")" = 1 ] || fail "the lock started more than once"
cleanup
if [ $ok = 1 ]; then [ -n "${OTO_SMOKE_DIR:-}" ] || rm -rf "$R"; echo "hotcorner: ok"; exit 0; fi
echo "hotcorner: failed (kept in $R)"; tail -8 "$R/lock.out" "$R/lock.err"; tail -15 "$R/lw.log"; exit 1
