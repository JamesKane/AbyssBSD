// SPDX-License-Identifier: BSD-2-Clause
//
// GTK's menus in Otorongo's menu bar (PHASE4 S6.2, FOREIGN-APPS §2). A GTK
// window says through gtk_shell1 where it exports its menus on D-Bus; the
// WindowServer tells dbus-bridge (ForeignMenuWire), which serves them as a
// MenuWire service, and gives the window that service's name as its menu
// address, so the menu bar hears it in otorongo_shell_v1.focused as it would
// an Otorongo application's. The wire side is C (gtk_shell.c); the policy is
// here; the sending is BridgeSender's.
//
// - **Capabilities.** GTK hides a menu bar the desktop says it shows. So
//   the desktop says so only while a menu bar is running (ADE learnt this
//   the hard way: without one, people lose their menus), and says it again
//   when the bar comes or goes; GTK follows a later event. Only
//   global_menu_bar is offered: ForeignMenuWire carries no window with an
//   application menu and no menu bar, so offering global_app_menu would
//   hide such a menu where nothing serves it.
// - **The address** is ForeignMenuWire's function of the window's
//   application id, its client's process and its window number (Toplevel's
//   id), so it is known before the bridge has made the service. An address
//   set through otorongo_menu_manager_v1 for the same surface wins.
//   Unlike that one, it is the window's alone: it never stands for the
//   application when the window has gone (appMemory).
// - **Withdrawn** (all null, no menu bar path or unique name, a string that
//   isn't a printable ASCII name of at most 255 bytes): the window has no
//   menus the desktop shows; the bridge is told `clear`. A client's bad
//   string is not a protocol error: it costs that window its global menus,
//   and GTK then keeps them in the window.

import CWlroots
@_spi(Otorongo) import OtoIPC

#if canImport(Glibc)
import Glibc
#endif

/// What a gtk_surface1 last said of its surface, and what the bridge was told.
struct GtkMenus {
    /// The client's strings, checked; nil when withdrawn.
    var request: Request?
    var pid: Int32 = 0
    /// The `set` the bridge was last sent, nil after a `clear` or before any.
    var sent: ForeignMenuWire.Properties?

    struct Request: Equatable {
        var applicationID: String
        var appMenuPath: String
        var menuBarPath: String
        var windowPath: String
        var applicationPath: String
        var uniqueName: String
    }
}

extension Compositor {
    /// gtk_shell1's capability bit for the menu bar (GTK's value).
    static let gtkGlobalMenuBar: UInt32 = 2

    /// Offer gtk_shell1 to every client.
    func makeGtkShell() {
        var hooks = unsafe tw_gtk_shell_hooks()
        unsafe hooks.ctx = unsafe Unmanaged.passUnretained(self).toOpaque()
        unsafe hooks.capabilities = { ctx in
            guard let ctx = unsafe ctx else { return 0 }
            let c = unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue()
            return c.gtkCapabilities
        }
        unsafe hooks.properties = { ctx, client, surface, strings in
            guard let ctx = unsafe ctx, let client = unsafe client, let surface = unsafe surface,
                  let strings = unsafe strings else { return }
            let c = unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue()
            let request = unsafe Compositor.gtkRequest(strings)
            unsafe c.gtkProperties(request, pid: Int32(tw_client_process(client)), for: surface)
        }
        unsafe hooks.gone = { ctx, surface in
            guard let ctx = unsafe ctx, let surface = unsafe surface else { return }
            unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue().gtkSurfaceGone(surface)
        }
        unsafe gtkShell = unsafe withUnsafePointer(to: &hooks) { unsafe tw_gtk_shell_create(session.display, $0) }
        if unsafe gtkShell == nil { ServerLog.say("gtk_shell1: could not create the global") }
    }

    /// What gtk_shell1 says now: the menu bar's bit while one runs.
    var gtkCapabilities: UInt32 {
        guard let p = unsafe privileged, unsafe tw_shell_has_menu_bar(p) else { return 0 }
        return Self.gtkGlobalMenuBar
    }

    /// A menu bar came or went: tell every gtk_shell1 bound, once per change.
    func menuBarChanged() {
        kdeOffer()
        let now = gtkCapabilities
        guard now != gtkCapabilitiesTold else { return }
        gtkCapabilitiesTold = now
        unsafe tw_gtk_shell_send_capabilities(gtkShell, now)
    }

    // MARK: - The strings, as bytes

    /// The six strings of set_dbus_properties, checked; nil when the window
    /// has no menus to show (see the top of this file).
    static func gtkRequest(_ strings: UnsafePointer<UnsafePointer<CChar>?>) -> GtkMenus.Request? {
        var out: [String] = []
        for i in 0..<Int(TW_GTK_PROPERTIES) {
            guard let s = unsafe gtkString(strings[i]) else { return nil }
            out.append(s)
        }
        let r = GtkMenus.Request(
            applicationID: out[Int(TW_GTK_APPLICATION_ID.rawValue)],
            appMenuPath: out[Int(TW_GTK_APP_MENU_PATH.rawValue)],
            menuBarPath: out[Int(TW_GTK_MENUBAR_PATH.rawValue)],
            windowPath: out[Int(TW_GTK_WINDOW_OBJECT_PATH.rawValue)],
            applicationPath: out[Int(TW_GTK_APPLICATION_OBJECT_PATH.rawValue)],
            uniqueName: out[Int(TW_GTK_UNIQUE_BUS_NAME.rawValue)])
        guard !r.menuBarPath.isEmpty, !r.uniqueName.isEmpty else { return nil }
        return r
    }

    /// "" for a null; nil for a string that is too long or not printable
    /// ASCII (D-Bus names and object paths are). Read as bytes, at most one
    /// past the limit.
    private static func gtkString(_ p: UnsafePointer<CChar>?) -> String? {
        guard let p = unsafe p else { return "" }
        var bytes: [UInt8] = []
        var i = 0
        while true {
            let b = unsafe UInt8(bitPattern: p[i])
            if b == 0 { break }
            guard b > 0x20, b < 0x7F, bytes.count < ForeignMenuWire.stringBytes else { return nil }
            bytes.append(b)
            i += 1
        }
        return String(decoding: bytes, as: UTF8.self)
    }

    // MARK: - Per surface

    func gtkProperties(_ request: GtkMenus.Request?, pid: Int32, for surface: UnsafeMutablePointer<wlr_surface>) {
        let key = OpaquePointer(surface)
        var m = unsafe gtkMenus[key] ?? GtkMenus()
        m.request = request
        m.pid = pid
        unsafe gtkMenus[key] = m
        unsafe gtkApply(surface)
    }

    /// The surface's gtk_surface1 has gone, or the surface itself.
    func gtkSurfaceGone(_ surface: UnsafeMutablePointer<wlr_surface>) {
        guard let m = unsafe gtkMenus.removeValue(forKey: OpaquePointer(surface)) else { return }
        guard let sent = m.sent else { return }
        toBridge(ForeignMenuWire.message(clear: sent.window))
        focusChanged()
    }

    /// A toplevel was made or destroyed: a surface's window number is its.
    func gtkToplevelChanged(_ t: Toplevel) {
        kdeToplevelChanged(t)
        guard unsafe gtkMenus[OpaquePointer(t.surface)] != nil else { return }
        unsafe gtkApply(t.surface)
    }

    /// Bring the bridge and the address in line with what the surface said
    /// and the window it is now.
    private func gtkApply(_ surface: UnsafeMutablePointer<wlr_surface>) {
        let key = OpaquePointer(surface)
        guard var m = unsafe gtkMenus[key] else { return }
        let t = toplevels.first { unsafe $0.surface == surface }
        var wanted: ForeignMenuWire.Properties?
        if let r = m.request, let t {
            let p = ForeignMenuWire.Properties(
                window: UInt64(t.id), pid: m.pid,
                appID: r.applicationID.isEmpty ? Self.sentAppID(t.appID ?? "") : r.applicationID,
                uniqueName: r.uniqueName, appMenuPath: r.appMenuPath, menuBarPath: r.menuBarPath,
                windowPath: r.windowPath, applicationPath: r.applicationPath)
            if ForeignMenuWire.message(set: p) != nil, Bootstrap.isValid(p.address) { wanted = p }
        }
        guard wanted != m.sent else { return }
        if let sent = m.sent, wanted?.window != sent.window {
            toBridge(ForeignMenuWire.message(clear: sent.window))
        }
        if let wanted, let message = ForeignMenuWire.message(set: wanted) { toBridge(message) }
        let addressChanged = wanted?.address != m.sent?.address
        m.sent = wanted
        unsafe gtkMenus[key] = m
        if addressChanged { focusChanged() }
    }

    /// The address the surface's GTK menus are served under, or "".
    func gtkMenuAddress(of surface: UnsafeMutablePointer<wlr_surface>) -> String {
        unsafe gtkMenus[OpaquePointer(surface)]?.sent?.address ?? ""
    }

    /// Surfaces whose GTK menus the bridge was told of (a witness for the
    /// tests).
    package var gtkMenuCount: Int { unsafe gtkMenus.values.filter { $0.sent != nil }.count }

    /// gtk_surface1 objects that speak for a surface (a witness for the
    /// tests).
    package var gtkSurfaceCount: Int { unsafe gtkShell.map { unsafe Int(tw_gtk_surface_count($0)) } ?? 0 }

    // MARK: - To the bridge

    /// Tell dbus-bridge `message`: through the tests' sink when there is
    /// one, else the sender, made the first time.
    func toBridge(_ message: Msg) {
        if let sink = bridgeSink { return sink(message) }
        if bridgeSender == nil { bridgeSender = BridgeSender() }
        bridgeSender?.post(message)
    }
}
