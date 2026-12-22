#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# reset.sh MODE: on the X870E, a live session with programs open; MODE reset = a chip reset in the middle, none = control
mode=$1; L=/var/log/otorongo_session.log
service otorongo_session onestop >/dev/null 2>&1; sleep 1; service otorongo_session onestart >/dev/null
i=0; until tail -c 4000 $L | grep -q "session is up" || [ $i -gt 30 ]; do sleep 0.5; i=$((i+1)); done; sleep 4
U="env XDG_RUNTIME_DIR=/var/run/user/1001 WAYLAND_DISPLAY=/var/run/user/1001/otorongo/wayland-0 HOME=/var/home/live OTO_RUNTIME_DIR=/var/run/user/1001/otorongo GDK_BACKEND=wayland PATH=/bin:/usr/bin:/usr/local/bin"
r() { su -m live -c "$U $1 >/tmp/app-$2.log 2>&1 &" ; }
rm -f /tmp/app-*.log
r /usr/local/Applications/TextEdit.app/Contents/FreeBSD/TextEdit textedit
r /usr/local/Applications/Terminal.app/Contents/FreeBSD/Terminal terminal
r /usr/local/bin/gtk3-demo gtk
r "/usr/local/bin/glmark2-es2-wayland -b jellyfish:duration=4 -b jellyfish:duration=4" gl
sub() { sysctl -n dev.drmn.0.render | grep -oE '^[0-9]+'; }
who() { for p in WindowServer Dock Finder SystemUIServer TextEdit Terminal gtk3-demo glmark2-es2-wayland Installer; do printf "%s=%s " $p "$(pgrep -x $(echo $p | cut -c1-19) | tr '\n' ,)"; done; echo; }
sleep 5; echo "before: $(who)"; ps -axo comm,pid -U live | grep -c .; a=$(sub); sleep 1; b=$(sub); echo "jobs in a second: $((b-a))"
n=$(wc -c < $L); m=$(dmesg | wc -l)
[ "$mode" = reset ] && sysctl dev.drmn.0.chip_reset=1 >/dev/null
sleep 9; echo "after: $(who)"
echo "-- kernel"; dmesg | tail -n +$((m+1)) | grep -a "finished\|did not\|FAILED\|panic\|frames" | cut -c1-140 | tail -6
echo "-- session log"; tail -c +$((n+1)) $L | cut -c1-200 | tail -15
echo "-- apps"; for f in /tmp/app-*.log; do echo "$f: $(tail -3 $f | tr '\n' '|' | cut -c1-300)"; done
r "/usr/local/bin/glmark2-es2-wayland -b jellyfish:duration=2" gl2; sleep 6; grep -a "FPS" /tmp/app-gl2.log | cut -c1-80; tail -2 /tmp/app-gl2.log
ls /var/coredumps /var/home/live/*.core /*.core 2>/dev/null
