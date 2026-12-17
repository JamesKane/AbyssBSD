// SPDX-License-Identifier: BSD-2-Clause
//
// Display: the connection, the registry and the global singletons, input
// routing, key repeat and the run-loop integration. From ADE's
// `surface/Display.swift` (381a0bc4), relicensed BSD-2-Clause by the owner.
//
// Lessons kept from ADE's HANDOFF: listeners live on the heap for the
// connection's life (§2.2); every slot of the bound version is filled, or
// libwayland aborts on the first event with none (§2.3); globals are bound
// through interface pointers held as values (§2.93); input is routed by the
// surface the `enter` event names (§2.22); the armed read is resolved before
// anything else may issue requests (§2.14, §2.18).
//
// Changed from ADE:
// - **One listener per type, not per object.** ADE allocated a listener
//   for every frame callback and never freed it until the connection
//   closed, so memory grew every frame. Listener structs here are shared:
//   the object they serve travels as the listener's `data`.
// - **No poll loop of its own.** The connection is a source on the main run
//   loop (`attachToMainRunLoop`), so AppKit runs one loop; `pump(timeoutMs:)`
//   serves the same events without a run loop, for tests.
// - **Every surface rescales** when an output's scale changes, not only the
//   first window.
// - Dropped: the menu bar's focus, layer shell, foreign toplevels,
//   screencopy, output management, session lock, idle notification, jails
//   and islands (later phases, or not at all).

import Foundation
import CWaylandProtocols
import CXkb

/// `wl_registry_bind` through an interface pointer held as a value (see
/// cwaylandprotocols.h).
@inline(__always)
func wcBind(_ registry: OpaquePointer, _ name: UInt32, _ interface: UnsafePointer<wl_interface>,
            _ version: UInt32) -> OpaquePointer? {
    unsafe wl_registry_bind(registry, name, interface, version).map(OpaquePointer.init)
}

/// A bound `wl_output`. Its properties take effect on `done`.
@safe // wraps Wayland client objects it creates and destroys itself; pointer members are unsafe-typed, so each dereference is marked `unsafe`
final class OutputInfo {
    let name: UInt32
    let proxy: OpaquePointer
    var scale: Int32 = 1
    var pendingScale: Int32 = 1
    init(name: UInt32, proxy: OpaquePointer) { self.name = name; unsafe self.proxy = unsafe proxy }
}

/// What the client does with the Wayland connection's events. Every surface
/// (window or popup) conforms, so input routes by surface.
protocol SurfaceOwner: AnyObject {
    var surface: OpaquePointer { get }
    func pointerEntered(x: Double, y: Double)
    func pointerLeft()
    func pointerMoved(x: Double, y: Double)
    func pointerButton(_ button: UInt32, pressed: Bool, time: UInt32)
    func pointerAxis(_ axis: UInt32, value: Double)
    func outputsChanged()
}

private final class WeakOwner {
    weak var owner: SurfaceOwner?
    init(_ o: SurfaceOwner) { owner = o }
}

/// Heap-allocated listener structs, one per listener type, kept for the
/// connection's life.
@safe // owns the listener tables it frees in deinit; pointer members are unsafe-typed
final class Listeners {
    private var table: [ObjectIdentifier: UnsafeMutableRawPointer] = unsafe [:]
    private var keyed: [String: UnsafeMutableRawPointer] = unsafe [:]
    private(set) var allocations = 0

    /// The one listener of type `L` filed under `key`, made on first use.
    func shared<L>(_ key: String, _ make: () -> L) -> UnsafeMutableRawPointer {
        if let p = unsafe keyed[key] { return unsafe p }
        let p = UnsafeMutablePointer<L>.allocate(capacity: 1)
        unsafe p.initialize(to: make())
        let raw = UnsafeMutableRawPointer(p)
        unsafe keyed[key] = unsafe raw
        allocations += 1
        return unsafe raw
    }

    deinit { for unsafe p in unsafe keyed.values { unsafe p.deallocate() } }
}

/// Register `listener` on `proxy` with `data`.
@inline(__always)
func wcAttach(_ proxy: OpaquePointer, _ listener: UnsafeMutableRawPointer, _ data: UnsafeMutableRawPointer?) {
    _ = unsafe wl_proxy_add_listener(proxy, listener.assumingMemoryBound(to: (@convention(c) () -> Void)?.self), data)
}

/// The shapes `wp_cursor_shape_v1` offers (the WindowServer draws them in
/// Aqua). Raw values are the protocol's.
public struct CursorShape: RawRepresentable, Sendable, Hashable {
    public let rawValue: UInt32
    public init(rawValue: UInt32) { self.rawValue = rawValue }
    public static let arrow = CursorShape(rawValue: WP_CURSOR_SHAPE_DEVICE_V1_SHAPE_DEFAULT.rawValue)
    public static let contextMenu = CursorShape(rawValue: WP_CURSOR_SHAPE_DEVICE_V1_SHAPE_CONTEXT_MENU.rawValue)
    public static let pointingHand = CursorShape(rawValue: WP_CURSOR_SHAPE_DEVICE_V1_SHAPE_POINTER.rawValue)
    public static let progress = CursorShape(rawValue: WP_CURSOR_SHAPE_DEVICE_V1_SHAPE_PROGRESS.rawValue)
    public static let wait = CursorShape(rawValue: WP_CURSOR_SHAPE_DEVICE_V1_SHAPE_WAIT.rawValue)
    public static let crosshair = CursorShape(rawValue: WP_CURSOR_SHAPE_DEVICE_V1_SHAPE_CROSSHAIR.rawValue)
    public static let iBeam = CursorShape(rawValue: WP_CURSOR_SHAPE_DEVICE_V1_SHAPE_TEXT.rawValue)
    public static let dragCopy = CursorShape(rawValue: WP_CURSOR_SHAPE_DEVICE_V1_SHAPE_COPY.rawValue)
    public static let dragLink = CursorShape(rawValue: WP_CURSOR_SHAPE_DEVICE_V1_SHAPE_ALIAS.rawValue)
    public static let operationNotAllowed = CursorShape(rawValue: WP_CURSOR_SHAPE_DEVICE_V1_SHAPE_NOT_ALLOWED.rawValue)
    public static let openHand = CursorShape(rawValue: WP_CURSOR_SHAPE_DEVICE_V1_SHAPE_GRAB.rawValue)
    public static let closedHand = CursorShape(rawValue: WP_CURSOR_SHAPE_DEVICE_V1_SHAPE_GRABBING.rawValue)
    public static let resizeLeftRight = CursorShape(rawValue: WP_CURSOR_SHAPE_DEVICE_V1_SHAPE_EW_RESIZE.rawValue)
    public static let resizeUpDown = CursorShape(rawValue: WP_CURSOR_SHAPE_DEVICE_V1_SHAPE_NS_RESIZE.rawValue)
}

/// The connection to the compositor. Single-threaded: create and use it on
/// one thread (AppKit's main thread).
@safe // wraps Wayland client objects it creates and destroys itself; pointer members are unsafe-typed, so each dereference is marked `unsafe`; closed in disconnect/deinit
public final class Display {
    /// The versions bound, capped to what this client handles (§2.117).
    public static let versionCaps: [String: UInt32] = [
        "wl_compositor": 6, "wl_shm": 1, "wl_seat": 5, "wl_output": 4,
        "wl_data_device_manager": 3, "xdg_wm_base": 6, "xdg_activation_v1": 1, "zwp_text_input_manager_v3": 1,
        "zxdg_decoration_manager_v1": 1, "wp_fractional_scale_manager_v1": 1, "zwlr_layer_shell_v1": 4, "ext_session_lock_manager_v1": 1, "ext_idle_notifier_v1": 1,
        "wp_viewporter": 1, "wp_cursor_shape_manager_v1": 1, "otorongo_menu_manager_v1": 1,
        "otorongo_application_v1": 2, "otorongo_window_v1": 1, "otorongo_shell_v1": 4, "otorongo_workspace_v1": 1,
    ]

    /// The version to bind `interface` at, offered `offered`: the lower of the
    /// two, so never above what this client handles; one not in the table is
    /// bound at 1.
    public static func versionToBind(_ interface: String, offered: UInt32) -> UInt32 {
        min(offered, versionCaps[interface] ?? 1)
    }

    let display: OpaquePointer
    let registry: OpaquePointer
    let listeners = Listeners()

    var compositor: OpaquePointer?
    private(set) var compositorVersion: UInt32 = 0
    var shm: OpaquePointer?
    var seat: OpaquePointer?
    var wmBase: OpaquePointer?
    var activation: OpaquePointer?
    private var textInputManager: OpaquePointer?
    /// The seat's text input, once the compositor offers the manager and the seat.
    public private(set) var textInput: TextInput?
    var decorationManager: OpaquePointer?
    var fractionalScaleManager: OpaquePointer?
    var viewporter: OpaquePointer?
    var cursorShapeManager: OpaquePointer?
    /// `otorongo_menu_manager_v1`, when the WindowServer offers it.
    var menuManager: OpaquePointer?
    /// `otorongo_window_v1`, when the WindowServer offers it: sheets and drawers it keeps attached.
    var windowManager: OpaquePointer?
    public var offersWindowAttachments: Bool { unsafe windowManager != nil }
    /// `otorongo_application_v1`, when the WindowServer offers it.
    private var application: OpaquePointer?
    /// Called with each `hidden` event of `otorongo_application_v1`: its
    /// answers to `setApplicationHidden`, and what the menu bar or the Dock
    /// did.
    public var onApplicationHidden: ((Bool) -> Void)?
    /// Whether this application is the one in front, as last said by
    /// `otorongo_application_v1`; nil when the compositor doesn't say.
    public private(set) var isApplicationActive: Bool?
    /// Called with each change of `isApplicationActive`.
    public var onApplicationActive: ((Bool) -> Void)?
    /// Where `otorongo_shell_v1` is, on the shell's privileged connection;
    /// bound only when asked for (`bindShell`).
    private var shellGlobal: (name: UInt32, version: UInt32)?
    private var shell: ShellClient?
    /// Where `zwlr_foreign_toplevel_manager_v1` is, on a shell's privileged
    /// connection; bound only when asked for (`bindForeignToplevels`).
    var foreignToplevelGlobal: (name: UInt32, version: UInt32)?
    var foreignToplevels: ForeignToplevelClient?
    /// Where `otorongo_workspace_v1` is; bound only when asked for
    /// (`watchApplications`).
    var workspaceGlobal: UInt32?
    var workspace: WorkspaceListing?
    private var dataDeviceManager: OpaquePointer?
    private var pointer: OpaquePointer?
    private var keyboard: OpaquePointer?
    private var cursorShapeDevice: OpaquePointer?

    /// Whether surfaces scale fractionally (`wp_fractional_scale_v1` with
    /// `wp_viewporter`), rather than by an integer buffer scale.
    public var fractionalScaling: Bool { unsafe fractionalScaleManager != nil && viewporter != nil }
    /// Whether the compositor lets a client ask to draw its own frame.
    public var offersDecorationChoice: Bool { unsafe decorationManager != nil }
    public var canActivate: Bool { unsafe activation != nil }
    /// Whether the compositor takes a surface's menu address
    /// (`otorongo-menu-v1`, an optional Otorongo protocol, ADR-0004).
    public var offersMenuAddresses: Bool { unsafe menuManager != nil }

    private var outputs: [OutputInfo] = []
    public let keyboardState: KeyboardState?

    /// The clipboard (text), once both `wl_seat` and the data device manager
    /// exist; nil on a compositor without them.
    public private(set) var clipboard: Clipboard?

    private var owners: [WeakOwner] = []
    private weak var pointerOwner: SurfaceOwner?
    private var pointerSurface: OpaquePointer?
    private weak var keyboardOwner: KeyboardOwner?
    /// `wlr-layer-shell`, offered only on the WindowServer's privileged
    /// connection; nil for an ordinary client.
    private(set) var layerShell: OpaquePointer?
    private var layerShellVersion: UInt32 = 0
    /// `ext-session-lock`, also the privileged connection's alone.
    private(set) var sessionLockManager: OpaquePointer?
    /// `ext-idle-notify`, offered to every client.
    private(set) var idleNotifier: OpaquePointer?
    private var pointerEnterSerial: UInt32 = 0
    /// The most recent pointer serial: a popup grab, a move or resize, and a
    /// drag all need one (the compositor checks them against a press).
    public internal(set) var lastPointerSerial: UInt32 = 0
    /// The latest button press's, which a drag starts from.
    private(set) var lastPressSerial: UInt32 = 0
    /// The most recent serial of any input: the clipboard needs one.
    public internal(set) var lastInputSerial: UInt32 = 0

    /// The open grabbing popups, oldest first.
    private var popups: [WeakOwner] = []
    /// The topmost open popup, which keys are given to while it is open
    /// (a popup grab doesn't move the keyboard; ADE §2.12).
    var activePopup: Popup? { popups.last(where: { $0.owner != nil })?.owner as? Popup }

    private var keyRepeat = RepeatSchedule()
    private var repeatEvent: KeyEvent?
    private var repeatTimer: DispatchSourceTimer?

    private var cursorShape: CursorShape = .arrow

    /// Called once when the connection fails (the compositor went away).
    public var onDisconnect: (() -> Void)?
    public private(set) var isConnected = true

    // Run-loop integration.
    private var readSource: DispatchSourceRead?
    private var observer: AnyObject?
    /// The run-loop observer, for the tests (that it goes with the display).
    var observerForTesting: AnyObject? { observer }
    private var flushScheduled = false
    /// How requests made outside an event handler reach the compositor on
    /// this Foundation (P3.1's run-loop finding): an observer before the run
    /// loop sleeps when there is one, otherwise a coalesced main-queue flush.
    public private(set) var flushMechanism = "none"

    /// Connect to `socket` (a name in `$XDG_RUNTIME_DIR` or an absolute
    /// path), or to `$WAYLAND_DISPLAY` when nil. Nil when there is no
    /// compositor, or it lacks `wl_compositor`, `wl_shm` or `xdg_wm_base`.
    public convenience init?(socket: String? = nil) {
        let d: OpaquePointer? = unsafe socket.map { s in unsafe s.withCString { unsafe wl_display_connect($0) } } ?? wl_display_connect(nil)
        guard let d = unsafe d else { return nil }
        unsafe self.init(connection: d)
    }

    /// Talk over a connection already made, as a shell process is handed its
    /// privileged one. The connection is this object's from here.
    public convenience init?(fileDescriptor: Int32) {
        guard let d = unsafe wl_display_connect_to_fd(fileDescriptor) else { return nil }
        unsafe self.init(connection: d)
    }

    private init?(connection d: OpaquePointer) {
        guard let reg = unsafe wl_display_get_registry(d) else { unsafe wl_display_disconnect(d); return nil }
        unsafe display = unsafe d
        unsafe registry = unsafe reg
        keyboardState = KeyboardState()

        let l = unsafe listeners.shared("wl_registry") { () -> wl_registry_listener in
            var rl = wl_registry_listener()
            unsafe rl.global = { data, _, name, iface, version in
                guard let data = unsafe data, let iface = unsafe iface else { return }
                unsafe Unmanaged<Display>.fromOpaque(data).takeUnretainedValue()
                    .global(name: name, interface: String(cString: iface), version: version)
            }
            unsafe rl.global_remove = { data, _, name in
                guard let data = unsafe data else { return }
                unsafe Unmanaged<Display>.fromOpaque(data).takeUnretainedValue().globalRemoved(name)
            }
            return rl
        }
        unsafe wcAttach(reg, l, Unmanaged.passUnretained(self).toOpaque())
        // Globals, then what binding them provoked (seat capabilities, the
        // keymap, output properties).
        unsafe wl_display_roundtrip(d)
        unsafe wl_display_roundtrip(d)
        // Everything is set by now, so a failure from here runs `deinit`,
        // which takes the connection down: not here too, or it is freed twice.
        guard unsafe compositor != nil, unsafe shm != nil, unsafe wmBase != nil else { return nil }
    }

    deinit {
        readSource?.cancel()
        repeatTimer?.cancel()
        if let observer { Self.removeObserver(observer) }
        // Objects that destroy proxies go before the connection does: a
        // request on a disconnected display is a use after free.
        clipboard = nil
        textInput = nil
        if let m = unsafe textInputManager { unsafe zwp_text_input_manager_v3_destroy(m) }
        if let d = unsafe cursorShapeDevice { unsafe wp_cursor_shape_device_v1_destroy(d) }
        unsafe wl_display_disconnect(display)
    }

    // MARK: - Requests and events

    /// Send queued requests now.
    public func flush() { _ = unsafe wl_display_flush(display) }

    /// Send everything and wait until the compositor has answered it.
    public func roundtrip() {
        if unsafe wl_display_roundtrip(display) < 0 { disconnected() }
    }

    /// The connection's descriptor, for a caller with its own loop.
    public var fileDescriptor: Int32 { unsafe wl_display_get_fd(display) }

    // MARK: The shell's view (otorongo-shell-v1)

    /// The shell protocol, bound on the first call: nil on a connection that
    /// isn't offered it (an ordinary client's). Only what will answer ⌘-Tab
    /// and Force Quit should ask, since the WindowServer leaves those to any
    /// client that has bound it. Events arrive once the run loop turns, so
    /// set the handlers at once; what is already known is in its properties.
    public func bindShell() -> ShellClient? {
        if let shell { return shell }
        guard isConnected, let global = shellGlobal,
              let proxy = unsafe wcBind(registry, global.name, wc_shell_iface, global.version) else { return nil }
        let s = unsafe ShellClient(display: self, proxy: proxy, version: global.version, listeners: listeners)
        shell = s
        requestsQueued()
        return s
    }

    // MARK: The application as a whole (otorongo-application-v1)

    /// Hide every other application, if this one is in front. False when
    /// the compositor can't.
    @discardableResult
    public func hideOtherApplications() -> Bool {
        unsafe applicationRequestFromVersion2 { unsafe otorongo_application_v1_hide_others($0) }
    }

    /// Show every hidden application. Like `hideOtherApplications`, heard
    /// only from the application in front.
    @discardableResult
    public func unhideAllApplications() -> Bool {
        unsafe applicationRequestFromVersion2 { unsafe otorongo_application_v1_unhide_all($0) }
    }

    /// Say where this application's menus are, whether or not it has a
    /// window ("" takes it back). False when the compositor can't.
    @discardableResult
    public func setApplicationMenuAddress(_ address: String) -> Bool {
        unsafe applicationRequestFromVersion2 { application in
            unsafe address.withCString { unsafe otorongo_application_v1_set_menu_address(application, $0) }
        }
    }

    /// Ask to be the application in front, with no window to ask for: heard
    /// only when none is.
    @discardableResult
    public func requestApplicationActivation() -> Bool {
        unsafe applicationRequestFromVersion2 { unsafe otorongo_application_v1_activate($0) }
    }

    private func applicationRequestFromVersion2(_ request: (OpaquePointer) -> Void) -> Bool {
        // The bound version says `active` exactly when it takes these.
        guard isConnected, let application = unsafe application, isApplicationActive != nil else { return false }
        unsafe request(application)
        requestsQueued()
        return true
    }

    /// Ask for this application to be hidden, or shown again, and with
    /// `activate` to come forward. Each request is answered through
    /// `onApplicationHidden`. False when the compositor doesn't offer the
    /// protocol.
    @discardableResult
    public func setApplicationHidden(_ hidden: Bool, activate: Bool) -> Bool {
        guard isConnected, let application = unsafe application else { return false }
        if hidden {
            unsafe otorongo_application_v1_hide(application)
        } else {
            unsafe otorongo_application_v1_unhide(application, activate ? 1 : 0)
        }
        requestsQueued()
        return true
    }

    private var flushSoonScheduled = false

    /// Send what is queued on the next turn of the run loop, or with the
    /// next request that flushes, whichever is first: for a request that
    /// should arrive together with what may follow it at once. A menu's end
    /// does, so that the compositor sees it and the next menu's start as one.
    func flushSoon() {
        guard !flushSoonScheduled else { return }
        flushSoonScheduled = true
        nonisolated(unsafe) weak let me = self
        RunLoop.current.add(Timer(timeInterval: 0, repeats: false) { _ in
            guard let me = unsafe me else { return }
            me.flushSoonScheduled = false
            if me.isConnected { me.flush() }
        }, forMode: .common)
    }

    /// A request was queued outside an event handler: make sure it is sent
    /// before the loop sleeps.
    func requestsQueued() {
        guard readSource != nil, observer == nil, !flushScheduled else { flush(); return }
        flushScheduled = true
        nonisolated(unsafe) let me = self
        DispatchQueue.main.async {
            unsafe me.flushScheduled = false
            unsafe me.dispatchPendingAndFlush()
        }
    }

    /// Serve events without a run loop: dispatch what is queued, wait up to
    /// `timeoutMs` (-1: for ever) for more or for a key repeat, and dispatch
    /// them. False once the connection is gone.
    @discardableResult
    public func pump(timeoutMs: Int32) -> Bool {
        guard isConnected else { return false }
        while unsafe wl_display_prepare_read(display) != 0 {
            if unsafe wl_display_dispatch_pending(display) < 0 { disconnected(); return false }
        }
        flush()
        var timeout = timeoutMs
        if let r = keyRepeat.timeoutMs(nowMs: Self.nowMs()) {
            timeout = timeout < 0 ? Int32(min(r, 1000)) : min(timeout, Int32(min(r, 1000)))
        }
        var pfd = pollfd(fd: fileDescriptor, events: Int16(POLLIN), revents: 0)
        let n = unsafe poll(&pfd, 1, timeout)
        if n > 0, pfd.revents & Int16(POLLIN) != 0 {
            if unsafe wl_display_read_events(display) < 0 { disconnected(); return false }
        } else {
            unsafe wl_display_cancel_read(display)
            if n > 0, pfd.revents & Int16(POLLHUP | POLLERR) != 0 { disconnected(); return false }
        }
        if unsafe wl_display_dispatch_pending(display) < 0 { disconnected(); return false }
        fireDueRepeats()
        flush()
        return isConnected
    }

    /// Milliseconds until the held key next repeats, or nil when no key is
    /// repeating: for a caller that serves the connection with `pump` from
    /// its own loop and must wake for repeats.
    public var nextRepeatMs: Int64? { keyRepeat.timeoutMs(nowMs: Self.nowMs()) }

    /// Serve the connection from the main run loop: a read source on the
    /// main queue, a timer for key repeat, and, where this Foundation has
    /// one, an observer that dispatches queued events and flushes before the
    /// loop sleeps. Call on the main thread, once.
    /// `useObserver: false` is for the run-loop probe only, to show what
    /// happens without the hook.
    public func attachToMainRunLoop(useObserver: Bool = true) {
        guard readSource == nil else { return }
        // The source has a descriptor of its own, closed when its cancel has
        // run: cancelling is asynchronous, and the connection's descriptor is
        // closed (and may be reused) by `wl_display_disconnect` at once.
        let sourceFD = fcntl(fileDescriptor, F_DUPFD_CLOEXEC, 0)
        guard sourceFD >= 0 else { return }
        let src = DispatchSource.makeReadSource(fileDescriptor: sourceFD, queue: .main)
        src.setCancelHandler { _ = close(sourceFD) }
        // Weakly: the source and the observer are this object's, and a strong
        // capture is a cycle that keeps it, and its connection, for ever.
        nonisolated(unsafe) weak var me: Display? = self
        src.setEventHandler { unsafe me?.readAvailable() }
        src.resume()
        readSource = src
        observer = useObserver ? Self.makeBeforeWaitingObserver { unsafe me?.dispatchPendingAndFlush() } : nil
        flushMechanism = observer != nil ? "run-loop observer (before waiting)" : "main-queue flush after each request"
        dispatchPendingAndFlush()
    }

    /// Stop serving from the main run loop.
    public func detachFromMainRunLoop() {
        readSource?.cancel(); readSource = nil
        repeatTimer?.cancel(); repeatTimer = nil
        if let observer { Self.removeObserver(observer) }
        observer = nil
    }

    /// When the connection's read source last fired (monotonic ms), and how
    /// often: diagnostics for the run-loop probe.
    private(set) var readWakeups: [Int64] = []

    private func readAvailable() {
        guard isConnected else { return }
        if readWakeups.count < 64 { readWakeups.append(Self.nowMs()) }
        while unsafe wl_display_prepare_read(display) != 0 {
            if unsafe wl_display_dispatch_pending(display) < 0 { disconnected(); return }
        }
        flush()
        if unsafe wl_display_read_events(display) < 0 { disconnected(); return }
        if unsafe wl_display_dispatch_pending(display) < 0 { disconnected(); return }
        flush()
    }

    func dispatchPendingAndFlush() {
        guard isConnected else { return }
        if unsafe wl_display_dispatch_pending(display) < 0 { disconnected(); return }
        flush()
    }

    private func disconnected() {
        guard isConnected else { return }
        isConnected = false
        readSource?.cancel(); readSource = nil
        repeatTimer?.cancel(); repeatTimer = nil
        onDisconnect?()
    }

    // MARK: - Globals

    private func global(name: UInt32, interface: String, version: UInt32) {
        func cap() -> UInt32 { Self.versionToBind(interface, offered: version) }
        let me = unsafe Unmanaged.passUnretained(self).toOpaque()
        switch interface {
        case "wl_compositor":
            compositorVersion = cap()
            unsafe compositor = unsafe wcBind(registry, name, wc_compositor_iface, compositorVersion)
        case "wl_shm":
            unsafe shm = unsafe wcBind(registry, name, wc_shm_iface, 1)
        case "wl_data_device_manager":
            unsafe dataDeviceManager = unsafe wcBind(registry, name, wc_data_device_manager_iface, cap())
            attachClipboardIfReady()
        case "wl_seat":
            guard let s = unsafe wcBind(registry, name, wc_seat_iface, cap()) else { return }
            unsafe seat = unsafe s
            let l = unsafe listeners.shared("wl_seat") { () -> wl_seat_listener in
                var sl = wl_seat_listener()
                unsafe sl.capabilities = { data, _, caps in
                    guard let data = unsafe data else { return }
                    unsafe Unmanaged<Display>.fromOpaque(data).takeUnretainedValue().seatCapabilities(caps)
                }
                unsafe sl.name = { _, _, _ in }
                return sl
            }
            unsafe wcAttach(s, l, me)
            attachClipboardIfReady()
            attachTextInputIfReady()
        case "xdg_wm_base":
            guard let b = unsafe wcBind(registry, name, wc_xdg_wm_base_iface, cap()) else { return }
            unsafe wmBase = unsafe b
            let l = unsafe listeners.shared("xdg_wm_base") { () -> xdg_wm_base_listener in
                var bl = xdg_wm_base_listener()
                unsafe bl.ping = { _, base, serial in if let base = unsafe base { unsafe xdg_wm_base_pong(base, serial) } }
                return bl
            }
            unsafe wcAttach(b, l, me)
        case "zwlr_layer_shell_v1":
            layerShellVersion = cap()
            unsafe layerShell = unsafe wcBind(registry, name, wc_layer_shell_iface, layerShellVersion)
        case "ext_session_lock_manager_v1":
            unsafe sessionLockManager = unsafe wcBind(registry, name, wc_session_lock_manager_iface, 1)
        case "ext_idle_notifier_v1":
            unsafe idleNotifier = unsafe wcBind(registry, name, wc_idle_notifier_iface, 1)
        case "xdg_activation_v1":
            unsafe activation = unsafe wcBind(registry, name, wc_xdg_activation_iface, 1)
        case "zwp_text_input_manager_v3":
            unsafe textInputManager = unsafe wcBind(registry, name, wc_text_input_manager_iface, 1)
            attachTextInputIfReady()
        case "zxdg_decoration_manager_v1":
            unsafe decorationManager = unsafe wcBind(registry, name, wc_decoration_manager_iface, 1)
        case "wp_fractional_scale_manager_v1":
            unsafe fractionalScaleManager = unsafe wcBind(registry, name, wc_fractional_scale_manager_iface, 1)
        case "wp_viewporter":
            unsafe viewporter = unsafe wcBind(registry, name, wc_viewporter_iface, 1)
        case "otorongo_menu_manager_v1":
            unsafe menuManager = unsafe wcBind(registry, name, wc_menu_manager_iface, 1)
        case "otorongo_window_v1":
            unsafe windowManager = unsafe wcBind(registry, name, wc_window_manager_iface, 1)
        case "otorongo_workspace_v1":
            workspaceGlobal = name
        case "otorongo_shell_v1":
            shellGlobal = (name, cap())
        case "zwlr_foreign_toplevel_manager_v1":
            foreignToplevelGlobal = (name, min(version, 3))
        case "otorongo_application_v1":
            guard let a = unsafe wcBind(registry, name, wc_application_iface, cap()) else { return }
            unsafe application = unsafe a
            let l = unsafe listeners.shared("otorongo_application_v1") { () -> otorongo_application_v1_listener in
                var al = otorongo_application_v1_listener()
                unsafe al.hidden = { data, _, hidden in
                    guard let data = unsafe data else { return }
                    unsafe Unmanaged<Display>.fromOpaque(data).takeUnretainedValue().onApplicationHidden?(hidden != 0)
                }
                unsafe al.active = { data, _, active in
                    guard let data = unsafe data else { return }
                    let d = unsafe Unmanaged<Display>.fromOpaque(data).takeUnretainedValue()
                    d.isApplicationActive = active != 0
                    d.onApplicationActive?(active != 0)
                }
                return al
            }
            unsafe wcAttach(a, l, me)
        case "wp_cursor_shape_manager_v1":
            unsafe cursorShapeManager = unsafe wcBind(registry, name, wc_cursor_shape_manager_iface, 1)
            attachCursorShapeIfReady()
        case "wl_output":
            guard let o = unsafe wcBind(registry, name, wc_output_iface, cap()) else { return }
            unsafe outputs.append(OutputInfo(name: name, proxy: o))
            let l = unsafe listeners.shared("wl_output") { () -> wl_output_listener in
                var ol = wl_output_listener()
                unsafe ol.geometry = { _, _, _, _, _, _, _, _, _, _ in }
                unsafe ol.mode = { _, _, _, _, _, _ in }
                unsafe ol.done = { data, output in
                    guard let data = unsafe data, let output = unsafe output else { return }
                    unsafe Unmanaged<Display>.fromOpaque(data).takeUnretainedValue().outputDone(output)
                }
                unsafe ol.scale = { data, output, factor in
                    guard let data = unsafe data, let output = unsafe output else { return }
                    unsafe Unmanaged<Display>.fromOpaque(data).takeUnretainedValue().outputScale(output, factor)
                }
                unsafe ol.name = { _, _, _ in }
                unsafe ol.description = { _, _, _ in }
                return ol
            }
            unsafe wcAttach(o, l, me)
        default:
            break
        }
    }

    private func globalRemoved(_ name: UInt32) {
        guard let i = outputs.firstIndex(where: { $0.name == name }) else { return }
        let proxy = unsafe outputs[i].proxy
        outputs.remove(at: i)
        if unsafe wl_output_get_version(proxy) >= 3 { unsafe wl_output_release(proxy) } else { unsafe wl_output_destroy(proxy) }
        everySurface { $0.outputsChanged() }
    }

    private func outputScale(_ proxy: OpaquePointer, _ factor: Int32) {
        for o in outputs where unsafe o.proxy == proxy { o.pendingScale = max(1, factor) }
    }

    private func outputDone(_ proxy: OpaquePointer) {
        var changed = false
        for o in outputs where unsafe o.proxy == proxy && o.scale != o.pendingScale {
            o.scale = o.pendingScale
            changed = true
        }
        // Every surface, not only the first window (ADE recomputed one).
        if changed { everySurface { $0.outputsChanged() } }
    }

    /// The integer scale of a bound output (1 if unknown).
    func scale(ofOutput proxy: OpaquePointer) -> Int32 {
        outputs.first { unsafe $0.proxy == proxy }?.scale ?? 1
    }

    public var outputCount: Int { outputs.count }

    // MARK: - Surfaces

    func register(_ owner: SurfaceOwner) {
        owners.removeAll { $0.owner == nil }
        owners.append(WeakOwner(owner))
    }

    func unregister(_ owner: SurfaceOwner) {
        owners.removeAll { $0.owner == nil || $0.owner === owner }
        popups.removeAll { $0.owner == nil || $0.owner === owner }
        if pointerOwner === owner { pointerOwner = nil; unsafe pointerSurface = nil }
        if let k = owner as? KeyboardOwner, keyboardOwner === k { keyboardOwner = nil; stopRepeat() }
    }

    func popupOpened(_ p: Popup) {
        popups.removeAll { $0.owner == nil }
        popups.append(WeakOwner(p))
    }

    /// The window whose surface `surface` is.
    func window(of surface: OpaquePointer?) -> Window? { unsafe owner(of: surface) as? Window }
    /// A window's surface or a layer's.
    func anySurface(of surface: OpaquePointer?) -> Surface? { unsafe owner(of: surface) as? Surface }

    private func owner(of surface: OpaquePointer?) -> SurfaceOwner? {
        guard let surface = unsafe surface else { return nil }
        return owners.lazy.compactMap { $0.owner }.first { unsafe $0.surface == surface }
    }

    private func everySurface(_ body: (SurfaceOwner) -> Void) {
        for o in owners { if let owner = o.owner { body(owner) } }
    }

    /// The window holding keyboard focus.
    public var keyWindow: Window? { keyboardOwner as? Window }

    /// Whether this connection may make layer surfaces: a shell process's.
    public var hasLayerShell: Bool { unsafe layerShell != nil }
    /// Whether this connection may lock the session.
    public var hasSessionLock: Bool { unsafe sessionLockManager != nil }
    /// The outputs there are, as the lock needs them (one lock surface each).
    var outputProxies: [OpaquePointer] { unsafe outputs.map { unsafe $0.proxy } }

    // MARK: - Seat

    private func attachClipboardIfReady() {
        guard clipboard == nil, let m = unsafe dataDeviceManager, let s = unsafe seat else { return }
        clipboard = unsafe Clipboard(display: self, manager: m, seat: s)
    }

    private func attachTextInputIfReady() {
        guard textInput == nil, let m = unsafe textInputManager, let s = unsafe seat else { return }
        textInput = unsafe TextInput(display: self, manager: m, seat: s)
    }

    private func attachCursorShapeIfReady() {
        guard unsafe cursorShapeDevice == nil, let m = unsafe cursorShapeManager, let p = unsafe pointer else { return }
        unsafe cursorShapeDevice = unsafe wp_cursor_shape_manager_v1_get_pointer(m, p)
    }

    /// The pointer shape over this client's surfaces. The WindowServer draws
    /// it; nothing happens on a compositor without cursor-shape.
    public func setCursor(_ shape: CursorShape) {
        cursorShape = shape
        guard let d = unsafe cursorShapeDevice, unsafe pointerSurface != nil else { return }
        unsafe wp_cursor_shape_device_v1_set_shape(d, pointerEnterSerial, shape.rawValue)
        requestsQueued()
    }

    private func seatCapabilities(_ caps: UInt32) {
        guard let seat = unsafe seat else { return }
        let me = unsafe Unmanaged.passUnretained(self).toOpaque()
        if caps & WL_SEAT_CAPABILITY_KEYBOARD.rawValue != 0, unsafe keyboard == nil, let k = unsafe wl_seat_get_keyboard(seat) {
            unsafe keyboard = unsafe k
            unsafe wcAttach(k, listeners.shared("wl_keyboard", Self.keyboardListener), unsafe me)
        }
        if caps & WL_SEAT_CAPABILITY_POINTER.rawValue != 0, unsafe pointer == nil, let p = unsafe wl_seat_get_pointer(seat) {
            unsafe pointer = unsafe p
            unsafe wcAttach(p, listeners.shared("wl_pointer", Self.pointerListener), unsafe me)
            attachCursorShapeIfReady()
        }
    }

    private static func pointerListener() -> wl_pointer_listener {
        var pl = wl_pointer_listener()
        unsafe pl.enter = { data, _, serial, surface, sx, sy in
            guard let data = unsafe data else { return }
            unsafe Unmanaged<Display>.fromOpaque(data).takeUnretainedValue()
                .pointerEnter(serial: serial, surface: surface, x: wl_fixed_to_double(sx), y: wl_fixed_to_double(sy))
        }
        unsafe pl.leave = { data, _, serial, surface in
            guard let data = unsafe data else { return }
            unsafe Unmanaged<Display>.fromOpaque(data).takeUnretainedValue().pointerLeave(surface)
            _ = serial
        }
        unsafe pl.motion = { data, _, _, sx, sy in
            guard let data = unsafe data else { return }
            unsafe Unmanaged<Display>.fromOpaque(data).takeUnretainedValue()
                .pointerOwner?.pointerMoved(x: wl_fixed_to_double(sx), y: wl_fixed_to_double(sy))
        }
        unsafe pl.button = { data, _, serial, time, button, state in
            guard let data = unsafe data else { return }
            let d = unsafe Unmanaged<Display>.fromOpaque(data).takeUnretainedValue()
            d.lastPointerSerial = serial
            d.lastInputSerial = serial
            if state == WL_POINTER_BUTTON_STATE_PRESSED.rawValue { d.lastPressSerial = serial }
            // While a drag of ours is carried no button reaches us: with one
            // that does, it is over, whether or not we were told.
            d.clipboard?.cancelDrag()
            d.pointerOwner?.pointerButton(button, pressed: state == WL_POINTER_BUTTON_STATE_PRESSED.rawValue, time: time)
        }
        unsafe pl.axis = { data, _, _, axis, value in
            guard let data = unsafe data else { return }
            unsafe Unmanaged<Display>.fromOpaque(data).takeUnretainedValue()
                .pointerOwner?.pointerAxis(axis, value: wl_fixed_to_double(value))
        }
        // Bound at v5: every slot filled (§2.3).
        unsafe pl.frame = { _, _ in }
        unsafe pl.axis_source = { _, _, _ in }
        unsafe pl.axis_stop = { _, _, _, _ in }
        unsafe pl.axis_discrete = { _, _, _, _ in }
        return pl
    }

    private func pointerEnter(serial: UInt32, surface: OpaquePointer?, x: Double, y: Double) {
        pointerEnterSerial = serial
        lastPointerSerial = serial
        lastInputSerial = serial
        unsafe pointerSurface = unsafe surface
        pointerOwner = unsafe owner(of: surface)
        if let d = unsafe cursorShapeDevice { unsafe wp_cursor_shape_device_v1_set_shape(d, serial, cursorShape.rawValue) }
        pointerOwner?.pointerEntered(x: x, y: y)
    }

    private func pointerLeave(_ surface: OpaquePointer?) {
        if let o = pointerOwner, unsafe surface == nil || o.surface == surface { o.pointerLeft() }
        pointerOwner = nil
        unsafe pointerSurface = nil
    }

    private static func keyboardListener() -> wl_keyboard_listener {
        var kl = wl_keyboard_listener()
        unsafe kl.keymap = { data, _, format, fd, size in
            guard let data = unsafe data else { close(fd); return }
            let d = unsafe Unmanaged<Display>.fromOpaque(data).takeUnretainedValue()
            if let ks = d.keyboardState { ks.loadKeymap(fd: fd, size: size, format: format) } else { close(fd) }
        }
        unsafe kl.enter = { data, _, serial, surface, _ in
            guard let data = unsafe data else { return }
            unsafe Unmanaged<Display>.fromOpaque(data).takeUnretainedValue().keyboardEnter(serial: serial, surface: surface)
        }
        unsafe kl.leave = { data, _, _, surface in
            guard let data = unsafe data else { return }
            unsafe Unmanaged<Display>.fromOpaque(data).takeUnretainedValue().keyboardLeave(surface)
        }
        unsafe kl.key = { data, _, serial, _, key, state in
            guard let data = unsafe data else { return }
            unsafe Unmanaged<Display>.fromOpaque(data).takeUnretainedValue()
                .key(serial: serial, evdev: key, pressed: state == WL_KEYBOARD_KEY_STATE_PRESSED.rawValue)
        }
        unsafe kl.modifiers = { data, _, _, dep, lat, lock, group in
            guard let data = unsafe data else { return }
            let d = unsafe Unmanaged<Display>.fromOpaque(data).takeUnretainedValue()
            d.keyboardState?.updateModifiers(depressed: dep, latched: lat, locked: lock, group: group)
            if let held = d.keyboardState?.currentModifiers() { d.keyboardOwner?.keyboardModifiersChanged(held) }
        }
        unsafe kl.repeat_info = { data, _, rate, delay in
            guard let data = unsafe data else { return }
            let d = unsafe Unmanaged<Display>.fromOpaque(data).takeUnretainedValue()
            d.keyRepeat.rate = rate
            d.keyRepeat.delayMs = delay
        }
        return kl
    }

    private func keyboardEnter(serial: UInt32, surface: OpaquePointer?) {
        lastInputSerial = serial
        let k = unsafe owner(of: surface) as? KeyboardOwner
        keyboardOwner = k
        (k as? Surface)?.keyboardEnterSerial = serial
        k?.keyboardFocusChanged(true)
    }

    private func keyboardLeave(_ surface: OpaquePointer?) {
        stopRepeat()
        if let k = keyboardOwner, unsafe surface == nil || (k as? SurfaceOwner)?.surface == surface {
            keyboardOwner = nil
            k.keyboardFocusChanged(false)
        }
    }

    private func key(serial: UInt32, evdev: UInt32, pressed: Bool) {
        // The serial a keyboard-driven copy quotes (ADE P9.1).
        lastInputSerial = serial
        guard let ks = keyboardState, let ev = ks.event(evdev: evdev, pressed: pressed) else { return }
        route(ev)
        if pressed {
            keyRepeat.press(evdev, repeats: ks.keyRepeats(evdev: evdev), nowMs: Self.nowMs())
            repeatEvent = keyRepeat.held != nil ? ev.repeated() : nil
            armRepeatTimer()
        } else {
            keyRepeat.release(evdev)
            if keyRepeat.held == nil { repeatEvent = nil }
        }
    }

    /// Keys go to the open menu if there is one, else the focused window.
    private func route(_ ev: KeyEvent) {
        if let p = activePopup { p.keyEvent(ev) } else { keyboardOwner?.keyEvent(ev) }
    }

    private func stopRepeat() {
        keyRepeat.cancel()
        repeatEvent = nil
    }

    private func fireDueRepeats() {
        guard let ev = repeatEvent else { return }
        if keyRepeat.due(nowMs: Self.nowMs()) > 0 { route(ev) }
    }

    private func armRepeatTimer() {
        guard readSource != nil else { return }      // pump() handles repeat itself
        repeatTimer?.cancel(); repeatTimer = nil
        guard let ms = keyRepeat.timeoutMs(nowMs: Self.nowMs()) else { return }
        let t = DispatchSource.makeTimerSource(queue: .main)
        nonisolated(unsafe) weak var weakMe: Display? = self
        t.schedule(deadline: .now() + .milliseconds(Int(ms)), repeating: .milliseconds(Int(keyRepeat.intervalMs)))
        t.setEventHandler {
            guard let me = unsafe weakMe else { return }
            guard me.repeatEvent != nil else { me.repeatTimer?.cancel(); me.repeatTimer = nil; return }
            me.fireDueRepeats()
            me.flush()
        }
        t.resume()
        repeatTimer = t
    }

    static func nowMs() -> Int64 {
        var ts = timespec()
        unsafe clock_gettime(CLOCK_MONOTONIC, &ts)
        return Int64(ts.tv_sec) * 1000 + Int64(ts.tv_nsec) / 1_000_000
    }
}
