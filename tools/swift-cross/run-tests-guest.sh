#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# In the aarch64 guest, with the tar from stage-tests.sh unpacked at / (on a tmpfs: the root is small), the sources
# at /opt/otopk (tests find fixtures by their build-time paths: link /home/jkane/swift-build/otopk to it and each
# Packages/otorongo-X/.build/debug to /opt/otorongo/X), fontconfig data in /opt/fc, xkeyboard-config in /opt/xkbd.
export LD_LIBRARY_PATH=/opt/otorongo-libs
export FONTCONFIG_FILE=/opt/fc/fonts/fonts.conf
export XKB_CONFIG_ROOT=/opt/xkbd/xkb
export TMPDIR=/opt/tmp; mkdir -p $TMPDIR
for p in ${PKGS:-platform ipc coregraphics text appearance services appkit apps shell integration devtools windowserver samples}; do
  cd /opt/otorongo/$p || continue
  t=$(ls *.xctest 2>/dev/null | head -1)
  [ -z "$t" ] && { echo "$p: no test bundle"; continue; }
  timeout 600 /opt/otorongo/$p/$t > /opt/tmp/$p.xc.log 2>&1; xrc=$?
  timeout 600 /opt/otorongo/$p/$t --testing-library swift-testing > /opt/tmp/$p.st.log 2>&1; src=$?
  xs=$(grep -E "^\s*Executed [0-9]+ tests" /opt/tmp/$p.xc.log | tail -1 | sed 's/^[ \t]*//')
  ss=$(sed 's/\x1b\[[0-9;]*m//g' /opt/tmp/$p.st.log | grep -E "Test run with" | tail -1)
  echo "$p: xctest rc=$xrc [$xs] | swift-testing rc=$src [$ss]"
done
