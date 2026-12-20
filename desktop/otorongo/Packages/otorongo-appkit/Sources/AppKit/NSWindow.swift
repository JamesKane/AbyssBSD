// SPDX-License-Identifier: BSD-2-Clause
//
// NSWindow and NSPanel (PHASE3 P3.4).
//
// The frame (title bar, traffic lights, title, grow box) is drawn here,
// client-side, through Appearance's FrameArt: the same code the WindowServer
// draws foreign windows' frames with, so both look and behave alike
// (ADR-0004: correct under any compositor). The window's style mask decides
// which lights are live and whether the grow box is drawn.
//
// Coordinates: a window's frame is in screen coordinates, bottom-left
// origin; its base coordinates have their origin at the frame's bottom-left
// corner and include the title bar, which sits above the content.
//
// **Position is a deviation.** A Wayland client can neither read nor set its
// global origin. `frame.origin` reports where the window was asked to be
// (centred on the screen at first), `setFrameOrigin(_:)` and `center()`
// remember the request and pass it to the backend as a placement hint, and
// nothing reads it back from the system.

@_spi(Otorongo) internal import Appearance
@_spi(Otorongo) import WaylandClient
public import OtoUndo

/// The window's delegate (default implementations natively; `@objc
/// optional` under Objective-C interop).
public protocol NSWindowDelegate: AnyObject {
    @MainActor func windowShouldClose(_ sender: NSWindow) -> Bool
    @MainActor func windowWillClose(_ notification: Notification)
    @MainActor func windowDidBecomeKey(_ notification: Notification)
    @MainActor func windowDidResignKey(_ notification: Notification)
    @MainActor func windowDidBecomeMain(_ notification: Notification)
    @MainActor func windowDidResignMain(_ notification: Notification)
    @MainActor func windowDidResize(_ notification: Notification)
    @MainActor func windowWillMiniaturize(_ notification: Notification)
    @MainActor func windowDidMiniaturize(_ notification: Notification)
    @MainActor func windowDidDeminiaturize(_ notification: Notification)
    @MainActor func windowShouldZoom(_ window: NSWindow, toFrame newFrame: NSRect) -> Bool
    /// The undo manager the window's responders use; nil for the window's own.
    @MainActor func windowWillReturnUndoManager(_ window: NSWindow) -> UndoManager?
}

@MainActor extension NSWindowDelegate {
    public func windowWillReturnUndoManager(_ window: NSWindow) -> UndoManager? { nil }
    public func windowShouldClose(_ sender: NSWindow) -> Bool { true }
    public func windowWillClose(_ notification: Notification) {}
    public func windowDidBecomeKey(_ notification: Notification) {}
    public func windowDidResignKey(_ notification: Notification) {}
    public func windowDidBecomeMain(_ notification: Notification) {}
    public func windowDidResignMain(_ notification: Notification) {}
    public func windowDidResize(_ notification: Notification) {}
    public func windowWillMiniaturize(_ notification: Notification) {}
    public func windowDidMiniaturize(_ notification: Notification) {}
    public func windowDidDeminiaturize(_ notification: Notification) {}
    public func windowShouldZoom(_ window: NSWindow, toFrame newFrame: NSRect) -> Bool { true }
}

#if OTO_OBJC
@objc(NSWindow) @objcMembers
#endif
@Responder
@MainActor
open class NSWindow: NSResponder, NSMenuItemValidation {
    public static let didBecomeKeyNotification = Notification.Name("NSWindowDidBecomeKeyNotification")
    public static let didResignKeyNotification = Notification.Name("NSWindowDidResignKeyNotification")
    public static let didBecomeMainNotification = Notification.Name("NSWindowDidBecomeMainNotification")
    public static let didResignMainNotification = Notification.Name("NSWindowDidResignMainNotification")
    public static let willCloseNotification = Notification.Name("NSWindowWillCloseNotification")
    public static let didResizeNotification = Notification.Name("NSWindowDidResizeNotification")
    public static let willMiniaturizeNotification = Notification.Name("NSWindowWillMiniaturizeNotification")
    public static let didMiniaturizeNotification = Notification.Name("NSWindowDidMiniaturizeNotification")
    public static let didDeminiaturizeNotification = Notification.Name("NSWindowDidDeminiaturizeNotification")

    public private(set) var frame: NSRect
    open var styleMask: StyleMask { didSet { _updateMenuStrip(); _frameChanged() } }
    open var title: String = "" { didSet { backend?.setTitle(title); _frameChanged() } }

    /// The file the window shows: its icon stands before the title. The file
    /// system is asked what the file is off the thread, so the icon comes a
    /// moment after; the old one stands till then (it isn't blanked between
    /// two files). Only one asking is out at a time for a window: what is
    /// set meanwhile is asked once that answers, so a file system that never
    /// does costs one thread. An answer that comes after the URL, or the
    /// icon, was changed is not used. (Not here: the title's menu of the
    /// folders above it, and dragging the icon.)
    open var representedURL: URL? {
        didSet {
            guard representedURL != oldValue else { return }
            _iconTicket += 1
            guard let url = representedURL, url.isFileURL else {
                _iconWanted = nil
                _titleIcon = nil
                return
            }
            _iconWanted = url.path
            // The icon is the answer to this URL only if nothing sets it
            // between now and then, however late the asking is made.
            _iconWantedStamp = _titleIconStamp
            _startIconLookup()
        }
    }

    private func _startIconLookup() {
        guard !_iconInFlight, let path = _iconWanted else { return }
        _iconInFlight = true
        let ticket = _iconTicket
        let stamp = _iconWantedStamp
        unsafe Self._lookUpIconName(path) { [weak self] name in
            guard let self else { return }
            self._iconInFlight = false
            if self._iconTicket != ticket {
                // The URL changed while it was out: ask for the latest.
                self._startIconLookup()
            } else if self._titleIconStamp == stamp {
                self._iconWanted = nil
                self._titleIcon = NSWorkspace._icon(named: name)
            }
        }
    }
    private var _iconWanted: String?
    private var _iconWantedStamp = 0
    private var _iconInFlight = false

    /// Which request for an icon is the latest, and how often the icon has
    /// been set.
    private var _iconTicket = 0
    private var _titleIconStamp = 0

    /// Ask what is at `path` away from the application's thread and deliver
    /// the theme's icon name there; tests put their own.
    nonisolated(unsafe) static var _lookUpIconName: (String, @escaping @MainActor @Sendable (String) -> Void) -> Void = {
        path, deliver in
        Thread.detachNewThread {
            let name = unsafe NSWorkspace.shared._iconName(forFile: path)
            let back: @MainActor @Sendable () -> Void = { deliver(name) }
            if let home = NSApplication._home {
                home.perform(back)
            } else {
                DispatchQueue.main.async { MainActor.assumeIsolated(back) }
            }
        }
    }

    /// `representedURL` as a path; "" for none.
    open var representedFilename: String {
        get { representedURL.flatMap { $0.isFileURL ? $0.path : nil } ?? "" }
        set { representedURL = newValue.isEmpty ? nil : URL(fileURLWithPath: newValue) }
    }

    /// The picture before the title. SPI: what shows a place that is no file
    /// (the computer, the Trash) gives its own.
    @_spi(Otorongo) public var _titleIcon: NSImage? {
        didSet {
            _titleIconStamp += 1
            _frameChanged()
        }
    }

    private var _documentIconButton: _DocumentIconButton?
    /// A program hid the document icon button: the frame doesn't draw it.
    var _titleIconHidden = false { didSet { if _titleIconHidden != oldValue { _frameChanged() } } }

    /// The window's standard buttons that are views: only the document icon
    /// button, which stands for the picture before the title, of a titled
    /// window, and only while there is a picture or a file is represented
    /// (whose picture is on its way): Apple's page for `representedURL` has a
    /// program set the URL and then the button's image at once. (Apple's page:
    /// nil when the button isn't in the window's hierarchy; the picture is
    /// drawn by the frame, so the button stands in no view tree.) Its `image` is the
    /// picture, which a program sets as Apple's page for `representedURL`
    /// shows. **Known difference:** the close, miniaturize, zoom and toolbar
    /// buttons are drawn by the frame, not views, and answer nil, as one that
    /// isn't in the window does: code that customises them finds none.
    open func standardWindowButton(_ b: NSWindow.ButtonType) -> NSButton? {
        guard b == .documentIconButton, styleMask.contains(.titled),
              _titleIcon != nil || representedURL?.isFileURL == true else { return nil }
        if let button = _documentIconButton { return button }
        let button = _DocumentIconButton(window: self)
        _documentIconButton = button
        return button
    }
    public weak var delegate: (any NSWindowDelegate)?

    func _sendTextInput(_ request: _TextInputRequest?) { backend?.setTextInput(request) }

    private var ownUndoManager: UndoManager?
    /// The window's undo manager: the delegate's if it gives one, else a
    /// manager made when first asked (Cocoa's `NSWindow.undoManager`).
    /// The text views of the window register their edits with it.
    open override var undoManager: UndoManager? {
        if let u = delegate?.windowWillReturnUndoManager(self) { return u }
        if ownUndoManager == nil { ownUndoManager = UndoManager() }
        return ownUndoManager
    }
    /// Edit ▸ Undo and Redo for whatever has no answer of its own further down the chain: a
    /// document window (the controller gives the document's manager), or a canvas that registers its
    /// edits with `undoManager`. A text field or text view that is first responder answers first.
    @IBAction open func undo(_ sender: Any?) { undoManager?.undo() }
    @IBAction open func redo(_ sender: Any?) { undoManager?.redo() }

    /// Undo and Redo are on when the manager has something to do, and say what it is ("Undo Draw Line").
    open func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        switch menuItem.action?.name {
        case "undo:":
            let m = undoManager
            menuItem.title = m?.undoMenuItemTitle ?? "Undo"
            return m?.canUndo ?? false
        case "redo:":
            let m = undoManager
            menuItem.title = m?.redoMenuItemTitle ?? "Redo"
            return m?.canRedo ?? false
        default: return true
        }
    }

    /// The delegate's, or the one made already, without making one (the run loop closes its event
    /// group: a document's manager comes through the delegate, and its groups close here too).
    var _undoManagerIfMade: UndoManager? { delegate?.windowWillReturnUndoManager(self) ?? ownUndoManager }
    public private(set) var windowNumber = 0
    /// Whether the window is on screen: ordered in, and its app not hidden
    /// by the system. That a hidden app's windows aren't visible is
    /// unverified against a Mac; Apple's page says "visible onscreen".
    public var isVisible: Bool { _isOrderedIn && !NSApplication.shared._concealsWindows }
    /// Ordered in, and so drawn, whether or not it can be seen.
    private var _isOrderedIn = false
    /// Closed, and not ordered front since. A window that isn't released
    /// when closed is still in `NSApp.windows` then.
    private var _isClosed = false
    public private(set) var isKeyWindow = false
    public private(set) var isMainWindow = false
    public private(set) var isMiniaturized = false
    /// When it was last minimised, in the order windows were: what a Dock
    /// click brings back is the last one (`NSApplication._reopen`).
    private(set) var _miniaturizedAt: UInt64 = 0
    private static var _miniaturizations: UInt64 = 0
    public private(set) var isZoomed = false
    public private(set) weak var firstResponder: NSResponder?
    public weak var initialFirstResponder: NSView?
    /// The content's background. Until a colour is set, and again after nil,
    /// Aqua's window pinstripe is drawn and this reads as
    /// `windowBackgroundColor`'s flat grey; setting that same object back
    /// keeps the pinstripe.
    open var backgroundColor: NSColor! {
        get { _background ?? Self._pinstripeStandIn }
        set { _background = newValue === Self._pinstripeStandIn ? nil : newValue }
    }
    private var _background: NSColor?
    private static let _pinstripeStandIn = NSColor.windowBackgroundColor
    /// Whether the document shown is modified (Jaguar puts a dot in the
    /// close light; not drawn yet: the lights have no dot state).
    open var isDocumentEdited = false
    open var acceptsMouseMovedEvents = false
    open var isReleasedWhenClosed = true

    /// A window fixed to the screen's edges, as the menu bar and the Dock
    /// are: set it, on a borderless window, before the window is first
    /// ordered in. It needs the shell's privileged connection. Private to
    /// the shell: AppKit's public API has no such thing.
    @_spi(Otorongo) public var _layerPlacement: LayerPlacement?
    /// For a layer surface larger than what it takes the pointer in: that
    /// part, in base coordinates (the Dock's shelf, under its labels' room).
    @_spi(Otorongo) public var _layerInputRect: NSRect?
    /// The pointer left the window (the shell's views have no tracking areas
    /// to hear it by yet).
    @_spi(Otorongo) public var _onPointerExit: (() -> Void)?
    /// The pointer came onto the window, at a point in base coordinates:
    /// one that jumps there moves no further to say where it is.
    @_spi(Otorongo) public var _onPointerEnter: ((NSPoint) -> Void)?

    private var _contentView: NSView?
    /// The sheet hanging from this window, if one is (NSSheet.swift).
    public internal(set) weak var attachedSheet: NSWindow?
    /// The window this one hangs from while it is a sheet.
    public internal(set) weak var sheetParent: NSWindow?
    var _sheetCompletion: ((NSApplication.ModalResponse) -> Void)?
    /// Where it hangs on the parent: 1 the top (a sheet), 2 and 3 the sides (a drawer).
    var _attachEdge: UInt32 = 1
    /// The drawers hanging from this window (NSDrawer.swift).
    var _drawers: [NSDrawer] = []
    /// A sheet has no title bar, whatever its style says.
    var _hasTitleBar: Bool { styleMask.contains(.titled) && sheetParent == nil }
    public var isSheet: Bool { sheetParent != nil }
    var _waitingSheets: [(NSWindow, ((NSApplication.ModalResponse) -> Void)?)] = []
    /// The band under the title bar, a second view tree beside the
    /// content's; there while the toolbar shows.
    private(set) var _toolbarView: _ToolbarView?
    private var pressedToolbarButton = false
    private var backend: (any WindowBackend)?
    /// Hears the keyboard come to this window's surface. Not the same as
    /// becoming key, which is the window being activated: an active window
    /// loses the keyboard to a bar or a desktop and gets it back.
    @_spi(Otorongo) public var _onKeyboardArrived: (() -> Void)?
    /// When the keyboard last came, by the window system's own numbering,
    /// which orders it among the application's connections; nil where there
    /// is no such number.
    @_spi(Otorongo) public var _keyboardSerial: UInt32?

    /// The provider the window was put on, if not the application's.
    private(set) var _ownProvider: (any WindowBackendProvider)?
    /// Put the window on another backend than the application's (SPI: a
    /// shell program's desktop), before it is first shown.
    @_spi(Otorongo) public func _use(_ provider: any WindowBackendProvider) {
        precondition(!_isOrderedIn, "a window changes backend only while it is out")
        backend?.close()
        _ownProvider = provider
        backend = provider.makeBackend(for: self)
    }
    private var userFrame: NSRect?
    private var lights: FrameArt.Lights = .normal
    private var pressedLight: FrameArt.Button?
    private weak var mouseDownView: NSView?
    private var displayScheduled = false
    private var needsDisplayFlag = true

    // MARK: Making a window

    public init(contentRect: NSRect, styleMask style: StyleMask, backing backingStoreType: BackingStoreType,
                defer flag: Bool) {
        styleMask = style
        frame = Self.frameRect(forContentRect: contentRect, styleMask: style)
        super.init()
        firstResponder = self
        windowNumber = NSApplication.shared._register(self)
        backend = NSApplication.shared._backend.makeBackend(for: self)
        if let address = NSApplication.shared._menuAddress { backend?.setMenuAddress(address) }
        contentView = NSView(frame: NSRect(origin: .zero, size: contentRect.size))
        _updateMenuStrip()
    }

    /// The frame around a content rectangle for a style.
    public class func frameRect(forContentRect cRect: NSRect, styleMask style: StyleMask) -> NSRect {
        guard style.contains(.titled) else { return cRect }
        var r = cRect
        r.size.height += style.contains(.utilityWindow) ? FrameMetrics.utilityTitleBarHeight : FrameMetrics.titleBarHeight
        return r
    }

    public class func contentRect(forFrameRect fRect: NSRect, styleMask style: StyleMask) -> NSRect {
        guard style.contains(.titled) else { return fRect }
        var r = fRect
        r.size.height = max(0, r.size.height - (style.contains(.utilityWindow) ? FrameMetrics.utilityTitleBarHeight : FrameMetrics.titleBarHeight))
        return r
    }

    /// Unlike the class method, this counts a toolbar that shows: it is in
    /// the frame and not in the content.
    /// The menu strip, where there is one, is counted as the toolbar is.
    open func frameRect(forContentRect contentRect: NSRect) -> NSRect {
        var r = Self.frameRect(forContentRect: contentRect, styleMask: _hasTitleBar ? styleMask : [])
        r.size.height += _toolbarHeight + _menuStripHeight
        return r
    }

    open func contentRect(forFrameRect frameRect: NSRect) -> NSRect {
        var r = Self.contentRect(forFrameRect: frameRect, styleMask: _hasTitleBar ? styleMask : [])
        r.size.height = max(0, r.size.height - _toolbarHeight - _menuStripHeight)
        return r
    }

    // MARK: The menu strip (MenuStrip.swift)

    /// The application's menus across the top, where no bar shows them.
    private(set) var _menuStrip: _MenuStripView?
    var _menuStripHeight: CGFloat { _menuStrip?.frame.height ?? 0 }

    /// Whether this window shows the menus: no bar does, it is a titled
    /// window that can be main (not a panel, nor the shell's layer
    /// surface), and the application has menus.
    private var wantsMenuStrip: Bool {
        guard _hasTitleBar, !(self is NSPanel), canBecomeMain, _layerPlacement == nil,
              !(_ownProvider ?? NSApplication.shared._backend)._showsMenuBar else { return false }
        return !_MenuStripView.menus(of: NSApplication.shared.mainMenu).isEmpty
    }

    /// The main menu, or what decides whether there is a strip, changed:
    /// the strip comes, goes, or reads its titles again. As for the
    /// toolbar, the content keeps its size and the frame grows or shrinks
    /// below its top edge; a zoomed window's frame stands.
    func _updateMenuStrip() {
        let wanted = wantsMenuStrip
        guard wanted || _menuStrip != nil else { return }
        let content = contentLayoutRect.size, before = _menuStripHeight
        if wanted, _menuStrip == nil {
            let strip = _MenuStripView(width: frame.width)
            strip.nextResponder = self
            strip._setWindow(self)
            _menuStrip = strip
        } else if !wanted, let strip = _menuStrip {
            strip.close()
            strip._setWindow(nil)
            strip.nextResponder = nil
            _menuStrip = nil
            if mouseDownView === strip { mouseDownView = nil }
        }
        _menuStrip?.reload()
        let height = _menuStripHeight
        guard height != before else { return }
        var f = frame
        if !isZoomed {
            f.size.height += height - before
            f.origin.y -= height - before
        }
        _placeBands(in: f.size)
        let resized = f.size != frame.size
        frame = f
        if resized { backend?.setPlacementHint(f.origin) }
        if contentLayoutRect.size != content {
            _contentView?.frame = contentLayoutRect
            post(Self.didResizeNotification) { $0.windowDidResize($1) }
        }
        _frameChanged()
    }

    /// The strip under the title bar, and the toolbar under it.
    private func _placeBands(in size: NSSize) {
        if let strip = _menuStrip {
            strip.frame = NSRect(x: 0, y: max(0, size.height - _titleBarHeight - strip.frame.height),
                                 width: size.width, height: strip.frame.height)
        }
        _placeToolbar(in: size)
    }

    // MARK: The toolbar

    /// On a titled window only. One window to a toolbar: given to another,
    /// it leaves the first.
    open var toolbar: NSToolbar? {
        didSet {
            guard toolbar !== oldValue else { return }
            if let old = oldValue, old.window === self { old.window = nil }
            if let new = toolbar {
                if let other = new.window, other !== self { other.toolbar = nil }
                new.window = self
            }
            _toolbarSizeChanged()
        }
    }

    open var showsToolbarButton = true {
        didSet { if showsToolbarButton != oldValue { _frameChanged() } }
    }

    @IBAction open func toggleToolbarShown(_ sender: Any?) {
        if let toolbar { toolbar.isVisible.toggle() }
    }

    @IBAction open func runToolbarCustomizationPalette(_ sender: Any?) {
        toolbar?.runCustomizationPalette(sender)
    }

    var _toolbarHeight: CGFloat { _toolbarView?.frame.height ?? 0 }

    private var toolbarButtonShows: Bool { toolbar != nil && showsToolbarButton && _hasTitleBar }

    private var sizingToolbar = false
    private var toolbarChangedAgain = false
    private var validatingToolbar = false

    /// The toolbar came, went, or changed. The content keeps its size and
    /// the frame grows or shrinks below its top edge; a zoomed window's
    /// frame stands, and the content gives up the room (**Proposed**; a
    /// page says only what a frame includes).
    func _toolbarSizeChanged() {
        // Asking the delegate for items changes the toolbar as it goes.
        guard !sizingToolbar else { toolbarChangedAgain = true; return }
        sizingToolbar = true
        // What changed while it was being fitted is fitted again; a toolbar
        // that changes every time is left after a few.
        var passes = 0
        repeat {
            toolbarChangedAgain = false
            fitToolbar()
            passes += 1
        } while toolbarChangedAgain && passes < 4
        sizingToolbar = false
        validateToolbar()
    }

    private func fitToolbar() {
        let content = contentLayoutRect.size, before = _toolbarHeight
        let wanted = _hasTitleBar && toolbar?.isVisible == true ? toolbar : nil
        if let old = _toolbarView, old.toolbar !== wanted {
            // A view that leaves resigns, which ends what is being edited.
            old._clear()
            old._setWindow(nil)
            old.nextResponder = nil
            _toolbarView = nil
        }
        var height: CGFloat = 0
        if let wanted {
            wanted._load()
            let view = _toolbarView ?? _ToolbarView(wanted, width: frame.width)
            height = view._height
            if _toolbarView == nil {
                _toolbarView = view
                view.nextResponder = self
                view._setWindow(self)
            }
            view.frame = NSRect(x: 0, y: 0, width: frame.width, height: height)
        }
        var f = frame
        if !isZoomed {
            f.size.height += height - before
            f.origin.y -= height - before
        }
        // The view is placed above the content, whose height is the rest.
        _placeBands(in: f.size)
        let resized = f.size != frame.size
        frame = f
        if resized { backend?.setPlacementHint(f.origin) }
        if contentLayoutRect.size != content {
            _contentView?.frame = contentLayoutRect
            post(Self.didResizeNotification) { $0.windowDidResize($1) }
        }
        _toolbarView?._layout()
        _frameChanged()
    }

    private func _placeToolbar(in size: NSSize) {
        guard let view = _toolbarView else { return }
        let height = view.frame.height
        view.frame = NSRect(x: 0, y: max(0, size.height - _titleBarHeight - _menuStripHeight - height),
                            width: size.width, height: height)
    }

    /// Brought up to date: the toolbar's items are validated.
    open func update() { validateToolbar() }

    private func validateToolbar() {
        // A validation that renames an item lays the toolbar out again, which
        // must not start another.
        guard _isOrderedIn, !validatingToolbar else { return }
        validatingToolbar = true
        defer { validatingToolbar = false }
        guard let toolbar else { return }
        toolbar._validatingAutomatically = true
        defer { toolbar._validatingAutomatically = false }
        toolbar.validateVisibleItems()
    }

    /// The content area, in base coordinates.
    open var contentLayoutRect: NSRect {
        NSRect(origin: .zero, size: contentRect(forFrameRect: frame).size)
    }

    /// The window's view; always the size of the content area.
    open var contentView: NSView? {
        get { _contentView }
        set {
            if let old = _contentView {
                old._setWindow(nil)
                old.nextResponder = nil
            }
            _contentView = newValue
            guard let v = newValue else { return }
            v.removeFromSuperview()
            v.frame = contentLayoutRect
            v.nextResponder = self
            v._setWindow(self)
            _frameChanged()
        }
    }

    open var screen: NSScreen? { NSScreen.screens.first }

    // MARK: Frame and position

    /// Set the window's frame. On Wayland the size is a request the
    /// compositor may answer differently; the origin is a hint (see the
    /// file comment).
    open func setFrame(_ frameRect: NSRect, display flag: Bool) {
        let oldSize = frame.size
        frame = frameRect
        backend?.setPlacementHint(frameRect.origin)
        if let sheet = attachedSheet { _positionSheet(sheet) }
        for d in _drawers { d._reposition() }
        if oldSize != frameRect.size {
            _placeBands(in: frameRect.size)
            _contentView?.frame = contentLayoutRect
            post(Self.didResizeNotification) { $0.windowDidResize($1) }
        }
        _frameChanged()
        if flag { display() }
    }

    open func setFrameOrigin(_ point: NSPoint) {
        frame.origin = point
        backend?.setPlacementHint(point)
        if let sheet = attachedSheet { _positionSheet(sheet) }
        for d in _drawers { d._reposition() }
    }

    open func setContentSize(_ size: NSSize) {
        var f = frame
        let fs = frameRect(forContentRect: NSRect(origin: .zero, size: size)).size
        f.origin.y += f.size.height - fs.height      // keep the top edge where it is
        f.size = fs
        setFrame(f, display: _isOrderedIn)
    }

    /// Centre the window on its screen, a little above the middle, as Cocoa
    /// does. A hint on Wayland.
    open func center() {
        guard let s = screen?.visibleFrame else { return }
        let x = s.minX + ((s.width - frame.width) / 2).rounded()
        let y = s.minY + ((s.height - frame.height) * 2 / 3).rounded()
        setFrameOrigin(NSPoint(x: x, y: y))
    }

    // MARK: Ordering, key and main

    @IBAction open func makeKeyAndOrderFront(_ sender: Any?) {
        // One already on screen may be under others: the system is asked to
        // bring it forward. (Wayland can only do that by activating it, so
        // `orderFront` alone leaves it where it is.)
        let wasOrderedIn = _isOrderedIn
        orderFront(sender)
        if wasOrderedIn, canBecomeKey { backend?.activate() }
        // An app that is behind asked for a window already on screen: the
        // system may refuse. It is key when the system says so
        // (`_backendActivated`), not before.
        let app = NSApplication.shared
        if wasOrderedIn, app._backend._reportsApplicationActive, !app.isActive {
            // It is still the window meant: `activate()` asks for the main
            // one.
            if canBecomeMain { makeMain() }
            return
        }
        makeKey()
        if canBecomeMain { makeMain() }
    }

    @IBAction open func orderFront(_ sender: Any?) {
        guard !_isOrderedIn else { return }
        _isOrderedIn = true
        _isClosed = false
        NSApplication.shared._setHeld(self, true)
        backend?.orderFront()
        validateToolbar()
        display()
    }

    @IBAction open func orderOut(_ sender: Any?) {
        guard _isOrderedIn else { return }
        _isOrderedIn = false
        _menuStrip?.close()
        backend?.orderOut()
        if isKeyWindow { resignKey() }
        if isMainWindow { resignMain() }
    }

    /// A window with a title bar or a grow box can be key (Cocoa's rule).
    open var canBecomeKey: Bool { styleMask.contains(.titled) || styleMask.contains(.resizable) || isSheet }
    open var canBecomeMain: Bool { canBecomeKey }

    open func makeKey() {
        guard canBecomeKey, !isKeyWindow else { return }
        NSApplication.shared.keyWindow?.resignKey()
        NSApplication.shared._setKey(self)
        becomeKey()
    }

    open func makeMain() {
        guard canBecomeMain, !isMainWindow else { return }
        NSApplication.shared.mainWindow?.resignMain()
        NSApplication.shared._setMain(self)
        becomeMain()
    }

    open func becomeKey() {
        isKeyWindow = true
        defer { _syncTextInput() }
        // A menu open from another window's strip goes as this one comes
        // forward.
        for w in NSApplication.shared.windows where w !== self { w._menuStrip?.close() }
        if firstResponder === self, let v = initialFirstResponder { _ = makeFirstResponder(v) }
        _frameChanged()
        post(Self.didBecomeKeyNotification) { $0.windowDidBecomeKey($1) }
        // The responder chain actions go along starts at the key window.
        validateToolbar()
    }

    open func resignKey() {
        isKeyWindow = false
        defer { _syncTextInput() }
        if NSApplication.shared.keyWindow === self { NSApplication.shared._setKey(nil) }
        _frameChanged()
        post(Self.didResignKeyNotification) { $0.windowDidResignKey($1) }
        validateToolbar()
    }

    open func becomeMain() {
        isMainWindow = true
        _frameChanged()
        post(Self.didBecomeMainNotification) { $0.windowDidBecomeMain($1) }
        validateToolbar()
    }

    open func resignMain() {
        isMainWindow = false
        if NSApplication.shared.mainWindow === self { NSApplication.shared._setMain(nil) }
        _frameChanged()
        post(Self.didResignMainNotification) { $0.windowDidResignMain($1) }
        validateToolbar()
    }

    // MARK: Closing, minimising, zooming

    /// The close light: ask the delegate, then close.
    @IBAction open func performClose(_ sender: Any?) {
        guard styleMask.contains(.closable) else { NSApplication.shared._beep(); return }
        if delegate?.windowShouldClose(self) == false { return }
        close()
    }

    /// Take the window off the screen. The app lets go of it. One that is
    /// released when closed leaves `NSApp.windows`; any other stays there,
    /// findable by its number, while something else holds it. Either works
    /// again when ordered front.
    open func close() {
        // A sheet goes with the window it hangs from, and ends when closed.
        if let sheet = attachedSheet { endSheet(sheet) }
        if let parent = sheetParent { parent.endSheet(self) }
        post(Self.willCloseNotification) { $0.windowWillClose($1) }
        orderOut(nil)
        let wasOpen = !_isClosed
        _isClosed = true
        NSApplication.shared._setHeld(self, false)
        // What `orderOut` skips for a window not ordered in: a minimised
        // one still has its surface, and any window may have been made key.
        backend?.orderOut()
        if isKeyWindow { resignKey() }
        if isMainWindow { resignMain() }
        isMiniaturized = false
        pressedLight = nil
        mouseDownView = nil
        lights = .normal
        if isReleasedWhenClosed {
            backend?.close()
            NSApplication.shared._unregister(self)
        }
        // Panels don't count, closing or left open (Apple's page).
        if wasOpen, !(self is NSPanel) { Self._askToTerminateIfNoneIsOpen() }
    }

    /// The last open window has closed: those still listed, if any, are
    /// closed ones kept for reuse, and panels.
    private static func _askToTerminateIfNoneIsOpen() {
        let app = NSApplication.shared
        guard app.windows.allSatisfy({ $0._isClosed || $0 is NSPanel }),
              app.delegate?.applicationShouldTerminateAfterLastWindowClosed(app) == true else { return }
        app.terminate(nil)
    }

    @IBAction open func performMiniaturize(_ sender: Any?) {
        guard styleMask.contains(.miniaturizable) else { NSApplication.shared._beep(); return }
        miniaturize(sender)
    }

    @IBAction open func miniaturize(_ sender: Any?) {
        guard !isMiniaturized else { return }
        post(Self.willMiniaturizeNotification) { $0.windowWillMiniaturize($1) }
        backend?.miniaturize()
    }

    open func deminiaturize(_ sender: Any?) {
        guard isMiniaturized else { return }
        isMiniaturized = false
        _isOrderedIn = false
        orderFront(sender)
        post(Self.didDeminiaturizeNotification) { $0.windowDidDeminiaturize($1) }
    }

    @IBAction open func performZoom(_ sender: Any?) {
        guard styleMask.contains(.resizable) else { NSApplication.shared._beep(); return }
        zoom(sender)
    }

    /// Toggle between the frame the user chose and the screen's visible
    /// frame (Cocoa's standard frame).
    @IBAction open func zoom(_ sender: Any?) {
        if isZoomed, let back = userFrame {
            backend?.requestFrame(back, zoomed: false)
            return
        }
        guard let standard = screen?.visibleFrame else { return }
        if delegate?.windowShouldZoom(self, toFrame: standard) == false { return }
        userFrame = frame
        backend?.requestFrame(standard, zoomed: true)
    }

    // MARK: Backend reports (SPI)

    /// The system gave the window `frame` (zoomed or not).
    @_spi(Otorongo) public func _backendConfigured(_ newFrame: NSRect, zoomed: Bool) {
        isZoomed = zoomed
        if !zoomed { userFrame = nil }
        setFrame(newFrame, display: _isOrderedIn)
    }

    @_spi(Otorongo) public func _backendMiniaturized(_ minimised: Bool) {
        if minimised {
            isMiniaturized = true
            Self._miniaturizations += 1
            _miniaturizedAt = Self._miniaturizations
            _isOrderedIn = false
            post(Self.didMiniaturizeNotification) { $0.windowDidMiniaturize($1) }
        } else {
            deminiaturize(nil)
        }
    }

    /// The system activated or deactivated the window.
    @_spi(Otorongo) public func _backendActivated(_ active: Bool) {
        if active { makeKey(); if canBecomeMain { makeMain() } } else if isKeyWindow { resignKey() }
        NSApplication.shared._windowActivationChanged(self, active)
    }

    @_spi(Otorongo) public var _backend: (any WindowBackend)? { backend }

    // MARK: Dragging destination

    /// What it takes a drop of. A view that registers answers as
    /// `NSDraggingDestination` says, by overriding these.
    private(set) var _registeredDraggedTypes: [NSPasteboard.PasteboardType] = []

    open func registerForDraggedTypes(_ newTypes: [NSPasteboard.PasteboardType]) {
        for type in newTypes where !_registeredDraggedTypes.contains(type) { _registeredDraggedTypes.append(type) }
    }

    open func unregisterDraggedTypes() { _registeredDraggedTypes = [] }

    /// Who answers for the window: a subclass that is a destination, else a
    /// delegate that is one. As on a Mac, `NSWindow` itself isn't, so a
    /// subclass writes the methods with no `override`. (Apple's forwards to a
    /// delegate that has the methods; ours must declare the conformance.)
    var _draggingDestination: (any NSDraggingDestination)? {
        (self as AnyObject) as? any NSDraggingDestination ?? delegate as? any NSDraggingDestination
    }

    /// The press being tracked is the drag's now: no release will come.
    func _dragBegan() {
        mouseDownView = nil
        pressedLight = nil
        pressedToolbarButton = false
    }

    /// The deepest view at `point`, in base coordinates, the toolbar's
    /// among them.
    func _view(at point: NSPoint) -> NSView? {
        _menuStrip?.hitTest(point) ?? _toolbarView?.hitTest(point) ?? _contentView?.hitTest(point)
    }

    // MARK: First responder and the key-view loop

    /// Make `responder` the first responder (nil: the window itself). False
    /// if the current one won't resign or the new one won't accept.
    open func makeFirstResponder(_ responder: NSResponder?) -> Bool {
        if responder === firstResponder { return true }
        defer { _syncTextInput() }
        if let current = firstResponder, current !== self, !current.resignFirstResponder() { return false }
        let target = responder ?? self
        if target !== self, !target.acceptsFirstResponder || !target.becomeFirstResponder() {
            firstResponder = self
            return false
        }
        firstResponder = target
        validateToolbar()
        return true
    }

    @IBAction open func selectNextKeyView(_ sender: Any?) {
        let start = firstResponder as? NSView
        if start?.nextKeyView == nil || start == nil { recalculateKeyViewLoopIfUnset() }
        let next: NSView?
        if let s = start { next = s.nextValidKeyView } else {
            next = (initialFirstResponder?.canBecomeKeyView == true ? initialFirstResponder : nil) ?? keyViewOrder().first
        }
        if let n = next { _ = makeFirstResponder(n) }
    }

    @IBAction open func selectPreviousKeyView(_ sender: Any?) {
        let start = firstResponder as? NSView
        if start?.previousKeyView == nil || start == nil { recalculateKeyViewLoopIfUnset() }
        let prev: NSView? = start.map { $0.previousValidKeyView } ?? keyViewOrder().last
        if let p = prev { _ = makeFirstResponder(p) }
    }

    /// Link every view that can take focus into one loop: top to bottom,
    /// then left to right, as they appear in the window.
    open func recalculateKeyViewLoop() {
        let order = keyViewOrder()
        guard !order.isEmpty else { return }
        for (i, v) in order.enumerated() { v.nextKeyView = order[(i + 1) % order.count] }
    }

    private var keyLoopSet = false

    private func recalculateKeyViewLoopIfUnset() {
        guard !keyLoopSet else { return }
        // The app linked no loop itself: make one (Cocoa 10.4's
        // autorecalculatesKeyViewLoop, which Jaguar's nibs did at load).
        if !allViews().contains(where: { $0.nextKeyView != nil }) { recalculateKeyViewLoop() }
        keyLoopSet = true
    }

    private func allViews() -> [NSView] {
        var out: [NSView] = []
        func walk(_ v: NSView) { out.append(v); v.subviews.forEach(walk) }
        if let c = _contentView { walk(c) }
        return out
    }

    private func keyViewOrder() -> [NSView] {
        allViews().filter { $0.canBecomeKeyView }.sorted { a, b in
            let fa = a.convert(a.bounds, to: nil), fb = b.convert(b.bounds, to: nil)
            if fa.maxY != fb.maxY { return fa.maxY > fb.maxY }
            return fa.minX < fb.minX
        }
    }

    // MARK: Events

    /// The window's own key handling, at the end of the responder chain:
    /// key equivalents without ⌘ (Return for the default button, Escape for
    /// the cancel button), Tab and Shift-Tab through the key-view loop,
    /// Escape as cancelOperation.
    open override func keyDown(with event: NSEvent) {
        if performKeyEquivalent(with: event) { return }
        let chars = event.charactersIgnoringModifiers ?? ""
        switch chars {
        case "\t":
            if event.modifierFlags.contains(.shift) { selectPreviousKeyView(nil) } else { selectNextKeyView(nil) }
        case "\u{19}":                       // back-tab
            selectPreviousKeyView(nil)
        case "\u{1b}":
            (firstResponder ?? self).cancelOperation(nil)
        default:
            noResponder(for: "keyDown:")
        }
    }

    open override func performKeyEquivalent(with event: NSEvent) -> Bool {
        _contentView?.performKeyEquivalent(with: event) == true
            || _toolbarView?.performKeyEquivalent(with: event) == true
    }

    /// Deliver an event that belongs to this window.
    open func sendEvent(_ event: NSEvent) {
        defer {
            // What a click or a key did may change what the toolbar's items
            // can do. Apple's page leaves drags, the pointer's comings and
            // goings, the wheel and a key's press out; a key's release it
            // puts off a while, which we don't.
            switch event.type {
            case .leftMouseDown, .leftMouseUp, .rightMouseDown, .rightMouseUp, .keyUp, .flagsChanged:
                validateToolbar()
            default: break
            }
        }
        switch event.type {
        case .keyDown:
            (firstResponder ?? self).keyDown(with: event)
        case .keyUp:
            (firstResponder ?? self).keyUp(with: event)
        case .flagsChanged:
            (firstResponder ?? self).flagsChanged(with: event)
        case .leftMouseDown:
            mouseDownInWindow(event)
        case .leftMouseDragged:
            if pressedToolbarButton { break }
            if let b = pressedLight {
                let over = region(at: event.locationInWindow) == light(b)
                setLights(over ? .pressed(b) : .hover)
            } else {
                mouseDownView?.mouseDragged(with: event)
            }
        case .leftMouseUp:
            if pressedToolbarButton {
                pressedToolbarButton = false
                if overToolbarButton(event.locationInWindow) { toggleToolbarShown(nil) }
            } else if let b = pressedLight {
                pressedLight = nil
                let over = region(at: event.locationInWindow) == light(b)
                setLights(overLights(topLeft(event.locationInWindow)) ? .hover : .normal)
                if over { perform(b) }
            } else {
                mouseDownView?.mouseUp(with: event)
                mouseDownView = nil
            }
        case .mouseMoved where _menuStrip?.tracker != nil:
            // Click, then point: the strip follows the pointer to another
            // title, or into its menu.
            _menuStrip?.pointerMoved(event.locationInWindow)
        case .mouseMoved, .mouseEntered:
            // Entering carries a position too: a pointer that arrives straight
            // over the lights shows their symbols without moving first.
            if pressedLight == nil, _hasTitleBar {
                setLights(overLights(topLeft(event.locationInWindow)) ? .hover : .normal)
            }
            if event.type == .mouseEntered { _onPointerEnter?(event.locationInWindow) }
            if event.type == .mouseMoved, acceptsMouseMovedEvents { (firstResponder ?? self).mouseMoved(with: event) }
        case .mouseExited:
            if pressedLight == nil { setLights(.normal) }
            _onPointerExit?()
        case .rightMouseDown:
            contentHit(event)?.rightMouseDown(with: event)
        case .rightMouseUp:
            contentHit(event)?.rightMouseUp(with: event)
        case .scrollWheel:
            contentHit(event)?.scrollWheel(with: event)
        default:
            break
        }
    }

    private func mouseDownInWindow(_ event: NSEvent) {
        let p = event.locationInWindow
        // A press away from an open menu of the strip only closes it.
        if _menuStrip?.pressAway(at: p) == true { return }
        let wasKey = isKeyWindow
        if !wasKey, canBecomeKey { makeKeyAndOrderFront(nil) }
        switch region(at: p) {
        case .close, .minimize, .zoom:
            let b = button(region(at: p))!
            guard isEnabled(b) else { return }
            pressedLight = b
            setLights(.pressed(b))
        case .titleBar:
            if overToolbarButton(p) { pressedToolbarButton = true } else { backend?.beginMove() }
        case .growBox where styleMask.contains(.resizable):
            backend?.beginResize()
        case .outside:
            return
        default:
            guard let v = contentHit(event) else { return }
            // The click that activates a window goes no further unless the
            // view takes first clicks (Jaguar).
            if !wasKey, !v.acceptsFirstMouse(for: event) { return }
            if v.acceptsFirstResponder { _ = makeFirstResponder(v) }
            mouseDownView = v
            v.mouseDown(with: event)
        }
    }

    private func contentHit(_ event: NSEvent) -> NSView? {
        if let hit = _menuStrip?.hitTest(event.locationInWindow) { return hit }
        if let hit = _toolbarView?.hitTest(event.locationInWindow) { return hit }
        guard let c = _contentView else { return nil }
        return c.hitTest(event.locationInWindow)
    }

    private func overToolbarButton(_ p: NSPoint) -> Bool {
        toolbarButtonShows && FrameMetrics.toolbarButton(width: frame.width).contains(topLeft(p))
    }

    // MARK: The frame

    private func topLeft(_ p: NSPoint) -> CGPoint { CGPoint(x: p.x, y: frame.height - p.y) }

    private func region(at p: NSPoint) -> FrameMetrics.Region {
        guard _hasTitleBar else {
            return NSRect(origin: .zero, size: frame.size).contains(p) ? .content : .outside
        }
        let r = styleMask.contains(.utilityWindow) ? FrameMetrics.utilityRegion(at: topLeft(p), frameSize: frame.size)
                                                    : FrameMetrics.region(at: topLeft(p), frameSize: frame.size)
        if r == .growBox, !styleMask.contains(.resizable) { return .content }
        return r
    }

    private func button(_ r: FrameMetrics.Region) -> FrameArt.Button? {
        switch r {
        case .close: .close
        case .minimize: .minimize
        case .zoom: .zoom
        default: nil
        }
    }

    private func light(_ b: FrameArt.Button) -> FrameMetrics.Region {
        switch b {
        case .close: .close
        case .minimize: .minimize
        case .zoom: .zoom
        }
    }

    /// Lights the style mask leaves live: close needs `.closable`,
    /// minimise `.miniaturizable`, zoom `.resizable` (Jaguar greys zoom on a
    /// window that cannot be resized).
    func isEnabled(_ b: FrameArt.Button) -> Bool {
        switch b {
        case .close: styleMask.contains(.closable)
        case .minimize: styleMask.contains(.miniaturizable)
        case .zoom: styleMask.contains(.resizable)
        }
    }

    private func perform(_ b: FrameArt.Button) {
        switch b {
        case .close: performClose(nil)
        case .minimize: performMiniaturize(nil)
        case .zoom: performZoom(nil)
        }
    }

    private func setLights(_ l: FrameArt.Lights) {
        guard l != lights else { return }
        lights = l
        _frameChanged()
    }

    /// The frame's art for the current state.
    /// A dialog whose title bar has no lights (the Open and Save panels').
    var _hidesLights = false
    /// A drawer's panel: drawn as `drawer.frame`, mirrored for one on the left.
    var _drawerFrame = false
    /// How far below the parent's bar an attached drawer starts.
    var _attachLeading: CGFloat = 0
    private func overLights(_ p: CGPoint) -> Bool {
        styleMask.contains(.utilityWindow) ? FrameMetrics.utilityCloseBox.union(FrameMetrics.utilityZoomBox).contains(p) : FrameMetrics.overLights(p)
    }
    var _titleBarHeight: CGFloat { styleMask.contains(.utilityWindow) ? FrameMetrics.utilityTitleBarHeight : FrameMetrics.titleBarHeight }

    var _frameKey: FrameArt.Key {
        var k = FrameArt.Key(width: frame.width, title: title, active: isKeyWindow || isMainWindow, lights: lights,
                     scale: backend?.scale ?? 1,
                     disabled: Set(FrameArt.Button.allCases.filter { !isEnabled($0) }),
                     toolbarButton: toolbarButtonShows, titleIcon: _titleIcon != nil && !_titleIconHidden)
        k.noLights = _hidesLights
        k.utility = styleMask.contains(.utilityWindow)
        return k
    }

    // MARK: Drawing

    func _frameChanged() { _scheduleDisplay() }

    /// Draw at the end of this turn of the run loop.
    func _scheduleDisplay() {
        needsDisplayFlag = true
        guard _isOrderedIn, !displayScheduled else { return }
        displayScheduled = true
        _onNextLoopTurn { [weak self] in
            self?.displayScheduled = false
            self?.displayIfNeeded()
        }
    }

    open var viewsNeedDisplay: Bool { needsDisplayFlag }

    open func displayIfNeeded() {
        if needsDisplayFlag { display() }
    }

    /// Draw the whole window now: the frame, the content's background, the
    /// view tree and the grow box.
    open func display() {
        needsDisplayFlag = false
        guard _isOrderedIn, let backend else { return }
        let size = frame.size
        let content = contentLayoutRect
        backend.present(size: size) { c in
            c.clear(CGRect(origin: .zero, size: size))
            if _drawerFrame {
                c.saveGState()
                if _attachEdge == 2 { c.translateBy(x: size.width, y: 0); c.scaleBy(x: -1, y: 1) }
                try? Appearance.drawPart("drawer.frame", in: CGRect(origin: .zero, size: size), context: c)
                c.restoreGState()
            } else if _hasTitleBar {
                // A dialog's pinstripe runs one row above a document window's (openfile against
                // aboutgui: white on rows 0 mod 4, not 1; refcheck/appkit-openpanel.md).
                let lift: CGFloat = _hidesLights ? 1 : 0
                try? Appearance.drawPart("window", in: CGRect(x: 0, y: 0, width: size.width, height: size.height + lift),
                                         context: c)
            }
            if isSheet, !_drawerFrame { _drawSheetBackground(size: size, in: c) }
            if let bg = _background {
                c.setFillColor(bg.cgColor)
                c.fill(content)
            }
            if _hasTitleBar {
                c.saveGState()
                c.translateBy(x: 0, y: content.height + _toolbarHeight + _menuStripHeight)
                let key = _frameKey
                try? FrameArt.drawTitleBar(key, width: size.width, in: c)
                if let icon = _titleIcon, !_titleIconHidden, let r = FrameArt.titleIconRect(key, width: size.width) {
                    // The bar's rectangles run down; this context runs up.
                    let box = NSRect(x: r.minX, y: _titleBarHeight - r.maxY,
                                     width: r.width, height: r.height)
                    NSGraphicsContext.saveGraphicsState()
                    NSGraphicsContext.current = NSGraphicsContext(cgContext: c, flipped: false)
                    icon._draw(upright: box, flipped: false, fraction: key.active ? 1 : 0.5)
                    NSGraphicsContext.restoreGraphicsState()
                }
                c.restoreGState()
            }
            _menuStrip?._draw(in: c)
            _toolbarView?._draw(in: c)
            _contentView?._draw(in: c)
            if _hasTitleBar, styleMask.contains(.resizable) {
                let g = FrameMetrics.gripSize
                try? Appearance.drawPart("window.grip",
                                         in: CGRect(x: size.width - g.width, y: 0, width: g.width, height: g.height),
                                         context: c)
            }
        }
    }

    // MARK: Notifications

    private func post(_ name: Notification.Name, _ tell: (any NSWindowDelegate, Notification) -> Void) {
        let n = Notification(name: name, object: self)
        if let d = delegate { tell(d, n) }
        NotificationCenter.default.post(n)
    }
}

/// A panel: an auxiliary window (inspectors, About panels). Panels hide when
/// their app is inactive (`hidesOnDeactivate`) and may become key only when
/// needed.
#if OTO_OBJC
@objc(NSPanel) @objcMembers
#endif
@Responder
@MainActor
open class NSPanel: NSWindow {
    open var becomesKeyOnlyIfNeeded = false
    open var isFloatingPanel = false
    open var worksWhenModal = false
    open var hidesOnDeactivate = true

    /// A panel is kept when closed, where a window is released (Apple's page
    /// for `isReleasedWhenClosed`).
    public override init(contentRect: NSRect, styleMask style: StyleMask, backing backingStoreType: BackingStoreType,
                         defer flag: Bool) {
        super.init(contentRect: contentRect, styleMask: style, backing: backingStoreType, defer: flag)
        isReleasedWhenClosed = false
    }
}

/// `standardWindowButton(.documentIconButton)`: the title's picture as a
/// button, with no view of its own to draw (the frame draws the picture).
@MainActor
private final class _DocumentIconButton: NSButton {
    private weak var owner: NSWindow?

    init(window: NSWindow) {
        owner = window
        super.init(frame: NSRect(x: 0, y: 0, width: 16, height: 16))
        isBordered = false
    }

    override var image: NSImage? {
        get { owner?._titleIcon }
        set { owner?._titleIcon = newValue }
    }

    override var isHidden: Bool {
        get { owner?._titleIconHidden == true || owner?._titleIcon == nil }
        set { owner?._titleIconHidden = newValue }
    }
}
