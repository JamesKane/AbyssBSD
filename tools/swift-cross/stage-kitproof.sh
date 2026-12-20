#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# The program that proves the kits package (D8a): oto-dockshot, which draws the Dock through AppKit, CoreGraphics, the text
# kits and Appearance into a PNG with no display, from a cross-built release build of the shell package, with its resource
# bundles and only the third-party libraries (cairo, freetype, ...) it needs. Not the Swift runtime and not the kits: the
# guest gets those from the two packages.   stage-kitproof.sh RELEASE_DIR [OUT.tar]
set -e
. "$(dirname "$0")/env.sh"
rel=${1:?release dir}; out=${2:-$B/kitproof-aarch64.tar}
PK=$B/pkgprefix/usr/local/lib
w=$B/kitproof; rm -rf "$w"; mkdir -p "$w/kitproof/libs" "$w/kitproof/fc"
cp "$rel/oto-dockshot" "$w/kitproof/"
for r in "$rel"/*_*.resources "$rel"/*_*.bundle; do [ -d "$r" ] && cp -R "$r" "$w/kitproof/"; done
needed() { readelf -d "$1" 2>/dev/null | sed -n 's/.*Shared library: \[\(.*\)\]/\1/p'; }
: > "$w/todo"; : > "$w/seen"; echo "$rel/oto-dockshot" >> "$w/todo"
for l in "$rel"/lib*.so; do echo "$l" >> "$w/todo"; done
while [ -s "$w/todo" ]; do
	f=$(head -1 "$w/todo"); sed -i '' 1d "$w/todo"
	for n in $(needed "$f"); do
		grep -qx "$n" "$w/seen" && continue; echo "$n" >> "$w/seen"
		if [ -e "$PK/$n" ]; then p=$(readlink -f "$PK/$n"); cp -n "$p" "$w/kitproof/libs/$n"; echo "$p" >> "$w/todo"; fi
	done
done
cat > "$w/kitproof/fc/fonts.conf" <<'F'
<?xml version="1.0"?><!DOCTYPE fontconfig SYSTEM "fonts.dtd">
<fontconfig><dir>/opt/kitproof/fonts</dir><cachedir>/opt/kitproof/fccache</cachedir></fontconfig>
F
tar -C "$w" -cf "$out" kitproof
ls -la "$out"; ls "$w/kitproof/libs" | wc -l
