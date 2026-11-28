// SPDX-License-Identifier: BSD-2-Clause
//
// Server-side Aqua frames for foreign windows (PHASE2 P2.9), drawn through
// the Appearance parts Phase 1 verified against the 10.2 references, in the
// order the scene recipes compose a window (refcheck/scenes/aboutgui.plist):
// `window.titlebar`, then `gadget.close`/`.minimize`/`.zoom` in their
// 15 × 15 boxes, then `window.title` centred. An inactive window's title bar
// is the same profile at 75 % (the part's `inactive` state), and its lights
// are grey (`inactive`).
//
// The art is drawn at the output's scale, so a 2× output gets a sharp frame
// (ADE drew at 1× and let the renderer stretch it).

@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import Appearance

@_spi(Otorongo)
public enum FrameArt {
    /// The traffic lights as the pointer leaves them. Jaguar shows the
    /// symbols on all three while the pointer is over any one of them, and
    /// darkens the one being pressed.
    public enum Lights: Hashable, Sendable {
        case normal
        case hover
        case pressed(Button)
    }

    public enum Button: Hashable, Sendable, CaseIterable {
        case close, minimize, zoom

        var part: String {
            switch self {
            case .close: "gadget.close"
            case .minimize: "gadget.minimize"
            case .zoom: "gadget.zoom"
            }
        }

        var box: CGRect {
            switch self {
            case .close: FrameMetrics.closeBox
            case .minimize: FrameMetrics.minimizeBox
            case .zoom: FrameMetrics.zoomBox
            }
        }
    }

    /// Everything a frame's pixels depend on.
    public struct Key: Hashable, Sendable {
        /// The frame's width in layout points (the surface's width).
        public var width: CGFloat
        public var title: String
        public var active: Bool
        public var lights: Lights
        /// The output's scale.
        public var scale: CGFloat

        public init(width: CGFloat, title: String, active: Bool, lights: Lights = .normal, scale: CGFloat = 1) {
            self.width = width; self.title = title; self.active = active; self.lights = lights; self.scale = scale
        }
    }

    /// The title bar of a frame, `key.width` × 23 points at `key.scale`.
    public static func titleBar(_ key: Key) throws(UnknownPart) -> ArtBitmap {
        let w = max(key.width, FrameMetrics.minimumWidth), h = FrameMetrics.titleBarHeight
        let c = Art.canvas(Int((w * key.scale).rounded(.up)), Int((h * key.scale).rounded(.up)))
        c.scaleBy(x: key.scale, y: key.scale)
        try drawTitleBar(key, width: w, in: c)
        return Art.bitmap(of: c)
    }

    /// Draw the title bar's parts onto `c`, whose user space is `h` = 23
    /// points tall with the title bar at its top. Exposed for the tests, which
    /// compare against the same parts drawn by hand.
    static func drawTitleBar(_ key: Key, width w: CGFloat, in c: CGContext) throws(UnknownPart) {
        let h = FrameMetrics.titleBarHeight
        let bar: DrawState = key.active ? [] : .inactive
        try Appearance.drawPart("window.titlebar", state: PartState(bar),
                                in: Art.flipped(FrameMetrics.titleBar(width: w), height: h), context: c)
        for b in Button.allCases {
            try Appearance.drawPart(b.part, state: PartState(lightState(b, key)),
                                    in: Art.flipped(b.box, height: h), context: c)
        }
        try Appearance.drawPart("window.title", state: PartState(label: key.title, parameters: ["x": Double(w / 2)]),
                                in: Art.flipped(FrameMetrics.titleBar(width: w), height: h), context: c)
    }

    /// The state a light is drawn in. Note: the Aqua theme's gadget lists
    /// don't draw `hover` or `pressed` yet (no gallery reference shows the
    /// symbols); the states are passed so the art follows when they do.
    static func lightState(_ b: Button, _ key: Key) -> DrawState {
        guard key.active else { return .inactive }
        switch key.lights {
        case .normal: return []
        case .hover: return .hover
        case .pressed(let p): return p == b ? [.hover, .pressed] : .hover
        }
    }

    /// The grow box's grip, 12 × 12 points at `scale`, to lay over the
    /// client's bottom-right corner (`FrameMetrics.grip`).
    public static func grip(scale: CGFloat) throws(UnknownPart) -> ArtBitmap {
        let s = FrameMetrics.gripSize
        let c = Art.canvas(Int((s.width * scale).rounded(.up)), Int((s.height * scale).rounded(.up)))
        c.scaleBy(x: scale, y: scale)
        try Appearance.drawPart("window.grip", in: CGRect(origin: .zero, size: s), context: c)
        return Art.bitmap(of: c)
    }
}
