// SPDX-License-Identifier: BSD-2-Clause
//
// The `otorongo-shell-v1` client (PHASE4 S2.3): which application is in
// front, what applications and windows there are, and the requests the menu
// bar and the Dock make of them. Only a shell process's privileged
// connection is offered it (`Display.bindShell`). New for Otorongo.

import CWaylandProtocols

/// The application in front: `app` 0 is none.
public struct ShellFocus: Equatable, Sendable {
    public var app: UInt32
    public var appID: String
    /// Where its menus are (a MenuWire service name), "" when it has none.
    public var menuAddress: String
    public init(app: UInt32, appID: String, menuAddress: String) {
        self.app = app; self.appID = appID; self.menuAddress = menuAddress
    }
}

public struct ShellWindow: Equatable, Sendable {
    public var id: UInt32
    public var title: String
    public var isMinimized: Bool
    public init(id: UInt32, title: String, isMinimized: Bool) {
        self.id = id; self.title = title; self.isMinimized = isMinimized
    }
}

public struct ShellApplication: Equatable, Sendable {
    public var app: UInt32
    public var appID: String
    /// Its first window's process, 0 when not known.
    public var processID: Int32
    public var isHidden: Bool
    public var windows: [ShellWindow]
    public init(app: UInt32, appID: String, processID: Int32, isHidden: Bool, windows: [ShellWindow]) {
        self.app = app; self.appID = appID; self.processID = processID
        self.isHidden = isHidden; self.windows = windows
    }
}

/// The answers to `list`, put together from their events. Each answer ends
/// with `done`, and they come in the order asked for.
struct ShellListing {
    private var applications: [ShellApplication] = []
    private var waiting: [([ShellApplication]) -> Void] = []

    mutating func ask(_ answer: @escaping ([ShellApplication]) -> Void) { waiting.append(answer) }

    mutating func add(_ application: ShellApplication) { applications.append(application) }

    mutating func add(_ window: ShellWindow, of app: UInt32) {
        guard let i = applications.lastIndex(where: { $0.app == app }) else { return }
        applications[i].windows.append(window)
    }

    /// The end of a pushed listing: what it had.
    mutating func pushed() -> [ShellApplication] {
        defer { applications = [] }
        return applications
    }

    /// The finished answer, and whom to give it.
    mutating func done() -> (([ShellApplication]) -> Void, [ShellApplication])? {
        let list = applications
        applications = []
        guard !waiting.isEmpty else { return nil }
        return (waiting.removeFirst(), list)
    }
}

/// The bound `otorongo_shell_v1`. It lasts as long as its `Display`.
@safe // wraps Wayland client objects it creates and destroys itself; pointer members are unsafe-typed, so each dereference is marked `unsafe`
public final class ShellClient {
    private unowned let display: Display
    private let proxy: OpaquePointer
    private var listing = ShellListing()
    private let version: UInt32
    private var onListing: (([ShellApplication]) -> Void)?

    /// The application in front; nil until the WindowServer has said.
    public private(set) var front: ShellFocus?
    /// The application in front changed, or its menu address did.
    public var onFocus: ((ShellFocus) -> Void)?
    /// ⌘-Tab (true) or ⌘-⇧-Tab: the switcher is the shell's to draw.
    public var onSwitchApplications: ((_ forward: Bool) -> Void)?
    /// The switching begun by `onSwitchApplications` is over: ⌘ was let go
    /// (activate what is chosen), or with `cancelled` called off.
    public var onSwitchEnded: ((_ cancelled: Bool) -> Void)?
    /// A ⌘ key for the front application, which has no window (after
    /// `takeKeyEquivalents`): an xkb keysym, and 1 Shift, 2 Control,
    /// 4 Option, 8 Command.
    public var onKeyEquivalent: ((_ keysym: UInt32, _ modifiers: UInt32) -> Void)?
    /// ⌥⌘-Esc, with the application in front.
    public var onForceQuitRequested: ((_ app: UInt32) -> Void)?

    init(display: Display, proxy: OpaquePointer, version: UInt32, listeners: Listeners) {
        self.version = version
        self.display = display
        unsafe self.proxy = unsafe proxy
        // Every event has a handler: libwayland aborts on a missing one.
        let l = unsafe listeners.shared("otorongo_shell_v1") { () -> otorongo_shell_v1_listener in
            var sl = otorongo_shell_v1_listener()
            unsafe sl.focused = { data, _, app, appID, address in
                guard let data = unsafe data, let appID = unsafe appID, let address = unsafe address else { return }
                let me = unsafe Unmanaged<ShellClient>.fromOpaque(data).takeUnretainedValue()
                let focus = unsafe ShellFocus(app: app, appID: String(cString: appID),
                                       menuAddress: String(cString: address))
                me.front = focus
                me.onFocus?(focus)
            }
            unsafe sl.application = { data, _, app, appID, pid, hidden in
                guard let data = unsafe data, let appID = unsafe appID else { return }
                unsafe Unmanaged<ShellClient>.fromOpaque(data).takeUnretainedValue().listing.add(
                    ShellApplication(app: app, appID: String(cString: appID), processID: pid,
                                     isHidden: hidden != 0, windows: []))
            }
            unsafe sl.window = { data, _, app, window, title, minimized in
                guard let data = unsafe data, let title = unsafe title else { return }
                unsafe Unmanaged<ShellClient>.fromOpaque(data).takeUnretainedValue().listing.add(
                    ShellWindow(id: window, title: String(cString: title), isMinimized: minimized != 0), of: app)
            }
            unsafe sl.done = { data, _ in
                guard let data = unsafe data else { return }
                let me = unsafe Unmanaged<ShellClient>.fromOpaque(data).takeUnretainedValue()
                if let (answer, list) = me.listing.done() { answer(list) }
            }
            unsafe sl.changed = { data, _ in
                guard let data = unsafe data else { return }
                let me = unsafe Unmanaged<ShellClient>.fromOpaque(data).takeUnretainedValue()
                let list = me.listing.pushed()
                me.onListing?(list)
            }
            unsafe sl.switch_applications = { data, _, forward in
                guard let data = unsafe data else { return }
                unsafe Unmanaged<ShellClient>.fromOpaque(data).takeUnretainedValue().onSwitchApplications?(forward != 0)
            }
            unsafe sl.switch_ended = { data, _, cancelled in
                guard let data = unsafe data else { return }
                unsafe Unmanaged<ShellClient>.fromOpaque(data).takeUnretainedValue().onSwitchEnded?(cancelled != 0)
            }
            unsafe sl.key_equivalent = { data, _, keysym, modifiers in
                guard let data = unsafe data else { return }
                unsafe Unmanaged<ShellClient>.fromOpaque(data).takeUnretainedValue().onKeyEquivalent?(keysym, modifiers)
            }
            unsafe sl.force_quit_requested = { data, _, app in
                guard let data = unsafe data else { return }
                unsafe Unmanaged<ShellClient>.fromOpaque(data).takeUnretainedValue().onForceQuitRequested?(app)
            }
            return sl
        }
        unsafe wcAttach(proxy, l, Unmanaged.passUnretained(self).toOpaque())
    }

    private func send(_ request: () -> Void) {
        guard display.isConnected else { return }
        request()
        display.requestsQueued()
    }

    /// Every application with a window, front to back, each with its
    /// windows. `answer` is never called if the connection goes first.
    public func list(_ answer: @escaping ([ShellApplication]) -> Void) {
        guard display.isConnected else { return }
        listing.ask(answer)
        send { unsafe otorongo_shell_v1_list(proxy) }
    }

    /// Have the listing pushed: `onChange` has every application, front to
    /// back, at once and after each change to them or their windows. Unlike
    /// `list`'s, it includes one with no window that has menus. A change of
    /// order alone isn't pushed (`onFocus` tells of the front). False when
    /// the WindowServer can't (version 1).
    @discardableResult
    public func watch(_ onChange: @escaping ([ShellApplication]) -> Void) -> Bool {
        guard display.isConnected, version >= 2 else { return false }
        let first = onListing == nil
        onListing = onChange
        if first { send { unsafe otorongo_shell_v1_watch(proxy) } }
        return true
    }

    /// Draw the application switcher: only now does `onSwitchApplications`
    /// hear of ⌘-Tab. False when the WindowServer can't (version 1).
    @discardableResult
    public func takeSwitching() -> Bool {
        guard display.isConnected, version >= 2 else { return false }
        send { unsafe otorongo_shell_v1_take_switching(proxy) }
        return true
    }

    /// Hear the ⌘ keys no window can. False when the WindowServer can't.
    @discardableResult
    public func takeKeyEquivalents() -> Bool {
        guard display.isConnected, version >= 2 else { return false }
        send { unsafe otorongo_shell_v1_take_key_equivalents(proxy) }
        return true
    }

    public func activate(app: UInt32) { send { unsafe otorongo_shell_v1_activate_app(proxy, app) } }
    /// As `activate(app:)`, but a desktop of this connection's that has the
    /// keyboard keeps it. With a WindowServer before version 3, the plain
    /// activation.
    public func activateKeepingDesktop(app: UInt32) {
        guard version >= 3 else { return activate(app: app) }
        send { unsafe otorongo_shell_v1_activate_app_keeping_desktop(proxy, app) }
    }
    /// The person's choice of how a window goes to the Dock. False when the WindowServer can't take it
    /// (before version 4): its own setting holds.
    @discardableResult
    public func setMinimizeEffect(genie: Bool) -> Bool {
        guard display.isConnected, version >= 4 else { return false }
        send { unsafe otorongo_shell_v1_set_minimize_effect(proxy, genie ? 1 : 0) }
        return true
    }
    public func hide(app: UInt32) { send { unsafe otorongo_shell_v1_hide_app(proxy, app) } }
    public func hideOthers(than app: UInt32) { send { unsafe otorongo_shell_v1_hide_others(proxy, app) } }
    public func showAll() { send { unsafe otorongo_shell_v1_show_all(proxy) } }
    public func activate(window: UInt32) { send { unsafe otorongo_shell_v1_activate_window(proxy, window) } }
    public func forceQuit(app: UInt32) { send { unsafe otorongo_shell_v1_force_quit(proxy, app) } }
}
