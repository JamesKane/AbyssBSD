#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Step 2: stock sway on seatd, pixman renderer, VT 9, 15 s, then back to VT 1.
m() { echo "STEP2 $*" > /dev/ttyu2; }
printf 'output * bg #336699 solid_color\n' > /var/tmp/oto-sway.conf
sync; m start
/usr/local/bin/loginwindow --activate-vt 9 >/dev/null 2>&1; m "vt9 rc=$?"
sync
env -i HOME=/home/jkane PATH=/usr/local/bin:/usr/bin:/bin XDG_RUNTIME_DIR=/var/tmp/oto-xdg WLR_RENDERER=pixman LIBSEAT_BACKEND=seatd WLR_DRM_DEVICES=/dev/dri/card0 \
  timeout 15 su jkane -c 'sway -c /var/tmp/oto-sway.conf' > /var/tmp/oto-step2-sway.log 2>&1
m "sway rc=$?"
/usr/local/bin/loginwindow --activate-vt 1 >/dev/null 2>&1; m "vt1 rc=$?"
sync; m done
