// SPDX-License-Identifier: BSD-2-Clause
//
// The small flags beside the Input Menu's layouts (`international-5`), drawn
// from their public geometry in rectangles (colours and bands, not the
// reference's pixels). A layout without a flag here is drawn without one.

@_spi(Otorongo) import AppKit
import Foundation

@MainActor
enum InputFlags {
    private static func c(_ hex: UInt32) -> NSColor {
        NSColor(calibratedRed: CGFloat((hex >> 16) & 255) / 255, green: CGFloat((hex >> 8) & 255) / 255,
                blue: CGFloat(hex & 255) / 255, alpha: 1)
    }

    private static let red: UInt32 = 0xCC1F2D, white: UInt32 = 0xFFFFFF, blue: UInt32 = 0x1B3C94
    private static let green: UInt32 = 0x1E8B3C, yellow: UInt32 = 0xF2C80F, black: UInt32 = 0x111111

    /// Bands across (`horizontal`) or down the flag, in equal parts.
    private static func bands(_ colours: [UInt32], horizontal: Bool, in r: NSRect) {
        let n = CGFloat(colours.count)
        for (i, hex) in colours.enumerated() {
            c(hex).setFill()
            let k = CGFloat(i)
            if horizontal {
                NSRect(x: r.minX, y: r.minY + (r.height * k / n).rounded(), width: r.width,
                       height: (r.height * (k + 1) / n).rounded() - (r.height * k / n).rounded()).fill()
            } else {
                NSRect(x: r.minX + (r.width * k / n).rounded(), y: r.minY,
                       width: (r.width * (k + 1) / n).rounded() - (r.width * k / n).rounded(), height: r.height).fill()
            }
        }
    }

    /// A cross of the given colour, its arms `t` wide, the vertical one `at` from the left.
    private static func cross(_ hex: UInt32, in r: NSRect, t: CGFloat, at: CGFloat) {
        c(hex).setFill()
        NSRect(x: r.minX, y: r.minY + ((r.height - t) / 2).rounded(), width: r.width, height: t).fill()
        NSRect(x: r.minX + at, y: r.minY, width: t, height: r.height).fill()
    }

    private static func triangle(_ hex: UInt32, in r: NSRect) {
        c(hex).setFill()
        let p = NSBezierPath()
        p.move(to: NSPoint(x: r.minX, y: r.minY))
        p.line(to: NSPoint(x: r.minX + r.width * 0.5, y: r.midY))
        p.line(to: NSPoint(x: r.minX, y: r.maxY))
        p.close()
        p.fill()
    }

    private static func diagonals(in r: NSRect) {
        c(red).setStroke()
        let p = NSBezierPath()
        p.lineWidth = 1
        p.move(to: NSPoint(x: r.minX, y: r.minY)); p.line(to: NSPoint(x: r.maxX, y: r.maxY))
        p.move(to: NSPoint(x: r.maxX, y: r.minY)); p.line(to: NSPoint(x: r.minX, y: r.maxY))
        p.stroke()
    }

    private static func unionJack(in r: NSRect) {
        c(blue).setFill(); r.fill()
        c(white).setStroke()
        let d = NSBezierPath(); d.lineWidth = 2
        d.move(to: NSPoint(x: r.minX, y: r.minY)); d.line(to: NSPoint(x: r.maxX, y: r.maxY))
        d.move(to: NSPoint(x: r.maxX, y: r.minY)); d.line(to: NSPoint(x: r.minX, y: r.maxY))
        d.stroke()
        diagonals(in: r)
        c(white).setFill()
        NSRect(x: r.minX, y: r.midY - 1.5, width: r.width, height: 3).fill()
        NSRect(x: r.midX - 1.5, y: r.minY, width: 3, height: r.height).fill()
        c(red).setFill()
        NSRect(x: r.minX, y: r.midY - 0.5, width: r.width, height: 1).fill()
        NSRect(x: r.midX - 0.5, y: r.minY, width: 1, height: r.height).fill()
    }

    /// Draw the flag for a layout in `r` (a flipped view's rectangle). Returns false if there is none.
    @discardableResult
    static func draw(_ name: String, in r: NSRect) -> Bool {
        switch name {
        case "U.S.":
            bands([red, white, red, white, red, white, red], horizontal: true, in: r)
            c(blue).setFill()
            NSRect(x: r.minX, y: r.minY, width: (r.width * 0.45).rounded(), height: (r.height * 4 / 7).rounded()).fill()
        case "Czech":
            bands([white, red], horizontal: true, in: r)
            triangle(blue, in: r)
        case "Hungarian": bands([red, white, green], horizontal: true, in: r)
        case "Polish": bands([white, red], horizontal: true, in: r)
        case "Slovak":
            bands([white, blue, red], horizontal: true, in: r)
            c(red).setFill()
            NSRect(x: r.minX + 2, y: r.minY + 3, width: 4, height: 5).fill()
        case "Australian":
            unionJack(in: NSRect(x: r.minX, y: r.minY, width: r.width / 2, height: r.height / 2))
            c(blue).setFill()
            NSRect(x: r.midX, y: r.minY, width: r.width / 2, height: r.height).fill()
            NSRect(x: r.minX, y: r.midY, width: r.width / 2, height: r.height / 2).fill()
            c(white).setFill()
            for p in [(3.0, 8.0), (9.0, 3.0), (10.0, 8.0), (8.0, 6.0)] { NSRect(x: r.minX + p.0, y: r.minY + p.1, width: 2, height: 2).fill() }
        case "Austrian": bands([red, white, red], horizontal: true, in: r)
        case "Belgian": bands([black, yellow, red], horizontal: false, in: r)
        case "Brazilian":
            c(green).setFill(); r.fill()
            c(yellow).setFill()
            let d = NSBezierPath()
            d.move(to: NSPoint(x: r.midX, y: r.minY + 1)); d.line(to: NSPoint(x: r.maxX - 1, y: r.midY))
            d.line(to: NSPoint(x: r.midX, y: r.maxY - 1)); d.line(to: NSPoint(x: r.minX + 1, y: r.midY)); d.close()
            d.fill()
            c(blue).setFill()
            NSBezierPath(ovalIn: NSRect(x: r.midX - 2.5, y: r.midY - 2.5, width: 5, height: 5)).fill()
        case "British": unionJack(in: r)
        case "Canadian \u{2013} CSA":
            bands([red, white, red], horizontal: false, in: NSRect(x: r.minX, y: r.minY, width: r.width, height: r.height))
            c(white).setFill()
            NSRect(x: r.minX + (r.width / 4).rounded(), y: r.minY, width: (r.width / 2).rounded(), height: r.height).fill()
            c(red).setFill()
            NSRect(x: r.midX - 1.5, y: r.minY + 3, width: 3, height: 5).fill()
        case "Danish": c(red).setFill(); r.fill(); cross(white, in: r, t: 2, at: 4)
        case "Dutch": bands([red, white, blue], horizontal: true, in: r)
        case "Finnish": c(white).setFill(); r.fill(); cross(blue, in: r, t: 3, at: 3)
        case "French": bands([blue, white, red], horizontal: false, in: r)
        case "German": bands([black, red, yellow], horizontal: true, in: r)
        case "Italian": bands([green, white, red], horizontal: false, in: r)
        case "Norwegian": c(red).setFill(); r.fill(); cross(white, in: r, t: 4, at: 3); cross(blue, in: r, t: 2, at: 4)
        case "Spanish": bands([red, yellow, yellow, red], horizontal: true, in: r)
        case "Swedish": c(blue).setFill(); r.fill(); cross(yellow, in: r, t: 2, at: 4)
        case "Swiss German":
            c(red).setFill(); r.fill()
            c(white).setFill()
            NSRect(x: r.midX - 3, y: r.midY - 1, width: 6, height: 2).fill()
            NSRect(x: r.midX - 1, y: r.midY - 3, width: 2, height: 6).fill()
        default: return false
        }
        return true
    }
}
