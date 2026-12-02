// SPDX-License-Identifier: BSD-2-Clause
//
// The geometry of an Aqua window frame (the WindowServer's or AppKit's), in layout points with a
// top-left origin (y down), as wlroots lays windows out. Figures are
// Themes/Aqua/METRICS.md's (measured on the 10.2 references):
//
//  - the title bar is 23 rows (top edge, 21 rows of profile, the line under
//    it) above the client's surface; a standard window has no side or
//    bottom border: what looks like one is the shadow;
//  - the traffic lights are 15 × 15 boxes at x 8, 30 and 52, y 3 (centres
//    22 px apart);
//  - the grow box is the body's bottom-right corner: the grip is drawn in a
//    12 × 12 box whose bottom-right pixel is the body's, and Jaguar's grab
//    area is 15 × 15.
//
// Placement, hit-testing and resizing share this one copy (PHASE2 P2.9).

@_spi(Otorongo) import CoreGraphics

@_spi(Otorongo)
public enum FrameMetrics {
    public static let titleBarHeight: CGFloat = 23
    /// A utility window's bar (font-1): 17 rows, with 11 × 11 lights at x 7, 25 and 43, y 3.
    public static let utilityTitleBarHeight: CGFloat = 17
    public static let utilityCloseBox = CGRect(x: 7, y: 3, width: 11, height: 11)
    public static let utilityMinimizeBox = CGRect(x: 25, y: 3, width: 11, height: 11)
    public static let utilityZoomBox = CGRect(x: 43, y: 3, width: 11, height: 11)
    /// The region at `point` in a utility window's frame: its lights, its bar, then the rest.
    public static func utilityRegion(at point: CGPoint, frameSize size: CGSize) -> Region {
        guard CGRect(origin: .zero, size: size).contains(point) else { return .outside }
        if utilityCloseBox.contains(point) { return .close }
        if utilityMinimizeBox.contains(point) { return .minimize }
        if utilityZoomBox.contains(point) { return .zoom }
        if point.y < utilityTitleBarHeight { return .titleBar }
        if growBox(frameSize: size).contains(point) { return .growBox }
        return .content
    }
    /// The toolbar button's box, in a frame `width` wide, from its top left
    /// (`menu-1`: 20 × 10, 6 down, 9 in from the right).
    public static func toolbarButton(width: CGFloat) -> CGRect {
        CGRect(x: width - 29, y: 6, width: 20, height: 10)
    }
    /// Side and bottom borders: none (METRICS.md, "Window body").
    public static let border: CGFloat = 0
    /// The traffic lights' boxes, from the frame's top-left.
    public static let closeBox = CGRect(x: 8, y: 3, width: 15, height: 15)
    public static let minimizeBox = CGRect(x: 30, y: 3, width: 15, height: 15)
    public static let zoomBox = CGRect(x: 52, y: 3, width: 15, height: 15)
    /// The grab area of the grow box and the box the grip is drawn in, both
    /// measured from the body's bottom-right corner.
    public static let growArea = CGSize(width: 15, height: 15)
    public static let gripSize = CGSize(width: 12, height: 12)
    /// The narrowest frame that still shows the three lights whole.
    public static let minimumWidth: CGFloat = 75

    /// The frame around a surface at `surface` (layout points).
    public static func frame(forSurface surface: CGRect) -> CGRect {
        CGRect(x: surface.minX - border, y: surface.minY - titleBarHeight,
               width: surface.width + 2 * border, height: surface.height + titleBarHeight + border)
    }

    /// The surface inside a frame at `frame`.
    public static func surface(forFrame frame: CGRect) -> CGRect {
        CGRect(x: frame.minX + border, y: frame.minY + titleBarHeight,
               width: frame.width - 2 * border, height: frame.height - titleBarHeight - border)
    }

    /// The title bar of a frame `width` wide, from the frame's top-left.
    public static func titleBar(width: CGFloat) -> CGRect {
        CGRect(x: 0, y: 0, width: width, height: titleBarHeight)
    }

    /// The grow box's grab area for a frame of `size`, from its top-left.
    public static func growBox(frameSize size: CGSize) -> CGRect {
        CGRect(x: size.width - border - growArea.width, y: size.height - border - growArea.height,
               width: growArea.width, height: growArea.height)
    }

    /// The box the grip is drawn in, for a frame of `size`.
    public static func grip(frameSize size: CGSize) -> CGRect {
        CGRect(x: size.width - border - gripSize.width, y: size.height - border - gripSize.height,
               width: gripSize.width, height: gripSize.height)
    }

    public enum Region: Equatable, Sendable {
        case close, minimize, zoom
        /// Dragging moves the window.
        case titleBar
        /// Dragging resizes from the bottom-right corner (Jaguar resizes only
        /// there).
        case growBox
        /// The client's own surface.
        case content
        case outside
    }

    /// What lies at `point` (from the frame's top-left) in a frame of `size`.
    /// The grow box lies over the content's corner, so it wins there.
    public static func region(at point: CGPoint, frameSize size: CGSize) -> Region {
        guard CGRect(origin: .zero, size: size).contains(point) else { return .outside }
        if closeBox.contains(point) { return .close }
        if minimizeBox.contains(point) { return .minimize }
        if zoomBox.contains(point) { return .zoom }
        if point.y < titleBarHeight { return .titleBar }
        if growBox(frameSize: size).contains(point) { return .growBox }
        return .content
    }

    /// Whether `point` is over any of the three lights: Jaguar shows the
    /// symbols on all three while the pointer is over one.
    public static func overLights(_ point: CGPoint) -> Bool {
        closeBox.union(zoomBox).contains(point)
    }
}
