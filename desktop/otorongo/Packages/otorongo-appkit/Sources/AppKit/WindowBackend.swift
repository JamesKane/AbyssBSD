// SPDX-License-Identifier: BSD-2-Clause
//
// The seam under NSWindow (PHASE3 P3.4): what a window needs from the
// system it is shown on. There are two: Wayland (an xdg_toplevel per
// window, WaylandClient, P3.1) and the offscreen one here, which draws into
// a bitmap and lets tests post events, so most of AppKit is tested with no
// compositor.
//
// The backend owns what a window cannot decide for itself on Wayland: its
// position, whether it is minimised or zoomed, and its size once the
// compositor has said. A window asks; the backend answers through the
// `_backend…` calls on NSWindow (at once offscreen; on a configure event
// under Wayland).

/// Makes window backends and answers questions about the screens.
@_spi(Otorongo)
@MainActor
public protocol WindowBackendProvider: AnyObject {
    var screens: [NSScreen] { get }
    func makeBackend(for window: NSWindow) -> any WindowBackend
    /// The pointer image for the whole app (cursor-shape names).
    func setCursor(_ shapeName: String)
    func beep()
    /// Ask the system to hide the whole app, or to show it again (with
    /// `activate`, in front). False when it can't: AppKit then takes the
    /// windows down itself. When true, the system answers every request
    /// through `NSApplication._systemHidApplication`, and reports there what
    /// it does of its own accord.
    func setApplicationHidden(_ hidden: Bool, activate: Bool) -> Bool
    /// The descriptors whose input AppKit should wake for, where it does its
    /// own waiting (`RunLoopWait.swift`).
    var _waitDescriptors: [Int32] { get }
    /// AppKit's wait found one of them readable: read and handle what came,
    /// without waiting.
    func _readInput()
    /// Whether the system says when the app is active, through
    /// `NSApplication._systemActivatedApplication`. Where it doesn't, AppKit
    /// takes the app to be active while one of its windows is.
    var _reportsApplicationActive: Bool { get }
    /// Ask the system to hide every other app, or to show every hidden one.
    /// It does either only for the app in front.
    /// Say where the app's menus are, whether or not it has a window.
    func _setApplicationMenuAddress(_ address: String)
    /// Ask to be in front with no window to ask for. The system refuses
    /// while another app is.
    func _requestActivation()
    func _hideOtherApplications()
    func _unhideAllApplications()
    /// Carry a drag. False when the system can't: AppKit then follows the
    /// pointer itself, over its own windows.
    func _startDrag(_ drag: _CarriedDrag) -> Bool
    /// Have the running applications listed: `changed` has them all before
    /// this returns, and again, on a later turn of the run loop, after each
    /// change. False when the system lists none. Asked once.
    func _watchApplications(_ changed: @escaping @MainActor ([_ListedApplication]) -> Void) -> Bool
    /// Whether a menu bar shows the application's menus: under Wayland, the
    /// compositor offers `otorongo_menu_manager_v1` (Otorongo's
    /// WindowServer, whose bar is SystemUIServer's). Where none does, each
    /// document window shows them in a strip of its own (ADR-0004,
    /// MenuStrip.swift).
    var _showsMenuBar: Bool { get }
}

extension WindowBackendProvider {
    public var _waitDescriptors: [Int32] { [] }
    public func _readInput() {}
    public var _reportsApplicationActive: Bool { false }
    public func _setApplicationMenuAddress(_ address: String) {}
    public func _requestActivation() {}
    public func _hideOtherApplications() {}
    public func _unhideAllApplications() {}
    public func _startDrag(_ drag: _CarriedDrag) -> Bool { false }
    public func _watchApplications(_ changed: @escaping @MainActor ([_ListedApplication]) -> Void) -> Bool { false }
    public func setApplicationHidden(_ hidden: Bool, activate: Bool) -> Bool { false }
    public var _showsMenuBar: Bool { true }
}

/// One window's surface on the system.
@_spi(Otorongo)
@MainActor
public protocol WindowBackend: AnyObject {
    /// Device pixels per point for this window's buffer.
    var scale: CGFloat { get }
    /// Draw a frame `size` points large with `body`, given a context whose
    /// user space is the window's base coordinates (bottom-left origin,
    /// points), and show it.
    func present(size: NSSize, _ body: (CGContext) -> Void)
    func setTitle(_ title: String)
    func orderFront()
    func orderOut()
    /// Bring a window already on screen forward and give it the keyboard.
    func activate()
    /// The window is gone for good.
    func close()
    /// Ask to be minimised; the backend calls `_backendMiniaturized`.
    func miniaturize()
    /// Ask for `frame` (zoomed or back); the backend calls
    /// `_backendConfigured` with what it got.
    func requestFrame(_ frame: NSRect, zoomed: Bool)
    /// The pointer went down in the title bar: the system moves the window.
    func beginMove()
    /// The pointer went down in the grow box: the system resizes it.
    func beginResize()
    /// Where the window wants to be. A Wayland client cannot place itself;
    /// this is a hint (PHASE3 P3.4, "Window position is a deviation").
    func setPlacementHint(_ origin: NSPoint)
    /// Where the app's menus are published (a MenuWire service name), for
    /// the WindowServer (`otorongo-menu-v1`); "" withdraws it.
    func setMenuAddress(_ address: String)
    /// Tell the input method what this window's focused text field is
    /// editing, or (nil) that it is editing nothing.
    func setTextInput(_ request: _TextInputRequest?)
    /// This window is a sheet of `parent`'s: the system keeps it hanging from
    /// the parent's title bar, centred, in front of it and moving with it
    /// (`otorongo_window_v1`). False where the system can't, and AppKit
    /// places it by hints then.
    func attachAsSheet(to parent: any WindowBackend) -> Bool
    /// The window is a sheet no more.
    func detachSheet()
}

extension WindowBackend {
    public func attachAsSheet(to parent: any WindowBackend) -> Bool { false }
    public func detachSheet() {}
    public func activate() {}
    /// A backend with nowhere to say it ignores it.
    public func setMenuAddress(_ address: String) {}
    public func setTextInput(_ request: _TextInputRequest?) {}
}

// MARK: - Offscreen

/// Windows drawn into bitmaps, for tests and headless rendering.
@_spi(Otorongo)
@MainActor
public final class OffscreenBackendProvider: WindowBackendProvider {
    public var screens: [NSScreen]
    public private(set) var cursor = "default"
    public private(set) var beeps = 0
    public private(set) var backends: [OffscreenWindowBackend] = []
    /// Stand in for a system that hides applications (tests): requests are
    /// recorded, and the test answers them.
    public var hidesApplications = false
    public private(set) var hideRequests: [(hidden: Bool, activate: Bool)] = []

    /// Stand in for a window system that carries drags (tests).
    public var carriesDrags: ((_CarriedDrag) -> Bool)?
    public func _startDrag(_ drag: _CarriedDrag) -> Bool { carriesDrags?(drag) ?? false }

    /// Stand in for a window system's input (tests).
    public var waitDescriptors: [Int32] = []
    public var onInput: (() -> Void)?
    public var _waitDescriptors: [Int32] { waitDescriptors }
    public func _readInput() { onInput?() }

    /// Stand in for a system with a menu bar (the default), or with none,
    /// where windows show menu strips (tests).
    public var showsMenuBar = true
    public var _showsMenuBar: Bool { showsMenuBar }

    /// Stand in for a system that says when the app is active (tests).
    public var reportsApplicationActive = false
    public var _reportsApplicationActive: Bool { reportsApplicationActive }

    /// Where the app last said its menus are, and how often it asked to be
    /// in front with no window.
    public private(set) var applicationMenuAddress = ""
    public private(set) var activationRequests = 0
    public func _setApplicationMenuAddress(_ address: String) { applicationMenuAddress = address }
    public func _requestActivation() { activationRequests += 1 }

    /// What was asked about the other apps.
    public private(set) var requestsOfOthers: [String] = []
    public func _hideOtherApplications() { requestsOfOthers.append("hide others") }
    public func _unhideAllApplications() { requestsOfOthers.append("unhide all") }

    public func setApplicationHidden(_ hidden: Bool, activate: Bool) -> Bool {
        guard hidesApplications else { return false }
        hideRequests.append((hidden, activate))
        return true
    }

    public init(screenSize: NSSize = NSSize(width: 1024, height: 768), scale: CGFloat = 1) {
        let frame = NSRect(origin: .zero, size: screenSize)
        var visible = frame
        visible.size.height -= NSScreen.menuBarHeight
        screens = [NSScreen(frame: frame, visibleFrame: visible, backingScaleFactor: scale)]
    }

    public func makeBackend(for window: NSWindow) -> any WindowBackend {
        let b = OffscreenWindowBackend(window: window, scale: screens.first?.backingScaleFactor ?? 1)
        backends.append(b)
        return b
    }
    public func setCursor(_ shapeName: String) { cursor = shapeName }
    public func beep() { beeps += 1 }
}

@_spi(Otorongo)
@MainActor
public final class OffscreenWindowBackend: WindowBackend {
    public private(set) weak var window: NSWindow?
    public let scale: CGFloat
    /// The last frame drawn.
    public private(set) var image: CGImage?
    public private(set) var presented = 0
    public private(set) var title = ""
    public private(set) var isShown = false
    /// How often it was asked forward while already on screen.
    public private(set) var activations = 0
    public func activate() { activations += 1 }
    public private(set) var isClosed = false
    public private(set) var moves = 0
    public private(set) var resizes = 0
    public private(set) var placementHint: NSPoint?
    public private(set) var menuAddress: String?
    /// The window this one hangs from, when it is a sheet and the "system" keeps it so (tests).
    public private(set) var sheetParentBackend: (any WindowBackend)?
    public var keepsSheets = false
    public func attachAsSheet(to parent: any WindowBackend) -> Bool {
        guard keepsSheets else { return false }
        sheetParentBackend = parent
        return true
    }
    public func detachSheet() { sheetParentBackend = nil }
    /// What the window's focused text field told the input method, in order (tests).
    public private(set) var textInputRequests: [_TextInputRequest?] = []
    public var lastTextInput: _TextInputRequest? { textInputRequests.last ?? nil }
    public func setTextInput(_ request: _TextInputRequest?) {
        if textInputRequests.last != .some(request) { textInputRequests.append(request) }
    }

    init(window: NSWindow, scale: CGFloat) { self.window = window; self.scale = scale }

    public func present(size: NSSize, _ body: (CGContext) -> Void) {
        let w = max(1, Int((size.width * scale).rounded(.up))), h = max(1, Int((size.height * scale).rounded(.up)))
        let c = unsafe CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
                          space: CGColorSpace(name: CGColorSpace.sRGB)!,
                          bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
        c.scaleBy(x: scale, y: scale)
        body(c)
        image = c.makeImage()
        presented += 1
    }
    public func setTitle(_ title: String) { self.title = title }
    public func orderFront() { isShown = true }
    public func orderOut() { isShown = false }
    public func close() { isShown = false; isClosed = true }
    public func miniaturize() { isShown = false; window?._backendMiniaturized(true) }
    public func requestFrame(_ frame: NSRect, zoomed: Bool) { window?._backendConfigured(frame, zoomed: zoomed) }
    public func beginMove() { moves += 1 }
    public func beginResize() { resizes += 1 }
    public func setPlacementHint(_ origin: NSPoint) { placementHint = origin }
    public func setMenuAddress(_ address: String) { menuAddress = address }
}
