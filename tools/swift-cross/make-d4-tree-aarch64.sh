#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Assemble the smoke-script tree of D4 for an aarch64 AbyssBSD guest, as one tar to unpack at / in the guest: a copy of
# desktop/otorongo's tools/ (the smoke scripts and what they call). The programs come from the install made by
# make-otorongo-stage-aarch64.sh; the smokes run against it with OTO_PREFIX=/usr/local (tools/smoke/lib-products.sh).
#   make-d4-tree-aarch64.sh [OUT.tar]       default $D/d4-tree-aarch64.tar
set -eu
. "$(dirname "$0")/env.sh"
here=$(cd "$(dirname "$0")" && pwd)
OTO=$here/../../desktop/otorongo
D=${OTO_STAGE_BUILDS:-$B/d4-aarch64}
[ -d "$OTO/tools" ] || OTO=$D/otopk-src
out=${1:-$D/d4-tree-aarch64.tar}
TREE=${OTO_D4_TREE:-/usr/local/oto-d4}
w=$D/tree-work
rm -rf "$w"; R=$w$TREE
mkdir -p "$R"
cp -R "$OTO/tools" "$R/tools"
rm -rf "$R/tools/icons" "$R/tools/fontstudy" "$R/tools/survey" "$R/tools/unicode" "$R/tools/bench"
tar -C "$w" --uid 0 --gid 0 --uname root --gname wheel -cf "$out" "${TREE#/}"
ls -la "$out"
