// SPDX-License-Identifier: BSD-2-Clause
//
// NSGraphicsContext, NSColor (the part a window and its views need now),
// NSScreen and NSCursor (PHASE3 P3.3–P3.4). Controls add to NSColor and
// NSFont in P3.5.

@_spi(Otorongo) internal import Appearance

// MARK: - NSGraphicsContext

#if OTO_OBJC
@objc(NSGraphicsContext) @objcMembers
#endif
@MainActor
open class NSGraphicsContext: NSObject {
    /// The context drawing goes to: a view's, during `draw(_:)`.
    public static var current: NSGraphicsContext?

    /// The Quartz context (10.10 spelling; Jaguar's `graphicsPort`).
    public let cgContext: CGContext
    public let isFlipped: Bool

    public init(cgContext: CGContext, flipped: Bool) {
        self.cgContext = cgContext; self.isFlipped = flipped
        super.init()
    }

    public static func saveGraphicsState() { current?.saveGraphicsState() }
    public static func restoreGraphicsState() { current?.restoreGraphicsState() }
    public func saveGraphicsState() { cgContext.saveGState() }
    public func restoreGraphicsState() { cgContext.restoreGState() }
}

// MARK: - NSColor

#if OTO_OBJC
@objc(NSColor) @objcMembers
#endif
/// `@unchecked Sendable`: a colour holds one immutable `CGColor` and nothing
/// else. `open` as Cocoa's is; a subclass adding mutable state must guard it
/// itself (the conformance is inherited).
open class NSColor: OtoAttributeValue, @unchecked Sendable {
    public let cgColor: CGColor        // 10.8 spelling

    public init(cgColor: CGColor) { self.cgColor = cgColor; super.init() }

    // The base's required initialisers (OtoAttributeValue's header says why).
    public required init(timeIntervalSinceReferenceDate ti: TimeInterval) { fatalError("a colour is not a date") }
    public required init?(coder: NSCoder) { fatalError("a colour is not coded") }

    public convenience init(calibratedRed red: CGFloat, green: CGFloat, blue: CGFloat, alpha: CGFloat) {
        self.init(cgColor: CGColor(red: red, green: green, blue: blue, alpha: alpha))
    }
    public convenience init(deviceRed red: CGFloat, green: CGFloat, blue: CGFloat, alpha: CGFloat) {
        self.init(cgColor: CGColor(red: red, green: green, blue: blue, alpha: alpha))
    }
    public convenience init(calibratedWhite white: CGFloat, alpha: CGFloat) {
        self.init(cgColor: CGColor(gray: white, alpha: alpha))
    }
    public convenience init(deviceWhite white: CGFloat, alpha: CGFloat) {
        self.init(cgColor: CGColor(gray: white, alpha: alpha))
    }

    public static var black: NSColor { NSColor(calibratedWhite: 0, alpha: 1) }
    public static var white: NSColor { NSColor(calibratedWhite: 1, alpha: 1) }
    public static var clear: NSColor { NSColor(calibratedWhite: 0, alpha: 0) }
    public static var gray: NSColor { NSColor(calibratedWhite: 0.5, alpha: 1) }
    public static var red: NSColor { NSColor(calibratedRed: 1, green: 0, blue: 0, alpha: 1) }
    public static var green: NSColor { NSColor(calibratedRed: 0, green: 1, blue: 0, alpha: 1) }
    public static var blue: NSColor { NSColor(calibratedRed: 0, green: 0, blue: 1, alpha: 1) }

    /// Text colour (black in Jaguar).
    public static var textColor: NSColor { .black }
    public static var controlTextColor: NSColor { .black }

    /// Make this the fill and stroke colour of the current context.
    @MainActor public func set() { setFill(); setStroke() }
    @MainActor public func setFill() { NSGraphicsContext.current?.cgContext.setFillColor(cgColor) }      // 10.3
    @MainActor public func setStroke() { NSGraphicsContext.current?.cgContext.setStrokeColor(cgColor) }  // 10.3

    open override func isEqual(_ object: Any?) -> Bool {
        guard let o = object as? NSColor else { return false }
        return o.cgColor == cgColor
    }
    open override var hash: Int {
        var h = 17
        for c in cgColor.components ?? [] { h = h &* 31 &+ Int(c * 255) }
        return h
    }
}

extension NSRect {
    /// Fill the rectangle with the current fill colour (Jaguar's `NSRectFill`).
    @MainActor public func fill() { NSGraphicsContext.current?.cgContext.fill(self) }
}

@MainActor public func NSRectFill(_ rect: NSRect) { rect.fill() }

// MARK: - NSScreen

#if OTO_OBJC
@objc(NSScreen) @objcMembers
#endif
@MainActor
open class NSScreen: NSObject {
    /// The whole display, bottom-left origin.
    public let frame: NSRect
    /// The display less the menu bar (and, later, the Dock).
    public let visibleFrame: NSRect
    /// Device pixels per point (10.7; Jaguar was 1×).
    public let backingScaleFactor: CGFloat

    @_spi(Otorongo)
    public init(frame: NSRect, visibleFrame: NSRect, backingScaleFactor: CGFloat) {
        self.frame = frame; self.visibleFrame = visibleFrame; self.backingScaleFactor = backingScaleFactor
        super.init()
    }

    /// The screen with the key window, else the first.
    public static var main: NSScreen? { NSApplication.shared.keyWindow?.screen ?? screens.first }
    public static var screens: [NSScreen] { NSApplication.shared._backend.screens }

    /// The menu bar's height, which the visible frame leaves out at the top.
    @_spi(Otorongo) public static let menuBarHeight: CGFloat = 22
}

// MARK: - NSCursor

#if OTO_OBJC
@objc(NSCursor) @objcMembers
#endif
@MainActor
open class NSCursor: NSObject {
    /// The cursor-shape name the WindowServer draws (PHASE2 P2.11).
    @_spi(Otorongo) public let shapeName: String

    init(shapeName: String) { self.shapeName = shapeName; super.init() }

    public static let arrow = NSCursor(shapeName: "default")
    public static let iBeam = NSCursor(shapeName: "text")
    public static let crosshair = NSCursor(shapeName: "crosshair")
    public static let pointingHand = NSCursor(shapeName: "pointer")     // 10.3
    public static let openHand = NSCursor(shapeName: "grab")            // 10.3
    public static let closedHand = NSCursor(shapeName: "grabbing")      // 10.3
    public static let resizeLeftRight = NSCursor(shapeName: "ew-resize") // 10.3
    public static let resizeUpDown = NSCursor(shapeName: "ns-resize")   // 10.3

    /// The cursor last set.
    public private(set) static var current: NSCursor = .arrow           // 10.0 currentCursor
    private static var stack: [NSCursor] = []

    public func set() {
        NSCursor.current = self
        NSApplication.shared._backend.setCursor(shapeName)
    }
    public func push() { NSCursor.stack.append(NSCursor.current); set() }
    public static func pop() { (stack.popLast() ?? .arrow).set() }
}
