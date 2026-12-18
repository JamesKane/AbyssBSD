// SPDX-License-Identifier: BSD-2-Clause
//
// Regressions from the Phase 0/1 review: inputs cairo would turn into a
// sticky error, state that leaked out of one operation, and blend modes
// that reached pixels their shape does not cover.

import Testing
import Foundation
@_spi(Otorongo) import CoreGraphics

private let sRGB = CGColorSpace(name: CGColorSpace.sRGB)!

private func context(_ w: Int = 16, _ h: Int = 16) -> CGContext {
    CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0, space: sRGB,
              bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
}

/// (r, g, b, a) at (x, y), y up.
private func px(_ c: CGContext, _ x: Int, _ y: Int) -> (r: UInt8, g: UInt8, b: UInt8, a: UInt8) {
    c.makeImage()!.pixel(x: x, y: c.height - 1 - y)
}

private func isRed(_ p: (r: UInt8, g: UInt8, b: UInt8, a: UInt8)) -> Bool { p.r == 255 && p.g == 0 && p.b == 0 && p.a == 255 }
private func isBlue(_ p: (r: UInt8, g: UInt8, b: UInt8, a: UInt8)) -> Bool { p.r == 0 && p.g == 0 && p.b == 255 && p.a == 255 }

private func image2x2() -> CGImage {
    let bytes: [UInt8] = [255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255]
    return CGImage(width: 2, height: 2, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: 8, space: sRGB,
                   bitmapInfo: CGBitmapInfo(alphaInfo: .premultipliedLast), provider: CGDataProvider(data: Data(bytes))!,
                   decode: nil, shouldInterpolate: false, intent: .defaultIntent)!
}

/// After `poison`, a plain blue fill must still land.
private func stillDraws(_ poison: (CGContext) -> Void) -> Bool {
    let c = context()
    poison(c)
    c.setBlendMode(.normal); c.setAlpha(1)
    c.setFillColor(red: 0, green: 0, blue: 1, alpha: 1)
    c.fill(CGRect(x: 0, y: 0, width: 16, height: 16))
    return isBlue(px(c, 8, 8))
}

@Suite struct StickyErrorTests {
    @Test func anEmptyImageRectDrawsNothingAndBreaksNothing() {
        #expect(stillDraws { $0.draw(image2x2(), in: CGRect(x: 2, y: 2, width: 0, height: 5)) })
    }

    @Test func aSingularCTMDrawsNothingAndBreaksNothing() {
        #expect(stillDraws { c in
            c.saveGState(); c.scaleBy(x: 0, y: 1)
            c.fill(CGRect(x: 0, y: 0, width: 4, height: 4))
            c.stroke(CGRect(x: 0, y: 0, width: 4, height: 4))
            c.draw(image2x2(), in: CGRect(x: 0, y: 0, width: 4, height: 4))
            c.drawLinearGradient(CGGradient(colorsSpace: sRGB, colors: [.black, .white], locations: nil)!,
                                 start: .zero, end: CGPoint(x: 4, y: 0), options: [])
            c._withBackend { _, _ in }
            c.restoreGState()
        })
    }

    @Test func anEmptyDashPatternStrokesSolid() {
        #expect(stillDraws { c in
            c.setLineDash(phase: 0, lengths: [0, 0])
            c.setLineDash(phase: 0, lengths: [-1, 2])
            c.stroke(CGRect(x: 2, y: 2, width: 4, height: 4))
        })
    }

    @Test func anExtraRestoreInsideALayerIsIgnored() {
        #expect(stillDraws { c in
            c.saveGState()
            c.beginTransparencyLayer()
            c.restoreGState(); c.restoreGState()
            c.fill(CGRect(x: 0, y: 0, width: 2, height: 2))
            c.endTransparencyLayer()
            c.restoreGState()
        })
    }

    @Test func aSaveLeftOpenInsideALayerIsClosedWithIt() {
        let c = context()
        c.beginTransparencyLayer()
        c.saveGState(); c.translateBy(x: 5, y: 5)
        c.endTransparencyLayer()
        #expect(c.ctm.isIdentity)
        #expect(stillDraws { _ in })
    }

    @Test func aZeroSizeMaskRectClipsEverything() {
        let c = context()
        c.clip(to: CGRect(x: 0, y: 0, width: 0, height: 0), mask: image2x2())
        c.setFillColor(red: 0, green: 0, blue: 1, alpha: 1)
        c.fill(CGRect(x: 0, y: 0, width: 16, height: 16))
        #expect(px(c, 8, 8).a == 0)
    }
}

@Suite struct LeakedStateTests {
    @Test func aOneSidedGradientLeavesNoClip() {
        let c = context()
        let g = CGGradient(colorsSpace: sRGB, colors: [.black, .white], locations: nil)!
        c.drawLinearGradient(g, start: CGPoint(x: 8, y: 0), end: CGPoint(x: 12, y: 0), options: [.drawsAfterEndLocation])
        c.setFillColor(red: 0, green: 0, blue: 1, alpha: 1)
        c.fill(CGRect(x: 0, y: 0, width: 4, height: 16))      // before the gradient's start
        #expect(isBlue(px(c, 1, 8)))
    }

    @Test func anEvenOddFillDoesNotMakeRectClipsEvenOdd() {
        let c = context()
        c.addRect(CGRect(x: 0, y: 0, width: 8, height: 8)); c.addRect(CGRect(x: 2, y: 2, width: 4, height: 4))
        c.eoFillPath()
        c.clear(CGRect(x: 0, y: 0, width: 16, height: 16))
        c.clip(to: [CGRect(x: 0, y: 0, width: 8, height: 8), CGRect(x: 4, y: 4, width: 8, height: 8)])
        c.setFillColor(red: 0, green: 0, blue: 1, alpha: 1)
        c.fill(CGRect(x: 0, y: 0, width: 16, height: 16))
        #expect(isBlue(px(c, 5, 5)))       // inside both rects: a union keeps it
    }
}

@Suite struct BoundedBlendTests {
    private func redCanvas() -> CGContext {
        let c = context()
        c.setFillColor(red: 1, green: 0, blue: 0, alpha: 1)
        c.fill(CGRect(x: 0, y: 0, width: 16, height: 16))
        return c
    }

    @Test(arguments: [CGBlendMode.copy, .clear])
    func aTranslucentFillChangesOnlyItsShape(_ mode: CGBlendMode) {
        let c = redCanvas()
        c.setAlpha(0.5); c.setBlendMode(mode)
        c.setFillColor(red: 0, green: 0, blue: 1, alpha: 1)
        c.fill(CGRect(x: 4, y: 4, width: 4, height: 4))
        #expect(isRed(px(c, 12, 12)), "\(mode)")
    }

    /// The direct path (alpha 1) and the group path (a shadow) agree on
    /// what every blend mode does outside the shape.
    @Test(arguments: [CGBlendMode.copy, .clear, .sourceIn, .sourceOut, .destinationIn, .destinationAtop, .xor])
    func bothPathsAgreeOutsideTheShape(_ mode: CGBlendMode) {
        func run(shadow: Bool) -> (r: UInt8, g: UInt8, b: UInt8, a: UInt8) {
            let c = redCanvas()
            c.setBlendMode(mode)
            if shadow { c.setShadow(offset: CGSize(width: 1, height: -1), blur: 0, color: CGColor(gray: 0, alpha: 0.001)) }
            c.setFillColor(red: 0, green: 0, blue: 1, alpha: 1)
            c.fill(CGRect(x: 4, y: 4, width: 4, height: 4))
            return px(c, 12, 12)
        }
        let direct = run(shadow: false), grouped = run(shadow: true)
        #expect(direct.r == grouped.r && direct.a == grouped.a, "\(mode)")
    }

    /// As in Quartz, the Porter-Duff modes leave what lies outside the
    /// shape alone; inside it they do what Porter and Duff say.
    @Test(arguments: [CGBlendMode.sourceIn, .sourceOut, .destinationIn, .destinationAtop])
    func porterDuffModesLeaveTheOutsideAlone(_ mode: CGBlendMode) {
        let c = redCanvas()
        c.setBlendMode(mode)
        c.setFillColor(red: 0, green: 0, blue: 1, alpha: 1)
        c.fill(CGRect(x: 4, y: 4, width: 4, height: 4))
        #expect(isRed(px(c, 12, 12)), "\(mode)")
        let inside = px(c, 5, 5)
        switch mode {
        case .sourceIn: #expect(isBlue(inside))            // S·Da
        case .sourceOut: #expect(inside.a == 0)            // S·(1−Da)
        case .destinationIn, .destinationAtop: #expect(isRed(inside))
        default: break
        }
    }

    /// A translucent source in sourceIn gives a translucent result (S·Da)
    /// across the whole shape: the shape bounds the mode, the colour's
    /// alpha does not.
    @Test func aTranslucentSourceInReplacesItsWholeShape() {
        let c = redCanvas()
        c.setBlendMode(.sourceIn)
        c.setFillColor(red: 0, green: 0, blue: 1, alpha: 0.5)
        c.fill(CGRect(x: 4, y: 4, width: 4, height: 4))
        let inside = px(c, 5, 5)
        #expect(inside.r == 0 && (126...129).contains(Int(inside.a)), "\(inside)")
        #expect(isRed(px(c, 12, 12)))
    }

    @Test func sourceInInsideALayerRecoloursTheSilhouette() {
        let c = context()
        c.beginTransparencyLayer()
        c.setFillColor(gray: 0, alpha: 1)
        c.fill(CGRect(x: 4, y: 4, width: 4, height: 4))
        c.setBlendMode(.sourceIn)
        c.setFillColor(red: 0, green: 0, blue: 1, alpha: 1)
        c.fill(CGRect(x: 0, y: 0, width: 16, height: 16))
        c.endTransparencyLayer()
        #expect(isBlue(px(c, 5, 5)))
        #expect(px(c, 12, 12).a == 0)
    }
}

@Suite struct ImageValidationTests {
    @Test func aRowStrideShorterThanARowIsRefused() {
        let p = CGDataProvider(data: Data(count: 4))!
        #expect(CGImage(width: 10, height: 1, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: 4, space: sRGB,
                        bitmapInfo: CGBitmapInfo(alphaInfo: .premultipliedLast), provider: p, decode: nil,
                        shouldInterpolate: false, intent: .defaultIntent) == nil)
        #expect(CGImage(width: 1, height: 2, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: -4, space: sRGB,
                        bitmapInfo: CGBitmapInfo(alphaInfo: .premultipliedLast), provider: p, decode: nil,
                        shouldInterpolate: false, intent: .defaultIntent) == nil)
        #expect(CGImage(maskWidth: 10, height: 1, bitsPerComponent: 8, bitsPerPixel: 8, bytesPerRow: 4,
                        provider: p, decode: nil, shouldInterpolate: false) == nil)
    }

    @Test func makeImageKeepsTheContextsSpaceAndLayout() {
        let gray = CGColorSpace(name: CGColorSpace.genericGrayGamma2_2)!
        let c = CGContext(data: nil, width: 4, height: 4, bitsPerComponent: 8, bytesPerRow: 0, space: gray,
                          bitmapInfo: CGImageAlphaInfo.none.rawValue)!
        c.setFillColor(gray: 1, alpha: 1)
        c.fill(CGRect(x: 0, y: 0, width: 4, height: 4))
        let img = c.makeImage()!
        #expect(img.colorSpace?.model == .monochrome)
        #expect(img.bitsPerPixel == 8 && img.alphaInfo == CGImageAlphaInfo.none)
        #expect(img.pixel(x: 1, y: 1).r == 255)

        let linear = CGColorSpace(name: CGColorSpace.linearSRGB)!
        let n = CGContext(data: nil, width: 2, height: 2, bitsPerComponent: 8, bytesPerRow: 0, space: linear,
                          bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
        #expect(n.makeImage()!.colorSpace?.name == CGColorSpace.linearSRGB)
    }
}

@Suite struct PathFidelityTests {
    @Test func aSegmentWithNoCurrentPointIsIgnored() {
        let p = CGMutablePath()
        p.addLine(to: CGPoint(x: 5, y: 5))
        p.addCurve(to: CGPoint(x: 1, y: 1), control1: .zero, control2: .zero)
        p.addArc(tangent1End: CGPoint(x: 1, y: 0), tangent2End: CGPoint(x: 1, y: 1), radius: 1)
        #expect(p.isEmpty)
    }

    @Test func curveBoundsAreExact() {
        // Sampling a curve falls short of its extremes between samples; solving does not.
        let p = CGMutablePath()
        p.addEllipse(in: CGRect(x: 0, y: 0, width: 100, height: 60))
        let b = p.boundingBoxOfPath
        #expect(abs(b.minX) < 1e-6 && abs(b.maxX - 100) < 1e-6 && abs(b.minY) < 1e-6 && abs(b.maxY - 60) < 1e-6)
        let q = CGMutablePath()
        q.move(to: .zero); q.addQuadCurve(to: CGPoint(x: 10, y: 0), control: CGPoint(x: 5, y: 10))
        #expect(abs(q.boundingBoxOfPath.maxY - 5) < 1e-9)
    }

    @Test func theContextsPathBoxIsInUserSpace() {
        let c = context()
        c.rotate(by: .pi / 4)
        c.addRect(CGRect(x: 0, y: 0, width: 4, height: 2))
        let b = c.boundingBoxOfPath
        #expect(abs(b.width - 4) < 1e-9 && abs(b.height - 2) < 1e-9)
    }
}

@Suite struct GradientOrderTests {
    @Test func stopsAtOneLocationKeepTheirOrder() {
        // A hard edge at 0.5: black before it, white after, in the order given.
        let g = CGGradient(colorsSpace: sRGB, colors: [.black, .black, .white, .white], locations: [0, 0.5, 0.5, 1])!
        let c = context(16, 1)
        c.drawLinearGradient(g, start: .zero, end: CGPoint(x: 16, y: 0), options: [])
        #expect(px(c, 3, 0).r == 0 && px(c, 12, 0).r == 255)
    }
}
