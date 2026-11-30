// SPDX-License-Identifier: BSD-2-Clause

import Testing
@testable @_spi(Otorongo) import AppKit
@_spi(Otorongo) import CoreGraphics

@MainActor @Suite(.serialized) struct BezierPathTests {
    // MARK: Pixels

    @Test func fillingPaintsInsideTheShapeOnly() {
        let out = drawn { _ in
            NSColor.red.set()
            NSBezierPath(rect: NSRect(x: 2, y: 20, width: 10, height: 6)).fill()
            NSColor.blue.set()
            NSBezierPath(ovalIn: NSRect(x: 12, y: 2, width: 16, height: 16)).fill()
        }
        #expect(out.at(2, 20) == .red)
        #expect(out.at(11, 25) == .red)
        #expect(out.at(12, 22) == .clear)
        #expect(out.at(2, 19) == .clear)
        #expect(out.at(20, 10) == .blue)
        #expect(out.at(12, 2) == .clear)    // the oval's corner
        #expect(out.at(27, 17) == .clear)
    }

    @Test func aRoundedRectangleLosesItsCornersAndGoesCounterclockwiseFromTheTopLeft() {
        let p = NSBezierPath(roundedRect: NSRect(x: 4, y: 4, width: 24, height: 16), xRadius: 8, yRadius: 4)
        let out = drawn { _ in NSColor.black.set(); p.fill() }
        for (x, y) in [(4, 4), (27, 4), (4, 19), (27, 19)] { #expect(out.at(x, y) == .clear, "(\(x), \(y))") }
        for (x, y) in [(4, 11), (27, 11), (16, 4), (16, 19), (16, 11)] {
            #expect(out.at(x, y) == .black, "(\(x), \(y))")
        }
        #expect(p.bounds.insetBy(dx: -1e-9, dy: -1e-9).contains(NSRect(x: 4, y: 4, width: 24, height: 16)))
        #expect(elements(p).map(\.0) == [.moveTo, .lineTo, .cubicCurveTo, .lineTo, .cubicCurveTo,
                                         .lineTo, .cubicCurveTo, .lineTo, .cubicCurveTo, .closePath])
        // Down the left side first.
        #expect(elements(p)[0].1 == [NSPoint(x: 4, y: 16)])
        #expect(abs(elements(p)[1].1[0].x - 4) < 1e-9 && abs(elements(p)[1].1[0].y - 8) < 1e-9)
        // No radius: a plain rectangle.
        let square = NSBezierPath()
        square.appendRoundedRect(NSRect(x: 0, y: 0, width: 4, height: 4), xRadius: 0, yRadius: 2)
        #expect(elements(square).map(\.0) == [.moveTo, .lineTo, .lineTo, .lineTo, .closePath])
    }

    private func wedge(clockwise: Bool) -> CGImage {
        drawn { _ in
            let p = NSBezierPath()
            p.move(to: NSPoint(x: 16, y: 16))
            p.appendArc(withCenter: NSPoint(x: 16, y: 16), radius: 14, startAngle: 0, endAngle: 90,
                        clockwise: clockwise)
            p.close()
            NSColor.black.set()
            p.fill()
        }
    }

    @Test func arcAnglesAreDegreesCounterclockwiseFromTheXAxis() {
        let quarter = wedge(clockwise: false)
        #expect(quarter.at(21, 21) == .black)
        #expect(quarter.at(10, 21) == .clear)
        #expect(quarter.at(10, 10) == .clear)
        #expect(quarter.at(21, 10) == .clear)
        let rest = wedge(clockwise: true)
        #expect(rest.at(21, 21) == .clear)
        #expect(rest.at(10, 21) == .black)
        #expect(rest.at(10, 10) == .black)
        #expect(rest.at(21, 10) == .black)
    }

    @Test func strokingCentresTheWidthOnThePathInTheStrokeColour() {
        let out = drawn { _ in
            NSColor.white.setFill()
            NSColor.green.setStroke()
            let p = NSBezierPath()
            p.move(to: NSPoint(x: 4, y: 10))
            p.line(to: NSPoint(x: 20, y: 10))
            p.lineWidth = 4
            p.stroke()
            p.lineCapStyle = .square
            p.transform(using: AffineTransform(translationByX: 0, byY: 10))
            p.stroke()
        }
        #expect(out.at(10, 8) == .green)
        #expect(out.at(10, 11) == .green)
        #expect(out.at(10, 7) == .clear)
        #expect(out.at(10, 12) == .clear)
        #expect(out.at(2, 10) == .clear)    // butt: nothing past the end
        #expect(out.at(2, 20) == .green)    // square: half a width past it
        #expect(out.at(21, 20) == .green)
        #expect(out.at(22, 20) == .clear)
    }

    @Test func strokingLeavesTheContextsLineStyleAlone() {
        let out = drawn { c in
            NSColor.black.set()
            let thick = NSBezierPath(rect: NSRect(x: 40, y: 40, width: 4, height: 4))
            thick.lineWidth = 10
            thick.stroke()
            // CoreGraphics' own width is still 1.
            c.beginPath()
            c.move(to: CGPoint(x: 0, y: 10.5))
            c.addLine(to: CGPoint(x: 32, y: 10.5))
            c.strokePath()
        }
        #expect(out.at(10, 10) == .black)
        #expect(out.at(10, 12) == .clear)
    }

    @Test func aZeroWidthIsOneDevicePixel() {
        let out = drawn { c in
            c.scaleBy(x: 4, y: 4)
            NSColor.black.set()
            let p = NSBezierPath()
            p.move(to: NSPoint(x: 0, y: 2.125))
            p.line(to: NSPoint(x: 8, y: 2.125))
            p.lineWidth = 0
            p.stroke()
        }
        #expect(out.at(10, 8) == .black)
        #expect(out.at(10, 7) == .clear)
        #expect(out.at(10, 9) == .clear)
    }

    @Test func dashesBreakTheStroke() {
        let p = NSBezierPath()
        p.move(to: NSPoint(x: 0, y: 4))
        p.line(to: NSPoint(x: 32, y: 4))
        p.lineWidth = 2
        let pattern: [CGFloat] = [4, 4]
        pattern.withUnsafeBufferPointer { p.setLineDash($0.baseAddress, count: 2, phase: 0) }
        let out = drawn { _ in
            NSColor.black.set()
            p.stroke()
        }
        #expect(out.at(1, 4) == .black)
        #expect(out.at(5, 4) == .clear)
        #expect(out.at(9, 4) == .black)

        var count = 0
        var phase: CGFloat = -1
        p.getLineDash(nil, count: &count, phase: &phase)
        #expect(count == 2 && phase == 0)
        var back = [CGFloat](repeating: 0, count: count)
        back.withUnsafeMutableBufferPointer { p.getLineDash($0.baseAddress, count: nil, phase: nil) }
        #expect(back == pattern)
    }

    @Test func theWindingRuleDecidesWhatIsInside() {
        let p = NSBezierPath(rect: NSRect(x: 4, y: 4, width: 24, height: 24))
        p.appendRect(NSRect(x: 10, y: 10, width: 12, height: 12))     // the same way round
        let solid = drawn { _ in NSColor.black.set(); p.fill() }
        #expect(solid.at(16, 16) == .black)
        p.windingRule = .evenOdd
        let ring = drawn { _ in NSColor.black.set(); p.fill() }
        #expect(ring.at(16, 16) == .clear)
        #expect(ring.at(6, 16) == .black)
        // Documented: containment is by the nonzero rule regardless.
        #expect(p.contains(NSPoint(x: 16, y: 16)))
        #expect(!p.contains(NSPoint(x: 2, y: 16)))
    }

    @Test func clippingNarrowsUntilTheStateIsRestored() {
        let out = drawn { _ in
            NSColor.black.set()
            NSGraphicsContext.saveGraphicsState()
            NSBezierPath(ovalIn: NSRect(x: 0, y: 0, width: 16, height: 16)).addClip()
            NSBezierPath.clip(NSRect(x: 0, y: 0, width: 8, height: 32))
            NSBezierPath.fill(NSRect(x: 0, y: 0, width: 32, height: 32))
            NSGraphicsContext.restoreGraphicsState()
            NSBezierPath.fill(NSRect(x: 24, y: 24, width: 4, height: 4))
        }
        #expect(out.at(4, 8) == .black)
        #expect(out.at(12, 8) == .clear)    // inside the oval, outside the rectangle
        #expect(out.at(0, 0) == .clear)     // inside the rectangle, outside the oval
        #expect(out.at(25, 25) == .black)
    }

    @Test func theClassMethodsStrokeRectanglesAndLines() {
        let out = drawn { _ in
            NSColor.black.set()
            NSBezierPath.stroke(NSRect(x: 2.5, y: 2.5, width: 10, height: 10))
            NSBezierPath.strokeLine(from: NSPoint(x: 20.5, y: 2), to: NSPoint(x: 20.5, y: 20))
        }
        #expect(out.at(2, 6) == .black)
        #expect(out.at(6, 12) == .black)
        #expect(out.at(6, 6) == .clear)
        #expect(out.at(20, 10) == .black)
        #expect(out.at(21, 10) == .clear)
    }

    // MARK: Elements

    private func elements(_ p: NSBezierPath) -> [(NSBezierPath.ElementType, [NSPoint])] {
        (0..<p.elementCount).map { i in
            var points = [NSPoint](repeating: NSPoint(x: -1, y: -1), count: 3)
            let type = points.withUnsafeMutableBufferPointer {
                p.element(at: i, associatedPoints: $0.baseAddress)
            }
            return (type, Array(points.prefix(type == .cubicCurveTo ? 3 : 1)))
        }
    }

    @Test func relativeStepsStartFromTheCurrentPointWhichCloseSendsBack() {
        let p = NSBezierPath()
        #expect(p.isEmpty)
        p.move(to: NSPoint(x: 1, y: 2))
        p.relativeLine(to: NSPoint(x: 3, y: 0))
        p.relativeCurve(to: NSPoint(x: 0, y: 6), controlPoint1: NSPoint(x: 2, y: 1),
                        controlPoint2: NSPoint(x: 2, y: 5))
        #expect(p.currentPoint == NSPoint(x: 4, y: 8))
        p.close()
        #expect(p.currentPoint == NSPoint(x: 1, y: 2))
        p.relativeMove(to: NSPoint(x: 10, y: 10))
        #expect(p.currentPoint == NSPoint(x: 11, y: 12))
        let e = elements(p)
        #expect(e.map(\.0) == [.moveTo, .lineTo, .cubicCurveTo, .closePath, .moveTo])
        #expect(e[2].1 == [NSPoint(x: 6, y: 3), NSPoint(x: 6, y: 7), NSPoint(x: 4, y: 8)])
        p.removeAllPoints()
        #expect(p.isEmpty && p.elementCount == 0)
    }

    @Test func boundsHoldTheCurveAndControlPointBoundsEveryPoint() {
        let p = NSBezierPath()
        #expect(p.controlPointBounds == .zero)
        p.move(to: .zero)
        p.curve(to: NSPoint(x: 12, y: 0), controlPoint1: NSPoint(x: 0, y: 8), controlPoint2: NSPoint(x: 12, y: 8))
        #expect(p.bounds == NSRect(x: 0, y: 0, width: 12, height: 6))
        #expect(p.controlPointBounds == NSRect(x: 0, y: 0, width: 12, height: 8))
    }

    @Test func anArcJoinsThePathItIsAppendedTo() {
        let p = NSBezierPath()
        p.appendArc(withCenter: NSPoint(x: 10, y: 10), radius: 5, startAngle: 0, endAngle: 90)
        #expect(elements(p).map(\.0) == [.moveTo, .cubicCurveTo])
        #expect(elements(p)[0].1 == [NSPoint(x: 15, y: 10)])
        let q = NSBezierPath()
        q.move(to: .zero)
        q.appendArc(withCenter: NSPoint(x: 10, y: 10), radius: 5, startAngle: 0, endAngle: 90)
        #expect(elements(q).map(\.0) == [.moveTo, .lineTo, .cubicCurveTo])

        // Round the corner at (10, 0).
        let r = NSBezierPath()
        r.move(to: .zero)
        r.appendArc(from: NSPoint(x: 10, y: 0), to: NSPoint(x: 10, y: 10), radius: 4)
        #expect(elements(r).map(\.0) == [.moveTo, .lineTo, .cubicCurveTo])
        #expect(abs(r.currentPoint.x - 10) < 1e-9 && abs(r.currentPoint.y - 4) < 1e-9)
    }

    @Test func appendingPointsAndPathsAndCopying() {
        let p = NSBezierPath()
        var points = [NSPoint(x: 0, y: 0), NSPoint(x: 4, y: 0), NSPoint(x: 4, y: 4)]
        points.withUnsafeMutableBufferPointer { p.appendPoints($0.baseAddress!, count: $0.count) }
        #expect(elements(p).map(\.0) == [.moveTo, .lineTo, .lineTo])
        p.lineWidth = 3
        p.windingRule = .evenOdd
        let copy = p.copy() as! NSBezierPath
        p.append(NSBezierPath(rect: NSRect(x: 8, y: 8, width: 2, height: 2)))
        #expect(copy.elementCount == 3 && p.elementCount > 3)
        #expect(copy.lineWidth == 3 && copy.windingRule == .evenOdd)
    }

    @Test func aNewPathTakesTheClassDefaults() {
        #expect(NSBezierPath.defaultLineWidth == 1)
        #expect(NSBezierPath.defaultMiterLimit == 10)
        #expect(NSBezierPath.defaultLineCapStyle == .butt)
        #expect(NSBezierPath.defaultLineJoinStyle == .miter)
        #expect(NSBezierPath.defaultWindingRule == .nonZero)
        let before = NSBezierPath()
        NSBezierPath.defaultLineWidth = 5
        defer { NSBezierPath.defaultLineWidth = 1 }
        #expect(NSBezierPath().lineWidth == 5)
        #expect(before.lineWidth == 1)
    }

    // MARK: NSAffineTransform

    /// A transform given as its matrix, so that these tests do not depend on
    /// the order in which Foundation combines translate, rotate and scale.
    private func matrix(_ m11: CGFloat, _ m12: CGFloat, _ m21: CGFloat, _ m22: CGFloat,
                        _ tX: CGFloat, _ tY: CGFloat) -> NSAffineTransform {
        let t = NSAffineTransform()
        t.transformStruct = NSAffineTransformStruct(m11: m11, m12: m12, m21: m21, m22: m22, tX: tX, tY: tY)
        return t
    }

    @Test func concatMovesWhatIsDrawnNext() {
        let out = drawn { c in
            c.translateBy(x: 4, y: 4)
            matrix(2, 0, 0, 2, 10, 2).concat()      // twice the size, then moved
            NSColor.black.set()
            NSBezierPath.fill(NSRect(x: 0, y: 0, width: 3, height: 3))
        }
        #expect(out.at(14, 6) == .black)
        #expect(out.at(19, 11) == .black)
        #expect(out.at(20, 6) == .clear)
        #expect(out.at(13, 6) == .clear)
    }

    @Test func setReplacesTheMatrix() {
        let out = drawn { c in
            c.translateBy(x: 16, y: 16)
            c.scaleBy(x: 2, y: 2)
            let t = NSAffineTransform()
            t.translateX(by: 3, yBy: 5)
            t.set()
            NSColor.black.set()
            NSBezierPath.fill(NSRect(x: 0, y: 0, width: 2, height: 2))
        }
        #expect(out.at(3, 5) == .black)
        #expect(out.at(4, 6) == .black)
        #expect(out.at(5, 5) == .clear)
        #expect(out.at(22, 26) == .clear)
    }

    @Test func transformingAPathMakesANewOneThatAgreesWithFoundationsPoints() {
        let t = matrix(0, 2, -2, 0, 20, 4)      // twice the size, a quarter turn, then moved
        let path = NSBezierPath(rect: NSRect(x: 0, y: 0, width: 6, height: 2))
        let moved = t.transform(path)
        #expect(path.bounds == NSRect(x: 0, y: 0, width: 6, height: 2))
        var first = NSPoint.zero
        _ = moved.element(at: 1, associatedPoints: &first)
        let expected = t.transform(NSPoint(x: 6, y: 0))
        #expect(abs(first.x - expected.x) < 1e-9 && abs(first.y - expected.y) < 1e-9)
        // The same matrix, given to the context, paints the same pixels.
        let byPath = drawn { _ in NSColor.black.set(); moved.fill() }
        let byContext = drawn { _ in
            t.concat()
            NSColor.black.set()
            path.fill()
        }
        for (x, y) in [(18, 10), (18, 4), (18, 15), (15, 10), (21, 10), (18, 17), (18, 3)] {
            #expect(byPath.at(x, y) == byContext.at(x, y), "(\(x), \(y))")
        }
        #expect(byPath.at(18, 10) == .black)
        #expect(byPath.at(21, 10) == .clear)
    }
}
