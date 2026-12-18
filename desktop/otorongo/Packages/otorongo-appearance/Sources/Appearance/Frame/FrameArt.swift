// SPDX-License-Identifier: BSD-2-Clause
//
// Aqua window frames, the WindowServer's for foreign windows (PHASE2 P2.9)
// and AppKit's own (PHASE3 P3.4), drawn through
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
@_spi(Otorongo) import OtoText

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

    @frozen public enum Button: Hashable, Sendable, CaseIterable {
        case close, minimize, zoom

        public var part: String {
            switch self {
            case .close: "gadget.close"
            case .minimize: "gadget.minimize"
            case .zoom: "gadget.zoom"
            }
        }

        public var utilityBox: CGRect {
            switch self {
            case .close: FrameMetrics.utilityCloseBox
            case .minimize: FrameMetrics.utilityMinimizeBox
            case .zoom: FrameMetrics.utilityZoomBox
            }
        }

        public var box: CGRect {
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
        /// Lights the window's style leaves out of use (an `NSPanel` that
        /// cannot be minimised or zoomed): drawn grey, and never lit by the
        /// pointer.
        public var disabled: Set<Button>
        /// The button at the right end that shows and hides a toolbar.
        public var toolbarButton: Bool
        /// Room is left before the title for the icon of what the window
        /// shows (`titleIconRect`), which whoever asked draws.
        public var titleIcon: Bool
        /// A dialog's bar (the Open panel's, openfile): the title alone, with no lights.
        public var noLights = false
        /// A utility window's bar: 17 rows, small lights.
        public var utility = false

        public init(width: CGFloat, title: String, active: Bool, lights: Lights = .normal, scale: CGFloat = 1,
                    disabled: Set<Button> = [], toolbarButton: Bool = false, titleIcon: Bool = false) {
            self.titleIcon = titleIcon
            self.width = width; self.title = title; self.active = active; self.lights = lights; self.scale = scale
            self.disabled = disabled
            self.toolbarButton = toolbarButton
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
    /// points tall with the title bar at its top. AppKit draws its windows'
    /// title bars with this, straight into the window's context; the tests
    /// compare it against the same parts drawn by hand.
    public static func drawTitleBar(_ key: Key, width w: CGFloat, in c: CGContext) throws(UnknownPart) {
        let h = key.utility ? FrameMetrics.utilityTitleBarHeight : FrameMetrics.titleBarHeight
        let bar: DrawState = key.active ? [] : .inactive
        let barRect = CGRect(x: 0, y: 0, width: w, height: h)
        try Appearance.drawPart(key.utility ? "window.titlebar.utility" : "window.titlebar", state: PartState(bar),
                                in: Art.flipped(barRect, height: h), context: c)
        for b in Button.allCases where !key.noLights {
            let box = key.utility ? b.utilityBox : b.box
            try Appearance.drawPart(key.utility ? b.part.replacingOccurrences(of: "gadget.", with: "gadget.utility.") : b.part,
                                    state: PartState(lightState(b, key)), in: Art.flipped(box, height: h), context: c)
        }
        if key.toolbarButton {
            try Appearance.drawPart("gadget.pill", state: PartState(bar),
                                    in: Art.flipped(FrameMetrics.toolbarButton(width: w), height: h), context: c)
        }
        let title = titleLayout(key, width: w)
        guard !title.text.isEmpty else { return }
        try Appearance.drawPart("window.title", state: PartState(label: title.text, parameters: ["x": Double(title.centerX)]),
                                in: Art.flipped(FrameMetrics.titleBar(width: w), height: h), context: c)
    }

    /// The title's place in `key`'s title bar, `w` wide.
    static func titleLayout(_ key: Key, width w: CGFloat) -> (text: String, centerX: CGFloat) {
        titleLayout(key.title, width: w,
                    rightEnd: key.toolbarButton ? FrameMetrics.toolbarButton(width: w).minX : w,
                    leading: key.titleIcon ? titleIconSize + titleIconGap : 0)
    }

    /// Where the title bar's icon goes (filemanager-2: 16 points square, 3
    /// down, 3 before the title), in the bar's coordinates, top left; nil
    /// with no icon, or no title to stand by.
    public static func titleIconRect(_ key: Key, width w: CGFloat) -> CGRect? {
        guard key.titleIcon else { return nil }
        let title = titleLayout(key, width: w)
        guard !title.text.isEmpty else { return nil }
        let left = title.centerX - titleWidth(title.text) / 2 - titleIconGap - titleIconSize
        return CGRect(x: left.rounded(), y: 3, width: titleIconSize, height: titleIconSize)
    }

    static let titleIconSize: CGFloat = 16
    static let titleIconGap: CGFloat = 3

    /// Where the title goes, as Jaguar placed it: centred on the title bar,
    /// unless that would run into the lights, then moved right of them; if it
    /// still doesn't fit before the right margin, cut with an ellipsis.
    ///
    /// `leading` is room kept before the text and centred with it (an icon's).
    public static func titleLayout(_ title: String, width w: CGFloat, rightEnd: CGFloat? = nil,
                                   leading: CGFloat = 0) -> (text: String, centerX: CGFloat) {
        let left = Button.zoom.box.maxX + titleGap + leading, right = (rightEnd ?? w) - titleGap
        guard right > left else { return ("", w / 2) }
        let room = right - left
        var text = String(title.prefix(titleCharacters))
        var width = titleWidth(text)
        if width > room {
            // The most characters that fit with "…" after them, found by
            // halving: a client's title may be thousands long, and this runs
            // in the WindowServer, so each measurement counts.
            let chars = Array(title.prefix(titleCharacters))
            func cut(_ n: Int) -> String {
                String(chars.prefix(n)).trimmingCharacters(in: .whitespaces) + "\u{2026}"
            }
            var fits = 0, over = chars.count + 1
            while over - fits > 1 {
                let middle = (fits + over) / 2
                if titleWidth(cut(middle)) <= room { fits = middle } else { over = middle }
            }
            text = cut(fits)
            width = titleWidth(text)
            if width > room { return ("", w / 2) }
        }
        let centred = w / 2 + leading / 2
        let x = centred - width / 2 >= left ? centred : left + width / 2
        return (text, x)
    }

    /// More characters than any title bar has room for.
    static let titleCharacters = 1024

    /// The space Jaguar keeps between the lights and the title, and at the
    /// right end of the bar.
    static let titleGap: CGFloat = 8

    static func titleWidth(_ s: String) -> CGFloat {
        let size = CGFloat(Appearance.theme.metric("chrome.titleSize") ?? 13)
        return Shaper.shape(s, size: size, fonts: Appearance.fonts(.chrome)).width
    }

    /// The state a light is drawn in (the gadget lists draw `hover` and
    /// `pressed` with Jaguar's symbols; refcheck/gadget-lights-hover.md).
    static func lightState(_ b: Button, _ key: Key) -> DrawState {
        if key.disabled.contains(b) { return .disabled }
        // Over an inactive window's lights, Jaguar shows them in colour with
        // their symbols: hover without `inactive` (refcheck/gadget-lights-hover.md).
        guard key.active || key.lights != .normal else { return .inactive }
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
