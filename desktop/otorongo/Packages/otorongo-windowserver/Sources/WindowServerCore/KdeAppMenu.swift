// SPDX-License-Identifier: BSD-2-Clause
//
// Qt's menus in Otorongo's menu bar (PHASE4 S7.Q, FOREIGN-APPS §3.3). A Qt
// application with KDE's platform integration says through
// org_kde_kwin_appmenu where a window's dbusmenu is on D-Bus; the
// WindowServer tells dbus-bridge (ForeignMenuWire `set`, kind "dbusmenu"),
// which serves it as a MenuWire service, and gives the window that service's
// name as its menu address, as GtkShell.swift does for GTK. The wire side is
// C (kde_appmenu.c); the policy is here.
//
// - **The global exists only while a menu bar runs.** The interface has no
//   capabilities event, so "no global menu here" can only be said by not
//   offering it, and Qt reads the registry at start: an application started
//   with no bar keeps its menus in its windows, and one started with a bar
//   running exports them. (As with GTK, ADE learnt that people lose their
//   menus when the desktop claims a menu bar it doesn't run.)
// - **The address** is ForeignMenuWire's function of the application id,
//   the client's process and the window number, known before the bridge
//   has made the service. Another address for the same surface wins in this
//   order: otorongo_menu_manager_v1's own, then GTK's, then this.
// - **Withdrawn** (a name or path that isn't a printable ASCII string of at
//   most 255 bytes, empty, or a path that doesn't start with "/", the
//   object released, the surface gone): the bridge is told `clear` once per
//   `set`. A client's bad string is not a protocol error; it costs that
//   window its global menu.

import CWlroots
@_spi(Otorongo) import OtoIPC

#if canImport(Glibc)
import Glibc
#endif

/// What a surface's appmenu object last said, and what the bridge was told.
struct DbusMenuSurface {
    var request: Request?
    var pid: Int32 = 0
    /// The `set` the bridge was last sent, nil after a `clear` or before any.
    var sent: ForeignMenuWire.Properties?

    struct Request: Equatable {
        var service: String
        var path: String
    }
}

extension Compositor {
    /// Make the manager (not yet offered: see `kdeOffer`).
    func makeKdeAppMenu() {
        var hooks = unsafe tw_kde_appmenu_hooks()
        unsafe hooks.ctx = unsafe Unmanaged.passUnretained(self).toOpaque()
        unsafe hooks.address = { ctx, client, surface, service, path in
            guard let ctx = unsafe ctx, let client = unsafe client, let surface = unsafe surface else { return }
            let c = unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue()
            let request = unsafe Compositor.kdeRequest(service: service, path: path)
            unsafe c.kdeProperties(request, pid: Int32(tw_client_process(client)), for: surface)
        }
        unsafe hooks.gone = { ctx, surface in
            guard let ctx = unsafe ctx, let surface = unsafe surface else { return }
            unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue().kdeSurfaceGone(surface)
        }
        unsafe kdeAppMenu = unsafe withUnsafePointer(to: &hooks) { unsafe tw_kde_appmenu_create(session.display, $0) }
        if unsafe kdeAppMenu == nil { ServerLog.say("org_kde_kwin_appmenu_manager: could not be made") }
        kdeOffer()
    }

    /// Offer the manager exactly while a menu bar runs.
    func kdeOffer() {
        _ = unsafe tw_kde_appmenu_set_offered(kdeAppMenu, gtkCapabilities != 0)
    }

    /// Whether the manager is a global now (a witness for the tests).
    package var kdeAppMenuOffered: Bool { unsafe tw_kde_appmenu_is_offered(kdeAppMenu) }

    // MARK: - The strings, as bytes

    /// The two strings, checked; nil when the window has no menus to show.
    static func kdeRequest(service: UnsafePointer<CChar>?, path: UnsafePointer<CChar>?) -> DbusMenuSurface.Request? {
        guard let s = unsafe kdeString(service), let p = unsafe kdeString(path),
              !s.isEmpty, p.hasPrefix("/") else { return nil }
        return DbusMenuSurface.Request(service: s, path: p)
    }

    /// nil for a string that is too long or not printable ASCII (D-Bus names
    /// and object paths are). Read as bytes, at most one past the limit.
    private static func kdeString(_ p: UnsafePointer<CChar>?) -> String? {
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

    func kdeProperties(_ request: DbusMenuSurface.Request?, pid: Int32, for surface: UnsafeMutablePointer<wlr_surface>) {
        let key = OpaquePointer(surface)
        var m = unsafe kdeMenus[key] ?? DbusMenuSurface()
        m.request = request
        m.pid = pid
        unsafe kdeMenus[key] = m
        unsafe kdeApply(surface)
    }

    /// The surface's appmenu object has gone, or the surface itself.
    func kdeSurfaceGone(_ surface: UnsafeMutablePointer<wlr_surface>) {
        guard let m = unsafe kdeMenus.removeValue(forKey: OpaquePointer(surface)) else { return }
        guard let sent = m.sent else { return }
        toBridge(ForeignMenuWire.message(clear: sent.window))
        focusChanged()
    }

    /// A toplevel was made or destroyed: a surface's window number is its.
    func kdeToplevelChanged(_ t: Toplevel) {
        guard unsafe kdeMenus[OpaquePointer(t.surface)] != nil else { return }
        unsafe kdeApply(t.surface)
    }

    private func kdeApply(_ surface: UnsafeMutablePointer<wlr_surface>) {
        let key = OpaquePointer(surface)
        guard var m = unsafe kdeMenus[key] else { return }
        let t = toplevels.first { unsafe $0.surface == surface }
        var wanted: ForeignMenuWire.Properties?
        if let r = m.request, let t {
            let p = ForeignMenuWire.Properties(
                window: UInt64(t.id), pid: m.pid, appID: Self.sentAppID(t.appID ?? ""),
                uniqueName: r.service, menuBarPath: r.path, kind: .dbusmenu)
            if ForeignMenuWire.message(set: p) != nil, Bootstrap.isValid(p.address) { wanted = p }
        }
        guard wanted != m.sent else { return }
        if let sent = m.sent, wanted?.window != sent.window {
            toBridge(ForeignMenuWire.message(clear: sent.window))
        }
        if let wanted, let message = ForeignMenuWire.message(set: wanted) { toBridge(message) }
        let addressChanged = wanted?.address != m.sent?.address
        m.sent = wanted
        unsafe kdeMenus[key] = m
        if addressChanged { focusChanged() }
    }

    /// The address the surface's Qt menus are served under, or "".
    func kdeMenuAddress(of surface: UnsafeMutablePointer<wlr_surface>) -> String {
        unsafe kdeMenus[OpaquePointer(surface)]?.sent?.address ?? ""
    }

    /// Surfaces whose Qt menus the bridge was told of (a witness for the
    /// tests).
    package var kdeMenuCount: Int { unsafe kdeMenus.values.filter { $0.sent != nil }.count }

    /// org_kde_kwin_appmenu objects that speak for a surface (a witness for
    /// the tests).
    package var kdeObjectCount: Int { unsafe Int(tw_kde_appmenu_object_count(kdeAppMenu)) }
}
