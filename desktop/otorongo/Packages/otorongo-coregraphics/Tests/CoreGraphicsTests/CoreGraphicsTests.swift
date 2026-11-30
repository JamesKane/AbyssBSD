// SPDX-License-Identifier: BSD-2-Clause
//
// CoreGraphics semantic tests (PHASE1 P1.6). Small bitmaps whose pixels are
// known exactly, or analytically.

import Testing
import Foundation
@_spi(Otorongo) import CoreGraphics

private let sRGB = CGColorSpace(name: CGColorSpace.sRGB)!

private func context(_ w: Int = 32, _ h: Int = 32) -> CGContext {
    CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0, space: sRGB,
              bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
}

/// (r, g, b, a) at (x, y) in **y-up** coordinates (as the drawing was).
private func px(_ c: CGContext, _ x: Int, _ y: Int) -> (r: UInt8, g: UInt8, b: UInt8, a: UInt8) {
    c.makeImage()!.pixel(x: x, y: c.height - 1 - y)
}

private func near(_ a: UInt8, _ b: Int, _ tol: Int = 2) -> Bool { abs(Int(a) - b) <= tol }

@Suite struct TransformTests {
    @Test func concatenationAndInverse() {
        let t = CGAffineTransform(translationX: 10, y: 5).rotated(by: .pi / 2).scaledBy(x: 2, y: 3)
        let p = CGPoint(x: 1, y: 1)
        let back = p.applying(t).applying(t.inverted())
        #expect(abs(back.x - 1) < 1e-9 && abs(back.y - 1) < 1e-9)
        #expect(CGAffineTransform.identity.isIdentity)
        let tr = CGAffineTransform(translationX: 3, y: 4)
        #expect(CGPoint.zero.applying(tr) == CGPoint(x: 3, y: 4))
    }

    @Test func rectApplyingIsTheBoundingBox() {
        let r = CGRect(x: 0, y: 0, width: 2, height: 1).applying(CGAffineTransform(rotationAngle: .pi / 2))
        #expect(abs(r.width - 1) < 1e-9 && abs(r.height - 2) < 1e-9)
    }

    @Test func stateStackRestoresTheCTM() {
        let c = context()
        c.saveGState()
        c.translateBy(x: 5, y: 6)
        c.scaleBy(x: 2, y: 2)
        #expect(c.ctm == CGAffineTransform(a: 2, b: 0, c: 0, d: 2, tx: 5, ty: 6))
        c.restoreGState()
        #expect(c.ctm.isIdentity)
    }
}

@Suite struct PathTests {
    @Test func boundingBoxesAndContainment() {
        let p = CGMutablePath()
        p.addRect(CGRect(x: 0, y: 0, width: 10, height: 10))
        p.addEllipse(in: CGRect(x: 20, y: 20, width: 10, height: 6))
        let bb = p.boundingBoxOfPath
        #expect(abs(bb.maxX - 30) < 1e-6 && abs(bb.maxY - 26) < 1e-6)
        #expect(p.contains(CGPoint(x: 5, y: 5)))
        #expect(p.contains(CGPoint(x: 25, y: 23)))
        #expect(!p.contains(CGPoint(x: 15, y: 15)))
    }

    @Test func evenOddLeavesTheHole() {
        let p = CGMutablePath()
        p.addRect(CGRect(x: 0, y: 0, width: 10, height: 10))
        p.addRect(CGRect(x: 3, y: 3, width: 4, height: 4))
        #expect(p.contains(CGPoint(x: 5, y: 5), using: .winding))
        #expect(!p.contains(CGPoint(x: 5, y: 5), using: .evenOdd))
    }

    @Test func arcsEndWhereTheyShould() {
        let p = CGMutablePath()
        p.addArc(center: .zero, radius: 10, startAngle: 0, endAngle: .pi / 2, clockwise: false)
        #expect(abs(p.currentPoint.x) < 1e-9 && abs(p.currentPoint.y - 10) < 1e-9)
        let q = CGMutablePath()
        q.addArc(center: .zero, radius: 10, startAngle: 0, endAngle: .pi / 2, clockwise: true)
        // Clockwise the long way round: through (0, -10), ending at (0, 10).
        #expect(q.boundingBoxOfPath.minY < -9.9)
    }

    @Test func tangentArcTouchesBothLines() {
        let p = CGMutablePath()
        p.move(to: CGPoint(x: 0, y: 0))
        p.addArc(tangent1End: CGPoint(x: 10, y: 0), tangent2End: CGPoint(x: 10, y: 10), radius: 3)
        #expect(abs(p.currentPoint.x - 10) < 1e-9 && abs(p.currentPoint.y - 3) < 1e-9)
    }

    @Test func tangentArcHasOneLineToItsStart() {
        // Corners and radii that don't land on exact binary fractions.
        for (corner, radius) in [(CGPoint(x: 10, y: 0), 4.0), (CGPoint(x: 7.3, y: 0.1), 2.7)] {
            let p = CGMutablePath()
            p.move(to: .zero)
            p.addArc(tangent1End: corner, tangent2End: CGPoint(x: corner.x, y: 10), radius: radius)
            var lines = 0
            p.applyWithBlock { e in if e.pointee.type == .addLineToPoint { lines += 1 } }
            #expect(lines == 1)
        }
    }

    @Test func elementsCanBeWalked() {
        let p = CGPath(roundedRect: CGRect(x: 0, y: 0, width: 20, height: 10), cornerWidth: 3, cornerHeight: 3, transform: nil)
        var moves = 0, curves = 0, closes = 0
        p.applyWithBlock { e in
            switch e.pointee.type {
            case .moveToPoint: moves += 1
            case .addCurveToPoint: curves += 1
            case .closeSubpath: closes += 1
            default: break
            }
        }
        #expect(moves == 1 && curves == 4 && closes == 1)
    }
}

@Suite struct PaintTests {
    @Test func originIsBottomLeftAndFillsAreExact() {
        let c = context()
        c.setFillColor(red: 1, green: 0, blue: 0, alpha: 1)
        c.fill(CGRect(x: 0, y: 0, width: 10, height: 10))
        #expect(px(c, 5, 5) == (255, 0, 0, 255))
        #expect(px(c, 5, 20).a == 0)
        #expect(c.makeImage()!.pixel(x: 5, y: 31) == (255, 0, 0, 255), "bottom row in memory order")
    }

    @Test func aHalfPixelRectCoversFourQuarters() {
        let c = context()
        c.setFillColor(gray: 0, alpha: 1)
        c.fill(CGRect(x: 1.5, y: 1.5, width: 1, height: 1))
        for (x, y) in [(1, 1), (2, 1), (1, 2), (2, 2)] { #expect(near(px(c, x, y).a, 64, 1)) }
    }

    @Test func strokesAreCentredOnThePath() {
        let c = context()
        c.setStrokeColor(gray: 0, alpha: 1)
        c.setLineWidth(2)
        c.strokeLineSegments(between: [CGPoint(x: 5, y: 0), CGPoint(x: 5, y: 32)])
        #expect(px(c, 4, 10).a == 255 && px(c, 5, 10).a == 255)
        #expect(px(c, 3, 10).a == 0 && px(c, 6, 10).a == 0)
    }

    @Test func dashesLeaveGaps() {
        let c = context()
        c.setStrokeColor(gray: 0, alpha: 1)
        c.setLineWidth(2)
        c.setLineDash(phase: 0, lengths: [4, 4])
        c.strokeLineSegments(between: [CGPoint(x: 0, y: 5), CGPoint(x: 32, y: 5)])
        #expect(px(c, 2, 5).a == 255 && px(c, 6, 5).a == 0 && px(c, 10, 5).a == 255)
    }

    @Test func clippingAndItsRestore() {
        let c = context()
        c.saveGState()
        c.clip(to: CGRect(x: 0, y: 0, width: 8, height: 8))
        c.setFillColor(gray: 0, alpha: 1)
        c.fill(CGRect(x: 0, y: 0, width: 32, height: 32))
        #expect(px(c, 4, 4).a == 255 && px(c, 12, 12).a == 0)
        #expect(abs(c.boundingBoxOfClipPath.width - 8) < 1e-9)
        c.restoreGState()
        c.fill(CGRect(x: 12, y: 12, width: 2, height: 2))
        #expect(px(c, 12, 12).a == 255)
    }

    @Test func globalAlphaScalesEverything() {
        let c = context()
        c.setAlpha(0.5)
        c.setFillColor(gray: 1, alpha: 1)
        c.fill(CGRect(x: 0, y: 0, width: 4, height: 4))
        #expect(near(px(c, 1, 1).a, 128))
    }

    @Test func multiplyBlends() {
        let c = context()
        c.setFillColor(red: 1, green: 1, blue: 0, alpha: 1)
        c.fill(CGRect(x: 0, y: 0, width: 4, height: 4))
        c.setBlendMode(.multiply)
        c.setFillColor(red: 0, green: 1, blue: 1, alpha: 1)
        c.fill(CGRect(x: 0, y: 0, width: 4, height: 4))
        #expect(px(c, 1, 1) == (0, 255, 0, 255))
    }

    @Test func clearIgnoresAlphaAndBlend() {
        let c = context()
        c.setFillColor(gray: 0, alpha: 1)
        c.fill(CGRect(x: 0, y: 0, width: 8, height: 8))
        c.setAlpha(0.1)
        c.clear(CGRect(x: 0, y: 0, width: 4, height: 4))
        #expect(px(c, 1, 1).a == 0 && px(c, 6, 6).a == 255)
    }
}

@Suite struct GradientTests {
    @Test func linearGradientInterpolatesInTheSpacesComponents() {
        let c = context(256, 4)
        let g = CGGradient(colorsSpace: sRGB, colors: [CGColor(red: 0, green: 0, blue: 0, alpha: 1),
                                                       CGColor(red: 1, green: 1, blue: 1, alpha: 1)], locations: [0, 1])!
        c.drawLinearGradient(g, start: CGPoint(x: 0, y: 0), end: CGPoint(x: 256, y: 0), options: [])
        #expect(near(px(c, 128, 1).r, 128, 2))
        #expect(px(c, 0, 1).r < 3 && px(c, 255, 1).r > 252)
    }

    @Test func aLinearSpaceGradientIsBrighterInTheMiddle() {
        let c = context(256, 4)
        let lin = CGColorSpace(name: CGColorSpace.genericRGBLinear)!
        let g = CGGradient(colorsSpace: lin, colors: [CGColor(red: 0, green: 0, blue: 0, alpha: 1),
                                                      CGColor(red: 1, green: 1, blue: 1, alpha: 1)], locations: nil)!
        c.drawLinearGradient(g, start: .zero, end: CGPoint(x: 256, y: 0), options: [])
        // Half the light is sRGB 0.735 (188).
        #expect(near(px(c, 128, 1).r, 188, 3))
    }

    @Test func withoutExtensionNothingPaintsBeyondTheEnds() {
        let c = context(32, 4)
        let g = CGGradient(colorsSpace: sRGB, colors: [CGColor.black, CGColor.black], locations: [0, 1])!
        c.drawLinearGradient(g, start: CGPoint(x: 8, y: 0), end: CGPoint(x: 16, y: 0), options: [])
        #expect(px(c, 4, 1).a == 0 && px(c, 12, 1).a == 255 && px(c, 24, 1).a == 0)
        let d = context(32, 4)
        d.drawLinearGradient(g, start: CGPoint(x: 8, y: 0), end: CGPoint(x: 16, y: 0), options: .drawsAfterEndLocation)
        #expect(px(d, 4, 1).a == 0 && px(d, 24, 1).a == 255)
    }
}

@Suite struct EffectTests {
    @Test func aHardShadowIsOffsetDownAndRight() {
        let c = context()
        c.setShadow(offset: CGSize(width: 4, height: -4), blur: 0, color: CGColor(gray: 0, alpha: 1))
        c.setFillColor(gray: 1, alpha: 1)
        c.fill(CGRect(x: 8, y: 16, width: 4, height: 4))
        #expect(px(c, 9, 17) == (255, 255, 255, 255), "the shape itself")
        #expect(px(c, 14, 13) == (0, 0, 0, 255), "its shadow, 4 right and 4 down")
        #expect(px(c, 14, 21).a == 0)
    }

    @Test func aBlurredShadowFadesOut() {
        let c = context()
        c.setShadow(offset: .zero, blur: 6, color: CGColor(gray: 0, alpha: 1))
        c.setFillColor(gray: 0, alpha: 1)
        c.fill(CGRect(x: 12, y: 12, width: 8, height: 8))
        let edge = px(c, 21, 16).a, far = px(c, 28, 16).a
        #expect(edge > 0 && edge < 255 && far < edge)
    }

    @Test func aTransparencyLayerCompositesAsOne() {
        let c = context()
        c.setAlpha(0.5)
        c.beginTransparencyLayer()
        c.setFillColor(gray: 0, alpha: 1)
        c.fill(CGRect(x: 0, y: 0, width: 8, height: 8))
        c.fill(CGRect(x: 4, y: 4, width: 8, height: 8))
        c.endTransparencyLayer()
        // The overlap is 50 %, not 75 %: the layer is laid down once.
        #expect(near(px(c, 6, 6).a, 128) && near(px(c, 1, 1).a, 128))
    }

    @Test func aGrayMaskClipsByLuminance() {
        let c = context(4, 2)
        let gray = CGColorSpaceCreateDeviceGray()
        let bytes: [UInt8] = [0, 255, 0, 255, 0, 255, 0, 255]
        let mask = CGImage(width: 4, height: 2, bitsPerComponent: 8, bitsPerPixel: 8, bytesPerRow: 4, space: gray,
                           bitmapInfo: CGBitmapInfo(alphaInfo: .none), provider: CGDataProvider(data: Data(bytes))!,
                           decode: nil, shouldInterpolate: false, intent: .defaultIntent)!
        c.interpolationQuality = .none
        c.clip(to: CGRect(x: 0, y: 0, width: 4, height: 2), mask: mask)
        c.setFillColor(gray: 0, alpha: 1)
        c.fill(CGRect(x: 0, y: 0, width: 4, height: 2))
        #expect(px(c, 0, 0).a == 0 && px(c, 1, 0).a == 255)
    }
}

@Suite struct ImageTests {
    private func redTopLeft() -> CGImage {
        // 2×2 RGBA bytes, top row first: red, white / white, white.
        let b: [UInt8] = [255, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255]
        return CGImage(width: 2, height: 2, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: 8, space: sRGB,
                       bitmapInfo: CGBitmapInfo(alphaInfo: .premultipliedLast), provider: CGDataProvider(data: Data(b))!,
                       decode: nil, shouldInterpolate: false, intent: .defaultIntent)!
    }

    @Test func imagesDrawUpright() {
        let c = context(2, 2)
        c.interpolationQuality = .none
        c.draw(redTopLeft(), in: CGRect(x: 0, y: 0, width: 2, height: 2))
        #expect(px(c, 0, 1) == (255, 0, 0, 255), "top-left stays top-left")
        #expect(px(c, 0, 0) == (255, 255, 255, 255))
    }

    @Test func pngRoundTrips() throws {
        let img = redTopLeft()
        let png = try #require(img.pngData())
        let back = try #require(CGImage.decodePNG(png))
        #expect(back.width == 2 && back.pixel(x: 0, y: 0) == (255, 0, 0, 255))
    }

    @Test func croppingKeepsTheTopLeftOrigin() throws {
        let img = try #require(redTopLeft().cropping(to: CGRect(x: 0, y: 0, width: 1, height: 1)))
        #expect(img.width == 1 && img.pixel(x: 0, y: 0) == (255, 0, 0, 255))
    }
}

@Suite struct LayoutTests {
    @Test func anRGBAContextWritesRGBABytes() {
        var mem = [UInt8](repeating: 0, count: 4 * 4 * 4)
        mem.withUnsafeMutableBytes { buf in
            let c = CGContext(data: buf.baseAddress, width: 4, height: 4, bitsPerComponent: 8, bytesPerRow: 16, space: sRGB,
                              bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
            c.setFillColor(red: 1, green: 0, blue: 0, alpha: 1)
            c.fill(CGRect(x: 0, y: 0, width: 4, height: 4))
        }
        #expect(Array(mem[0..<4]) == [255, 0, 0, 255])
    }

    @Test func aGrayContextWritesGrayBytes() {
        let gray = CGColorSpaceCreateDeviceGray()
        let c = CGContext(data: nil, width: 4, height: 4, bitsPerComponent: 8, bytesPerRow: 0, space: gray,
                          bitmapInfo: CGImageAlphaInfo.none.rawValue)!
        c.setFillColor(gray: 1, alpha: 1)
        c.fill(CGRect(x: 0, y: 0, width: 4, height: 4))
        #expect(c.data!.load(as: UInt8.self) == 255)
        #expect(c.bitsPerPixel == 8)
    }

    @Test func unsupportedLayoutsAreRefused() {
        #expect(CGContext(data: nil, width: 4, height: 4, bitsPerComponent: 16, bytesPerRow: 0, space: sRGB,
                          bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) == nil)
    }

    @Test func grayGamma22IsNearlySRGB() {
        let v = CGColor(gray: 0.5, alpha: 1)
        let c = context(1, 1)
        c.setFillColor(v)
        c.fill(CGRect(x: 0, y: 0, width: 1, height: 1))
        #expect(near(px(c, 0, 0).r, 128, 3))
    }
}
