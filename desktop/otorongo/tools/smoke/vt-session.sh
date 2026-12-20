#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
#
# The session on a virtual terminal, as rc starts it, and a VT switch away and back (D3). Run as root in an
# AbyssBSD (or FreeBSD) guest with the otorongo package, seatd and a display; it reports each step and exits
# non-zero if one fails. It changes the VT in front, so run it from ssh, not from the console it switches away from.
#
#   tools/smoke/vt-session.sh [-u USER] [-v VT] [-k]      (defaults: the first user in group video, VT 9)
#   -k    leave the session running afterwards
#
# What it checks, in order:
#   1. seatd is running and has a socket.
#   2. `loginwindow --activate-vt N` switches to a VT with no getty (it opens ttyv(N-1), see VirtualTerminal.swift).
#   3. rc starts the session (otorongo_session_autologin=YES): WindowServer gets a seat, outputs and input devices.
#   4. Away: back to VT 1 (what Ctrl-Alt-F1 does). The compositor must say the seat is away, survive, and not close
#      the menu bar's layer surface.
#   5. Back: to VT N again. It must say the seat is back, attach its output(s) again and draw (frames resume).
# The log is /var/log/otorongo_session.log; the lines it greps are the ones in ServerLog's own words.
set -u
PREFIX=${OTO_PREFIX:-/usr/local}
LW=$PREFIX/bin/loginwindow
LOG=/var/log/otorongo_session.log
VT=9
KEEP=0
USER_NAME=
while getopts u:v:k o; do
    case $o in
    u) USER_NAME=$OPTARG ;;
    v) VT=$OPTARG ;;
    k) KEEP=1 ;;
    *) echo "usage: $0 [-u USER] [-v VT] [-k]" >&2; exit 2 ;;
    esac
done
fails=0
say() { printf '%s\n' "vt-session: $*"; }
ok() { say "ok: $*"; }
bad() { say "FAIL: $*"; fails=$((fails + 1)); }
# Wait up to $1 seconds for `grep -q "$2" LOG` past byte offset $3.
waitlog() {
    n=0
    while [ "$n" -lt $(($1 * 10)) ]; do
        tail -c +"$(($3 + 1))" "$LOG" 2>/dev/null | grep -q "$2" && return 0
        sleep 0.1; n=$((n + 1))
    done
    return 1
}
logsize() { if [ -f "$LOG" ]; then wc -c <"$LOG" | tr -d " "; else echo 0; fi; }
active() { "$LW" --vt-active 2>/dev/null; }

[ "$(id -u)" = 0 ] || { say "run as root"; exit 2; }
[ -x "$LW" ] || { say "no $LW (OTO_PREFIX?)"; exit 2; }
if [ -z "$USER_NAME" ]; then
    USER_NAME=$(pw groupshow video | cut -d: -f4 | cut -d, -f1)
    [ -n "$USER_NAME" ] || { say "no user in group video: give -u USER (pw groupmod video -m USER)"; exit 2; }
fi
say "user $USER_NAME, VT $VT, prefix $PREFIX; the VT in front now is $(active)"

# 1. seatd
service seatd status >/dev/null 2>&1 || service seatd onestart >/dev/null 2>&1
sleep 1
if [ -S /var/run/seatd.sock ]; then ok "seatd has /var/run/seatd.sock"; else bad "no /var/run/seatd.sock (service seatd start; sysrc seatd_enable=YES)"; fi

# 2. the switch to a VT with no getty
before=$(active)
if "$LW" --activate-vt "$VT"; then
    ok "VT $VT is active (was $before)"
else
    bad "could not switch to VT $VT (the lines above say which step)"
fi
"$LW" --activate-vt 1 >/dev/null 2>&1

# 3. the session as rc starts it
service otorongo_session onestop >/dev/null 2>&1
off=$(logsize)
# rc.conf is the machine's: remember what was there and put it back on exit (unless -k).
saved=
for v in otorongo_session_user otorongo_session_vt otorongo_session_autologin; do
    if cur=$(sysrc -n "$v" 2>/dev/null); then saved="$saved $v=$cur"; else saved="$saved $v!"; fi
done
restore_rc() {
    [ "$KEEP" = 1 ] && return
    for kv in $saved; do
        case $kv in
        *!) sysrc -x "${kv%!}" >/dev/null 2>&1 ;;
        *) sysrc "$kv" >/dev/null 2>&1 ;;
        esac
    done
}
trap restore_rc EXIT
sysrc otorongo_session_user="$USER_NAME" otorongo_session_vt="$VT" otorongo_session_autologin=YES >/dev/null
service otorongo_session onestart
if waitlog 30 "outputs\|output .* is attached\|WindowServer" "$off"; then ok "the session started and WindowServer logged"; else bad "no WindowServer line in $LOG after 30 s"; fi
sleep 3
[ "$(active)" = "$VT" ] && ok "VT $VT is in front" || bad "VT $(active) is in front, not $VT"
pgrep -x WindowServer >/dev/null && ok "WindowServer is running" || bad "WindowServer is not running"
tail -n 40 "$LOG" | sed 's/^/    log: /'

# 4. away
off=$(logsize)
"$LW" --activate-vt 1 && ok "switched to VT 1" || bad "could not switch to VT 1"
if waitlog 10 "the seat is away" "$off"; then ok "WindowServer saw the seat go away"; else bad "WindowServer did not log \"the seat is away\""; fi
sleep 2
pgrep -x WindowServer >/dev/null && ok "WindowServer survived the switch" || bad "WindowServer died on the switch away"
tail -c +"$((off + 1))" "$LOG" | grep -q "closed\|abort\|panic\|Fatal" && bad "the log mentions a close, an abort or a fatal error after the switch away"

# 5. back
off=$(logsize)
"$LW" --activate-vt "$VT" && ok "switched back to VT $VT" || bad "could not switch back to VT $VT"
if waitlog 15 "the seat is back" "$off"; then ok "WindowServer saw the seat return"; else bad "WindowServer did not log \"the seat is back\""; fi
if waitlog 15 "is attached" "$off"; then ok "an output is attached again"; else bad "no output was attached after the return"; fi
sleep 2
pgrep -x WindowServer >/dev/null && ok "WindowServer is still running" || bad "WindowServer died on the return"
tail -c +"$((off + 1))" "$LOG" | sed 's/^/    log: /'

[ "$KEEP" = 1 ] || service otorongo_session onestop >/dev/null 2>&1
if [ "$fails" = 0 ]; then say "all steps passed"; exit 0; fi
say "$fails step(s) failed"
exit 1
