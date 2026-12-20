#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Make the aarch64 package of Otorongo's kits (D8a): the shared libraries every Otorongo program links (CoreGraphics, the text
# kits, Appearance, AppKit, the platform and IPC libraries), from a cross-built release build of the shell package
# (build-package.sh PKG SCRATCH -c release). They install into /usr/local/lib/otorongo, which the package registers with
# ldconfig. On amd64 the same libraries are part of the x11/otorongo port's package; aarch64 has no ports build yet.
#   make-kits-pkg.sh RELEASE_DIR [OUTDIR]   -> OUTDIR/otorongo-kits-<version>.pkg   (default $B/pkgout-kits)
set -e
. "$(dirname "$0")/env.sh"
rel=${1:?the release directory of the cross build (SCRATCH/aarch64-unknown-freebsd/release)}
out=${2:-$B/pkgout-kits}
ver=0.7.0
libdir=/usr/local/lib/otorongo
w=$B/pkgwork-kits
rm -rf "$w"; mkdir -p "$w/root$libdir" "$w/root/usr/local/libdata/ldconfig" "$w/meta" "$out"
n=0
for l in "$rel"/lib*.so; do
	file "$l" | grep -q 'ELF.*aarch64' || { echo "make-kits-pkg: $l is not an aarch64 library"; exit 1; }
	cp -p "$l" "$w/root$libdir/"; n=$((n + 1))
done
[ $n -ge 6 ] || { echo "make-kits-pkg: expected the six kit libraries in $rel, found $n"; exit 1; }
echo $libdir > "$w/root/usr/local/libdata/ldconfig/otorongo"
( cd "$w/root" && find ./usr \( -type f -o -type l \) | sed 's|^\.||' | sort ) > "$w/plist"
size=$(du -sk "$w/root" | cut -f1)
cat > "$w/meta/+MANIFEST" <<M
name: otorongo-kits
version: "$ver"
origin: x11/otorongo-kits
comment: "Otorongo's kits (CoreGraphics, text, Appearance, AppKit, platform, IPC) as shared libraries"
maintainer: abyssbsd@localhost
www: https://github.com/JamesKane/Otorongo
abi: "FreeBSD:15:aarch64"
arch: "freebsd:15:aarch64:64"
prefix: /usr/local
licenselogic: single
licenses: ["BSD2CLAUSE"]
flatsize: $((size * 1024))
deps: { swift-runtime: { origin: lang/swift-runtime, version: "6.4" } }
desc: <<EOD
The shared libraries of Otorongo's kits in $libdir, registered with ldconfig; Otorongo's programs link them.
EOD
scripts: {
  post-install: "/etc/rc.d/ldconfig restart >/dev/null 2>&1 || /sbin/ldconfig -m $libdir || :"
  post-deinstall: "/etc/rc.d/ldconfig restart >/dev/null 2>&1 || :"
}
M
pkg create -M "$w/meta/+MANIFEST" -r "$w/root" -p "$w/plist" -f txz -o "$out" 2>&1 | tail -5
ls -la "$out"/otorongo-kits-*.pkg
