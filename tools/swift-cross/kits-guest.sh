#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# In an aarch64 AbyssBSD guest as root (D8a): install only the swift-runtime and otorongo-kits packages, with no Swift toolchain,
# and run the program that draws through the kits. usage: kits-guest.sh RUNTIME_PKG KITS_PKG PROOF_TAR
set -e
rt=${1:?runtime pkg}; kits=${2:?kits pkg}; proof=${3:?proof tar}
mkdir -p /opt; mount | grep -q " on /opt " || mount -t tmpfs -o size=1g tmpfs /opt
[ ! -e /usr/local/swift6-aarch64 ]; unset LD_LIBRARY_PATH
ASSUME_ALWAYS_YES=yes pkg add "$rt"
ASSUME_ALWAYS_YES=yes pkg add "$kits"
tar -xf "$proof" -C /opt
cd /opt/kitproof
export LD_LIBRARY_PATH=/opt/kitproof/libs FONTCONFIG_FILE=/opt/kitproof/fc/fonts.conf
l=$(ldd ./oto-dockshot)
printf '%s\n' "$l" | grep -E "OtoAppKit|CoreGraphics|swiftCore|Foundation.so" | sed 's/(0x.*//'
chk() { d=$1; shift; "$@" || { echo "kits-guest: FAILED: $d"; exit 1; }; }
chk "a library is not found" sh -c '! printf "%s\n" "$1" | grep "not found"' _ "$l"
chk "AppKit is not from the kits package" sh -c 'printf "%s\n" "$1" | grep "/usr/local/lib/otorongo/libOtoAppKit.so"' _ "$l" >/dev/null
chk "Swift is not from the runtime package" sh -c 'printf "%s\n" "$1" | grep "/usr/local/lib/swift-runtime/libswiftCore.so"' _ "$l" >/dev/null
./oto-dockshot empty /opt/kitproof/dock.png
ls -la /opt/kitproof/
chk "no PNG was written" test -s /opt/kitproof/dock.png
chk "not a PNG" sh -c 'head -c 4 /opt/kitproof/dock.png | od -An -tx1 | tr -d " " | grep 89504e47' >/dev/null
pkg delete -y otorongo-kits >/dev/null
chk "the program still starts without the kits package" sh -c '! ./oto-dockshot empty /opt/kitproof/dock2.png >/dev/null 2>&1'
echo "kits package smoke test passed"
