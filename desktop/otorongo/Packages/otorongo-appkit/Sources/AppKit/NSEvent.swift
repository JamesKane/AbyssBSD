// SPDX-License-Identifier: BSD-2-Clause
//
// NSEvent: mouse, key, scroll and application-defined events (PHASE3 P3.3).
// Window backends (Wayland, or the offscreen one tests use) make them with
// the class factory methods Cocoa documents and post them to NSApp.

#if OTO_OBJC
@objc(NSEvent) @objcMembers
#endif
/// `@unchecked Sendable`: every stored property is a `let`, so an event is
/// immutable once made and may cross threads. The class is `open` (Cocoa's
/// is subclassed) and the conformance is inherited: a subclass that adds
/// mutable state must guard it itself.
open class NSEvent: NSObject, @unchecked Sendable {
    public let type: EventType
    public let modifierFlags: ModifierFlags
    public let timestamp: TimeInterval
    /// Where the event happened, in its window's base coordinates (bottom-left
    /// origin, title bar included); for a key event, where the pointer was.
    public let locationInWindow: NSPoint
    public let windowNumber: Int
    public let clickCount: Int
    public let pressure: Float
    private let _characters: String?
    private let _charactersIgnoringModifiers: String?
    private let _isARepeat: Bool
    public let keyCode: UInt16
    public let deltaX: CGFloat
    public let deltaY: CGFloat
    /// A scroll event's movement in points. Wayland gives it so, so it is
    /// always precise; `deltaX` and `deltaY` are about a line for each ten
    /// (**unverified** against a Mac).
    public let scrollingDeltaX: CGFloat
    public let scrollingDeltaY: CGFloat
    public var hasPreciseScrollingDeltas: Bool { type == .scrollWheel }
    public let subtype: Int16
    public let data1: Int
    public let data2: Int

    init(type: EventType, location: NSPoint, modifierFlags: ModifierFlags, timestamp: TimeInterval,
         windowNumber: Int, clickCount: Int = 0, pressure: Float = 0, characters: String? = nil,
         charactersIgnoringModifiers: String? = nil, isARepeat: Bool = false, keyCode: UInt16 = 0,
         deltaX: CGFloat = 0, deltaY: CGFloat = 0, scrollingDeltaX: CGFloat = 0, scrollingDeltaY: CGFloat = 0,
         subtype: Int16 = 0, data1: Int = 0, data2: Int = 0) {
        self.scrollingDeltaX = scrollingDeltaX; self.scrollingDeltaY = scrollingDeltaY
        self.type = type; self.locationInWindow = location; self.modifierFlags = modifierFlags
        self.timestamp = timestamp; self.windowNumber = windowNumber; self.clickCount = clickCount
        self.pressure = pressure; self._characters = characters
        self._charactersIgnoringModifiers = charactersIgnoringModifiers; self._isARepeat = isARepeat
        self.keyCode = keyCode; self.deltaX = deltaX; self.deltaY = deltaY
        self.subtype = subtype; self.data1 = data1; self.data2 = data2
        super.init()
    }

    /// The window the event belongs to.
    @MainActor public var window: NSWindow? { NSApplication.shared.window(withWindowNumber: windowNumber) }

    /// A key event's characters. Asking a non-key event is a programming
    /// error in Cocoa (it raises); here it traps the same way.
    public var characters: String? {
        precondition(type == .keyDown || type == .keyUp, "characters asked of a \(type.rawValue) event")
        return _characters
    }

    public var charactersIgnoringModifiers: String? {
        precondition(type == .keyDown || type == .keyUp, "charactersIgnoringModifiers asked of a \(type.rawValue) event")
        return _charactersIgnoringModifiers
    }

    public var isARepeat: Bool {
        precondition(type == .keyDown || type == .keyUp, "isARepeat asked of a \(type.rawValue) event")
        return _isARepeat
    }

    // MARK: Making events (the modern SDK's spellings of Jaguar's factories)

    public class func mouseEvent(with type: EventType, location: NSPoint, modifierFlags flags: ModifierFlags,
                                 timestamp time: TimeInterval, windowNumber wNum: Int, context unusedPassNil: NSGraphicsContext?,
                                 eventNumber eNum: Int, clickCount cNum: Int, pressure: Float) -> NSEvent? {
        NSEvent(type: type, location: location, modifierFlags: flags, timestamp: time, windowNumber: wNum,
                clickCount: cNum, pressure: pressure)
    }

    public class func keyEvent(with type: EventType, location: NSPoint, modifierFlags flags: ModifierFlags,
                               timestamp time: TimeInterval, windowNumber wNum: Int, context unusedPassNil: NSGraphicsContext?,
                               characters keys: String, charactersIgnoringModifiers ukeys: String,
                               isARepeat flag: Bool, keyCode code: UInt16) -> NSEvent? {
        guard type == .keyDown || type == .keyUp || type == .flagsChanged else { return nil }
        return NSEvent(type: type, location: location, modifierFlags: flags, timestamp: time, windowNumber: wNum,
                       characters: keys, charactersIgnoringModifiers: ukeys, isARepeat: flag, keyCode: code)
    }

    public class func otherEvent(with type: EventType, location: NSPoint, modifierFlags flags: ModifierFlags,
                                 timestamp time: TimeInterval, windowNumber wNum: Int, context unusedPassNil: NSGraphicsContext?,
                                 subtype: Int16, data1 d1: Int, data2 d2: Int) -> NSEvent? {
        NSEvent(type: type, location: location, modifierFlags: flags, timestamp: time, windowNumber: wNum,
                subtype: subtype, data1: d1, data2: d2)
    }

    /// A scroll-wheel event (Jaguar had no public factory for one; backends
    /// use this).
    @_spi(Otorongo)
    public class func _scrollEvent(location: NSPoint, deltaX: CGFloat, deltaY: CGFloat, modifierFlags: ModifierFlags,
                                   timestamp: TimeInterval, windowNumber: Int) -> NSEvent {
        NSEvent(type: .scrollWheel, location: location, modifierFlags: modifierFlags, timestamp: timestamp,
                windowNumber: windowNumber, deltaX: deltaX / 10, deltaY: deltaY / 10,
                scrollingDeltaX: deltaX, scrollingDeltaY: deltaY)
    }

    /// Seconds since the system started, as event timestamps count.
    @_spi(Otorongo) public static var _now: TimeInterval { ProcessInfo.processInfo.systemUptime }
}
