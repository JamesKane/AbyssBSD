// SPDX-License-Identifier: BSD-2-Clause

import Testing
@testable @_spi(Otorongo) import AppKit
@_spi(Otorongo) import CoreGraphics

@MainActor @Suite(.serialized) struct ImageTests {
    let quarters = NSImage(data: quartersPNG())!
    let all = NSRect(x: 0, y: 0, width: 8, height: 8)

    @Test func aPNGLoadsAtAPointToAPixelAndDrawsUpright() {
        #expect(quarters.size == NSSize(width: 8, height: 8))
        #expect(quarters.isValid)
        let out = drawn { _ in
            quarters.draw(in: NSRect(x: 10, y: 6, width: 8, height: 8), from: .zero, operation: .sourceOver,
                          fraction: 1)
        }
        #expect(out.at(11, 12) == .red)
        #expect(out.at(16, 12) == .green)
        #expect(out.at(11, 7) == .blue)
        #expect(out.at(16, 7) == .clear)
        #expect(out.at(9, 12) == .clear)
        #expect(out.at(11, 14) == .clear)
        #expect(out.at(11, 5) == .clear)
    }

    @Test func aPNGLoadsFromAFile() throws {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("oto-image-\(UUID()).png")
        try quartersPNG().write(to: url)
        defer { try? FileManager.default.removeItem(at: url) }
        #expect(NSImage(contentsOfFile: url.path)?.size == NSSize(width: 8, height: 8))
        #expect(NSImage(contentsOf: url)?.isValid == true)
    }

    @Test func whatIsNotAWholePNGIsRefused() {
        #expect(NSImage(data: Data()) == nil)
        #expect(NSImage(data: Data([1, 2, 3, 4, 5, 6, 7, 8, 9])) == nil)
        let png = quartersPNG()
        #expect(NSImage(data: png.prefix(png.count / 2)) == nil)
        #expect(NSImage(contentsOfFile: "/nonexistent/otorongo.png") == nil)
        #expect(NSImage(contentsOf: URL(string: "https://example.invalid/a.png")!) == nil)
    }

    @Test func theFractionMakesTheImageTranslucent() {
        let out = drawn { c in
            c.setFillColor(.white)
            c.fill(all)
            quarters.draw(in: all, from: .zero, operation: .sourceOver, fraction: 0.5)
        }
        #expect(out.at(1, 6).isNear(Pixel(r: 255, g: 128, b: 128, a: 255)))
        #expect(out.at(6, 1) == .white)
    }

    private func overBlue(_ op: NSCompositingOperation) -> CGImage {
        drawn(16, 8) { c in
            c.setFillColor(red: 0, green: 0, blue: 1, alpha: 1)
            c.fill(CGRect(x: 0, y: 0, width: 16, height: 8))
            quarters.draw(in: all, from: .zero, operation: op, fraction: 1)
        }
    }

    @Test func theOperationDecidesHowTheImageMeetsWhatIsThere() {
        // The image's clear quarter: kept under sourceOver, replaced by copy.
        #expect(overBlue(.sourceOver).at(6, 1) == .blue)
        #expect(overBlue(.copy).at(6, 1) == .clear)
        #expect(overBlue(.copy).at(1, 6) == .red)
        // Under an opaque background, nothing shows.
        #expect(overBlue(.destinationOver).at(1, 6) == .blue)
        // destinationOut cuts the image's shape out of the background.
        let out = overBlue(.destinationOut)
        #expect(out.at(1, 6) == .clear)
        #expect(out.at(6, 1) == .blue)
        // Outside the destination rectangle nothing changes.
        for op: NSCompositingOperation in [.copy, .destinationOut, .sourceIn, .destinationIn] {
            #expect(overBlue(op).at(12, 4) == .blue, "operation \(op.rawValue)")
        }
    }

    @Test func fromPicksPartOfTheImageInItsOwnBottomLeftPoints() {
        // The top left quarter, doubled.
        let out = drawn { _ in
            quarters.draw(in: NSRect(x: 4, y: 4, width: 8, height: 8),
                          from: NSRect(x: 0, y: 4, width: 4, height: 4), operation: .sourceOver, fraction: 1)
        }
        #expect(out.at(4, 4) == .red)       // no bleed from the neighbours
        #expect(out.at(11, 11) == .red)
        #expect(out.at(12, 8) == .clear)
        #expect(out.at(3, 8) == .clear)
    }

    @Test func aFromRectOffThePixelGridOrOutsideTheImageStaysInPlace() {
        // Half off the left edge: that half draws nothing, the rest is red.
        let outside = drawn { _ in
            quarters.draw(in: NSRect(x: 0, y: 0, width: 8, height: 4),
                          from: NSRect(x: -4, y: 4, width: 8, height: 4), operation: .sourceOver, fraction: 1)
        }
        #expect(outside.at(1, 2) == .clear)
        #expect(outside.at(6, 2) == .red)
        // Inside the red quarter, on half pixels.
        let between = drawn { _ in
            quarters.draw(in: NSRect(x: 8, y: 8, width: 12, height: 12),
                          from: NSRect(x: 0.5, y: 4.5, width: 3, height: 3), operation: .sourceOver, fraction: 1)
        }
        #expect(between.at(14, 14) == .red)
        #expect(between.at(21, 14) == .clear)
        #expect(between.at(14, 7) == .clear)
    }

    @Test func drawAtAPointIsUnscaled() {
        let out = drawn { _ in
            quarters.draw(at: NSPoint(x: 20, y: 20), from: .zero, operation: .sourceOver, fraction: 1)
            quarters.draw(at: NSPoint(x: 2, y: 2), from: NSRect(x: 4, y: 4, width: 4, height: 4),
                          operation: .sourceOver, fraction: 1)
        }
        #expect(out.at(21, 26) == .red)
        #expect(out.at(28, 26) == .clear)
        #expect(out.at(3, 3) == .green)
        #expect(out.at(6, 3) == .clear)
    }

    @Test func changingTheSizeScalesThePictureAndItsFromCoordinates() {
        let image = NSImage(data: quartersPNG())!
        image.size = NSSize(width: 16, height: 16)
        let out = drawn { _ in
            image.draw(at: .zero, from: .zero, operation: .sourceOver, fraction: 1)
            image.draw(at: NSPoint(x: 20, y: 0), from: NSRect(x: 8, y: 8, width: 8, height: 8),
                       operation: .sourceOver, fraction: 1)
        }
        #expect(out.at(3, 12) == .red)
        #expect(out.at(12, 12) == .green)
        #expect(out.at(24, 4) == .green)
    }

    @Test func inAFlippedContextTheImageFollowsTheCoordinates() {
        let out = drawn(8, 8, flipped: true) { _ in
            quarters.draw(in: all, from: .zero, operation: .sourceOver, fraction: 1)
        }
        // Upside down on the screen: blue is now on top.
        #expect(out.at(1, 6) == .blue)
        #expect(out.at(1, 1) == .red)
    }

    @Test func lockFocusDrawsIntoAnEmptyImageAndRestoresTheContext() {
        let image = NSImage(size: NSSize(width: 8, height: 8))
        #expect(!image.isValid)
        let out = drawn { _ in
            let outer = NSGraphicsContext.current
            image.lockFocus()
            #expect(NSGraphicsContext.current !== outer)
            #expect(NSGraphicsContext.current?.isFlipped == false)
            NSColor.red.set()
            NSBezierPath.fill(NSRect(x: 0, y: 4, width: 4, height: 4))
            image.unlockFocus()
            #expect(NSGraphicsContext.current === outer)
            image.draw(at: NSPoint(x: 8, y: 8), from: .zero, operation: .sourceOver, fraction: 1)
        }
        #expect(image.isValid)
        #expect(out.at(9, 14) == .red)
        #expect(out.at(14, 14) == .clear)
        #expect(out.at(9, 9) == .clear)
        #expect(out.at(1, 6) == .clear)     // nothing drawn into the outer context meanwhile
    }

    @Test func lockFocusKeepsWhatTheImageHeld() {
        let image = NSImage(data: quartersPNG())!
        image.lockFocus()
        NSColor.black.set()
        NSBezierPath.fill(NSRect(x: 4, y: 0, width: 4, height: 4))
        image.unlockFocus()
        let out = image.rasterized()!
        #expect(out.at(6, 1) == .black)
        #expect(out.at(1, 6) == .red)
        #expect(out.at(6, 6) == .green)
        #expect(out.at(1, 1) == .blue)
    }

    @Test func anImageOfACGImageTakesTheSizeAskedFor() {
        let cg = CGImage.decodePNG(quartersPNG())!
        #expect(NSImage(cgImage: cg, size: .zero).size == NSSize(width: 8, height: 8))
        let small = NSImage(cgImage: cg, size: NSSize(width: 4, height: 4))
        let twice = small.rasterized(scale: 2)!
        #expect(twice.width == 8 && twice.height == 8)
        #expect(twice.at(1, 6) == .red)
        #expect(twice.at(6, 6) == .green)
        #expect(NSImage(size: .zero).rasterized() == nil)
    }

    /// The pixels of `image` that are not clear, within `rect`.
    private func ink(_ image: CGImage, _ rect: NSRect) -> [Pixel] {
        var found: [Pixel] = []
        for y in Int(rect.minY)..<Int(rect.maxY) {
            for x in Int(rect.minX)..<Int(rect.maxX) where image.at(x, y).a != 0 {
                found.append(image.at(x, y))
            }
        }
        return found
    }

    @Test func aThemeIconDrawsFromItsDrawList() throws {
        let folder = try #require(NSImage(themeIcon: "icon.folder", size: NSSize(width: 32, height: 32)))
        #expect(folder.isValid)
        #expect(NSImage(themeIcon: "icon.no-such-thing", size: NSSize(width: 32, height: 32)) == nil)
        let rect = NSRect(x: 8, y: 8, width: 32, height: 32)
        let out = drawn(48, 48) { _ in folder.draw(in: rect, from: .zero, operation: .sourceOver, fraction: 1) }
        #expect(ink(out, rect).count > 32 * 32 / 3)
        #expect(out.at(24, 24).a == 255)
        #expect(ink(out, NSRect(x: 0, y: 0, width: 4, height: 48)).isEmpty)
        // The rasterised icon is the same picture.
        #expect(folder.rasterized()!.at(16, 16).isNear(out.at(24, 24)))
    }

    @Test func theFractionAndOperationActOnAWholeThemeIcon() throws {
        let folder = try #require(NSImage(themeIcon: "icon.folder", size: NSSize(width: 32, height: 32)))
        let rect = NSRect(x: 8, y: 8, width: 32, height: 32)
        // Overlapping strokes drawn one by one at half opacity would build
        // up past half; composited as one, none can.
        let half = drawn(48, 48) { _ in folder.draw(in: rect, from: .zero, operation: .sourceOver, fraction: 0.5) }
        let alphas = ink(half, rect).map(\.a)
        #expect(!alphas.isEmpty)
        #expect(alphas.allSatisfy { $0 <= 129 })
        #expect(alphas.max()! >= 127)
        // An operation that acts outside its own ink stays in the rectangle.
        let cut = drawn(48, 48) { c in
            c.setFillColor(red: 0, green: 0, blue: 1, alpha: 1)
            c.fill(CGRect(x: 0, y: 0, width: 48, height: 48))
            folder.draw(in: rect, from: .zero, operation: .destinationIn, fraction: 1)
        }
        #expect(cut.at(2, 2) == .blue)
        #expect(cut.at(45, 24) == .blue)
        #expect(cut.at(24, 24) == .blue)
        #expect(cut.at(8, 39).a < 255)      // a corner the folder leaves clear
    }
}
