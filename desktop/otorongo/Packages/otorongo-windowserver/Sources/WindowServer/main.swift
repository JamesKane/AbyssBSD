// SPDX-License-Identifier: BSD-2-Clause
//
// The WindowServer executable (PHASE2.md). The binary is also its own bench:
// flags in, a verdict out, a non-zero exit when an assertion fails.
//
//   WindowServer headless        [--width N] [--height N] [--hz N] [--frames N] [--nodes N]
//                                [--assert-missed-permille N]
//   WindowServer bench-metronome [--hz N] [--frames N] [--surfaces N]
//                                [--assert-missed-permille N] [--assert-cost-p99-us N]
//   WindowServer bench-alloc     [--frames N] [--nodes N]
//
// `run` (a session on DRM or nested) arrives with the compositor (P2.5).

import CAllocProbe
import WindowServerCore

#if canImport(Glibc)
import Glibc
#endif

func say(_ fd: Int32, _ s: String) {
    var line = Array((s + "\n").utf8)
    _ = line.withUnsafeMutableBufferPointer { write(fd, $0.baseAddress, $0.count) }
}

func usage() -> Never {
    say(2, """
        usage: WindowServer headless        [--width N] [--height N] [--hz N] [--frames N] [--nodes N]
                                            [--assert-missed-permille N]
               WindowServer bench-metronome [--hz N] [--frames N] [--surfaces N]
                                            [--assert-missed-permille N] [--assert-cost-p99-us N]
               WindowServer bench-alloc     [--frames N] [--nodes N]
        """)
    exit(2)
}

var args = CommandLine.arguments.dropFirst()
guard let mode = args.popFirst() else { usage() }
var options: [String: Int] = [:]
while let flag = args.popFirst() {
    guard flag.hasPrefix("--"), let v = args.popFirst(), let n = Int(v), n >= 0 else { usage() }
    options[String(flag.dropFirst(2))] = n
}
let known: Set<String> = ["width", "height", "hz", "frames", "nodes", "surfaces",
                          "assert-missed-permille", "assert-cost-p99-us"]
for k in options.keys where !known.contains(k) { say(2, "WindowServer: unknown option --\(k)"); usage() }

let report: BenchReport
switch mode {
case "headless":
    report = Bench.headless(width: Int32(options["width"] ?? 1024), height: Int32(options["height"] ?? 768),
                            hz: UInt64(max(options["hz"] ?? 60, 1)), frames: max(options["frames"] ?? 120, 1),
                            nodes: options["nodes"] ?? 64, maxMissedPermille: options["assert-missed-permille"])
case "bench-metronome":
    report = Bench.metronome(hz: UInt64(max(options["hz"] ?? 240, 1)), frames: max(options["frames"] ?? 600, 1),
                             surfaces: options["surfaces"] ?? 512,
                             maxMissedPermille: options["assert-missed-permille"],
                             maxCostP99Us: options["assert-cost-p99-us"].map(UInt64.init))
case "bench-alloc":
    report = Bench.allocations(frames: max(options["frames"] ?? 5000, 1), nodes: options["nodes"] ?? 200,
                               probeWorks: { ap_alloc_probe_works() == 1 }, arm: ap_alloc_arm,
                               count: { UInt(ap_alloc_count()) }, disarm: ap_alloc_disarm)
default:
    usage()
}
for line in report.lines { say(1, line) }
for f in report.failures { say(2, "FAIL \(f)") }
if !report.ok { exit(1) }
say(1, "  verdict           ok")
