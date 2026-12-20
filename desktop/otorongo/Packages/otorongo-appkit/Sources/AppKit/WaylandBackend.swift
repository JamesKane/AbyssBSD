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
// The connection is served on the run loop that runs AppKit's main-actor
// code (`RunLoop.current` when the provider is made), not through the main
// queue: once `dispatchMain()` has run (an async main, a test runner) that
// loop is not the main queue's, and a main-queue block can't run while
// main-actor code turns the loop. A read source fires on its own queue,
// stops until served, and hands a non-blocking `pump` to the loop with a
// zero-delay timer (which wakes a sleeping loop); key repeats get a timer
// on the same loop. Without `attachToMainRunLoop`, WaylandClient flushes
// each request as it is made.

import Foundation
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) internal import OtoIPC
@_spi(Otorongo) internal import OtoPlatform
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
        // The event that answers the bind may already be past: it says "not
        // hidden", as the app starts.
        d.onApplicationHidden = { hidden in
            MainActor.assumeIsolated { NSApplication.shared._systemHidApplication(hidden) }
        }
        d.onApplicationActive = { active in
            MainActor.assumeIsolated { NSApplication.shared._systemActivatedApplication(active) }
        }
        attachPasteboard(d)
        attachTextInput(d)
        dragging?.attach()
        serve()
    }

    /// A second connection beside the application's own, for windows only it
    /// can make (the Finder's desktop, on the shell's connection). It draws
    /// its windows, brings them their input and carries drags from and to
    /// them; what is the application's as a whole (being hidden or in front,
    /// the pasteboard, the listing of what runs) stays with the first. Give it to
    /// `NSApplication._addBackend` so that its input is waited for.
    public init(secondary display: Display, appID: String? = nil) {
        self.display = display
        self.appID = appID ?? Bundle.main.bundleIdentifier ?? ProcessInfo.processInfo.processName
        let frame = NSRect(x: 0, y: 0, width: 1024, height: 768)
        fallbackScreen = NSScreen(frame: frame, visibleFrame: frame, backingScaleFactor: 1)
        attachTextInput(display)
        // Dragging is by the connection the surface is on. One drag at a time
        // in the application, whichever it began on: one carried between its
        // own two is read from its pasteboard.
        dragging?.attach()
        serve()
    }

    /// The input method's answers go to the key window's text field.
    private func attachTextInput(_ d: Display) {
        d.textInput?.onBatch = { b in
            MainActor.assumeIsolated {
                NSApplication.shared._textInputBatch(_TextInputBatch(
                    commit: b.commit, deleteBefore: Int(b.deleteBefore), deleteAfter: Int(b.deleteAfter), preedit: b.preedit,
                    cursorBegin: Int(b.cursorBegin), cursorEnd: Int(b.cursorEnd), isCurrent: b.isCurrent))
            }
        }
    }

    /// The general pasteboard goes through `pbs` where the session has one,
    /// else on the Wayland selection; with no data devices either, it stays
    /// within the process. One of them only: each takes the other's selection
    /// for another program's.
    private func attachPasteboard(_ d: Display) {
        nonisolated(unsafe) let display = d
        let home = ServingThread()
        // A look-up never waits. A name nobody has fails at once; a `pbs`
        // still starting is given the second the handshake waits.
        if let connection = try? Bootstrap.lookUp(PasteboardService.name),
           let pbs = PbsPasteboard(connection: connection.release(), for: .general, fallback: {
               home.perform { unsafe Self.attachSelection(display) }
           }) {
            NSPasteboard.general._attach(pbs)
        } else {
            Self.attachSelection(d)
        }
    }

    private static func attachSelection(_ d: Display) {
        if let clipboard = d.clipboard {
            NSPasteboard.general._attach(WaylandPasteboard(d, clipboard, of: .general))
        }
    }

    /// None once the connection has gone: it would be readable for ever.
    public var _waitDescriptors: [Int32] { display.isConnected ? [display.fileDescriptor] : [] }

    private var dragging: WaylandDragging? {
        display.clipboard.map { WaylandDragging(clipboard: $0, provider: self) }
    }

    public func _startDrag(_ drag: _CarriedDrag) -> Bool {
        guard dragging?.start(drag) == true else { return false }
        // The release goes to the window system's drag, not to the window.
        (drag.window._backend as? WaylandWindowBackend)?.pressTaken()
        return true
    }


    public func _watchApplications(_ changed: @escaping @MainActor ([_ListedApplication]) -> Void) -> Bool {
        let home = ServingThread()
        nonisolated(unsafe) let changed = changed
        var first = true
        // What comes before this returns: the newest of it is the first.
        var newest: [_ListedApplication]?
        let watching = display.watchApplications { listing in
            let listed = listing.map {
                _ListedApplication(app: $0.app, processID: $0.processID, appID: $0.appID,
                                   isHidden: $0.isHidden, isActive: $0.isActive)
            }
            // Apple: what these say changes only when the run loop turns, and
            // a round trip made elsewhere may be what read this.
            if first {
                newest = listed
            } else {
                home.later { MainActor.assumeIsolated { unsafe changed(listed) } }
            }
        }
        first = false
        if watching, let newest { unsafe changed(newest) }
        return watching
    }

    public var _reportsApplicationActive: Bool { display.isApplicationActive != nil }
    /// The registry was read before `init` returned, so this is known before
    /// the first window is made.
    public var _showsMenuBar: Bool { display.offersMenuAddresses }
    public func _setApplicationMenuAddress(_ address: String) { display.setApplicationMenuAddress(address) }
    public func _requestActivation() { display.requestApplicationActivation() }
    public func _hideOtherApplications() { display.hideOtherApplications() }
    public func _unhideAllApplications() { display.unhideAllApplications() }

    public func setApplicationHidden(_ hidden: Bool, activate: Bool) -> Bool {
        display.setApplicationHidden(hidden, activate: activate)
    }

    public func _readInput() {
        if source != nil { dispatch() }
    }

    private var source: (any DispatchSourceRead)?
    private var repeatTimer: Timer?
    /// The menu opened last (tests).
    public internal(set) weak var lastMenu: WaylandMenuSurface?

    /// Serve the connection on this thread's run loop (see the header).
    private func serve() {
        nonisolated(unsafe) let loop = RunLoop.current   // CFRunLoop takes timers from any thread
        let box = SourceBox(self)
        // The source has a descriptor of its own, closed when its cancel has run: cancelling is asynchronous, and the
        // connection's descriptor is closed at once when the compositor goes (libdispatch: "BUG in libdispatch
        // client: kevent delete: Bad file descriptor", seen in SystemUIServer at the end of a session).
        let sourceFD = fcntl(display.fileDescriptor, F_DUPFD_CLOEXEC, 0)
        guard sourceFD >= 0 else { return }
        let src = DispatchSource.makeReadSource(fileDescriptor: sourceFD, queue: DispatchQueue(label: "org.otorongo.wayland"))
        src.setCancelHandler { _ = close(sourceFD) }
        box.source = src
        src.setEventHandler { @Sendable in
            guard let src = box.source else { return }
            src.suspend()
            unsafe loop.add(Timer(timeInterval: 0, repeats: false) { _ in
                MainActor.assumeIsolated { box.provider?.dispatch() }
                box.source?.resume()
            }, forMode: .common)
        }
        src.resume()
        source = src
        dispatch()          // what the connection's set-up round trips queued
    }

    /// Read and dispatch what has arrived, without waiting; then wake for
    /// the next key repeat, if a key is held.
    private func dispatch() {
        guard display.pump(timeoutMs: 0) else {
            source?.cancel()
            source = nil
            return
        }
        repeatTimer?.invalidate()
        repeatTimer = nil
        if let ms = display.nextRepeatMs {
            let t = Timer(timeInterval: Double(max(ms, 1)) / 1000, repeats: false) { [weak self] _ in
                MainActor.assumeIsolated { self?.dispatch() }
            }
            RunLoop.current.add(t, forMode: .common)
            repeatTimer = t
        }
    }

    /// The provider, for the read source's handler on its own queue.
    private final class SourceBox: @unchecked Sendable {
        weak var provider: WaylandBackendProvider?
        var source: (any DispatchSourceRead)?
        init(_ p: WaylandBackendProvider) { provider = p }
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
    /// The same for a window placed as a layer surface (`_layerPlacement`).
    public private(set) var layer: LayerWindow?
    private var image: CGImage?
    private var title = ""
    private var pointer: CGPoint = .zero
    private var buttons: NSEvent.ModifierFlags = []
    private var leftDown = false
    private var modifiers: NSEvent.ModifierFlags = []
    private var lastKeyCode: UInt16 = 0
    private var lastClick: (time: UInt32, count: Int, at: CGPoint) = (0, 0, .zero)
    private lazy var relay = Relay(self)

    /// The window this one is a sheet of (`otorongo-window-v1`), held until both toplevels exist.
    private weak var sheetParent: WaylandWindowBackend?
    public func attachAsSheet(to parent: any WindowBackend) -> Bool {
        guard provider.display.offersWindowAttachments, let p = parent as? WaylandWindowBackend else { return false }
        sheetParent = p
        attachToParent()
        return true
    }
    public func detachSheet() {
        sheetParent = nil
        surface?.detach()
    }
    private func attachToParent() {
        guard let s = surface, let p = sheetParent?.surface, let w = nsWindow, let parent = w.sheetParent else { return }
        s.attach(to: p, edge: w._attachEdge, offset: Int32((parent._sheetOffset + w._attachLeading).rounded()))
    }

    public func setTextInput(_ request: _TextInputRequest?) {
        guard let t = provider.display.textInput else { return }
        guard let r = request else { if t.isEnabled { t.disable() }; return }
        let h = nsWindow?.frame.height ?? 0
        // The window's base coordinates run up; the surface's down.
        let rect = CGRect(x: r.cursorRect.minX, y: h - r.cursorRect.maxY, width: r.cursorRect.width, height: r.cursorRect.height)
        let content: TextInputContent = switch r.purpose {
        case .normal: .normal
        case .multiline: .multiline
        case .password: .password
        }
        let state = TextInputState(surrounding: r.surrounding, cursor: Int32(r.cursor), anchor: Int32(r.anchor), cursorRect: rect, content: content)
        if t.isEnabled { t.update(state) } else { t.enable(state) }
    }

    init(provider: WaylandBackendProvider, window: NSWindow) {
        self.provider = provider
        self.nsWindow = window
    }

    public var scale: CGFloat { CGFloat(surface?.scale ?? layer?.scale ?? 1) }

    // MARK: WindowBackend

    public func present(size: NSSize, _ body: (CGContext) -> Void) {
        let s = scale
        let w = max(1, Int((size.width * s).rounded(.up))), h = max(1, Int((size.height * s).rounded(.up)))
        guard let c = unsafe CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
                                space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue
                                    | CGBitmapInfo.byteOrder32Little.rawValue) else { return }
        c.scaleBy(x: s, y: s)
        body(c)
        image = c.makeImage()
        if let layer {
            let lw = Int32(size.width.rounded()), lh = Int32(size.height.rounded())
            if layer.size.width != lw || layer.size.height != lh { layer.setSize(width: lw, height: lh) }
            if let input = nsWindow?._layerInputRect {
                // The window's base coordinates run up; the surface's down.
                layer.setInputRegion(x: Int32(input.minX.rounded(.down)),
                                     y: Int32((size.height - input.maxY).rounded(.down)),
                                     width: Int32(input.width.rounded(.up)), height: Int32(input.height.rounded(.up)))
            }
            layer.setNeedsDisplay()
            return
        }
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
        guard surface == nil, layer == nil, let w = nsWindow else { return }
        let size = w.frame.size
        if let placement = w._layerPlacement {
            // The compositor chooses the size along an axis the surface is
            // held to at both ends, and says so in its first configure.
            layer = LayerWindow(display: provider.display, placement: placement,
                                width: Int32(max(1, size.width.rounded())),
                                height: Int32(max(1, size.height.rounded())), delegate: relay)
            return
        }
        surface = WaylandClient.Window(display: provider.display, title: title.isEmpty ? w.title : title,
                                       appID: provider.appID,
                                       width: Int32(max(1, size.width.rounded())),
                                       height: Int32(max(1, size.height.rounded())), delegate: relay)
        if !menuAddress.isEmpty { surface?.setMenuAddress(menuAddress) }
        attachToParent()
        applySizeLimits(size)
    }

    /// A window that isn't resizable tells the compositor its size is fixed
    /// (minimum = maximum), so a tiling compositor floats it at its own size
    /// rather than stretching it; a resizable one has no limits.
    private func applySizeLimits(_ size: NSSize) {
        guard let surface, let w = nsWindow else { return }
        if w.styleMask.contains(.resizable) {
            surface.setMinSize(width: 0, height: 0)
            surface.setMaxSize(width: 0, height: 0)
        } else {
            let width = Int32(max(1, size.width.rounded())), height = Int32(max(1, size.height.rounded()))
            surface.setMinSize(width: width, height: height)
            surface.setMaxSize(width: width, height: height)
        }
    }

    public func activate() { _ = surface?.activate() }

    /// Wayland has no "hide": the toplevel goes, and comes back on the next
    /// `orderFront`.
    public func orderOut() {
        surface?.close()
        surface = nil
        layer?.close()
        layer = nil
    }

    public func close() {
        orderOut()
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
            applySizeLimits(frame.size)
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

    /// Where this window's menus are published (`otorongo-menu-v1`), kept
    /// across `orderOut`, when the toplevel goes.
    public private(set) var menuAddress = ""
    public func setMenuAddress(_ address: String) {
        menuAddress = address
        surface?.setMenuAddress(address)
    }

    // MARK: From WaylandClient

    fileprivate func render(into buffer: PixelBuffer) {
        guard let c = unsafe CGContext(data: buffer.data, width: Int(buffer.width), height: Int(buffer.height),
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

    fileprivate func layerConfigured() {
        guard let layer, let w = nsWindow else { return }
        let size = NSSize(width: CGFloat(layer.size.width), height: CGFloat(layer.size.height))
        if size != w.frame.size { w._backendConfigured(NSRect(origin: w.frame.origin, size: size), zoomed: false) }
        w.display()
    }

    /// The compositor took the surface away.
    fileprivate func layerGone() {
        layer = nil
        nsWindow?.orderOut(nil)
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

    /// No release of the press there was will come.
    fileprivate func pressTaken() { leftDown = false }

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
        lastKeyCode = KeyCodes.mac(evdev: k.keycode)
        flagsChanged(to: flags)
        guard let plain = KeyCodes.characters(keysym: k.keysym, text: k.unmodifiedText.isEmpty ? k.text : k.unmodifiedText)
        else { return }
        // The window system drops control characters from a key's text, so Control-D arrives
        // with none; Cocoa's `characters` for it is the control character itself (a terminal
        // needs it, found by T5's real-session run).
        guard let chars = KeyCodes.characters(keysym: k.keysym, text: k.text) ?? KeyCodes.control(plain, held: flags.contains(.control))
        else { return }
        send(NSEvent.keyEvent(with: k.pressed ? .keyDown : .keyUp, location: location(pointer), modifierFlags: flags,
                              timestamp: NSEvent._now, windowNumber: w.windowNumber, context: nil,
                              characters: chars, charactersIgnoringModifiers: plain, isARepeat: k.isRepeat,
                              keyCode: KeyCodes.mac(evdev: k.keycode)))
    }

    /// What is held changed, by the window system's word: it comes after a
    /// modifier's own key event, and without it a click after ⌘ was let go
    /// would still have ⌘ held.
    fileprivate func modifiersChanged(_ held: KeyModifiers) { flagsChanged(to: Self.flags(held)) }

    private func flagsChanged(to flags: NSEvent.ModifierFlags) {
        guard flags != modifiers, let w = nsWindow else { return }
        modifiers = flags
        send(NSEvent.keyEvent(with: .flagsChanged, location: location(pointer), modifierFlags: flags,
                              timestamp: NSEvent._now, windowNumber: w.windowNumber, context: nil,
                              characters: "", charactersIgnoringModifiers: "", isARepeat: false,
                              keyCode: lastKeyCode))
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
        if focused, let window = nsWindow {
            window._keyboardSerial = (surface ?? layer as Surface?)?.keyboardEnterSerial
            window._onKeyboardArrived?()
        }
    }

    // MARK: The delegate WaylandClient calls

    /// WaylandClient's delegate is not main-actor isolated; its callbacks
    /// arrive on the main queue (the read source) or in `pump`, both on the
    /// main actor's thread.
    private final class Relay: WindowDelegate, LayerWindowDelegate, @unchecked Sendable {
        unowned let b: WaylandWindowBackend
        init(_ b: WaylandWindowBackend) { self.b = b }
        func render(_ window: WaylandClient.Window, into buffer: PixelBuffer) {
            nonisolated(unsafe) let buf = buffer
            MainActor.assumeIsolated { unsafe b.render(into: buf) }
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
        func keyboardModifiersChanged(_ window: WaylandClient.Window, _ modifiers: KeyModifiers) {
            MainActor.assumeIsolated { b.modifiersChanged(modifiers) }
        }
        func render(_ layer: LayerWindow, into buffer: PixelBuffer) {
            nonisolated(unsafe) let buf = buffer
            MainActor.assumeIsolated { unsafe b.render(into: buf) }
        }
        func layerDidConfigure(_ layer: LayerWindow) { MainActor.assumeIsolated { b.layerConfigured() } }
        func layerClosed(_ layer: LayerWindow) { MainActor.assumeIsolated { b.layerGone() } }
        func layerScaleChanged(_ layer: LayerWindow) { MainActor.assumeIsolated { b.scaleChanged() } }
        func pointerEntered(_ layer: LayerWindow, x: Double, y: Double) {
            MainActor.assumeIsolated { b.pointerEntered(x: x, y: y) }
        }
        func pointerLeft(_ layer: LayerWindow) { MainActor.assumeIsolated { b.pointerLeft() } }
        func pointerMoved(_ layer: LayerWindow, x: Double, y: Double) {
            MainActor.assumeIsolated { b.pointerMoved(x: x, y: y) }
        }
        func pointerButton(_ layer: LayerWindow, button: UInt32, pressed: Bool, time: UInt32) {
            MainActor.assumeIsolated { b.pointerButton(button, pressed: pressed, time: time) }
        }
        func keyEvent(_ layer: LayerWindow, _ event: KeyEvent) { MainActor.assumeIsolated { b.key(event) } }
        func keyboardFocusChanged(_ layer: LayerWindow, focused: Bool) {
            MainActor.assumeIsolated { b.focus(focused) }
        }
        func keyboardModifiersChanged(_ layer: LayerWindow, _ modifiers: KeyModifiers) {
            MainActor.assumeIsolated { b.modifiersChanged(modifiers) }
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

    /// What Control makes of a one-character key: the C0 control (`@A–Z[\]^_` and
    /// lower case folded), or nil when Control is not held or does not apply.
    static func control(_ plain: String, held: Bool) -> String? {
        guard held, plain.unicodeScalars.count == 1, let c = plain.unicodeScalars.first?.value else { return nil }
        switch c {
        case 0x40...0x5F: return String(Unicode.Scalar(UInt8(c - 0x40)))
        case 0x61...0x7A: return String(Unicode.Scalar(UInt8(c - 0x60)))
        default: return nil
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

// MARK: - Menus

/// Menus as xdg_popups (MenuTracking's seam): a pop-up button's or a
/// context menu's popup grabs the pointer from its window; a submenu opens
/// beside its row. The tracker draws; the popup passes it the pointer.
/// Keys stay with the window's keyboard focus during a popup grab (ADE
/// HANDOFF §2.12), and NSApp hands them to the open menu.
extension WaylandBackendProvider: MenuSurfaceProvider {
    public func openMenu(_ tracker: MenuTracker, size: NSSize, anchor: MenuAnchor) -> (any MenuSurface)? {
        let s = WaylandMenuSurface(tracker: tracker)
        let w = Int32(size.width.rounded(.up)), h = Int32(size.height.rounded(.up))
        switch anchor {
        case .window(let window, let rect):
            guard let owner = window._backend as? WaylandWindowBackend else { return nil }
            s.owner = owner
            let a = PopupAnchor(x: Int32(rect.minX.rounded()), y: Int32((window.frame.height - rect.maxY).rounded()),
                                width: Int32(max(1, rect.width.rounded())), height: Int32(max(1, rect.height.rounded())))
            s.popup = owner.surface?.openPopup(anchor: a, width: w, height: h, delegate: s.relay)
                ?? owner.layer?.openPopup(anchor: a, width: w, height: h, delegate: s.relay)
        case .submenu(let parent, let row):
            guard let p = parent.surface as? WaylandMenuSurface, let pp = p.popup else { return nil }
            s.owner = p.owner
            s.popup = pp.openSubmenu(rowY: Int32(row.minY.rounded()), rowHeight: Int32(max(1, row.height.rounded())),
                                     offsetY: Int32(MenuMetrics.padding), width: w, height: h, delegate: s.relay)
        }
        guard s.popup != nil else { return nil }
        lastMenu = s
        return s
    }
}

/// One open menu's popup.
@_spi(Otorongo)
@MainActor
public final class WaylandMenuSurface: MenuSurface {
    let tracker: MenuTracker
    fileprivate weak var owner: WaylandWindowBackend?
    public fileprivate(set) var popup: Popup?
    fileprivate lazy var relay = Relay(self)

    init(tracker: MenuTracker) { self.tracker = tracker }

    public func setNeedsDisplay() { popup?.setNeedsDisplay() }

    public func close() {
        popup?.close()
        popup = nil
    }

    fileprivate func render(into buffer: PixelBuffer) {
        guard let c = unsafe CGContext(data: buffer.data, width: Int(buffer.width), height: Int(buffer.height),
                                bitsPerComponent: 8, bytesPerRow: Int(buffer.stride),
                                space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue
                                    | CGBitmapInfo.byteOrder32Little.rawValue) else { return }
        c.clear(CGRect(x: 0, y: 0, width: Int(buffer.width), height: Int(buffer.height)))
        c.scaleBy(x: CGFloat(buffer.scale), y: CGFloat(buffer.scale))
        tracker.draw(in: c, size: NSSize(width: CGFloat(buffer.width) / CGFloat(buffer.scale),
                                         height: CGFloat(buffer.height) / CGFloat(buffer.scale)))
    }

    /// WaylandClient's popup delegate (not main-actor isolated; its
    /// callbacks arrive on the main actor's thread, from `pump`).
    fileprivate final class Relay: PopupDelegate, @unchecked Sendable {
        unowned let s: WaylandMenuSurface
        init(_ s: WaylandMenuSurface) { self.s = s }
        func render(_ popup: Popup, into buffer: PixelBuffer) {
            nonisolated(unsafe) let buf = buffer
            MainActor.assumeIsolated { unsafe s.render(into: buf) }
        }
        func pointerMoved(_ popup: Popup, x: Double, y: Double) {
            MainActor.assumeIsolated { s.tracker.pointerMoved(x: CGFloat(x), y: CGFloat(y)) }
        }
        func pointerEntered(_ popup: Popup, x: Double, y: Double) {
            MainActor.assumeIsolated { s.tracker.pointerMoved(x: CGFloat(x), y: CGFloat(y)) }
        }
        func pointerLeft(_ popup: Popup) { MainActor.assumeIsolated { s.tracker.pointerExited() } }
        func pointerButton(_ popup: Popup, button: UInt32, pressed: Bool, time: UInt32) {
            MainActor.assumeIsolated { s.tracker.pointerButton(pressed: pressed) }
        }
        func keyEvent(_ popup: Popup, _ event: KeyEvent) {
            MainActor.assumeIsolated { s.owner?.key(event) }
        }
        /// The compositor dismissed the popup: a click outside the chain.
        func popupDismissed(_ popup: Popup) {
            MainActor.assumeIsolated {
                s.popup = nil
                s.tracker.clickedOutside()
            }
        }
    }
}
