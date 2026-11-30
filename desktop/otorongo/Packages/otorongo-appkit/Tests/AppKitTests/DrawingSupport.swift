// SPDX-License-Identifier: BSD-2-Clause
//
// Support for the drawing tests (PHASE4 S1.3): an offscreen context made
// current, and its pixels. Pixels are premultiplied, and (x, y) names the
// one whose lower-left corner is there, y up, as drawing code does.

import Testing
@testable @_spi(Otorongo) import AppKit
@_spi(Otorongo) import CoreGraphics

struct Pixel: Equatable, CustomStringConvertible {
    var r: UInt8, g: UInt8, b: UInt8, a: UInt8
    var description: String { "(\(r), \(g), \(b), \(a))" }

    static let clear = Pixel(r: 0, g: 0, b: 0, a: 0)
    static let white = Pixel(r: 255, g: 255, b: 255, a: 255)
    static let black = Pixel(r: 0, g: 0, b: 0, a: 255)
    static let red = Pixel(r: 255, g: 0, b: 0, a: 255)
    static let green = Pixel(r: 0, g: 255, b: 0, a: 255)
    static let blue = Pixel(r: 0, g: 0, b: 255, a: 255)

    func isNear(_ o: Pixel, within t: Int = 2) -> Bool {
        abs(Int(r) - Int(o.r)) <= t && abs(Int(g) - Int(o.g)) <= t
            && abs(Int(b) - Int(o.b)) <= t && abs(Int(a) - Int(o.a)) <= t
    }
}

func drawingContext(_ width: Int, _ height: Int) -> CGContext {
    CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
              space: CGColorSpaceCreateDeviceRGB(),
              bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
}

extension CGImage {
    func at(_ x: Int, _ y: Int) -> Pixel {
        let p = pixel(x: x, y: height - 1 - y)
        return Pixel(r: p.r, g: p.g, b: p.b, a: p.a)
    }
}

/// A context's pixels after `body` has drawn with it current.
@MainActor
func drawn(_ width: Int = 32, _ height: Int = 32, flipped: Bool = false, _ body: (CGContext) -> Void) -> CGImage {
    let context = drawingContext(width, height)
    if flipped {
        context.translateBy(x: 0, y: CGFloat(height))
        context.scaleBy(x: 1, y: -1)
    }
    let previous = NSGraphicsContext.current
    NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: flipped)
    defer { NSGraphicsContext.current = previous }
    body(context)
    return context.makeImage()!
}

/// An 8×8 PNG with a different quarter in each corner: top left red, top
/// right green, bottom left blue, bottom right clear.
func quartersPNG() -> Data {
    let c = drawingContext(8, 8)
    for (color, x, y) in [(CGColor(red: 1, green: 0, blue: 0, alpha: 1), 0, 4),
                          (CGColor(red: 0, green: 1, blue: 0, alpha: 1), 4, 4),
                          (CGColor(red: 0, green: 0, blue: 1, alpha: 1), 0, 0)] {
        c.setFillColor(color)
        c.fill(CGRect(x: x, y: y, width: 4, height: 4))
    }
    return c.makeImage()!.pngData()!
}
