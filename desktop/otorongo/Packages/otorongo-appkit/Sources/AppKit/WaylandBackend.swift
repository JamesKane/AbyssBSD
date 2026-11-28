// SPDX-License-Identifier: BSD-2-Clause
//
// The Wayland window backend (PHASE3 P3.4): each NSWindow is an
// xdg_toplevel from WaylandClient (P3.1). AppKit draws the whole window,
// Aqua frame included, into a bitmap at the window's scale; the backend
// copies it into the Wayland buffer when WaylandClient asks for a frame.
// Input arrives as WaylandClient callbacks in logical surface coordinates
// (top-left origin) and leaves as NSEvents in window base coordinates
// (bottom-left origin), sent straight to NSApp.
//
// The connection is served by the main run loop (WaylandClient's
// `attachToMainRunLoop`: a read source on the main queue and an observer
// that flushes before the loop sleeps), which is the loop `NSApplication.run`
// runs in an app.

import Foundation
@_spi(Otorongo) import CoreGraphics
import WaylandClient

/// Windows as Wayland toplevels.
@_spi(Otorongo)
@MainActor
public final class WaylandBackendProvider: WindowBackendProvider {
    public let display: Display
    /// The app id every window reports (`xdg_toplevel.set_app_id`).
    public var appID: String
    private var fallbackScreen: NSScreen

    /// Connect to `socket` (or `$WAYLAND_DISPLAY`) and serve it from the
    /// main run loop. Nil when no compositor answers.
    public init?(socket: String? = nil, appID: String? = nil) {
        guard let d = Display(socket: socket) else { return nil }
        display = d
        self.appID = appID ?? Bundle.main.bundleIdentifier ?? ProcessInfo.processInfo.processName
        let frame = NSRect(x: 0, y: 0, width: 1024, height: 768)
        var visible = frame
        visible.size.height -= NSScreen.menuBarHeight
        fallbackScreen = NSScreen(frame: frame, visibleFrame: visible, backingScaleFactor: 1)
        d.attachToMainRunLoop()
    }

    /// A Wayland client learns no screen geometry it could place windows
    /// with, only the bounds a configure suggests. Until a window has been
    /// configured with bounds, the screen is 1024 × 768 (PHASE3 P3.4).
    public var screens: [NSScreen] { [fallbackScreen] }

    func learnBounds(width: Int32, height: Int32, scale: CGFloat) {
        guard width > 0, height > 0 else { return }
        let frame = NSRect(x: 0, y: 0, width: CGFloat(width), height: CGFloat(height) + NSScreen.menuBarHeight)
        var visible = frame
        visible.size.height -= NSScreen.menuBarHeight
        fallbackScreen = NSScreen(frame: frame, visibleFrame: visible, backingScaleFactor: scale)
    }

    public func makeBackend(for window: NSWindow) -> any WindowBackend {
        WaylandWindowBackend(provider: self, window: window)
    }

    public func setCursor(_ shapeName: String) {
        display.setCursor(Self.cursorShape(shapeName))
    }

    /// No system beep on Wayland; Jaguar's was a sound. Nothing yet.
    public func beep() {}

    static func cursorShape(_ name: String) -> CursorShape {
        switch name {
        case "text": .iBeam
        case "pointer": .pointingHand
        case "crosshair": .crosshair
        case "grab": .openHand
        case "grabbing": .closedHand
        case "ew-resize", "col-resize": .resizeLeftRight
        case "ns-resize", "row-resize": .resizeUpDown
        case "not-allowed": .operationNotAllowed
        case "wait": .wait
        case "progress": .progress
        case "copy": .dragCopy
        case "alias": .dragLink
        case "context-menu": .contextMenu
        default: .arrow
        }
    }
}

/// One NSWindow's toplevel.
@_spi(Otorongo)
@MainActor
public final class WaylandWindowBackend: WindowBackend {
    private unowned let provider: WaylandBackendProvider
    private weak var nsWindow: NSWindow?
    /// The toplevel while the window is ordered in; none while it is out.
    public private(set) var surface: WaylandClient.Window?
    private var image: CGImage?
    private var title = ""
    private var pointer: CGPoint = .zero
    private var buttons: NSEvent.ModifierFlags = []
    private var leftDown = false
    private var modifiers: NSEvent.ModifierFlags = []
    private var lastClick: (time: UInt32, count: Int, at: CGPoint) = (0, 0, .zero)
    private lazy var relay = Relay(self)

    init(provider: WaylandBackendProvider, window: NSWindow) {
        self.provider = provider
        self.nsWindow = window
    }

    public var scale: CGFloat { CGFloat(surface?.scale ?? 1) }

    // MARK: WindowBackend

    public func present(size: NSSize, _ body: (CGContext) -> Void) {
        let s = scale
        let w = max(1, Int((size.width * s).rounded(.up))), h = max(1, Int((size.height * s).rounded(.up)))
        guard let c = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
                                space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue
                                    | CGBitmapInfo.byteOrder32Little.rawValue) else { return }
        c.scaleBy(x: s, y: s)
        body(c)
        image = c.makeImage()
        guard let surface else { return }
        let lw = Int32(size.width.rounded()), lh = Int32(size.height.rounded())
        if surface.size.width != lw || surface.size.height != lh {
            surface.setSize(width: lw, height: lh)
        } else {
            surface.setNeedsDisplay()
        }
    }

    public func setTitle(_ title: String) {
        self.title = title
        surface?.setTitle(title)
    }

    public func orderFront() {
        guard surface == nil, let w = nsWindow else { return }
        let size = w.frame.size
        surface = WaylandClient.Window(display: provider.display, title: title.isEmpty ? w.title : title,
                                       appID: provider.appID,
                                       width: Int32(max(1, size.width.rounded())),
                                       height: Int32(max(1, size.height.rounded())), delegate: relay)
    }

    /// Wayland has no "hide": the toplevel goes, and comes back on the next
    /// `orderFront`.
    public func orderOut() {
        surface?.close()
        surface = nil
    }

    public func close() {
        surface?.close()
        surface = nil
        image = nil
    }

    /// The compositor hides the window; it reports nothing back, and only
    /// it restores (activation brings the window back).
    public func miniaturize() {
        guard let surface, surface.minimize() else { return }
        nsWindow?._backendMiniaturized(true)
    }

    public func requestFrame(_ frame: NSRect, zoomed: Bool) {
        guard let surface else { nsWindow?._backendConfigured(frame, zoomed: zoomed); return }
        if zoomed != surface.isMaximized {
            surface.setMaximized(zoomed)
        } else {
            surface.setSize(width: Int32(frame.width.rounded()), height: Int32(frame.height.rounded()))
            nsWindow?._backendConfigured(frame, zoomed: zoomed)
        }
    }

    public func beginMove() { surface?.beginMove() }
    public func beginResize() { surface?.beginResize(.bottomRight) }

    /// A Wayland client cannot place itself (PHASE3 P3.4): kept for a
    /// protocol that can take it (`otorongo-window-v1`, Phase 5).
    public private(set) var placementHint: NSPoint?
    public func setPlacementHint(_ origin: NSPoint) { placementHint = origin }

    // MARK: From WaylandClient

    fileprivate func render(into buffer: PixelBuffer) {
        guard let c = CGContext(data: buffer.data, width: Int(buffer.width), height: Int(buffer.height),
                                bitsPerComponent: 8, bytesPerRow: Int(buffer.stride),
                                space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue
                                    | CGBitmapInfo.byteOrder32Little.rawValue) else { return }
        let full = CGRect(x: 0, y: 0, width: Int(buffer.width), height: Int(buffer.height))
        c.clear(full)
        guard let image else { return }
        c.setBlendMode(.copy)
        // The image is the window at the same scale; pin it to the top-left
        // when sizes differ for a frame (a resize in flight).
        c.draw(image, in: CGRect(x: 0, y: full.height - CGFloat(image.height),
                                 width: CGFloat(image.width), height: CGFloat(image.height)))
    }

    fileprivate func configured(_ change: ConfigureState.Change) {
        guard let surface, let w = nsWindow else { return }
        if let b = surface.bounds { provider.learnBounds(width: b.width, height: b.height, scale: scale) }
        if change.size || change.first {
            let size = NSSize(width: CGFloat(surface.size.width), height: CGFloat(surface.size.height))
            if size != w.frame.size || surface.isMaximized != w.isZoomed {
                w._backendConfigured(NSRect(origin: w.frame.origin, size: size), zoomed: surface.isMaximized)
            }
        }
        if change.states || change.first {
            if w.isMiniaturized, surface.isActivated { w._backendMiniaturized(false) }
            w._backendActivated(surface.isActivated)
        }
        w._frameChanged()
        if image == nil || change.first { w.display() }
    }

    fileprivate func scaleChanged() {
        nsWindow?.display()
    }

    fileprivate func shouldClose() { nsWindow?.performClose(nil) }

    // MARK: Input

    private func location(_ p: CGPoint) -> NSPoint {
        NSPoint(x: p.x, y: (nsWindow?.frame.height ?? 0) - p.y)
    }

    private func send(_ e: NSEvent?) {
        guard let e else { return }
        NSApplication.shared.sendEvent(e)
    }

    private func mouse(_ type: NSEvent.EventType, clicks: Int = 0) -> NSEvent? {
        guard let w = nsWindow else { return nil }
        return NSEvent.mouseEvent(with: type, location: location(pointer), modifierFlags: modifiers,
                                  timestamp: NSEvent._now, windowNumber: w.windowNumber, context: nil,
                                  eventNumber: 0, clickCount: clicks, pressure: clicks > 0 ? 1 : 0)
    }

    fileprivate func pointerEntered(x: Double, y: Double) {
        pointer = CGPoint(x: x, y: y)
        send(mouse(.mouseEntered))
    }

    fileprivate func pointerLeft() {
        send(mouse(.mouseExited))
    }

    fileprivate func pointerMoved(x: Double, y: Double) {
        pointer = CGPoint(x: x, y: y)
        send(mouse(leftDown ? .leftMouseDragged : .mouseMoved))
    }

    fileprivate func pointerButton(_ button: UInt32, pressed: Bool, time: UInt32) {
        switch button {
        case 0x110:                                 // BTN_LEFT
            leftDown = pressed
            let clicks = pressed ? clickCount(time) : lastClick.count
            send(mouse(pressed ? .leftMouseDown : .leftMouseUp, clicks: clicks))
        case 0x111:                                 // BTN_RIGHT
            send(mouse(pressed ? .rightMouseDown : .rightMouseUp, clicks: 1))
        default:
            send(mouse(pressed ? .otherMouseDown : .otherMouseUp, clicks: 1))
        }
    }

    /// Clicks within the double-click interval and a few points of each
    /// other count up, as Cocoa's `clickCount` does.
    private func clickCount(_ time: UInt32) -> Int {
        let near = abs(pointer.x - lastClick.at.x) <= 4 && abs(pointer.y - lastClick.at.y) <= 4
        let count = (time &- lastClick.time) <= 500 && near ? lastClick.count + 1 : 1
        lastClick = (time, count, pointer)
        return count
    }

    fileprivate func pointerAxis(_ axis: UInt32, value: Double) {
        guard let w = nsWindow else { return }
        // Wayland's positive value scrolls down/right; Cocoa's deltaY is
        // positive for a wheel turned up (content moves down).
        let d = CGFloat(-value)
        send(NSEvent._scrollEvent(location: location(pointer), deltaX: axis == 1 ? d : 0, deltaY: axis == 0 ? d : 0,
                                  modifierFlags: modifiers, timestamp: NSEvent._now, windowNumber: w.windowNumber))
    }

    fileprivate func key(_ k: KeyEvent) {
        guard let w = nsWindow else { return }
        let flags = Self.flags(k.modifiers)
        if flags != modifiers {
            modifiers = flags
            send(NSEvent.keyEvent(with: .flagsChanged, location: location(pointer), modifierFlags: flags,
                                  timestamp: NSEvent._now, windowNumber: w.windowNumber, context: nil,
                                  characters: "", charactersIgnoringModifiers: "", isARepeat: false,
                                  keyCode: KeyCodes.mac(evdev: k.keycode)))
        }
        guard let chars = KeyCodes.characters(keysym: k.keysym, text: k.text),
              let plain = KeyCodes.characters(keysym: k.keysym, text: k.unmodifiedText.isEmpty ? k.text : k.unmodifiedText)
        else { return }
        send(NSEvent.keyEvent(with: k.pressed ? .keyDown : .keyUp, location: location(pointer), modifierFlags: flags,
                              timestamp: NSEvent._now, windowNumber: w.windowNumber, context: nil,
                              characters: chars, charactersIgnoringModifiers: plain, isARepeat: k.isRepeat,
                              keyCode: KeyCodes.mac(evdev: k.keycode)))
    }

    static func flags(_ m: KeyModifiers) -> NSEvent.ModifierFlags {
        var f: NSEvent.ModifierFlags = []
        if m.contains(.shift) { f.insert(.shift) }
        if m.contains(.control) { f.insert(.control) }
        if m.contains(.option) { f.insert(.option) }
        if m.contains(.command) { f.insert(.command) }
        if m.contains(.capsLock) { f.insert(.capsLock) }
        return f
    }

    fileprivate func focus(_ focused: Bool) {
        if !focused { modifiers = [] }
    }

    // MARK: The delegate WaylandClient calls

    /// WaylandClient's delegate is not main-actor isolated; its callbacks
    /// arrive on the main queue (the read source) or in `pump`, both on the
    /// main actor's thread.
    private final class Relay: WindowDelegate, @unchecked Sendable {
        unowned let b: WaylandWindowBackend
        init(_ b: WaylandWindowBackend) { self.b = b }
        func render(_ window: WaylandClient.Window, into buffer: PixelBuffer) {
            nonisolated(unsafe) let buf = buffer
            MainActor.assumeIsolated { b.render(into: buf) }
        }
        func pointerEntered(_ window: WaylandClient.Window, x: Double, y: Double) {
            MainActor.assumeIsolated { b.pointerEntered(x: x, y: y) }
        }
        func pointerLeft(_ window: WaylandClient.Window) { MainActor.assumeIsolated { b.pointerLeft() } }
        func pointerMoved(_ window: WaylandClient.Window, x: Double, y: Double) {
            MainActor.assumeIsolated { b.pointerMoved(x: x, y: y) }
        }
        func pointerButton(_ window: WaylandClient.Window, button: UInt32, pressed: Bool, time: UInt32) {
            MainActor.assumeIsolated { b.pointerButton(button, pressed: pressed, time: time) }
        }
        func pointerAxis(_ window: WaylandClient.Window, axis: UInt32, value: Double) {
            MainActor.assumeIsolated { b.pointerAxis(axis, value: value) }
        }
        func keyEvent(_ window: WaylandClient.Window, _ event: KeyEvent) {
            MainActor.assumeIsolated { b.key(event) }
        }
        func keyboardFocusChanged(_ window: WaylandClient.Window, focused: Bool) {
            MainActor.assumeIsolated { b.focus(focused) }
        }
        func windowShouldClose(_ window: WaylandClient.Window) { MainActor.assumeIsolated { b.shouldClose() } }
        func windowDidConfigure(_ window: WaylandClient.Window, change: ConfigureState.Change) {
            MainActor.assumeIsolated { b.configured(change) }
        }
        func windowScaleChanged(_ window: WaylandClient.Window) { MainActor.assumeIsolated { b.scaleChanged() } }
    }
}

/// Key translation: X keysyms to Cocoa's characters (function keys in the
/// Unicode private-use range, as Cocoa documents `NSUpArrowFunctionKey` and
/// the rest), and evdev key codes to the Mac virtual key codes Cocoa reports
/// in `keyCode` (ANSI layout, positions not characters).
enum KeyCodes {
    /// Characters for a key, or nil for a key that types nothing (a lone
    /// modifier).
    static func characters(keysym: UInt32, text: String) -> String? {
        switch keysym {
        case 0xff0d, 0xff8d: return "\r"                    // Return, keypad Enter
        case 0xff09: return "\t"
        case 0xfe20: return "\u{19}"                         // back-tab
        case 0xff1b: return "\u{1b}"
        case 0xff08: return "\u{7f}"                         // Backspace is Cocoa's "delete"
        case 0xffff: return "\u{F728}"                       // forward delete
        case 0xff52: return "\u{F700}"                       // up
        case 0xff54: return "\u{F701}"                       // down
        case 0xff51: return "\u{F702}"                       // left
        case 0xff53: return "\u{F703}"                       // right
        case 0xff50: return "\u{F729}"                       // home
        case 0xff57: return "\u{F72B}"                       // end
        case 0xff55: return "\u{F72C}"                       // page up
        case 0xff56: return "\u{F72D}"                       // page down
        case 0xffbe...0xffc9: return String(UnicodeScalar(0xF704 + (keysym - 0xffbe))!)  // F1–F12
        default:
            if (0xffe1...0xffee).contains(keysym) { return nil }  // modifiers
            return text.isEmpty ? nil : text
        }
    }

    /// evdev key code → Mac virtual key code (Inside Macintosh's ANSI
    /// positions, as `NSEvent.keyCode` reports them). Keys without one
    /// report 0xFFFF.
    static func mac(evdev: UInt32) -> UInt16 {
        table[evdev] ?? 0xFFFF
    }

    private static let table: [UInt32: UInt16] = [
        30: 0x00, 31: 0x01, 32: 0x02, 33: 0x03, 35: 0x04, 34: 0x05, 44: 0x06, 45: 0x07,   // a s d f h g z x
        46: 0x08, 47: 0x09, 48: 0x0B, 16: 0x0C, 17: 0x0D, 18: 0x0E, 19: 0x0F, 21: 0x10,   // c v b q w e r y
        20: 0x11, 2: 0x12, 3: 0x13, 4: 0x14, 5: 0x15, 7: 0x16, 6: 0x17, 13: 0x18,         // t 1 2 3 4 6 5 =
        10: 0x19, 8: 0x1A, 12: 0x1B, 9: 0x1C, 11: 0x1D, 27: 0x1E, 24: 0x1F, 22: 0x20,     // 9 7 - 8 0 ] o u
        26: 0x21, 23: 0x22, 25: 0x23, 28: 0x24, 38: 0x25, 36: 0x26, 40: 0x27, 37: 0x28,   // [ i p ⏎ l j ' k
        39: 0x29, 43: 0x2A, 51: 0x2B, 53: 0x2C, 49: 0x2D, 50: 0x2E, 52: 0x2F, 15: 0x30,   // ; \ , / n m . ⇥
        57: 0x31, 41: 0x32, 14: 0x33, 1: 0x35, 125: 0x37, 42: 0x38, 58: 0x39, 56: 0x3A,   // ␣ ` ⌫ ⎋ ⌘ ⇧ ⇪ ⌥
        29: 0x3B, 54: 0x3C, 100: 0x3D, 97: 0x3E,                                          // ⌃ ⇧r ⌥r ⌃r
        111: 0x75, 102: 0x73, 107: 0x77, 104: 0x74, 109: 0x79,                            // ⌦ home end pgup pgdn
        105: 0x7B, 106: 0x7C, 108: 0x7D, 103: 0x7E,                                       // ← → ↓ ↑
        96: 0x4C,                                                                         // keypad Enter
        59: 0x7A, 60: 0x78, 61: 0x63, 62: 0x76, 63: 0x60, 64: 0x61, 65: 0x62, 66: 0x64,   // F1–F8
        67: 0x65, 68: 0x6D, 87: 0x67, 88: 0x6F,                                           // F9–F12
    ]
}
