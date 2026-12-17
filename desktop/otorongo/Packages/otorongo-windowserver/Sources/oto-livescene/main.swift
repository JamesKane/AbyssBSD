// SPDX-License-Identifier: BSD-2-Clause
//
// oto-livescene: a screen made by the real WindowServer, for reference checks
// of what it draws itself: the Aqua frames and the window shadows (PHASE2
// P2.12). It runs a headless WindowServer in-process, opens windows with the
// test client, places them through remembered places, makes one active,
// hides the pointer and writes the main display as a PNG.
//
//   oto-livescene --width W --height H --out FILE.png [--desktop #rrggbb]
//                 [--window x,y,w,h,#rrggbb,title ...] [--active N]
//                 [--app PATH [--scene NAME]]
//                 [--effect scale|genie|expose[:PROGRESS] [--hover N]]
//
// `--effect` freezes a window effect part way (PHASE6 S4) and captures it:
// `scale` or `genie` minimises the active window and holds the flight at
// PROGRESS (0 to 1, default 0.5); `expose` opens Exposé, holds it at
// PROGRESS (default 1) and, with `--hover N`, puts the pointer on window N.
//
// With `--app`, the windows are an AppKit app's own (PHASE3 P3.10): the app
// at PATH is started against this WindowServer with `--scene NAME`, and each
// `--window` names one of its windows by title (the colour is ignored). The
// app draws its own Aqua frame; this places it through remembered places
// (its app id is the executable's name), makes one active, waits until the
// app stops drawing, and captures.
//
// A window is its frame in the canvas: (x, y) is the title bar's top left,
// w × h the frame with the title bar. `--active` is a window's index (the
// last by default). The display is made a menu bar taller than the canvas
// and the windows that much lower, since no frame may go under the menu
// bar; the capture is cropped back, so the canvas's top row is the frame's
// first.

import Foundation
import CWaylandTestClient
import CWlroots
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import WindowServerCore

#if canImport(Glibc)
import Glibc
@_spi(Otorongo) import Appearance
#endif

/// The AppKit app's pid once started (`--app`): `exit` runs no `defer`, so a
/// failure ends the app here rather than leave it behind.
nonisolated(unsafe) var appPID: pid_t = 0

func fail(_ s: String) -> Never {
    FileHandle.standardError.write(Data("oto-livescene: \(s)\n".utf8))
    if unsafe appPID > 0 { unsafe kill(appPID, SIGKILL) }
    exit(2)
}

func usage() -> Never {
    print("""
        usage: oto-livescene --width W --height H --out FILE.png [--desktop #rrggbb]
                             [--window x,y,w,h,#rrggbb,title ...] [--active N]
                             [--app PATH [--scene NAME]] [--effect scale|genie|expose[:PROGRESS] [--hover N]]
        """)
    exit(0)
}

struct Window { var x, y, w, h: Int32; var argb: UInt32; var title: String }

/// `#rrggbb` as bytes, or nil.
func rgb(_ s: Substring) -> (UInt8, UInt8, UInt8)? {
    let b = Array(s.utf8)
    guard b.first == UInt8(ascii: "#"), let v = ColorMath.hex6(b.dropFirst()) else { return nil }
    return (UInt8(v >> 16 & 0xFF), UInt8(v >> 8 & 0xFF), UInt8(v & 0xFF))
}

var width: Int32 = 0, height: Int32 = 0, out: String?, active: Int?, appPath: String?, scene: String?
var effect: (name: String, progress: Float)?, hover: Int?
var desktop: (UInt8, UInt8, UInt8) = (255, 255, 255)
var windows: [Window] = []
var argv = CommandLine.arguments.dropFirst()
while let flag = argv.popFirst() {
    if flag == "--help" { usage() }
    guard let v = argv.popFirst() else { fail("\(flag) needs a value") }
    switch flag {
    case "--width": width = Int32(v) ?? 0
    case "--height": height = Int32(v) ?? 0
    case "--out": out = v
    case "--active": guard let n = Int(v), n >= 0 else { fail("bad --active \(v)") }; active = n
    case "--app": appPath = v
    case "--scene": scene = v
    case "--hover": guard let n = Int(v), n >= 0 else { fail("bad --hover \(v)") }; hover = n
    case "--effect":
        let f = v.split(separator: ":", maxSplits: 1)
        guard let name = f.first.map(String.init), ["scale", "genie", "expose"].contains(name) else { fail("bad --effect \(v)") }
        let p = f.count > 1 ? Float(f[1]) : nil
        guard f.count == 1 || p != nil else { fail("bad --effect progress \(v)") }
        effect = (name, p ?? (name == "expose" ? 1 : 0.5))
    case "--desktop": guard let c = rgb(Substring(v)) else { fail("bad --desktop \(v)") }; desktop = c
    case "--window":
        // The title is last and may hold commas.
        let f = v.split(separator: ",", maxSplits: 5, omittingEmptySubsequences: false)
        guard f.count == 6, let x = Int32(f[0]), let y = Int32(f[1]), let w = Int32(f[2]), let h = Int32(f[3]),
              w > 0, h > Int32(FrameMetrics.titleBarHeight), let c = rgb(f[4]) else { fail("bad --window \(v)") }
        let argb = 0xFF00_0000 | UInt32(c.0) << 16 | UInt32(c.1) << 8 | UInt32(c.2)
        windows.append(Window(x: x, y: y, w: w, h: h, argb: argb, title: String(f[5])))
    default: fail("unknown option \(flag)")
    }
}
guard width > 0, height > 0, let out else { fail("--width, --height and --out are required") }
if let a = active, a >= windows.count { fail("--active \(a): there are \(windows.count) windows") }

let top = Compositor.menuBarHeight
let app = "org.otorongo.livescene"
let places = MemoryPlaces()
for (i, w) in windows.enumerated() {
    // An AppKit app's windows all carry its id (the executable's name).
    let id = appPath.map { URL(fileURLWithPath: $0).lastPathComponent } ?? "\(app).\(i)"
    guard let key = WindowPlaces.key(appID: id, title: w.title) else { fail("window \(i) has no key") }
    places.remember(WindowPlace(x: w.x, y: w.y + top), forKey: key)
}

// A short socket path: a Unix socket's name has room for about 100 bytes.
let dir = "/tmp/ols-\(getpid())"
unsafe mkdir(dir, 0o700)
defer { unsafe unlink(dir + "/w"); unsafe unlink(dir + "/w.lock"); unsafe rmdir(dir) }

let server: Server
do {
    // A margin below the canvas, cropped away like the menu bar: the
    // WindowServer fits a window so its shadow stays on screen, and some
    // references cut the shadow off (font-1 shows 10 of its 23 rows).
    server = try Server(.headless(sizes: [.init(width, height + top + 32)], refreshMilliHz: 1_000_000),
                        socket: dir + "/w", places: places)
} catch {
    fail("\(error)")
}
for o in server.outputs {
    o.background = wlr_render_color(r: Float(desktop.0) / 255, g: Float(desktop.1) / 255, b: Float(desktop.2) / 255, a: 1)
}
server.seat.setCursor(.hidden)
// A still is a still: no effect may be part way when it is taken (a sheet slides in over 0.2 s). `--effect` below
// asks for one on purpose.
server.compositor.effectSettings.reduce = true

// The test client, or an AppKit app started against this server.
let client: OpaquePointer? = unsafe appPath == nil ? tc_connect(dir + "/w") : nil
if unsafe appPath == nil && client == nil { fail("cannot connect to the WindowServer") }
defer { if let client = unsafe client { unsafe tc_disconnect(client) } }
var appProcess: Process?
defer { if let p = appProcess, p.isRunning { kill(p.processIdentifier, SIGKILL); p.waitUntilExit() } }

/// Client and server in turn, until `done` or `frames` frames.
@MainActor @discardableResult
func spin(_ frames: Int = 200, until done: () -> Bool = { false }) -> Bool {
    for _ in 0..<frames {
        if let client = unsafe client { _ = unsafe tc_pump(client) }
        server.frame()
        if let client = unsafe client { _ = unsafe tc_pump(client) }
        if done() { return true }
    }
    return false
}

/// Frames until the app has committed nothing new for `quiet` frames in a
/// row (it has finished drawing), at most `limit`.
@MainActor func settle(quiet: Int = 40, limit: Int = 4000) {
    var last = server.compositor.clientCommits, still = 0
    for _ in 0..<limit {
        server.frame()
        let now = server.compositor.clientCommits
        still = now == last ? still + 1 : 0
        last = now
        if still >= quiet { return }
    }
}

var toplevels: [Toplevel] = []
if let appPath {
    let p = Process()
    p.executableURL = URL(fileURLWithPath: appPath)
    p.arguments = scene.map { ["--scene", $0] } ?? []
    var env = ProcessInfo.processInfo.environment
    env["WAYLAND_DISPLAY"] = dir + "/w"
    env["XDG_RUNTIME_DIR"] = dir
    env["OTO_RUNTIME_DIR"] = dir
    env["OTO_APPKIT_BACKEND"] = "wayland"
    p.environment = env
    do { try p.run() } catch { fail("cannot start \(appPath): \(error)") }
    appProcess = p
    unsafe appPID = p.processIdentifier
    for (i, w) in windows.enumerated() {
        var found: Toplevel?
        guard spin(4000, until: {
            found = server.compositor.toplevels.first { $0.mapped && $0.title == w.title }
            return found != nil
        }), let t = found else { fail("the app's window \"\(w.title)\" (\(i)) never mapped") }
        toplevels.append(t)
    }
    if let a = active ?? (toplevels.isEmpty ? nil : toplevels.count - 1) { server.seat.focus(toplevels[a]) }
    settle()
} else {
guard spin(until: { unsafe tc_has_global(client, "xdg_wm_base") }) else { fail("no xdg_wm_base") }
for (i, w) in windows.enumerated() {
    let content = w.h - Int32(FrameMetrics.titleBarHeight)
    guard unsafe tc_window_create(client, w.w, content, w.title, "\(app).\(i)", TC_DECORATION_SERVER, w.argb) != nil else {
        fail("cannot make window \(i)")
    }
    var found: Toplevel?
    let before = Set(toplevels.map { ObjectIdentifier($0) })
    guard spin(until: {
        found = server.compositor.toplevels.first { !before.contains(ObjectIdentifier($0)) && $0.mapped }
        return found != nil
    }), let t = found else { fail("window \(i) never mapped") }
    toplevels.append(t)
}
if let a = active ?? (toplevels.isEmpty ? nil : toplevels.count - 1) { server.seat.focus(toplevels[a]) }
spin(8)
}

for (i, t) in toplevels.enumerated() {
    let r = t.windowRect, w = windows[i]
    if r.x != w.x || r.y != w.y + top || r.width != w.w || r.height != w.h {
        fail("window \(i) is at \(r.x),\(r.y - top) \(r.width)×\(r.height), not \(w.x),\(w.y) \(w.w)×\(w.h)")
    }
}

if let effect {
    let c = server.compositor
    c.effectSettings = EffectSettings(reduce: false, style: effect.name == "genie" ? .genie : .scale)
    c.effectSettings.minimiseNs = 3_600_000_000_000
    c.effectSettings.exposeNs = 3_600_000_000_000
    if effect.name == "expose" {
        c.toggleExpose()
        if let n = hover, n < toplevels.count, let r = c.exposeSlot(of: toplevels[n]) {
            c.exposeHover(Double(r.x + r.width / 2), Double(r.y + r.height / 2))
        }
    } else if let t = server.seat.focused ?? toplevels.last {
        c.setMinimized(t, true)
    }
    c.pinEffects(at: effect.progress)
    spin(2)
}
guard let cap = server.outputs.first?.captureRGB() else { fail("no capture") }
// RGB → premultiplied RGBA (opaque), the menu bar's rows dropped.
let W = Int(width), H = Int(height), skip = Int(top)
var rgba = [UInt8](repeating: 255, count: W * H * 4)
for y in 0..<H {
    for x in 0..<W {
        let s = ((y + skip) * cap.width + x) * 3, d = (y * W + x) * 4
        rgba[d] = cap.rgb[s]; rgba[d + 1] = cap.rgb[s + 1]; rgba[d + 2] = cap.rgb[s + 2]
    }
}
guard let provider = CGDataProvider(data: Data(rgba)),
      let image = unsafe CGImage(width: W, height: H, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: W * 4,
                          space: CGColorSpace(name: CGColorSpace.sRGB)!,
                          bitmapInfo: CGBitmapInfo(alphaInfo: .premultipliedLast), provider: provider,
                          decode: nil, shouldInterpolate: false, intent: .defaultIntent),
      let png = image.pngData() else { fail("cannot encode the capture") }
guard FileManager.default.createFile(atPath: out, contents: png) else { fail("cannot write \(out)") }
