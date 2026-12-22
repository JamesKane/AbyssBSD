#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# metal.sh: C1 and C2 on the real display: WindowServer run on the DRM output, alone, then with GL and hostile clients
S=/usr/local/libexec/otorongo-smoke; W=/usr/local/bin/WindowServer; D=/var/run/user/1001/c; O=/tmp/metal
rm -rf $D; mkdir -p $D $O; chown live $D $O; chmod 700 $D
service otorongo_session onestop >/dev/null 2>&1; sleep 1
E="env XDG_RUNTIME_DIR=$D HOME=/var/home/live LIBSEAT_BACKEND=seatd PATH=/bin:/usr/bin:/usr/local/bin"
as() { su -m live -c "$E $1"; }
vidcontrol -s 9 < /dev/ttyv0
echo "== C1: 900 frames alone"; as "timeout 25 $W run --frames 900" 2>&1 | tee $O/c1.txt | cut -c1-140
sleep 1; vidcontrol -s 9 < /dev/ttyv0
echo "== C2: 1200 frames, hostile clients and a full-speed GL program on the same display"
as "timeout 35 $W run --frames 1200 --socket $D/w" > $O/c2.txt 2>&1 &
i=0; until as "env WAYLAND_DISPLAY=$D/w $S/oto-present --probe" 2>/dev/null || [ $i -gt 60 ]; do sleep 0.1; i=$((i+1)); done
as "env WAYLAND_DISPLAY=$D/w $S/oto-present 480" > $O/present.txt 2>&1 & p=$!
for a in "flood 6" hard zombie deaf churn decorated; do as "env WAYLAND_DISPLAY=$D/w timeout 14 $S/oto-adversary $a" > "$O/adv-${a%% *}.txt" 2>&1 & done
as "env WAYLAND_DISPLAY=$D/w timeout 12 /usr/local/bin/glmark2-es2-wayland -b jellyfish:duration=8" > $O/gl.txt 2>&1 &
wait $p; echo "present: $(tail -1 $O/present.txt)"; wait
cut -c1-140 $O/c2.txt; grep -a FPS $O/gl.txt; tail -qn1 $O/adv-*.txt | cut -c1-140
vidcontrol -s 1 < /dev/ttyv0; dmesg | tail -4 | cut -c1-160; rm -rf $D
