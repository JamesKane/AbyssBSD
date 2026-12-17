// SPDX-License-Identifier: BSD-2-Clause
//
// Applications, and what the shell may do with them (PHASE2 P2.8,
// otorongo-shell-v1). Jaguar layers, hides and quits whole applications, so
// the WindowServer groups windows into applications: the windows of one
// Wayland connection, joined by those of another connection activated with
// a token the first one asked for, when the token carries the window's app
// id (a launcher's child, a browser's second process). Numbers are not
// reused while the WindowServer runs; 0 is no application.
//
// The privileged socket and the shell protocol's wire side are C
// (privileged.c); the policy is here.

import CWlroots

#if canImport(Glibc)
import Glibc
#endif

extension Compositor {
    // MARK: - Applications

    /// The application number for windows of `client`.
    func applicationNumber(for client: OpaquePointer?) -> UInt32 {
        guard let client = unsafe client else { return 0 }
        if let n = unsafe appNumbers[client] { return n }
        lastAppNumber &+= 1
        unsafe appNumbers[client] = lastAppNumber
        unsafe appClientListeners[client] = unsafe tw_listen_client_destroy(client, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue().clientGone(OpaquePointer(data))
        }, unsafe Unmanaged.passUnretained(self).toOpaque())
        return lastAppNumber
    }

    /// `client`'s windows join `app` (activation by a token another
    /// application asked for).
    func join(client: OpaquePointer?, to app: UInt32) {
        guard let client = unsafe client, app != 0, unsafe appNumbers[client] != app else { return }
        let was = unsafe appNumbers.updateValue(app, forKey: client)
        let wasHidden = was.map(hiddenApps.contains) ?? false
        if let was { forgetIfUnused(app: was) }
        if hiddenApps.contains(app) != wasHidden { unsafe tellHidden(client) }
        for t in toplevels where unsafe t.client == client {
            t.app = app
            t.hidden = hiddenApps.contains(app)
            if t.mapped { remember(t) }
        }
        applicationsJoined += 1
        listingChanged()
    }

    /// A client disconnected: its number goes, so that a later client in
    /// the same memory inherits nothing, and an application with no client
    /// left leaves the front.
    private func clientGone(_ client: OpaquePointer) {
        unsafe tw_listener_free(appClientListeners.removeValue(forKey: client))
        unsafe toldActive.remove(client)
        guard let app = unsafe appNumbers.removeValue(forKey: client) else { return }
        forgetIfUnused(app: app)
        listingChanged()
    }

    private func forgetIfUnused(app: UInt32) {
        guard unsafe !appNumbers.values.contains(app) else { return }
        hiddenApps.remove(app)
        appMemory[app] = nil
        if behindShell == app {
            behindShell = 0
            focusChanged()
        }
        if windowlessFront == app {
            windowlessFront = 0
            seat?.focusTopmost()
        }
    }

    /// Keep what `t` says of its application. An address is only replaced
    /// by another: it outlives the surface that gave it.
    func remember(_ t: Toplevel) {
        guard unsafe appNumbers.values.contains(t.app) else { return }
        var m = unsafe appMemory[t.app] ?? ("", "", processOfClient(t.client))
        if let id = t.appID, !id.isEmpty { m.appID = id }
        // Only an address the application gave: a GTK window's is its own.
        let address = unsafe explicitMenuAddress(of: t.surface)
        if !address.isEmpty { m.menuAddress = address }
        if appMemory[t.app].map({ $0 != m }) ?? true { listingChanged() }
        appMemory[t.app] = m
    }

    // A title or an app id is a client's own word, of any length it can
    // send. A message over libwayland's limit (4096 bytes) would end the
    // connection of whoever is told, so what is passed on is cut.
    static let sentAppIDBytes = 255
    static let sentTitleBytes = 1024

    static func sentAppID(_ appID: String) -> String { cut(appID, to: sentAppIDBytes) }

    /// `text`'s first `limit` bytes, ending between characters.
    static func cut(_ text: String, to limit: Int) -> String {
        let bytes = text.utf8
        guard bytes.count > limit else { return text }
        var end = bytes.index(bytes.startIndex, offsetBy: limit)
        // A continuation byte is 10xxxxxx: back up to where its character starts.
        while end > bytes.startIndex, bytes[end] & 0xC0 == 0x80 { bytes.formIndex(before: &end) }
        return String(decoding: bytes[..<end], as: UTF8.self)
    }

    private func processOfClient(_ client: OpaquePointer?) -> Int32 {
        unsafe client.map { unsafe Int32(tw_client_process($0)) } ?? 0
    }

    /// Whether an application stays in front with no window on screen: only
    /// one still connected that has menus for the menu bar to show.
    func staysInFront(app: UInt32) -> Bool {
        !hiddenApps.contains(app) && !(appMemory[app]?.menuAddress ?? "").isEmpty
    }

    /// Every application with a mapped window, front to back by its
    /// frontmost window.
    package var applicationNumbers: [UInt32] {
        var out: [UInt32] = []
        for t in toplevels.reversed() where t.mapped && !out.contains(t.app) { out.append(t.app) }
        return out
    }

    /// Clients that have an application number (a witness for the tests).
    package var knownClients: Int { unsafe appNumbers.count }

    package func windows(ofApp app: UInt32) -> [Toplevel] { toplevels.filter { $0.app == app } }

    /// The application in front: the active window's, or one with no window
    /// on screen. Never the shell's own: its windows (the menu bar's About
    /// panel) have the keyboard in front of whichever application was in
    /// front (PHASE4 S2.5, proposed).
    package var frontApplication: UInt32 {
        guard let active = seat?.focused else { return windowlessFront }
        return isShellWindow(active) ? appBehindShell() : active.app
    }

    /// Whether `t` is a window of a shell process.
    func isShellWindow(_ t: Toplevel) -> Bool {
        guard let privileged = unsafe privileged, let client = unsafe t.client else { return false }
        return unsafe tw_client_is_privileged(privileged, client)
    }

    /// The application an active shell window is in front of: the one it came
    /// up over while that has a window or may stay without, else that of the
    /// next window down.
    func appBehindShell() -> UInt32 {
        if behindShell != 0,
           toplevels.contains(where: { $0.app == behindShell && $0.visible }) || staysInFront(app: behindShell) {
            return behindShell
        }
        return toplevels.last(where: { $0.visible && !isShellWindow($0) })?.app ?? 0
    }

    private var frontAppID: String {
        let app = frontApplication
        if let active = seat?.focused, active.app == app { return active.appID ?? "" }
        return toplevels.last(where: { $0.app == app && $0.visible })?.appID ?? appMemory[app]?.appID ?? ""
    }

    /// Whether xdg-activation may bring `t` forward (PHASE4 S3.0,
    /// **Proposed**): an application can't put itself in front of another
    /// just by asking. It may when its application is in front, or nothing
    /// is; when the token was asked for by the application in front or by a
    /// shell process (which may hand it to another); or when the token names
    /// an input event the asker was sent, which wlroots has checked. Asked
    /// before the token's joining of applications, which would make any
    /// asker's application the target's.
    ///
    /// Open: such an event need not be recent.
    func mayActivate(_ t: Toplevel, with token: UnsafeMutablePointer<wlr_xdg_activation_token_v1>?) -> Bool {
        let front = frontApplication
        if front == 0 || t.app == front { return true }
        guard let token = unsafe token else { return false }
        if unsafe token.pointee.seat != nil { return true }
        guard let surface = unsafe token.pointee.surface?.pointee.resource,
              let asker = unsafe wl_resource_get_client(surface) else { return false }
        if let privileged = unsafe privileged, unsafe tw_client_is_privileged(privileged, asker) { return true }
        return unsafe appNumbers[asker] == front
    }

    /// Bring an application forward: shown if hidden, all its windows up,
    /// its frontmost focused.
    package func activate(app: UInt32) {
        if hiddenApps.contains(app) { setHidden(app: app, false) }
        guard let front = toplevels.last(where: { $0.app == app && $0.visible })
                ?? toplevels.last(where: { $0.app == app && $0.mapped }) else {
            if unsafe appNumbers.values.contains(app), staysInFront(app: app) { seat?.bringForwardWithNoWindow(app: app) }
            return
        }
        for w in toplevels where w.app == app && w.minimized && w.mapped { setMinimized(w, false) }
        raiseApplication(of: front)
        seat?.focus(front)
    }

    /// One window forward, as the Window menu does.
    package func activate(window t: Toplevel) {
        if hiddenApps.contains(t.app) { setHidden(app: t.app, false) }
        if t.minimized { setMinimized(t, false) }
        raise(t)
        seat?.focus(t)
    }

    /// ⌘-H: every window of the application leaves the screen; the next
    /// application in front gets the keyboard.
    package func setHidden(app: UInt32, _ on: Bool) {
        guard app != 0, hiddenApps.contains(app) != on else { return }
        if on { hiddenApps.insert(app) } else { hiddenApps.remove(app) }
        for t in toplevels where t.app == app {
            t.hidden = on
            if t.mapped { relayout(t) }
        }
        if on, frontApplication == app { seat?.focusTopmost() }
        for unsafe (client, n) in unsafe appNumbers where n == app { unsafe tellHidden(client) }
        listingChanged()
        idle?.refresh()
    }

    package func hideOthers(than app: UInt32) {
        // Not the shell's: a panel of the menu bar's is not an application.
        for a in applicationNumbers where a != app && !windows(ofApp: a).contains(where: isShellWindow) {
            setHidden(app: a, true)
        }
    }

    package func showAll() {
        for a in hiddenApps { setHidden(app: a, false) }
        // With everything hidden there was nothing in front.
        if frontApplication == 0 { seat?.focusTopmost() }
    }

    /// Force Quit: every process behind the application's windows is
    /// killed. Only ever asked for by the shell (the person chose).
    @discardableResult
    package func forceQuit(app: UInt32) -> Int {
        var pids: [Int32] = []
        for t in toplevels where t.app == app {
            if let pid = t.processToKill, !pids.contains(pid) { pids.append(pid) }
        }
        for pid in pids { kill(pid, SIGKILL) }
        forceQuits += pids.count
        ServerLog.say("force quit: application \(app), \(pids.count) process(es)")
        return pids.count
    }

    // MARK: - What an application asks about itself (otorongo-application-v1)

    /// Offer otorongo_application_v1 to every client.
    func makeApplications() {
        var hooks = unsafe tw_application_hooks()
        unsafe hooks.ctx = unsafe Unmanaged.passUnretained(self).toOpaque()
        // Asked as the global is bound, first: an application is one from
        // then, whether or not it ever has a window.
        unsafe hooks.is_hidden = { ctx, client in
            guard let ctx = unsafe ctx, let client = unsafe client else { return false }
            let c = unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue()
            _ = unsafe c.applicationNumber(for: client)
            return unsafe c.isHidden(client)
        }
        unsafe hooks.set_menu_address = { ctx, client, address in
            guard let ctx = unsafe ctx, let client = unsafe client, let address = unsafe address else { return }
            unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue()
                .client(client, saysItsMenusAreAt: String(cString: address))
        }
        unsafe hooks.activate = { ctx, client in
            guard let ctx = unsafe ctx, let client = unsafe client else { return }
            unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue().asksToBeInFront(client)
        }
        unsafe hooks.hide = { ctx, client in
            guard let ctx = unsafe ctx, let client = unsafe client else { return }
            unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue().client(client, asksHidden: true)
        }
        unsafe hooks.unhide = { ctx, client, activate in
            guard let ctx = unsafe ctx, let client = unsafe client else { return }
            unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue()
                .client(client, asksHidden: false, activate: activate)
        }
        unsafe hooks.is_active = { ctx, client in
            guard let ctx = unsafe ctx, let client = unsafe client else { return false }
            let c = unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue()
            let active = unsafe c.isActive(client)
            // What it is told now is what a change is measured from.
            if active { unsafe c.toldActive.insert(client) } else { unsafe c.toldActive.remove(client) }
            return active
        }
        // Both reach other applications: only the one in front may.
        unsafe hooks.hide_others = { ctx, client in
            guard let ctx = unsafe ctx, let client = unsafe client else { return }
            let c = unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue()
            if unsafe c.isActive(client) { c.hideOthers(than: c.frontApplication) }
        }
        unsafe hooks.unhide_all = { ctx, client in
            guard let ctx = unsafe ctx, let client = unsafe client else { return }
            let c = unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue()
            if unsafe c.isActive(client) { c.showAll() }
        }
        unsafe applicationRequests = unsafe withUnsafePointer(to: &hooks) { unsafe tw_applications_create(session.display, $0) }
        if unsafe applicationRequests == nil { ServerLog.say("otorongo_application_v1: could not create the global") }
    }

    /// The application's own word on where its menus are, which stands
    /// with no window.
    private func client(_ client: OpaquePointer, saysItsMenusAreAt address: String) {
        let app = unsafe applicationNumber(for: client)
        var memory = unsafe appMemory[app] ?? ("", "", processOfClient(client))
        guard memory.menuAddress != address else { return }
        memory.menuAddress = address
        appMemory[app] = memory
        listingChanged()
        // One in front only for its menus leaves with them.
        if address.isEmpty, windowlessFront == app { seat?.focusTopmost() }
        focusChanged()
    }

    /// An application asks to be in front: only into an empty place.
    private func asksToBeInFront(_ client: OpaquePointer) {
        guard frontApplication == 0, let app = unsafe appNumbers[client] else { return }
        activate(app: app)
    }

    private func isActive(_ client: OpaquePointer) -> Bool {
        let front = frontApplication
        return unsafe front != 0 && appNumbers[client] == front
    }

    /// Tell each application whose being in front has changed.
    private func tellActive() {
        for unsafe client in unsafe appNumbers.keys {
            let active = unsafe isActive(client)
            guard unsafe active != toldActive.contains(client) else { continue }
            if active { unsafe toldActive.insert(client) } else { unsafe toldActive.remove(client) }
            unsafe tw_applications_send_active(applicationRequests, client, active)
        }
    }

    private func isHidden(_ client: OpaquePointer) -> Bool {
        unsafe appNumbers[client].map(hiddenApps.contains) ?? false
    }

    private func tellHidden(_ client: OpaquePointer) {
        unsafe tw_applications_send_hidden(applicationRequests, client, isHidden(client))
    }

    /// `client` hides its own application, or shows it again. It is always
    /// answered: setHidden tells it of a change, and this of none.
    private func client(_ client: OpaquePointer, asksHidden hide: Bool, activate: Bool = false) {
        let app = unsafe applicationNumber(for: client)
        guard hiddenApps.contains(app) != hide else { return unsafe tellHidden(client) }
        setHidden(app: app, hide)
        // Forward, but with its minimised windows left where they are.
        if !hide, activate, let front = toplevels.last(where: { $0.app == app && $0.visible }) {
            raiseApplication(of: front)
            seat?.focus(front)
        }
    }

    // MARK: - The shell protocol

    /// Create the privileged side: the filter, otorongo_shell_v1, and the
    /// socket when one is named.
    func makePrivileged(socket path: String?) throws(CompositorError) {
        var hooks = unsafe tw_shell_hooks()
        unsafe hooks.ctx = unsafe Unmanaged.passUnretained(self).toOpaque()
        unsafe hooks.bound = { ctx, shell in
            guard let ctx = unsafe ctx, let shell = unsafe shell else { return }
            let c = unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue()
            let app = c.frontApplication
            unsafe tw_shell_send_focused(shell, app, Compositor.sentAppID(c.frontAppID), c.frontMenuAddress)
        }
        unsafe hooks.list = { ctx, shell in
            guard let ctx = unsafe ctx, let shell = unsafe shell else { return }
            unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue().answerList(shell)
        }
        unsafe hooks.menu_bar_changed = { ctx in
            guard let ctx = unsafe ctx else { return }
            unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue().menuBarChanged()
        }
        unsafe hooks.watch = { ctx, shell in
            guard let ctx = unsafe ctx, let shell = unsafe shell else { return }
            unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue().pushList(shell)
        }
        unsafe hooks.activate_app = { ctx, app in
            guard let ctx = unsafe ctx else { return }
            unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue().activate(app: app)
        }
        unsafe hooks.activate_app_keeping_desktop = { ctx, asker, app in
            guard let ctx = unsafe ctx else { return }
            let compositor = unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue()
            // The Finder, coming forward for a press on its desktop. The
            // keyboard never passes through the window: it hears of it on
            // another connection than the desktop does, in no certain order.
            unsafe compositor.seat?.keeping(compositor.seat?.desktopKeyboard(of: asker)) {
                compositor.activate(app: app)
            }
        }
        unsafe hooks.set_minimize_effect = { ctx, effect in
            guard let ctx = unsafe ctx else { return }
            let compositor = unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue()
            // 0 scale, 1 genie; anything else leaves the setting as it is.
            switch effect {
            case 0: compositor.effectSettings.style = .scale
            case 1: compositor.effectSettings.style = .genie
            default: return
            }
            ServerLog.say("minimise effect: \(compositor.effectSettings.style.rawValue)")
        }
        unsafe hooks.hide_app = { ctx, app in
            guard let ctx = unsafe ctx else { return }
            unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue().setHidden(app: app, true)
        }
        unsafe hooks.hide_others = { ctx, app in
            guard let ctx = unsafe ctx else { return }
            unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue().hideOthers(than: app)
        }
        unsafe hooks.show_all = { ctx in
            guard let ctx = unsafe ctx else { return }
            unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue().showAll()
        }
        unsafe hooks.activate_window = { ctx, id in
            guard let ctx = unsafe ctx else { return }
            let c = unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue()
            if let t = c.toplevels.first(where: { $0.id == id && $0.mapped }) { c.activate(window: t) }
        }
        unsafe hooks.force_quit = { ctx, app in
            guard let ctx = unsafe ctx else { return }
            unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue().forceQuit(app: app)
        }
        guard let p = unsafe withUnsafePointer(to: &hooks, { unsafe tw_privileged_create(session.display, $0) }) else {
            throw .noGlobal("otorongo_shell_v1")
        }
        unsafe privileged = unsafe p
        if let path {
            let r = unsafe path.withCString { unsafe tw_privileged_socket_add(p, $0) }
            guard r == 0 else { throw .socket(unsafe "\(path) (\(String(cString: strerror(-r))))") }
            privilegedSocketPath = path
        }
    }

    /// Offer `global` only on the privileged socket.
    func privilegedOnly(_ global: OpaquePointer?) {
        guard let p = unsafe privileged, let global = unsafe global else { return }
        _ = unsafe tw_privileged_add_global(p, global)
    }

    private func sendApplications(to shell: UnsafeMutablePointer<wl_resource>, shellsOwn: Bool = true) {
        for app in applicationNumbers {
            let wins = windows(ofApp: app).filter(\.mapped)
            guard let first = wins.first, shellsOwn || !isShellWindow(first) else { continue }
            let pid = first.reportedPID
            unsafe tw_shell_send_application(shell, app, Self.sentAppID(first.appID ?? ""), pid > 0 ? pid : 0, hiddenApps.contains(app))
            for t in wins {
                unsafe tw_shell_send_window(shell, app, t.id, Self.cut(t.title ?? "", to: Self.sentTitleBytes), t.minimized)
            }
        }
    }

    private func answerList(_ shell: UnsafeMutablePointer<wl_resource>) {
        unsafe sendApplications(to: shell)
        unsafe tw_shell_send_done(shell)
    }

    /// The pushed listing (`watch`): `list`'s without the shell processes,
    /// whose windows (the menu bar's About panel) are no application's, then
    /// the applications with no window that have menus, which are still
    /// running. (A Finder that is a shell process will have to be let in:
    /// S5.)
    private func pushList(_ shell: UnsafeMutablePointer<wl_resource>) {
        unsafe sendApplications(to: shell, shellsOwn: false)
        let shown = Set(applicationNumbers)
        for (app, memory) in appMemory.sorted(by: { $0.key < $1.key })
        where !shown.contains(app) && !memory.menuAddress.isEmpty {
            guard let client = unsafe appNumbers.first(where: { unsafe $0.value == app })?.key,
                  unsafe !(privileged.map { unsafe tw_client_is_privileged($0, client) } ?? false) else { continue }
            unsafe tw_shell_send_application(shell, app, Self.sentAppID(memory.appID), Int32(tw_client_process(client)),
                                      hiddenApps.contains(app))
        }
        unsafe tw_shell_send_changed(shell)
    }

    /// The applications or their windows may have changed. Watching shells
    /// are sent the listing once everything already received has been
    /// handled, so that changes made together are sent as one.
    func listingChanged() {
        workspaceChanged()
        guard unsafe listingSource == nil, let p = unsafe privileged, unsafe tw_shell_each_watcher(p, nil, nil) > 0 else { return }
        unsafe listingSource = unsafe wl_event_loop_add_idle(wl_display_get_event_loop(session.display), { data in
            guard let data = unsafe data else { return }
            unsafe Unmanaged<Compositor>.fromOpaque(data).takeUnretainedValue().pushListing()
        }, unsafe Unmanaged.passUnretained(self).toOpaque())
    }

    private func pushListing() {
        unsafe listingSource = nil          // an idle source goes once it has run
        guard let p = unsafe privileged else { return }
        _ = unsafe tw_shell_each_watcher(p, { ctx, shell in
            guard let ctx = unsafe ctx, let shell = unsafe shell else { return }
            unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue().pushList(shell)
        }, unsafe Unmanaged.passUnretained(self).toOpaque())
        listingsPushed += 1
    }

    /// Focus moved: tell the shell when the application in front changed.
    func focusChanged() {
        workspaceChanged()
        let app = frontApplication
        if let t = seat?.focused { updateForeign(t) }
        for t in toplevels where t.foreignHandle != nil && t !== seat?.focused { updateForeign(t) }
        tellActive()
        let address = frontMenuAddress
        guard app != lastToldFront || address != lastToldAddress, let p = unsafe privileged else { return }
        lastToldFront = app
        lastToldAddress = address
        unsafe tw_shell_send_focused_all(p, app, Self.sentAppID(frontAppID), address)
    }

    // MARK: - Menu addresses (otorongo-menu-v1, PHASE3 P3.7)

    /// Offer otorongo_menu_manager_v1 to every client. When an address
    /// changes, the shell hears it if it is the front application's.
    func makeMenus() {
        unsafe menus = unsafe tw_menus_create(session.display, Unmanaged.passUnretained(self).toOpaque()) { ctx, surface in
            guard let ctx = unsafe ctx else { return }
            let c = unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue()
            if let t = c.toplevels.first(where: { unsafe $0.surface == surface }) { c.remember(t) }
            c.focusChanged()
        }
        if unsafe menus == nil { ServerLog.say("otorongo_menu_manager_v1: could not create the global") }
    }

    /// The menu address of `surface`, or "": the one it set through
    /// otorongo_menu_manager_v1, else its GTK menus' (GtkShell.swift).
    package func menuAddress(of surface: UnsafeMutablePointer<wlr_surface>) -> String {
        let own = unsafe explicitMenuAddress(of: surface)
        if !own.isEmpty { return own }
        let gtk = unsafe gtkMenuAddress(of: surface)
        if !gtk.isEmpty { return gtk }
        let kde = unsafe kdeMenuAddress(of: surface)
        return kde.isEmpty ? unsafe x11MenuAddress(of: surface) : kde
    }

    /// The address `surface` set through otorongo_menu_manager_v1, or "".
    func explicitMenuAddress(of surface: UnsafeMutablePointer<wlr_surface>) -> String {
        guard let menus = unsafe menus, let a = unsafe tw_menu_address(menus, surface) else { return "" }
        return unsafe String(cString: a)
    }

    /// Where the front application's menus live: its active window's
    /// address, else that of its frontmost window that has one. Menus are
    /// the application's (Jaguar), so any of its windows may say.
    package var frontMenuAddress: String {
        let app = frontApplication
        guard app != 0 else { return "" }
        let active = seat?.focused.flatMap { $0.app == app ? $0 : nil }
        if let active {
            let own = unsafe menuAddress(of: active.surface)
            if !own.isEmpty { return own }
        }
        for t in toplevels.reversed() where t.app == app && t.mapped {
            let a = unsafe menuAddress(of: t.surface)
            if !a.isEmpty { return a }
        }
        // With no window active, what the application last said.
        return active == nil ? appMemory[app]?.menuAddress ?? "" : ""
    }

    /// Surfaces that have a menu address now (a witness for the tests).
    package var menuAddressCount: Int { unsafe menus.map { unsafe Int(tw_menu_record_count($0)) } ?? 0 }

    /// Wire the seat's keys to the shell: ⌥⌘-Esc asks it for the Force Quit
    /// window; ⌘-Tab asks it for the switcher (or cycles here when no shell
    /// listens).
    func wireSeat(_ s: Seat) {
        unsafe s.onForceQuit = { [unowned self] _ in
            guard let p = unsafe privileged, unsafe tw_shell_count(p) > 0 else {
                ServerLog.say("Force Quit asked for; no shell is listening yet")
                return
            }
            unsafe tw_shell_send_force_quit_requested_all(p, frontApplication)
        }
        // ⌘-Tab is the shell's that took switching; with none, cycled here.
        s.onApplicationSwitch = { [unowned self, unowned s] forward in
            if let p = unsafe privileged, unsafe tw_shell_send_switch(p, forward) > 0 {
                // C6: the switcher's next picture answers this key.
                if let drawer = unsafe tw_shell_switch_client(p),
                   let layer = layers.first(where: { unsafe $0.mapped && wl_resource_get_client($0.surface.pointee.resource) == drawer }),
                   let at = s.takeUnansweredInput() {
                    unsafe stage.expectReply(from: layer.surface, kind: .switching, inputAt: at)
                }
                return true
            }
            cycleApplications(forward: forward)
            return false
        }
        // ⌘ keys of a front application with no window.
        s.onWindowlessKey = { [unowned self] keysym, modifiers in
            guard let privileged = unsafe privileged, windowlessFront != 0, frontApplication == windowlessFront else { return false }
            return unsafe tw_shell_send_key_equivalent(privileged, keysym, modifiers) > 0
        }
        s.onSwitchEnded = { [unowned self] cancelled in
            if let privileged = unsafe privileged { unsafe tw_shell_send_switch_ended(privileged, cancelled) }
        }
    }

    // MARK: - The session lock

    func sessionLocked() {
        for s in stage.scenes { s.locked = true }
        stage.invalidate()
        if moving != nil { endMove() }
        if resizing != nil { endResize() }
        // Popup grabs end: menus close under the lock (ADE §2.101).
        for p in popups where p.mapped { unsafe wlr_xdg_popup_destroy(p.popup) }
        seat?.sessionLocked()
    }

    func sessionUnlocked() {
        for s in stage.scenes { s.locked = false }
        stage.invalidate()
        seat?.sessionUnlocked()
    }

    package var locked: Bool { lock?.locked ?? false }

    // MARK: - Displays

    /// A new arrangement (output management): every scene shows its
    /// display's new box, and windows and layers are placed again.
    package func applyLayout(_ new: DisplayLayout) {
        for s in stage.scenes { if let d = new.named(s.displayName) { s.show(d) } }
        outputsChanged(new)
        arrangeLayers()
    }
}
