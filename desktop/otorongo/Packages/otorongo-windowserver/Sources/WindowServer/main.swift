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
    _ = unsafe line.withUnsafeMutableBufferPointer { unsafe write(fd, $0.baseAddress, $0.count) }
}

func usage() -> Never {
    say(2, """
        usage: WindowServer run             [--socket PATH] [--privileged-socket PATH] [--reduce-effects 1]
               WindowServer headless        --socket PATH [--privileged-socket PATH] [--width N] [--height N]
                                            [--hz N] [--frames N] [--reduce-effects 1]
                                            [--xwayland 0|1] [--x-display-file PATH]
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
let pathOptions: Set<String> = ["socket", "privileged-socket", "capture", "x-display-file"]
while let flag = args.popFirst() {
    guard flag.hasPrefix("--"), let v = args.popFirst() else { usage() }
    let name = String(flag.dropFirst(2))
    if pathOptions.contains(name) { paths[name] = v; continue }
    guard let n = Int(v), n >= 0 else { usage() }
    options[name] = n
}
let known: Set<String> = ["width", "height", "hz", "frames", "nodes", "surfaces", "warmup",
                          "assert-missed-permille", "assert-cost-p99-us", "watch-reply", "reduce-effects", "xwayland"]
for k in options.keys where !known.contains(k) { say(2, "WindowServer: unknown option --\(k)"); usage() }

/// A session: serve clients until told to stop (or for `--frames` frames),
/// then exit. The server is released before the process exits, so its
/// sockets and lock file go with it (loginwindow's SIGTERM ends here too).
@MainActor func session(_ kind: WlrootsSession.Kind) -> Never {
    let status = serve(kind)
    exit(status)
}

@MainActor func serve(_ kind: WlrootsSession.Kind) -> Int32 {
    let server: Server
    // XWayland is opt-in: `--xwayland 1`, else OTO_XWAYLAND, else the
    // `xwayland` key of the WindowServer's defaults (docs/design/FOREIGN-APPS.md §4).
    let settings = UserDefaults(suiteName: "org.otorongo.WindowServer")
    let xwayland = XWindowPolicy.enabled(
        option: options["xwayland"], environment: ProcessInfo.processInfo.environment,
        defaults: settings?.object(forKey: "xwayland") != nil ? settings?.bool(forKey: "xwayland") : nil)
    do {
        server = try Server(kind, socket: paths["socket"], privilegedSocket: paths["privileged-socket"],
                            places: DefaultsPlaces() ?? MemoryPlaces(),
                            keyboardDefaults: settings,
                            xwayland: xwayland, xwaylandDisplayFile: paths["x-display-file"])
    } catch {
        say(2, "WindowServer: \(error)")
        return 1
    }
    defer { server.shutdown() }
    // `--reduce-effects 1` (or OTO_REDUCE_EFFECTS): every effect takes no
    // time, so a bench or a test is deterministic (docs/EFFECTS.md).
    if options["reduce-effects"] == 1 { server.compositor.effectSettings.reduce = true }
    if case .auto = kind { Server.requestRealtime() }
    let outs = server.outputs.map { "\($0.name) (\($0.backendName))" }.joined(separator: ", ")
    let privileged = server.compositor.privilegedSocketPath.map { " and \($0)" } ?? ""
    say(2, "WindowServer: serving \(server.compositor.socketPath)\(privileged) on \(outs), renderer \(server.session.rendererName)")
    if let frames = options["frames"], frames > 0 {
        // `--warmup N`: frames before the measured `--frames`, which the
        // report leaves out.
        for _ in 0..<(options["warmup"] ?? 0) { server.frame() }
        server.beginMeasurement()
        for _ in 0..<frames { server.frame() }
        for line in server.report() { say(1, line) }
    } else {
        server.run()
    }
    // `--capture FILE`: the main display as it last was: a PNG when FILE
    // ends in ".png", a binary PPM otherwise.
    if let file = paths["capture"] {
        guard let cap = server.outputs.first?.captureRGB() else { say(2, "WindowServer: no capture"); return 1 }
        let data: Data
        if file.utf8.reversed().starts(with: ".png".utf8.reversed()) {
            guard let png = Capture.png(width: cap.width, height: cap.height, rgb: cap.rgb) else {
                say(2, "WindowServer: could not encode \(file)")
                return 1
            }
            data = png
        } else {
            data = Data(Array("P6\n\(cap.width) \(cap.height)\n255\n".utf8) + cap.rgb)
        }
        guard FileManager.default.createFile(atPath: file, contents: data) else {
            say(2, "WindowServer: could not write \(file)")
            return 1
        }
    }
    return 0
}

// A serving WindowServer ends on SIGTERM, SIGINT or SIGHUP through its event
// loop (Server). Block them here, before any thread exists, so every thread
// inherits the mask and none takes the default action instead.
if mode == "run" || (mode == "headless" && paths["socket"] != nil) {
    var set = sigset_t()
    unsafe sigemptyset(&set)
    for sig in [SIGTERM, SIGINT, SIGHUP] { unsafe sigaddset(&set, sig) }
    unsafe pthread_sigmask(SIG_BLOCK, &set, nil)
}
if mode == "run" { session(.auto) }
if mode == "headless", paths["socket"] != nil {
    let hz = Int32(max(options["hz"] ?? 60, 1))
    session(.headless(sizes: [.init(Int32(options["width"] ?? 1024), Int32(options["height"] ?? 768))],
                      refreshMilliHz: hz * 1000))
}

/// `bench-alloc --socket PATH`: the whole frame path of a serving
/// WindowServer, clients attached (the bench script starts them): frame
/// clock, dispatch, latch, composite, submit, frame callbacks, presentation
/// feedback, the stage. Warm-up frames first, until the clients are drawing,
/// then the probe counts what the server's one thread allocates, by the
/// object that called the allocator.
///
/// The gate is the WindowServer's own code: this executable (Swift and the C
/// shim) and the Swift runtime and Foundation it calls. Those must make no
/// allocation. libwayland, wlroots and the renderer allocate for every
/// message they marshal and every frame they render (libwayland mallocs a
/// closure per event, pixman per render pass); that is theirs, reported per
/// frame, and not ours to remove.
@MainActor func allocationSession(socket: String) -> Never {
    var r = BenchReport()
    guard ap_alloc_probe_works() == 1 else {
        say(2, "FAIL the allocation probe is blind (see bench-alloc)")
        exit(1)
    }
    let server: Server
    do {
        let hz = Int32(max(options["hz"] ?? 240, 1))
        server = try Server(.headless(sizes: [.init(1024, 768)], refreshMilliHz: hz * 1000),
                            socket: socket, places: MemoryPlaces())
    } catch {
        say(2, "WindowServer: \(error)")
        exit(1)
    }
    let warmup = max(options["warmup"] ?? 240, 1), frames = max(options["frames"] ?? 480, 1)
    for _ in 0..<warmup { server.frame() }
    let commitsBefore = server.compositor.clientCommits
    // `--watch-reply 1`: measure with C6's watch armed on a client's window,
    // as when a menu is on its way (PHASE4 S2.8). Arming is off the frame
    // path and not counted; what takes and times the reply is.
    let watching = (options["watch-reply"] ?? 0) != 0
    let repliesBefore = server.replyLatency.count
    if watching {
        // The client that goes on drawing, not whichever mapped first: one
        // that sits still would never answer.
        guard let t = server.compositor.toplevels.first(where: {
            $0.mapped && $0.appID == "org.otorongo.test.present"
        }) else {
            say(2, "FAIL no window to watch")
            exit(1)
        }
        unsafe server.compositor.stage.expectReply(from: t.surface, inputAt: Mono.now())
    }
    ap_alloc_arm()
    for _ in 0..<frames { server.frame() }
    ap_alloc_disarm()
    // Ours: this executable, the Swift runtime, Foundation, Dispatch, and
    // any caller the loader couldn't place (counted against us, to be safe).
    let me = CommandLine.arguments[0].split(separator: "/").last.map(String.init) ?? "WindowServer"
    var own: UInt = 0
    var theirs: [(String, UInt)] = []
    for i in 0..<ap_alloc_libraries() {
        let count = UInt(ap_alloc_library_count(i))
        guard let cname = unsafe ap_alloc_library_name(i) else { own += count; continue }
        let name = unsafe String(cString: cname)
        let base = name.split(separator: "/").last.map(String.init) ?? name
        if base == me || base.hasPrefix("libswift") || base.hasPrefix("libFoundation") || base.hasPrefix("libdispatch") {
            own += count
        } else {
            theirs.append((base, count))
        }
    }
    own += UInt(ap_alloc_library_count(-1))
    let commits = server.compositor.clientCommits - commitsBefore
    r.say("bench-alloc: \(frames) frames of a serving WindowServer (after \(warmup) warm-up), clients attached")
    r.say("  probe             live (the positive control saw its own allocations)")
    r.say("  windows           \(server.compositor.toplevels.count)")
    r.say("  client commits    \(commits) while measured")
    r.say("  allocations       \(own) by the WindowServer's own code")
    for (lib, count) in theirs.sorted(by: { $0.0 < $1.0 }) {
        let perFrame = Double(count) / Double(frames)
        r.say("                    \(count) by \(lib) (\((perFrame * 10).rounded() / 10) a frame; not ours)")
    }
    if watching {
        let replies = server.replyLatency.count - repliesBefore
        r.say("  replies watched   \(replies)")
        if replies == 0 { r.fail("the watched reply was never timed, so the armed path wasn't measured") }
    }
    if commits == 0 { r.fail("no client drew while measured: the bench measured an idle server") }
    if own != 0 { r.fail("the WindowServer's own code allocated \(own) times in \(frames) serving frames") }
    for line in r.lines { say(1, line) }
    for f in r.failures { say(2, "FAIL \(f)") }
    exit(r.ok ? 0 : 1)
}

if mode == "bench-alloc", let socket = paths["socket"] { allocationSession(socket: socket) }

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
