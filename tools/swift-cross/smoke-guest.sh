#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Smoke test of the aarch64 toolchain tar, run in an aarch64 AbyssBSD (or FreeBSD) guest as root. usage:
#   smoke-guest.sh TAR   (mounts a tmpfs on /opt unless it is mounted already, unpacks, compiles and runs two programs)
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
