// SPDX-License-Identifier: BSD-2-Clause
//
// Where a picture goes: its size, how many quarter turns it has been given,
// and the zoom, as numbers, so the arithmetic can be tested without a screen.

import Foundation
import CoreGraphics

public struct PreviewLayout: Equatable, Sendable {
    /// The zoom factors Zoom In and Zoom Out step through.
    public static let steps: [CGFloat] = [0.05, 0.1, 0.25, 0.5, 0.75, 1, 1.5, 2, 3, 4, 8, 16]

    public var imageSize: CGSize
    /// Clockwise quarter turns, 0 to 3.
    public private(set) var quarterTurns = 0
    public var zoom: CGFloat = 1

    public init(imageSize: CGSize) { self.imageSize = imageSize }

    /// The picture's size as it sits, turned.
    public var turnedSize: CGSize {
        quarterTurns % 2 == 0 ? imageSize : CGSize(width: imageSize.height, height: imageSize.width)
    }

    /// What it takes up on the screen, in points.
    public var displaySize: CGSize { CGSize(width: turnedSize.width * zoom, height: turnedSize.height * zoom) }

    public mutating func rotate(clockwise: Bool) { quarterTurns = (quarterTurns + (clockwise ? 1 : 3)) % 4 }

    public mutating func zoomIn() { zoom = Self.steps.first { $0 > zoom * 1.001 } ?? Self.steps.last! }
    public mutating func zoomOut() { zoom = Self.steps.last { $0 < zoom * 0.999 } ?? Self.steps.first! }
    public mutating func actualSize() { zoom = 1 }

    /// The zoom at which the whole picture fits in `available`, never above
    /// one (a small picture is not blown up to fill the window).
    public static func fit(_ size: CGSize, in available: CGSize) -> CGFloat {
        guard size.width > 0, size.height > 0, available.width > 0, available.height > 0 else { return 1 }
        return min(1, available.width / size.width, available.height / size.height)
    }

    public mutating func zoomToFit(in available: CGSize) { zoom = Self.fit(turnedSize, in: available) }

    /// The rectangle the picture fills in a view of `bounds`, centred.
    public func frame(in bounds: CGSize) -> CGRect {
        let d = displaySize
        return CGRect(x: ((bounds.width - d.width) / 2).rounded(.down), y: ((bounds.height - d.height) / 2).rounded(.down),
                      width: d.width, height: d.height)
    }

    /// "1024 × 768 pixels, 50%", for the window's subtitle and the tests.
    public var caption: String {
        "\(Int(imageSize.width)) \u{00D7} \(Int(imageSize.height)) pixels, \(Int((zoom * 100).rounded()))%"
    }
}
