// SPDX-License-Identifier: BSD-2-Clause
//
// oto-bannershot: the notification banners as BannerView draws them, over a
// flat desktop under the menu bar, written as a PNG (PHASE4 S7.N). A
// development tool, not part of the product; the banners are composed, so
// there is no reference to check it against (refcheck/
// notification-banner-composed.md).
//
//   oto-bannershot stack OUT.png     three cards: buttons, an urgent one with a
//                                    long body, and a plain one
//   oto-bannershot one OUT.png       one card with a summary and a body

import Foundation
@_spi(Otorongo) import AppKit
@_spi(Otorongo) import Appearance
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import OtoIPC
import BannerCore

@MainActor func shoot(_ name: String, _ out: String) -> Int32 {
    guard let posts = BannerScenes.posts(named: name) else { return 2 }
    let app = NSApplication.shared
    app._backend = OffscreenBackendProvider()
    let model = BannerModel(measure: BannerView.measure)
    for p in posts { model.post(p) }
    let size = model.surfaceSize
    let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: size.width, height: size.height), styleMask: [],
                          backing: .buffered, defer: false)
    window.backgroundColor = .clear
    let view = BannerView(model: model, frame: NSRect(x: 0, y: 0, width: size.width, height: size.height))
    window.contentView = view
    window.orderFront(nil)
    window.display()
    guard let image = (window._backend as? OffscreenWindowBackend)?.image,
          let canvas = unsafe CGContext(data: nil, width: 1024, height: 768, bitsPerComponent: 8, bytesPerRow: 0,
                                 space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                 bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue
                                     | CGBitmapInfo.byteOrder32Little.rawValue) else { return 1 }
    // A desktop of Aqua blue, and the bar across the top.
    canvas.setFillColor(CGColor(srgbRed: 0x33 / 255.0, green: 0x66 / 255.0, blue: 0xA5 / 255.0, alpha: 1))
    canvas.fill(CGRect(x: 0, y: 0, width: 1024, height: 768))
    try? Appearance.drawPart("menubar", in: CGRect(x: 0, y: 768 - 22, width: 1024, height: 22), context: canvas)
    // The surface hangs from the bar's bottom edge, at the right.
    let x = 1024 - size.width, top = 768 - 22 - size.height
    canvas.draw(image, in: CGRect(x: x, y: top, width: size.width, height: size.height))
    print("banners \(Int(x)),22 \(Int(size.width))x\(Int(size.height))")
    guard let png = canvas.makeImage()?.pngData(), FileManager.default.createFile(atPath: out, contents: png)
    else { return 1 }
    return 0
}

let arguments = CommandLine.arguments
guard arguments.count == 3 else {
    print("usage: oto-bannershot stack|one OUT.png")
    exit(2)
}
exit(MainActor.assumeIsolated { shoot(arguments[1], arguments[2]) })
