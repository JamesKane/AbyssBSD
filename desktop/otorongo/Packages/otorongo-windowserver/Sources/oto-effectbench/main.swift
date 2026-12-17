// SPDX-License-Identifier: BSD-2-Clause
//
// oto-effectbench: the effect lanes of the frame-contract benches
// (docs/EFFECTS.md §5; run by tools/bench/otorongo-windowserver.sh). A
// headless WindowServer and a test client in one process, effects ON
// (reduce-effects off, the default durations), one effect after another
// started the moment the last ends, so an effect is in flight for most of the
// measured frames. It reports what the C1 benches report, in the same words,
// so the gate reads them the same way:
//
//   oto-effectbench LANE [--hz N] [--frames N] [--warmup N] [--windows N]
//                        [--assert-missed-permille N] [--assert-cost-p99-us N]
//                        [--min-active-percent N]
//
//   LANE  idle    nothing running (the E0 baseline: the tick installed, no effect)
//         scale   one of 8 windows minimised and restored, again and again   (E1)
//         genie   the same with the genie                                    (E2)
//         expose  12 windows: Exposé opens, the hover moves, it closes        (E3)
//         sheet   a sheet slides in on a window, goes, again                  (E4)
//         menu    a menu opens, closes and fades, again                       (E5)
//
// The bench fails when too few of the measured frames had an effect in
// flight (`--min-active-percent`, default 40; the idle lane wants none): it
// would have measured an idle server and said nothing.

import Foundation
import CWaylandTestClient
import CWlroots
@_spi(Otorongo) import WindowServerCore

#if canImport(Glibc)
import Glibc
#endif

func say(_ s: String) { print(s) }

func die(_ s: String) -> Never {
    FileHandle.standardError.write(Data("oto-effectbench: \(s)\n".utf8))
    exit(2)
}

// MARK: - Options

var argv = CommandLine.arguments.dropFirst()
guard let lane = argv.popFirst(), ["idle", "scale", "genie", "expose", "sheet", "menu"].contains(lane) else {
    die("usage: oto-effectbench idle|scale|genie|expose|sheet|menu [--hz N] [--frames N] [--warmup N] [--windows N] "
        + "[--assert-missed-permille N] [--assert-cost-p99-us N] [--min-active-percent N]")
}
var opt: [String: Int] = [:]
while let flag = argv.popFirst() {
    guard flag.hasPrefix("--"), let v = argv.popFirst(), let n = Int(v), n >= 0 else { die("bad option \(flag)") }
    opt[String(flag.dropFirst(2))] = n
}
let hz = max(opt["hz"] ?? 240, 1)
let frames = max(opt["frames"] ?? 240, 1)
let warmup = opt["warmup"] ?? 36
let windowCount = max(opt["windows"] ?? (lane == "expose" ? 12 : 8), 1)
let minActive = opt["min-active-percent"] ?? (lane == "idle" ? 0 : 40)

// MARK: - The server and its client

// A short socket path: a Unix socket's name has room for about 100 bytes.
var base = ProcessInfo.processInfo.environment["TMPDIR"] ?? ""
if base.isEmpty || base.utf8.count > 60 { base = "/tmp" }
while base.count > 1 && base.hasSuffix("/") { base.removeLast() }
let dir = "\(base)/oeb-\(getpid())"
unsafe mkdir(dir, 0o700)
defer { unsafe unlink(dir + "/w"); unsafe unlink(dir + "/w.lock"); unsafe unlink(dir + "/p"); unsafe rmdir(dir) }

let server: Server
do {
    server = try Server(.headless(sizes: [.init(1024, 768)], refreshMilliHz: Int32(hz) * 1000),
                        socket: dir + "/w", privilegedSocket: lane == "menu" ? dir + "/p" : nil,
                        places: MemoryPlaces())
} catch {
    die("\(error)")
}
let c = server.compositor
// Effects ON, at their own durations: the point of these lanes.
c.effectSettings = EffectSettings(reduce: false, style: lane == "genie" ? .genie : .scale)

/// The test client's handles, held so the rest of this file is free of
/// pointers: each is used only through the methods below.
@safe struct Client {
    private let p: OpaquePointer
    init?(socket: String) { guard let p = unsafe tc_connect(socket) else { return nil }; unsafe self.p = p }
    init?(fd: Int32) { guard let p = unsafe tc_connect_fd(fd) else { return nil }; unsafe self.p = p }
    func pump() { _ = unsafe tc_pump(p) }
    func disconnect() { unsafe tc_disconnect(p) }
    var hasShell: Bool { unsafe tc_has_global(p, "xdg_wm_base") }
    func window(_ w: Int32, _ h: Int32, _ title: String, _ app: String, _ dec: tc_decoration, _ argb: UInt32) -> Win? {
        guard let q = unsafe tc_window_create(p, w, h, title, app, dec, argb) else { return nil }
        return unsafe Win(q)
    }
    func layer(_ layer: UInt32, anchor: UInt32, height: Int32, zone: Int32, argb: UInt32) -> Win? {
        guard let q = unsafe tc_layer_create(p, layer, anchor, 0, height, zone, 0, argb) else { return nil }
        return unsafe Win(q)
    }
}

@safe struct Win {
    private let p: OpaquePointer
    init(_ p: OpaquePointer) { unsafe self.p = p }
    func destroy() { unsafe tc_window_destroy(p) }
    func attach(to parent: Win, edge: UInt32, offset: Int32) { _ = unsafe tc_window_attach(p, parent.p, edge, offset) }
    func menu(x: Int32, y: Int32, width: Int32, height: Int32, argb: UInt32) -> Win? {
        guard let q = unsafe tc_layer_popup_create(p, x, y, width, height, argb) else { return nil }
        return unsafe Win(q)
    }
}

var clients: [Client] = []
defer {
    // As the WindowServer ends: clients gone before the seat is.
    for k in clients { k.disconnect() }
    server.shutdown()
}

@MainActor func pumpAll() { for k in clients { k.pump() } }

/// Client(s) and server in turn, until `done` or `n` frames.
@MainActor @discardableResult
func spin(_ n: Int = 240, until done: () -> Bool = { false }) -> Bool {
    for _ in 0..<n {
        pumpAll()
        server.frame()
        pumpAll()
        if done() { return true }
    }
    return false
}

@MainActor func connect() -> Client {
    guard let k = Client(socket: dir + "/w") else { die("cannot connect to the WindowServer") }
    clients.append(k)
    guard spin(until: { k.hasShell }) else { die("no xdg_wm_base") }
    return k
}

/// Windows made together, so the setup takes a few frames and not a few
/// dozen: all created, then every new one waited for.
@MainActor func windows(_ k: Client, _ specs: [(w: Int32, h: Int32, title: String, app: String, dec: tc_decoration)])
    -> [(Win, Toplevel)] {
    let before = Set(c.toplevels.map { ObjectIdentifier($0) })
    var made: [Win] = []
    for (i, s) in specs.enumerated() {
        let argb = 0xFF00_0000 | UInt32((i * 53 + 40) & 0xFF) << 16 | UInt32((i * 97 + 90) & 0xFF) << 8 | 0xA0
        guard let w = k.window(s.w, s.h, s.title, s.app, s.dec, argb) else { die("cannot make window \(i)") }
        made.append(w)
    }
    var fresh: [Toplevel] = []
    guard spin(until: {
        fresh = c.toplevels.filter { !before.contains(ObjectIdentifier($0)) && $0.mapped }
        return fresh.count == specs.count
    }) else { die("\(specs.count) windows never mapped (\(fresh.count) did)") }
    return Array(zip(made, fresh))
}

// MARK: - The lanes: what to do before each frame

/// Called before every frame, measured or not; starts the next effect when
/// the last has ended. Returns nothing: `active` below says whether an
/// effect is in flight.
var step: (Int) -> Void = { _ in }
var sawEffect: () -> Bool = { false }

let defaultSpecs = (0..<windowCount).map { (w: Int32(320), h: Int32(220), title: "Window \($0)",
                                           app: "org.otorongo.effectbench.\($0)", dec: TC_DECORATION_SERVER) }

switch lane {
case "idle":
    _ = windows(connect(), defaultSpecs)

case "scale", "genie":
    let made = windows(connect(), defaultSpecs)
    let t = made[made.count / 2].1
    step = { _ in
        // The next flight starts when the last has landed: down, then back.
        if !c.effectsRunning { c.setMinimized(t, !t.minimized) }
    }
    sawEffect = { c.effectsStartedCount > 0 }

case "expose":
    let made = windows(connect(), defaultSpecs)
    var phase = 0, hovers = 0, tick = 0
    step = { _ in
        tick += 1
        if c.effectsRunning { return }
        if !c.exposeIsOpen {
            c.toggleExpose(); phase = 0; hovers = 0
        } else if hovers >= 12 {
            c.exposeDismiss()
        } else if tick % 4 == 0 {
            // The pointer moves to the next window's slot: a hover change, which
            // makes the outline and the label (not per frame).
            if let r = c.exposeSlot(of: made[(phase + hovers) % made.count].1) {
                c.exposeHover(Double(r.x + r.width / 2), Double(r.y + r.height / 2))
            }
            hovers += 1
        }
    }
    sawEffect = { c.effectsStartedCount > 0 }

case "sheet":
    let k = connect()
    let parent = windows(k, [(w: 400, h: 300, title: "Document", app: "org.otorongo.doc", dec: TC_DECORATION_CLIENT)])[0]
    var sheet: Win?
    var asked = false, held = 0
    var before: Set<ObjectIdentifier> = []
    var sheetT: Toplevel?
    var sheets = 0
    step = { _ in
        if sheet == nil {
            before = Set(c.toplevels.map { ObjectIdentifier($0) })
            sheet = k.window(200, 100, "Sheet", "org.otorongo.doc", TC_DECORATION_CLIENT, 0xFF40_90D0)
            asked = false; held = 0; sheetT = nil
        } else if sheetT == nil {
            sheetT = c.toplevels.first { !before.contains(ObjectIdentifier($0)) && $0.mapped }
            if sheetT != nil, let s = sheet { s.attach(to: parent.0, edge: 1, offset: 23); asked = true; sheets += 1 }
        } else if asked && !c.effectsRunning {
            // The slide is over: hold a few frames, then the sheet goes.
            held += 1
            if held > 6, let s = sheet {
                s.destroy()
                sheet = nil
                sheetT = nil
            }
        }
    }
    sawEffect = { c.sheetsAttached > 0 && c.effectsStartedCount > 0 }

case "menu":
    let shell: Client = {
        #if os(Linux)
        let stream = Int32(SOCK_STREAM.rawValue)
        #else
        let stream = SOCK_STREAM
        #endif
        let fd = socket(AF_UNIX, stream, 0)
        guard fd >= 0 else { die("no socket") }
        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let path = dir + "/p"
        unsafe withUnsafeMutableBytes(of: &addr.sun_path) { buf in
            for (i, b) in path.utf8.enumerated() where i < buf.count - 1 { unsafe buf[i] = b }
        }
        let ok = unsafe withUnsafePointer(to: &addr) {
            unsafe $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                unsafe Glibc.connect(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        guard ok == 0 else { die("cannot connect to the privileged socket") }
        // The server accepts it on its next dispatch.
        spin(2)
        guard let k = Client(fd: fd) else { die("tc_connect_fd") }
        clients.append(k)
        guard spin(until: { k.hasShell }) else { die("no xdg_wm_base for the shell") }
        return k
    }()
    let app = connect()
    guard let bar = shell.layer(2, anchor: 1 | 4 | 8, height: 22, zone: 22, argb: 0xFF80_8080) else { die("no menu bar") }
    _ = windows(app, defaultSpecs)
    guard spin(until: { c.layers.first?.mapped == true }) else { die("the menu bar never mapped") }
    var menu: Win?
    var drawn = 0
    step = { _ in
        if menu == nil {
            if !c.effectsRunning && c.popups.allSatisfy({ !$0.mapped }) {
                menu = bar.menu(x: 40, y: 22, width: 160, height: 200, argb: 0xFF00_00FF)
                drawn = 0
            }
        } else if c.popups.contains(where: { $0.mapped }) {
            // Drawn for a few frames (it has a picture to fade), then closed.
            drawn += 1
            if drawn > 6, let m = menu { m.destroy(); menu = nil }
        }
    }
    sawEffect = { c.menuFadesStarted > 0 }

default:
    die("no lane \(lane)")
}

// MARK: - Run

for _ in 0..<2 { spin(1) }
var active = 0
@MainActor func frame(_ measured: Bool) {
    pumpAll()
    step(0)
    pumpAll()
    if measured && (c.effectsRunning || c.exposeIsOpen) { active += 1 }
    server.frame()
}
for _ in 0..<warmup { frame(false) }
server.beginMeasurement()
let began = Mono.now()
for _ in 0..<frames { frame(true) }
let elapsed = Mono.since(began, Mono.now())

let m = server.measuredFrames()
let permille = m.frames > 0 ? m.missed * 1000 / m.frames : 0
let activePercent = m.frames > 0 ? active * 100 / m.frames : 0
say("effectbench \(lane): \(hz) Hz, \(frames) frames (after \(warmup) warm-up), \(windowCount) windows, effects on")
say("  wall clock        \(elapsed / 1_000_000) ms (nominal \(UInt64(frames) * 1000 / UInt64(hz)) ms)")
say("  effect in flight  \(active) of \(m.frames) frames (\(activePercent) %)")
say("  composite cost    p50 \(microseconds(m.costP50Ns))  p99 \(microseconds(m.costP99Ns))")
say("  missed flips      \(m.missed) of \(m.frames) (\(permille) per mille)")

var failures: [String] = []
if let limit = opt["assert-missed-permille"], permille > limit {
    failures.append("\(m.missed) missed of \(m.frames) (\(permille) per mille), limit \(limit) per mille")
}
if let limit = opt["assert-cost-p99-us"], m.costP99Ns / 1000 > UInt64(limit) {
    failures.append("composite cost p99 \(microseconds(m.costP99Ns)), limit \(limit) us")
}
if lane != "idle" {
    if !sawEffect() { failures.append("no effect ever started: the lane measured an idle server") }
    if activePercent < minActive {
        failures.append("an effect was in flight in \(activePercent) % of the frames, wanted at least \(minActive) %")
    }
}
for f in failures { FileHandle.standardError.write(Data("FAIL \(f)\n".utf8)) }
if !failures.isEmpty { exit(1) }
say("  verdict           ok")
