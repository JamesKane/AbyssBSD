// SPDX-License-Identifier: BSD-2-Clause
//
// How the WindowServer tells `dbus-bridge` where a foreign (GTK) window's
// menus are (PHASE4 S6.2), service `com.otorongo.dbus-bridge`. One-way
// messages, none answered:
//
//   set    {window, pid, app-id, unique-name, app-menu, menubar, window-path,
//           app-path}   this window's menus are exported on the D-Bus
//                       connection the bridge knows as `unique-name`, at
//                       these object paths ("" for one the app didn't give);
//                       the bridge serves them as a MenuWire service under
//                       `address(appID:pid:window:)`
//   clear  {window}    that window is gone, or no longer exports menus
//   x11    {window, x11-window, pid, app-id}
//                      this window is the X11 window `x11-window`, of a client
//                      that says it is process `pid` (XWayland, P6.0d). A Qt
//                      application with no KDE integration registers its
//                      menu with `com.canonical.AppMenu.Registrar` by that X
//                      window id; the bridge pairs the two, **only when the
//                      registering connection is that very process**. A
//                      `clear` of the window ends it.
//
// A `set` may carry `kind`: "gtk" (org.gtk.Menus, the default, and what a
// `set` with no `kind` is) or "dbusmenu" (a Qt window's
// com.canonical.dbusmenu, PHASE4 S7.Q), where `menubar` is the object path of
// the menu, `unique-name` the connection it is on, and the other paths are
// empty.
//
// `window` is the WindowServer's own number for the surface; `pid` is the
// client's process. The names the bridge serves and the WindowServer hands
// the menu bar are the same function of the same three values, so no reply
// is needed: a window's address is known before the bridge has made it, and
// a menu bar that asks too soon is told the name isn't there, as for any
// application that is still starting.

@_spi(Otorongo)
public enum ForeignMenuWire {
    public static let serviceName = "com.otorongo.dbus-bridge"
    /// The most any one string may be: a D-Bus name or object path.
    public static let stringBytes = 255

    /// What kind of menu the application exports.
    public enum Kind: String, Sendable {
        case gtk
        case dbusmenu
    }

    public struct Properties: Equatable, Sendable {
        public var kind: Kind
        public var window: UInt64
        public var pid: Int32
        public var appID: String
        public var uniqueName: String
        public var appMenuPath: String
        public var menuBarPath: String
        public var windowPath: String
        public var applicationPath: String

        public init(window: UInt64, pid: Int32, appID: String = "", uniqueName: String,
                    appMenuPath: String = "", menuBarPath: String = "",
                    windowPath: String = "", applicationPath: String = "", kind: Kind = .gtk) {
            self.kind = kind
            self.window = window
            self.pid = pid
            self.appID = appID
            self.uniqueName = uniqueName
            self.appMenuPath = appMenuPath
            self.menuBarPath = menuBarPath
            self.windowPath = windowPath
            self.applicationPath = applicationPath
        }

        /// The MenuWire name this window's menus are served under.
        public var address: String { ForeignMenuWire.address(appID: appID, pid: pid, window: window) }
    }

    /// `menus.<app>_w<window>.<pid>`: a MenuWire name of at most 64 bytes.
    /// An application with no id is called "gtk". The underscore is a byte
    /// `MenuWire.slug` never makes, so no application's own MenuWire name
    /// (`menus.<app>.<pid>`) has this shape (`isAddress`).
    public static func address(appID: String, pid: Int32, window: UInt64) -> String {
        let slug = MenuWire.slug(appID.isEmpty ? "gtk" : appID)
        // Keep the name inside 64 bytes: the window and pid are what tell
        // two apart, so the id is what gives way.
        let tail = "_w\(window)"
        let fixed = MenuWire.servicePrefix.utf8.count + tail.utf8.count + 1 + String(pid).utf8.count
        let room = max(1, 64 - fixed)
        var name = String(decoding: Array(slug.utf8.prefix(room)), as: UTF8.self)
        while name.last == "." { name.removeLast() }
        if name.isEmpty { name = "gtk" }
        // Not `MenuWire.serviceName`, whose slug would make the "_" a "-".
        return MenuWire.servicePrefix + name + tail + ".\(pid)"
    }

    /// Whether `name` has the shape `address` makes: `menus.`, a slug of
    /// [a-z0-9.-], `_w`, the window's digits, `.`, the pid's digits.
    ///
    /// bootstrapd lets the holder of `serviceName` claim such names for other
    /// processes (Bootstrapd.swift, "Foreign menus"). No application's own
    /// MenuWire name matches, since its slug has no underscore, so that
    /// leave can never take an application's name from it.
    public static func isAddress(_ name: String) -> Bool {
        guard Bootstrap.isValid(name), Bootstrap.owningPid(name) != nil else { return false }
        let b = Array(name.utf8)
        let prefix = Array(MenuWire.servicePrefix.utf8)
        guard b.starts(with: prefix), let lastDot = b.lastIndex(of: 0x2E) else { return false }
        let middle = b[prefix.count..<lastDot]
        guard let underscore = middle.lastIndex(of: 0x5F) else { return false }
        let slug = middle[..<underscore], window = middle[(underscore + 1)...]
        let slugByte = { (c: UInt8) in (0x61...0x7A).contains(c) || (0x30...0x39).contains(c) || c == 0x2E || c == 0x2D }
        return !slug.isEmpty && slug.allSatisfy(slugByte)
            && window.count >= 2 && window.first == 0x77
            && window.dropFirst().allSatisfy { (0x30...0x39).contains($0) }
    }

    /// Nil when a string is too long, the unique name is empty, or
    /// there is no menu bar path (nothing to serve).
    public static func message(set p: Properties) -> Msg? {
        guard !p.uniqueName.isEmpty, !p.menuBarPath.isEmpty else { return nil }
        let strings = [p.appID, p.uniqueName, p.appMenuPath, p.menuBarPath, p.windowPath, p.applicationPath]
        guard strings.allSatisfy({ $0.utf8.count <= stringBytes }) else { return nil }
        var m = Msg()
        m.set("op", "set")
        m.set("window", p.window)
        m.set("pid", UInt64(bitPattern: Int64(p.pid)))
        m.set("app-id", bytes: Array(p.appID.utf8))
        m.set("unique-name", bytes: Array(p.uniqueName.utf8))
        m.set("app-menu", bytes: Array(p.appMenuPath.utf8))
        m.set("menubar", bytes: Array(p.menuBarPath.utf8))
        m.set("window-path", bytes: Array(p.windowPath.utf8))
        m.set("app-path", bytes: Array(p.applicationPath.utf8))
        // Only a kind that isn't GTK's is said, so GTK's messages are as
        // they were.
        if p.kind != .gtk { m.set("kind", bytes: Array(p.kind.rawValue.utf8)) }
        return m
    }

    /// An X11 window as the WindowServer knows it: its own number, the X
    /// window id the client uses, the process the client claims to be
    /// (`_NET_WM_PID`: a claim, never a fact) and its app id.
    public struct X11Window: Equatable, Sendable {
        public var window: UInt64
        public var x11: UInt32
        public var pid: Int32
        public var appID: String
        public init(window: UInt64, x11: UInt32, pid: Int32, appID: String = "") {
            self.window = window; self.x11 = x11; self.pid = pid; self.appID = appID
        }
        /// The MenuWire name its menus are served under, once paired.
        public var address: String { ForeignMenuWire.address(appID: appID, pid: pid, window: window) }
    }

    /// Nil when the app id is too long or the process is nobody's (below 2).
    public static func message(x11 w: X11Window) -> Msg? {
        guard w.appID.utf8.count <= stringBytes, w.pid > 1 else { return nil }
        var m = Msg()
        m.set("op", "x11")
        m.set("window", w.window)
        m.set("x11-window", UInt64(w.x11))
        m.set("pid", UInt64(bitPattern: Int64(w.pid)))
        m.set("app-id", bytes: Array(w.appID.utf8))
        return m
    }

    /// What an `x11` message carries; nil when it isn't one, or a field is out of range or not UTF-8.
    public static func x11Window(_ m: Msg) -> X11Window? {
        guard m.string("op") == "x11", let window = m.uint64("window"), let x = m.uint64("x11-window"),
              let id = UInt32(exactly: x), let pidBits = m.uint64("pid"),
              let pid = Int32(exactly: Int64(bitPattern: pidBits)), pid > 1,
              let appID = text(m, "app-id") else { return nil }
        return X11Window(window: window, x11: id, pid: pid, appID: appID)
    }

    public static func message(clear window: UInt64) -> Msg {
        var m = Msg()
        m.set("op", "clear")
        m.set("window", window)
        return m
    }

    /// What a `set` carries; nil when it isn't one, or a string is too long
    /// or not UTF-8.
    public static func properties(_ m: Msg) -> Properties? {
        guard m.string("op") == "set", let window = m.uint64("window"), let pidBits = m.uint64("pid"),
              let pid = Int32(exactly: Int64(bitPattern: pidBits)),
              let appID = text(m, "app-id"), let unique = text(m, "unique-name"),
              let appMenu = text(m, "app-menu"), let menuBar = text(m, "menubar"),
              let windowPath = text(m, "window-path"), let appPath = text(m, "app-path"),
              !unique.isEmpty, !menuBar.isEmpty else { return nil }
        var kind = Kind.gtk
        if let said = m.bytes("kind") {
            guard let k = Kind(rawValue: String(decoding: said, as: UTF8.self)),
                  Array(k.rawValue.utf8) == said else { return nil }
            kind = k
        }
        return Properties(window: window, pid: pid, appID: appID, uniqueName: unique,
                          appMenuPath: appMenu, menuBarPath: menuBar,
                          windowPath: windowPath, applicationPath: appPath, kind: kind)
    }

    /// The window a `clear` names.
    public static func cleared(_ m: Msg) -> UInt64? {
        m.string("op") == "clear" ? m.uint64("window") : nil
    }

    private static func text(_ m: Msg, _ key: String) -> String? {
        guard let b = m.bytes(key), b.count <= stringBytes else { return nil }
        let s = String(decoding: b, as: UTF8.self)
        return Array(s.utf8) == b ? s : nil
    }
}
