#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Step 1: only a VT switch. Away to VT 9 and back to VT 1, markers on the serial port.
m() { echo "STEP1 $*" > /dev/ttyu2; }
sync; m start
/usr/local/bin/loginwindow --activate-vt 9; m "away rc=$?"
sleep 5
/usr/local/bin/loginwindow --activate-vt 1; m "back rc=$?"
sync; m done
