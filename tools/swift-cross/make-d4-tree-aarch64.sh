#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Assemble the smoke-script tree of D4 for an aarch64 AbyssBSD guest, as one tar to unpack at / in the guest: a copy of
# desktop/otorongo's tools/ and, for every package built by build-package.sh, the programs, kit libraries and resource
# bundles of its release build under <TREE>/Packages/otorongo-NAME/.build/release, with .build/debug a link to it. The
# smoke scripts in tools/smoke/ look for `Packages/otorongo-NAME/.build/debug/PROGRAM` of the tree they are given, so
# `sh TREE/tools/smoke/session.sh TREE` runs them against the cross-built programs without a compiler in the guest.
#   make-d4-tree-aarch64.sh [OUT.tar]       default $D/d4-tree-aarch64.tar
# Needs the builds of windowserver shell services devtools apps samples in $D/NAME (D=$B/d4-aarch64, override with OTO_STAGE_BUILDS).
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
mkdir -p "$R/Packages"
cp -R "$OTO/tools" "$R/tools"
rm -rf "$R/tools/icons" "$R/tools/fontstudy" "$R/tools/survey" "$R/tools/unicode" "$R/tools/bench"
for p in windowserver shell services devtools apps samples; do
	src=$D/$p/aarch64-unknown-freebsd/release
	dst=$R/Packages/otorongo-$p/.build
	mkdir -p "$dst/release"
	for f in "$src"/*; do
		n=${f##*/}
		if [ -d "$f" ]; then
			case $n in *_*.bundle|*_*.resources) cp -R "$f" "$dst/release/$n";; esac
		elif [ -x "$f" ] && file "$f" | grep -q 'ELF.*aarch64'; then
			install -m 755 "$f" "$dst/release/$n"
		fi
	done
	ln -s release "$dst/debug"
done
tar -C "$w" --uid 0 --gid 0 --uname root --gname wheel -cf "$out" "${TREE#/}"
ls -la "$out"
