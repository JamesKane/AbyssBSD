#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Copy new kernel message lines to the debug serial port (ttyu2) until killed.
n=0
while :; do
  dmesg | awk -v n=$n 'NR>n' > /var/tmp/oto-mirror.new
  c=$(wc -l < /var/tmp/oto-mirror.new)
  if [ "$c" -gt 0 ]; then cat /var/tmp/oto-mirror.new > /dev/ttyu2; n=$((n+c)); fi
  sleep 0.2
done
