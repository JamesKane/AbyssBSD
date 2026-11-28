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

func fail(_ s: String) -> Never {
    FileHandle.standardError.write(Data("oto-livescene: \(s)\n".utf8))
    exit(2)
}

func usage() -> Never {
    print("""
        usage: oto-livescene --width W --height H --out FILE.png [--desktop #rrggbb]
                             [--window x,y,w,h,#rrggbb,title ...] [--active N]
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

var width: Int32 = 0, height: Int32 = 0, out: String?, active: Int?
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
    guard let key = WindowPlaces.key(appID: "\(app).\(i)", title: w.title) else { fail("window \(i) has no key") }
    places.remember(WindowPlace(x: w.x, y: w.y + top), forKey: key)
}

// A short socket path: a Unix socket's name has room for about 100 bytes.
let dir = "/tmp/ols-\(getpid())"
mkdir(dir, 0o700)
defer { unlink(dir + "/w"); unlink(dir + "/w.lock"); rmdir(dir) }

let server: Server
do {
    server = try Server(.headless(sizes: [.init(width, height + top)], refreshMilliHz: 1_000_000),
                        socket: dir + "/w", places: places)
} catch {
    fail("\(error)")
}
for o in server.outputs {
    o.background = wlr_render_color(r: Float(desktop.0) / 255, g: Float(desktop.1) / 255, b: Float(desktop.2) / 255, a: 1)
}
server.seat.setCursor(.hidden)

guard let client = tc_connect(dir + "/w") else { fail("cannot connect to the WindowServer") }
defer { tc_disconnect(client) }

/// Client and server in turn, until `done` or `frames` frames.
@MainActor @discardableResult
func spin(_ frames: Int = 200, until done: () -> Bool = { false }) -> Bool {
    for _ in 0..<frames {
        _ = tc_pump(client)
        server.frame()
        _ = tc_pump(client)
        if done() { return true }
    }
    return false
}

guard spin(until: { tc_has_global(client, "xdg_wm_base") }) else { fail("no xdg_wm_base") }
var toplevels: [Toplevel] = []
for (i, w) in windows.enumerated() {
    let content = w.h - Int32(FrameMetrics.titleBarHeight)
    guard tc_window_create(client, w.w, content, w.title, "\(app).\(i)", TC_DECORATION_SERVER, w.argb) != nil else {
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

for (i, t) in toplevels.enumerated() {
    let r = t.windowRect, w = windows[i]
    if r.x != w.x || r.y != w.y + top || r.width != w.w || r.height != w.h {
        fail("window \(i) is at \(r.x),\(r.y - top) \(r.width)×\(r.height), not \(w.x),\(w.y) \(w.w)×\(w.h)")
    }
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
      let image = CGImage(width: W, height: H, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: W * 4,
                          space: CGColorSpace(name: CGColorSpace.sRGB)!,
                          bitmapInfo: CGBitmapInfo(alphaInfo: .premultipliedLast), provider: provider,
                          decode: nil, shouldInterpolate: false, intent: .defaultIntent),
      let png = image.pngData() else { fail("cannot encode the capture") }
guard FileManager.default.createFile(atPath: out, contents: png) else { fail("cannot write \(out)") }
