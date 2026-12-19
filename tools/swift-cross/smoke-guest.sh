#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Smoke test of the aarch64 toolchain tar, run in an aarch64 AbyssBSD (or FreeBSD) guest as root. usage:
#   smoke-guest.sh TAR [PKG]   (mounts a tmpfs on /opt unless it is mounted already, unpacks, compiles and runs two programs)
set -e
tar_=${1:?tar}
mkdir -p /opt
mount | grep -q " on /opt " || mount -t tmpfs -o size=4g tmpfs /opt
rm -rf /opt/toolchain-aarch64
tar -xf "$tar_" -C /opt
T=/opt/toolchain-aarch64
export PATH=$T/bin:$PATH LD_LIBRARY_PATH=$T/sdk/usr/lib/swift/freebsd
cd /opt
cat > smoke1.swift <<'S'
print("hello from swiftc on aarch64")
S
swiftc -sdk $T/sdk smoke1.swift -o smoke1
[ "$(./smoke1)" = "hello from swiftc on aarch64" ]
cat > smoke2.swift <<'S'
import Foundation
struct P: Codable { var name: String; var n: Int }
@main struct M { static func main() async {
  let e = JSONEncoder(); e.outputFormatting = .sortedKeys   // key order is otherwise random per process
  let d = try! e.encode(P(name: "abyss", n: 7))
  let p = try! JSONDecoder().decode(P.self, from: d)
  let r = await withTaskGroup(of: Int.self) { g in for i in 1...4 { g.addTask { i * i } }; return await g.reduce(0, +) }
  print(String(data: d, encoding: .utf8)!, p.n, r)
} }
S
swiftc -O -parse-as-library -sdk $T/sdk smoke2.swift -o smoke2
[ "$(./smoke2)" = '{"n":7,"name":"abyss"} 7 30' ]
echo "smoke test passed"
# With a package as the second argument: drop the unpacked tree, install the package with pkg(8) (onto its own tmpfs, so
# the guest's disk is not needed) and compile and run a program with the installed toolchain.
pkg_=${2:-}
if [ -n "$pkg_" ]; then
	rm -rf "$T"
	P=/usr/local/swift6-aarch64
	mkdir -p $P; mount | grep -q " on $P " || mount -t tmpfs -o size=3g tmpfs $P
	ASSUME_ALWAYS_YES=yes pkg add "$pkg_"
	[ -x $P/bin/swiftc ]
	export PATH=$P/bin:$PATH LD_LIBRARY_PATH=$P/sdk/usr/lib/swift/freebsd
	cd /opt
	swiftc -O -parse-as-library -sdk $P/sdk smoke2.swift -o smoke3
	[ "$(./smoke3)" = '{"n":7,"name":"abyss"} 7 30' ]
	pkg info swift-aarch64 | head -3
	echo "package smoke test passed"
fi
# With a runtime package as the third argument (D8a): remove the toolchain completely, install only the runtime package and
# run the program the toolchain built. No LD_LIBRARY_PATH, no toolchain directory: the loader finds the libraries
# through the hints the package registered.
rt_=${3:-}
if [ -n "$rt_" ]; then
	umount $P
	rmdir $P 2>/dev/null || true
	[ ! -e $P/bin/swiftc ]
	unset LD_LIBRARY_PATH
	ASSUME_ALWAYS_YES=yes pkg add "$rt_"
	cd /opt
	[ "$(./smoke3)" = '{"n":7,"name":"abyss"} 7 30' ]
	ldd ./smoke3 | grep -E "swift|Foundation" | head -4
	! ldd ./smoke3 | grep -q "not found"
	pkg info swift-runtime | head -3
	pkg delete -y swift-runtime >/dev/null
	! ./smoke3 >/dev/null 2>&1    # without the package the program no longer runs: the test above did not pass by accident
	echo "runtime package smoke test passed"
fi
