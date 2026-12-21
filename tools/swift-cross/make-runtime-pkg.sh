#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Make the Swift runtime package (D8a): only the shared libraries a Swift program needs at run time (the standard library,
# concurrency, regular expressions, Dispatch and Foundation with its ICU data; about 85 MB), with no compiler and no SDK.
# Programs built by the toolchain package find them through the loader's hints (the package registers its directory with
# ldconfig), so a system running Otorongo needs this package and not the toolchain (Q4, spike G).
#   make-runtime-pkg.sh aarch64 [OUTDIR]   from the aarch64 toolchain tar ($B/swift-aarch64-freebsd15.2.tar)
#   make-runtime-pkg.sh amd64   [OUTDIR]   from the installed lang/swift6 (/usr/local/swift6) on this host, but with
#                                          libdispatch from build-dispatch-amd64.sh (its timers do not spin)
# Output: OUTDIR/swift-runtime-<version>.pkg (default $B/pkgout-runtime-<arch>). Runs on the amd64 build server; the
# architecture is what the manifest says, since `pkg create` only packs a tree.
set -e
. "$(dirname "$0")/env.sh"
arch=${1:?aarch64 or amd64}
out=${2:-$B/pkgout-runtime-$arch}
libdir=/usr/local/lib/swift-runtime
w=$B/pkgwork-runtime-$arch
rm -rf "$w"; mkdir -p "$w/root$libdir" "$w/root/usr/local/libdata/ldconfig" "$w/root/usr/local/share/licenses/swift-runtime" "$w/meta" "$out"
case $arch in
aarch64)
	ver=6.4.4
	src=$w/src; mkdir -p "$src"
	tar -xf "$B/swift-aarch64-freebsd15.2.tar" -C "$src" --strip-components 1
	from=$src/sdk/usr/lib/swift/freebsd ;;
amd64)
	# _1: our libdispatch in place of the package's.
	ver=$(pkg query %v swift6 | sed 's/[,_].*//')_1
	sh "$(dirname "$0")/build-dispatch-amd64.sh"
	from=/usr/local/swift6/usr/local/lib/swift/freebsd ;;
*) echo "unknown architecture $arch"; exit 2 ;;
esac
# The set from spike G, plus what a debug build and the other standard modules name.
for l in swiftCore swift_Concurrency swift_StringProcessing swift_RegexParser swiftSynchronization swiftObservation \
	swiftGlibc swiftSwiftOnoneSupport swiftRegexBuilder swiftDistributed swift_Builtin_float swift_Volatile swiftDispatch \
	BlocksRuntime dispatch Foundation FoundationEssentials FoundationInternationalization _FoundationICU; do
	cp -p "$from/lib$l.so" "$w/root$libdir/"
done
[ "$arch" = aarch64 ] || cp -p "$B/dispatch-amd64/libdispatch.so" "$w/root$libdir/"
echo $libdir > "$w/root/usr/local/libdata/ldconfig/swift-runtime"
cat > "$w/root/usr/local/share/licenses/swift-runtime/LICENSE" <<L
The Swift runtime libraries (the standard library, concurrency, Dispatch, Foundation and their dependencies) are
Apache License 2.0 with the Runtime Library Exception (https://www.swift.org/LICENSE.txt). Foundation also carries
ICU data (Unicode License, https://www.unicode.org/license.txt). Built from the sources pinned in
tools/swift-cross/sources.lock (aarch64) or taken from lang/swift6 (amd64), except amd64's libdispatch, built from
sources.lock. libdispatch is modified: tools/swift-cross/0002-libdispatch-freebsd-timers.patch.
L
( cd "$w/root" && find ./usr \( -type f -o -type l \) | sed 's|^\.||' | sort ) > "$w/plist"
size=$(du -sk "$w/root" | cut -f1)
cat > "$w/meta/+MANIFEST" <<M
name: swift-runtime
version: "$ver"
origin: lang/swift-runtime
comment: "Swift $ver runtime libraries and Foundation (shared, without the compiler)"
maintainer: abyssbsd@localhost
www: https://github.com/swiftlang/swift
abi: "FreeBSD:15:$arch"
arch: "freebsd:15:$arch:64"
prefix: /usr/local
licenselogic: multi
licenses: ["APACHE20"]
flatsize: $((size * 1024))
desc: <<EOD
The shared libraries Swift programs need at run time, in $libdir and registered with ldconfig. No compiler.
EOD
scripts: {
  post-install: "/etc/rc.d/ldconfig restart >/dev/null 2>&1 || /sbin/ldconfig -m $libdir || :"
  post-deinstall: "/etc/rc.d/ldconfig restart >/dev/null 2>&1 || :"
}
M
pkg create -M "$w/meta/+MANIFEST" -r "$w/root" -p "$w/plist" -f txz -o "$out" 2>&1 | tail -5
ls -la "$out"/swift-runtime-*.pkg
