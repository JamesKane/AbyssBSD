// SPDX-License-Identifier: BSD-2-Clause
//
// The WindowServer executable (PHASE2.md). The binary is also its own bench:
// flags in, a verdict out, a non-zero exit when an assertion fails.
//
//   WindowServer run             [--socket PATH] [--privileged-socket PATH]
//   WindowServer headless        --socket PATH [--privileged-socket PATH] [--width N] [--height N] [--hz N]
//                                [--frames N]
//   WindowServer headless        [--width N] [--height N] [--hz N] [--frames N] [--nodes N]
//                                [--assert-missed-permille N]
//   WindowServer bench-metronome [--hz N] [--frames N] [--surfaces N]
//                                [--assert-missed-permille N] [--assert-cost-p99-us N]
//   WindowServer bench-alloc     [--frames N] [--nodes N]
//
// `run` is a session on DRM, or nested inside another Wayland compositor
// (wlroots chooses from the environment); `headless --socket` is the same
// session on headless outputs, for tests and loginwindow's own. Without
// `--socket`, `headless` is the scene bench of P2.2–P2.4.

import CAllocProbe
import Foundation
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
        usage: WindowServer run             [--socket PATH] [--privileged-socket PATH]
               WindowServer headless        --socket PATH [--privileged-socket PATH] [--width N] [--height N]
                                            [--hz N] [--frames N]
               WindowServer headless        [--width N] [--height N] [--hz N] [--frames N] [--nodes N]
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
var paths: [String: String] = [:]
let pathOptions: Set<String> = ["socket", "privileged-socket", "capture"]
while let flag = args.popFirst() {
    guard flag.hasPrefix("--"), let v = args.popFirst() else { usage() }
    let name = String(flag.dropFirst(2))
    if pathOptions.contains(name) { paths[name] = v; continue }
    guard let n = Int(v), n >= 0 else { usage() }
    options[name] = n
}
let known: Set<String> = ["width", "height", "hz", "frames", "nodes", "surfaces",
                          "assert-missed-permille", "assert-cost-p99-us"]
for k in options.keys where !known.contains(k) { say(2, "WindowServer: unknown option --\(k)"); usage() }

/// A session: serve clients until told to stop (or for `--frames` frames).
@MainActor func session(_ kind: WlrootsSession.Kind) -> Never {
    let server: Server
    do {
        server = try Server(kind, socket: paths["socket"], privilegedSocket: paths["privileged-socket"],
                            places: DefaultsPlaces() ?? MemoryPlaces(),
                            keyboardDefaults: UserDefaults(suiteName: "org.otorongo.WindowServer"))
    } catch {
        say(2, "WindowServer: \(error)")
        exit(1)
    }
    if case .auto = kind { Server.requestRealtime() }
    let outs = server.outputs.map { "\($0.name) (\($0.backendName))" }.joined(separator: ", ")
    let privileged = server.compositor.privilegedSocketPath.map { " and \($0)" } ?? ""
    say(2, "WindowServer: serving \(server.compositor.socketPath)\(privileged) on \(outs)")
    if let frames = options["frames"], frames > 0 {
        for _ in 0..<frames { server.frame() }
    } else {
        server.run()
    }
    // `--capture FILE`: the main display as it last was, a binary PPM.
    if let file = paths["capture"] {
        guard let cap = server.outputs.first?.captureRGB() else { say(2, "WindowServer: no capture"); exit(1) }
        var data = Array("P6\n\(cap.width) \(cap.height)\n255\n".utf8)
        data += cap.rgb
        guard FileManager.default.createFile(atPath: file, contents: Data(data)) else {
            say(2, "WindowServer: could not write \(file)")
            exit(1)
        }
    }
    exit(0)
}

if mode == "run" { session(.auto) }
if mode == "headless", paths["socket"] != nil {
    let hz = Int32(max(options["hz"] ?? 60, 1))
    session(.headless(sizes: [.init(Int32(options["width"] ?? 1024), Int32(options["height"] ?? 768))],
                      refreshMilliHz: hz * 1000))
}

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
