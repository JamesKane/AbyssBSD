// SPDX-License-Identifier: BSD-2-Clause
//
// oto-dockshot: the Dock as DockView draws it, with as many tiles as a 10.2
// reference screenshot shows, written as a PNG for otorongo-refcheck (PHASE4
// S3.6). A development tool, not part of the product.
//
//   oto-dockshot empty OUT.png   `empty`'s Dock: eleven applications, the
//                                first running, the separator, two more
//   oto-dockshot empty-left OUT.png, empty-right, full-left, full-right: the same Dock at a side of the
//                                display (as the Dock draws it; no Jaguar reference exists for a side)
//   oto-dockshot full OUT.png    `full`'s: eighteen, thirteen running, and
//                                five past the separator, so it has shrunk
//
// The picture is a 1024 × 768 display over a flat colour: `empty`'s desktop
// beside the Dock's left end, or the one given, since its picture lightens to
// the right (#3366a5 behind the separator).

import Foundation
@_spi(Otorongo) import AppKit
@_spi(Otorongo) import CoreGraphics
import DockCore

@MainActor func shoot(_ named: String, _ out: String, desktop: Int) -> Int32 {
    let applications: Int, others: Int, running: Set<Int>
    let parts = named.split(separator: "-")
    let scene = String(parts[0])
    let position = parts.count > 1 ? DockPosition(rawValue: String(parts[1])) : .bottom
    guard let position else { return 2 }
    switch scene {
    case "empty": (applications, others, running) = (11, 2, [0])
    case "full": (applications, others, running) = (18, 5, [0, 1, 3, 4, 9, 10, 11, 12, 13, 14, 15, 16, 17])
    default: return 2
    }
    let app = NSApplication.shared
    app._backend = OffscreenBackendProvider()
    let layout = DockLayout(applications: applications, others: others, displayWidth: position.isVertical ? 768 : 1024)
    let tiles = (0..<(applications + others)).map { i in
        i == applications + others - 1 ? DockTile.trash
            : DockTile(kind: .application, name: "\(i)", identifier: "tile.\(i)", icon: "", isKept: true,
                       app: running.contains(i) ? UInt32(i + 1) : nil, processID: 0, isHidden: false)
    }
    let room = position.isVertical ? DockView.sideLabelRoom : DockView.labelRoom
    let surface = position.viewSize(along: layout.width, across: layout.height + room)
    let window = NSWindow(contentRect: NSRect(origin: .zero, size: surface), styleMask: [], backing: .buffered, defer: false)
    window.backgroundColor = .clear
    let view = DockView(frame: NSRect(origin: .zero, size: surface))
    view.position = position
    view.layout = layout
    view.tiles = tiles
    window.contentView = view
    window.orderFront(nil)
    window.display()
    guard let image = (window._backend as? OffscreenWindowBackend)?.image,
          let canvas = unsafe CGContext(data: nil, width: 1024, height: 768, bitsPerComponent: 8, bytesPerRow: 0,
                                 space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                 bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue
                                     | CGBitmapInfo.byteOrder32Little.rawValue) else { return 1 }
    canvas.setFillColor(CGColor(srgbRed: CGFloat(desktop >> 16 & 0xFF) / 255,
                                green: CGFloat(desktop >> 8 & 0xFF) / 255,
                                blue: CGFloat(desktop & 0xFF) / 255, alpha: 1))
    canvas.fill(CGRect(x: 0, y: 0, width: 1024, height: 768))
    // The surface is centred at the bottom, as the WindowServer places it.
    let x = position == .right ? 1024 - surface.width : position == .left ? 0 : CGFloat(1024 / 2 - Int(layout.width) / 2)
    let y = position.isVertical ? CGFloat(768 / 2) - surface.height / 2 : 0
    canvas.draw(image, in: CGRect(x: x, y: y, width: surface.width, height: surface.height))
    print("dock \(Int(x)),\(768 - Int(y + surface.height)) \(Int(surface.width))x\(Int(surface.height))")
    guard let png = canvas.makeImage()?.pngData(), FileManager.default.createFile(atPath: out, contents: png)
    else { return 1 }
    return 0
}

let arguments = CommandLine.arguments
let colour = arguments.count == 4 ? Int(arguments[3].drop { $0 == "#" }, radix: 16) : 0x183B7F
guard arguments.count == 3 || arguments.count == 4, let colour else {
    print("usage: oto-dockshot empty|full[-left|-right] OUT.png [#rrggbb]")
    exit(2)
}
exit(MainActor.assumeIsolated { shoot(arguments[1], arguments[2], desktop: colour) })
