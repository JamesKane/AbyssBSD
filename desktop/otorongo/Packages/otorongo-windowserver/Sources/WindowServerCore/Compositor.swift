// SPDX-License-Identifier: BSD-2-Clause
//
// The compositor: the globals clients bind, the windows they make, and the
// Jaguar rules for where windows go (PHASE2 P2.5, WINDOWSERVER-AND-SHELL
// §5). From ADE (e329b0c2^/381a0bc4, undertow Compositor.swift and
// Decorations.swift), relicensed BSD-2-Clause by the owner. Changed from
// ADE: no islands, shoals, jails, Ebb or snapping; windows are fed to the
// stage as nodes, never listed per frame; frames are drawn through
// Appearance (FrameArt) at the output's scale; Jaguar's placement (cascade
// from the top left), resizing only from the grow box, zoom and minimise.
//
// Rules kept from ADE: a listener's context is the object it was registered
// on; every destroy handler frees its own listeners; nothing schedules a
// configure before a surface's first commit (HANDOFF §2.98); popups,
// subsurfaces and frame callbacks walk whole surface trees (§2.71, §2.62).

@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import Appearance
@_spi(Otorongo) import OtoIPC
import CWlroots

#if canImport(Glibc)
import Glibc
#endif

package enum CompositorError: Error, Equatable, CustomStringConvertible {
    case noGlobal(String)
    case socket(String)

    package var description: String {
        switch self {
        case .noGlobal(let g): "could not create the \(g) global"
        case .socket(let s): "could not listen on \(s)"
        }
    }
}

/// xdg-decoration's per-window object, with its listeners.
@safe // holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe`
private final class XdgDecoration {
    let decoration: UnsafeMutablePointer<wlr_xdg_toplevel_decoration_v1>
    weak var compositor: Compositor?
    var listeners: [UnsafeMutablePointer<tw_listener>?] = unsafe []
    init(_ d: UnsafeMutablePointer<wlr_xdg_toplevel_decoration_v1>, _ c: Compositor) { unsafe decoration = unsafe d; compositor = c }
    deinit { for unsafe l in unsafe listeners { unsafe tw_listener_free(l) } }
}

/// KDE's server-decoration object: GTK 3 and 4 (and so Firefox) ask for a
/// server-drawn frame only through this (PHASE2 §3, P2.0c).
@safe // holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe`
private final class KdeDecoration {
    let decoration: UnsafeMutablePointer<wlr_server_decoration>
    weak var compositor: Compositor?
    var listeners: [UnsafeMutablePointer<tw_listener>?] = unsafe []
    init(_ d: UnsafeMutablePointer<wlr_server_decoration>, _ c: Compositor) { unsafe decoration = unsafe d; compositor = c }
    deinit { for unsafe l in unsafe listeners { unsafe tw_listener_free(l) } }
}

@safe // holds compositor-owned pointers only while its destroy listener keeps it registered, and frees its own listeners in deinit; pointer members stay unsafe-typed, so each dereference is marked `unsafe`
package final class Compositor {
    package let session: WlrootsSession
    package let stage: Stage
    package let art: ArtTextures
    let surfaceRecords = SurfaceRecords()
    package let places: PlaceStore
    package private(set) var layout: DisplayLayout
    /// Every live toplevel, bottom to top: the stacking order.
    package internal(set) var toplevels: [Toplevel] = []
    package private(set) var popups: [PopupSurface] = []
    /// The ordinary socket, and the privileged one: a socket of its own
    /// (mode 0600) whose clients alone are offered the shell's globals
    /// (P2.8, Shell.swift, privileged.c).
    package private(set) var socketPath = ""
    package internal(set) var privilegedSocketPath: String?
    /// The seat, once there is one. Its keys are wired to the shell, and the
    /// protocols that need a seat are made with it.
    package weak var seat: Seat? {
        didSet {
            guard let s = seat, oldValue !== s else { return }
            wireSeat(s)
            if xwaylandWanted { unsafe startXWayland(seat: s.seat) }
            constraints = unsafe PointerConstraints(compositor: self, seat: s.seat)
            textInput = unsafe TextInputRelay(compositor: self, seat: s.seat)
        }
    }

    // MARK: The protocols of P2.7 and P2.8

    package internal(set) var layers: [LayerSurface] = []
    /// Each display's usable area once layer surfaces took their exclusive
    /// zones; a display with none reserved is absent.
    var layerUsable: [String: Rect] = [:]
    package private(set) var lock: SessionLock?
    package private(set) var foreign: ForeignToplevels?
    package private(set) var outputManagement: OutputManagement?
    package private(set) var explicitSync: ExplicitSync?
    package private(set) var idle: Idle?
    package private(set) var constraints: PointerConstraints?
    package private(set) var textInput: TextInputRelay?
    package private(set) var layerShellGlobal: OpaquePointer?
    package private(set) var screencopyOffered = false
    /// The privileged socket and shell protocol (C, privileged.c).
    var privileged: OpaquePointer?
    /// While one of the shell's own windows is active, the application that
    /// was in front when it became so.
    var behindShell: UInt32 = 0
    /// Layers whose last menu has gone, and the pending look at them.
    private var closedMenus: [LayerSurface] = []
    private var closedMenusSource: OpaquePointer?
    /// The clients last told their application is in front.
    var toldActive: Set<OpaquePointer> = unsafe []
    /// Activation requests turned down (a witness for the tests).
    package var activationsRefused = 0
    /// A pushed listing is due (Shell.swift).
    var listingSource: OpaquePointer?
    /// How many times the listing was pushed (a witness for the tests).
    package var listingsPushed = 0
    /// otorongo_application_v1 (C, application.c).
    var applicationRequests: OpaquePointer?
    /// otorongo_window_v1 (C, window.c), and the windows hanging from others (Sheets.swift).
    var windowRequests: OpaquePointer?
    var attachments: [Attachment] = []
    package var sheetsAttached = 0
    /// Effects (Effects.swift): how they are set, the windows on their way,
    /// Exposé when it is open, and witnesses for the tests.
    package var effectSettings = EffectSettings.fromEnvironment { name in
        unsafe getenv(name).map { unsafe String(cString: $0) }
    }
    var windowEffects: [WindowEffect] = []
    var expose: Expose?
    var menuFades: [MenuFade] = []
    package internal(set) var menuFadesStarted = 0
    /// The keys that show and hide Exposé (`OTO_EXPOSE_KEYS`, xkb key names
    /// separated by commas; F9 by default).
    package var exposeKeysyms: [UInt32] = Compositor.keysyms(fromEnvironment: "OTO_EXPOSE_KEYS", default: "F9")
    var effectsStarted = 0
    /// Hot corners (HotCorners.swift): where the pointer rests, the settings read on arriving, the clock, what
    /// "start the screen effect" does, the dwell timer, and a witness for the tests.
    var hotCorners = HotCornerTracker()
    var hotCornerSettingsRead = HotCornerSettings()
    package var hotCornerSettings: () -> HotCornerSettings = { HotCornerSettings.fromFile() }
    package var hotCornerClock: () -> UInt64 = { Mono.now() }
    package var hotCornerLock: () -> Void = { Compositor.askLoginWindowToLock() }
    var hotCornerTimer: OpaquePointer?
    package internal(set) var hotCornerFires: [(HotCorner, HotCornerAction)] = []
    package internal(set) var exposeOpens = 0
    package internal(set) var exposePicks = 0
    /// otorongo_menu_manager_v1: menu addresses per surface (C, menu.c).
    var menus: OpaquePointer?
    /// gtk_shell1 (C, gtk_shell.c), and what its surfaces said (GtkShell.swift).
    var gtkShell: OpaquePointer?
    var gtkMenus: [OpaquePointer: GtkMenus] = unsafe [:]
    /// The capabilities gtk_shell1 last sent to every binding.
    var gtkCapabilitiesTold: UInt32 = 0
    /// org_kde_kwin_appmenu_manager (C, kde_appmenu.c), and what its surfaces said (KdeAppMenu.swift).
    var kdeAppMenu: OpaquePointer?
    var kdeMenus: [OpaquePointer: DbusMenuSurface] = unsafe [:]
    /// Where messages for dbus-bridge go: the tests' sink, or else the
    /// sender, made when first needed.
    package var bridgeSink: ((Msg) -> Void)?
    var bridgeSender: BridgeSender?

    // MARK: XWayland (XWayland.swift), opt-in

    /// Whether this WindowServer was asked to run XWayland. Off: nothing of it exists.
    package let xwaylandWanted: Bool
    /// Where the X display name is written once known (for whoever launches
    /// X clients); nil for nowhere.
    package var xwaylandDisplayFile: String?
    var xwayland: XWaylandHost?
    var overrides: [XOverride] = []
    var wlrCompositor: UnsafeMutablePointer<wlr_compositor>?

    // MARK: Applications (Shell.swift)

    var appNumbers: [OpaquePointer: UInt32] = unsafe [:]
    /// Heard when each of those clients goes.
    var appClientListeners: [OpaquePointer: UnsafeMutablePointer<tw_listener>] = unsafe [:]
    /// What an application was last known by, for when it has no window.
    var appMemory: [UInt32: (appID: String, menuAddress: String, process: Int32)] = [:]
    /// otorongo_workspace_v1 (Workspace.swift).
    var workspace: OpaquePointer?
    var workspaceSource: OpaquePointer?
    var lastWorkspaceListing: [WorkspaceEntry]?
    /// How many changed listings have been pushed (a witness for the tests).
    package internal(set) var workspacePushes = 0
    /// The application in front with no window on screen; 0 for none.
    var windowlessFront: UInt32 = 0
    var lastAppNumber: UInt32 = 0
    package internal(set) var hiddenApps: Set<UInt32> = []
    var lastToldFront: UInt32 = 0
    var lastToldAddress = ""
    package internal(set) var applicationsJoined = 0
    package internal(set) var forceQuits = 0

    // MARK: Witnesses, for tests and the log

    package private(set) var surfacesCreated = 0
    package private(set) var popupsMapped = 0
    package private(set) var restoredCount = 0
    package private(set) var maximizeCount = 0
    package private(set) var minimizeCount = 0
    package private(set) var resizesStarted = 0
    package private(set) var movesStarted = 0
    /// Buffers committed by windows nobody can see.
    package private(set) var hiddenCommits = 0
    /// Every commit any client surface made (C2's proof that the load
    /// arrived), roles or not.
    package internal(set) var clientCommits = 0

    // MARK: Globals

    private var xdgShell: UnsafeMutablePointer<wlr_xdg_shell>?
    package private(set) var outputLayout: UnsafeMutablePointer<wlr_output_layout>?
    package private(set) var kdeDecorationManager: UnsafeMutablePointer<wlr_server_decoration_manager>?
    package private(set) var dmabufOffered = false
    private var listeners: [UnsafeMutablePointer<tw_listener>?] = unsafe []
    private var xdgDecorations: [XdgDecoration] = []
    private var kdeDecorations: [KdeDecoration] = []
    var lastToplevelID: UInt32 = 0
    private var cascade: Int32 = 0

    /// Jaguar's menu bar: 22 points across the top of the main display.
    /// Windows are placed below it even before the menu bar exists (Phase 4),
    /// and layer-shell's exclusive zones refine the usable area in P2.7.
    package static let menuBarHeight: Int32 = 22
    package static let minimumWindowWidth: Int32 = 120
    package static let minimumWindowHeight: Int32 = 40
    /// How often a window nobody can see is told to draw: once a second.
    static let hiddenFramePeriodNs: UInt64 = 1_000_000_000

    /// The output scale the art is drawn at: the main display's.
    package var scale: CGFloat { CGFloat(layout.main?.scale ?? 1) }

    /// Where windows may go on the main display: below the menu bar.
    package var usableArea: Rect { usableArea(of: layout.main) }

    /// What layer surfaces left of the display; until a layer surface
    /// reserves space on the main display (the menu bar, Phase 4), its top
    /// 22 points are kept free for the menu bar anyway.
    package func usableArea(of d: DisplayBox?) -> Rect {
        guard let d else { return Rect(x: 0, y: 0, width: 0, height: 0) }
        if let u = layerUsable[d.name] { return u }
        let top = d.name == layout.main?.name ? Self.menuBarHeight : 0
        return Rect(x: d.x, y: d.y + top, width: d.width, height: d.height - top)
    }

    package init(session: WlrootsSession, layout: DisplayLayout, stage: Stage, places: PlaceStore,
                 socket: String?, privilegedSocket: String?, xwayland: Bool = false) throws(CompositorError) {
        xwaylandWanted = xwayland
        self.session = session
        self.layout = layout
        self.stage = stage
        self.places = places
        self.art = unsafe ArtTextures(renderer: session.renderer)
        let display = unsafe session.display

        // The arrangement, told to wlroots and through xdg-output to clients.
        unsafe outputLayout = unsafe wlr_output_layout_create(display)
        if let ol = unsafe outputLayout {
            for d in layout.displays {
                if let o = unsafe session.output(named: d.name) { _ = unsafe wlr_output_layout_add(ol, o, d.x, d.y) }
            }
            _ = unsafe wlr_xdg_output_manager_v1_create(display, ol)
        }

        // wl_compositor 6 *without* a renderer: a commit only records its
        // buffer, and a frame makes the texture when it draws the surface
        // (SurfaceRecord; P2.13's GLES C2 finding). And wl_shm, which
        // wlr_compositor_create does not make and without which no client
        // can attach a buffer.
        guard let comp = unsafe wlr_compositor_create(display, 6, nil) else { throw .noGlobal("wl_compositor") }
        unsafe wlrCompositor = unsafe comp
        _ = unsafe wlr_subcompositor_create(display)
        _ = unsafe wlr_shm_create_with_renderer(display, 1, session.renderer)
        _ = unsafe wlr_data_device_manager_create(display)
        _ = unsafe wlr_primary_selection_v1_device_manager_create(display)
        _ = unsafe wlr_viewporter_create(display)
        _ = unsafe wlr_fractional_scale_manager_v1_create(display, 1)
        guard unsafe wlr_presentation_create(display, session.backend, 2) != nil else { throw .noGlobal("wp_presentation") }
        // linux-dmabuf from the renderer: what it can import. pixman (every
        // headless run) imports none, so it is not offered there (§2.73).
        dmabufOffered = unsafe wlr_linux_dmabuf_v1_create_with_renderer(display, 5, session.renderer) != nil
        _ = unsafe wlr_security_context_manager_v1_create(display)
        _ = unsafe wlr_pointer_gestures_v1_create(display)
        _ = unsafe wlr_tablet_v2_create(display)

        // xdg-shell 6, for `suspended`. wm_capabilities are answered per
        // window on its first commit, never left to wlroots' default, which
        // claims a window menu the WindowServer does not draw.
        guard let shell = unsafe wlr_xdg_shell_create(display, 6) else { throw .noGlobal("xdg_wm_base") }
        unsafe xdgShell = unsafe shell

        // Server-side decorations, two ways (P2.0c): xdg-decoration, which
        // foot, Qt and our own test client use, and KDE's, which is the only
        // way GTK asks. Both are answered "server-side" when asked.
        guard let xdgDeco = unsafe wlr_xdg_decoration_manager_v1_create(display) else {
            throw .noGlobal("zxdg_decoration_manager_v1")
        }
        guard let kde = unsafe wlr_server_decoration_manager_create(display) else {
            throw .noGlobal("org_kde_kwin_server_decoration_manager")
        }
        unsafe wlr_server_decoration_manager_set_default_mode(kde, UInt32(WLR_SERVER_DECORATION_MANAGER_MODE_SERVER.rawValue))
        unsafe kdeDecorationManager = unsafe kde

        let me = unsafe Unmanaged.passUnretained(self).toOpaque()
        unsafe listeners.append(tw_listen(&comp.pointee.events.new_surface, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            let c = unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue()
            c.surfacesCreated += 1
            unsafe SurfaceRecord.watch(data.assumingMemoryBound(to: wlr_surface.self), for: c)
        }, unsafe me))
        unsafe listeners.append(tw_listen(&shell.pointee.events.new_toplevel, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            let c = unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue()
            c.lastToplevelID &+= 1
            let t = unsafe Toplevel(data.assumingMemoryBound(to: wlr_xdg_toplevel.self), id: c.lastToplevelID, compositor: c)
            t.app = unsafe c.applicationNumber(for: t.client)
            t.hidden = c.hiddenApps.contains(t.app)
            c.toplevels.append(t)
            c.gtkToplevelChanged(t)
        }, unsafe me))
        unsafe listeners.append(tw_listen(&shell.pointee.events.new_popup, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            let c = unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue()
            unsafe c.popups.append(PopupSurface(data.assumingMemoryBound(to: wlr_xdg_popup.self), compositor: c))
        }, unsafe me))
        unsafe listeners.append(tw_listen(&xdgDeco.pointee.events.new_toplevel_decoration, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue()
                .newXdgDecoration(data.assumingMemoryBound(to: wlr_xdg_toplevel_decoration_v1.self))
        }, unsafe me))
        unsafe listeners.append(tw_listen(&kde.pointee.events.new_decoration, { ctx, data in
            guard let ctx = unsafe ctx, let data = unsafe data else { return }
            unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue()
                .newKdeDecoration(data.assumingMemoryBound(to: wlr_server_decoration.self))
        }, unsafe me))
        // xdg-activation: a client raising its own window (the spatial Finder
        // re-opening a folder brings its window forward).
        if let activation = unsafe wlr_xdg_activation_v1_create(display) {
            unsafe listeners.append(tw_listen(&activation.pointee.events.request_activate, { ctx, data in
                guard let ctx = unsafe ctx, let data = unsafe data else { return }
                let c = unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue()
                let ev = unsafe data.assumingMemoryBound(to: wlr_xdg_activation_v1_request_activate_event.self)
                guard let s = unsafe ev.pointee.surface, let t = c.toplevels.first(where: { unsafe $0.surface == s }) else { return }
                let mayCome = unsafe c.mayActivate(t, with: ev.pointee.token)
                // A token another application asked for, naming this
                // window's app id: the window joins that application (a
                // launcher's child, a browser's second process).
                if let token = unsafe ev.pointee.token, let src = unsafe token.pointee.surface?.pointee.resource,
                   let srcClient = unsafe wl_resource_get_client(src), unsafe srcClient != t.client,
                   let want = unsafe token.pointee.app_id, let have = t.appID, unsafe String(cString: want) == have,
                   let srcApp = unsafe c.appNumbers[srcClient] {
                    unsafe c.join(client: t.client, to: srcApp)
                }
                guard mayCome else {
                    c.activationsRefused += 1
                    return
                }
                c.activate(window: t)
            }, unsafe me))
        }

        // Explicit sync, only where it can be kept (§2.87).
        explicitSync = unsafe ExplicitSync(display: display, compositor: comp, renderer: session.renderer, backend: session.backend)
        if explicitSync != nil { unsafe stage.acquire = { unsafe ExplicitSync.acquire($0) } }
        idle = Idle(compositor: self)
        windowEffects.reserveCapacity(32)
        menuFades.reserveCapacity(8)
        stage.beforeLatch = { [unowned self] target in self.effectsTick(target) }

        // The privileged side (P2.8): the filter and otorongo_shell_v1 first,
        // then the globals only the shell may bind.
        try makePrivileged(socket: privilegedSocket)
        makeMenus()
        makeGtkShell()
        makeKdeAppMenu()
        makeApplications()
        makeWindowRequests()
        makeWorkspace()
        if let ls = unsafe wlr_layer_shell_v1_create(display, 4) {
            unsafe layerShellGlobal = unsafe ls.pointee.global
            unsafe privilegedOnly(ls.pointee.global)
            unsafe listeners.append(tw_listen(&ls.pointee.events.new_surface, { ctx, data in
                guard let ctx = unsafe ctx, let data = unsafe data else { return }
                unsafe Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue()
                    .newLayer(data.assumingMemoryBound(to: wlr_layer_surface_v1.self))
            }, unsafe me))
        }
        if let sc = unsafe wlr_screencopy_manager_v1_create(display) {
            screencopyOffered = true
            unsafe privilegedOnly(sc.pointee.global)
        }
        // The pasteboard service's way to the selection (`pbs`, PHASE4
        // S4.2): it reads and sets it with no window and no input, so it is
        // for the privileged socket alone.
        if let control = unsafe wlr_ext_data_control_manager_v1_create(display, 1) {
            unsafe privilegedOnly(control.pointee.global)
        }
        foreign = unsafe ForeignToplevels(display: display)
        unsafe privilegedOnly(foreign?.wlrManager?.pointee.global)
        unsafe privilegedOnly(foreign?.extList?.pointee.global)
        outputManagement = OutputManagement(compositor: self)
        unsafe privilegedOnly(outputManagement?.manager.pointee.global)
        lock = SessionLock(compositor: self)
        unsafe privilegedOnly(lock?.global)

        // The sockets. An absolute path is used as is (libwayland ≥ 1.22);
        // without one, the first free wayland-N in XDG_RUNTIME_DIR.
        if let socket {
            guard unsafe socket.withCString({ unsafe wl_display_add_socket(display, $0) }) == 0 else { throw .socket(socket) }
            socketPath = socket
        } else {
            guard let name = unsafe wl_display_add_socket_auto(display) else { throw .socket("wayland-N") }
            socketPath = unsafe String(cString: name)
        }
    }

    deinit {
        stopXWayland()
        removeHotCornerTimer()
        if let s = unsafe closedMenusSource { _ = unsafe wl_event_source_remove(s) }
        if let s = unsafe listingSource { _ = unsafe wl_event_source_remove(s) }
        unsafe listingSource = nil
        for unsafe l in unsafe appClientListeners.values { unsafe tw_listener_free(l) }
        for unsafe l in unsafe listeners { unsafe tw_listener_free(l) }
        unsafe listeners = unsafe []
        for p in popups { p.teardown() }
        for t in toplevels { t.teardown(); destroyTitleTexture(t) }
        xdgDecorations = []
        kdeDecorations = []
        for l in layers { l.teardown() }
        unsafe tw_menus_destroy(menus)
        unsafe tw_gtk_shell_destroy(gtkShell)
        unsafe tw_kde_appmenu_destroy(kdeAppMenu)
        bridgeSender?.stop()
        unsafe tw_applications_destroy(applicationRequests)
        unsafe tw_windows_destroy(windowRequests)
        if let workspaceSource = unsafe workspaceSource { unsafe wl_event_source_remove(workspaceSource) }
        unsafe tw_workspace_destroy(workspace)
        unsafe tw_privileged_destroy(privileged)
    }

    // MARK: - The windows' lives

    func committed(_ t: Toplevel) {
        if let xdg = unsafe t.xdg, unsafe xdg.pointee.base.pointee.initial_commit {
            // xdg-shell: the first commit is answered with a configure before
            // the client may attach a buffer. Size 0×0: the client chooses.
            t.setSize(0, 0)
            _ = unsafe wlr_xdg_toplevel_set_wm_capabilities(xdg,
                UInt32(WLR_XDG_TOPLEVEL_WM_CAPABILITIES_MAXIMIZE.rawValue
                       | WLR_XDG_TOPLEVEL_WM_CAPABILITIES_MINIMIZE.rawValue
                       | WLR_XDG_TOPLEVEL_WM_CAPABILITIES_FULLSCREEN.rawValue))
            answerDecoration(t)
            let u = usableArea
            _ = unsafe wlr_xdg_toplevel_set_bounds(xdg, u.width, max(0, u.height - Int32(FrameMetrics.titleBarHeight)))
            let asked = unsafe xdg.pointee.requested
            if unsafe asked.fullscreen { setFullscreen(t, true) } else if unsafe asked.maximized { setMaximized(t, true) }
            return
        }
        if t.minimized, unsafe t.surface.pointee.current.committed & UInt32(WLR_SURFACE_STATE_BUFFER.rawValue) != 0 {
            hiddenCommits += 1
        }
        resizeCommitted(t)
        if t.mapped { relayout(t) }
    }

    func mapped(_ t: Toplevel) {
        // A window that opens while Exposé is up would sit over the others.
        if expose != nil { exposeDismiss() }
        place(t)
        addNodes(t)
        if t.isX11 {
            ServerLog.say("XWayland: window mapped (\(t.appID ?? "no class")), application \(t.app), at \(t.x),\(t.y)")
            x11Announce(t)
        }
        ServerLog.trace("mapped \(t.id) app=\(t.app) rect \(t.windowRect.x) \(t.windowRect.y) \(t.windowRect.width) \(t.windowRect.height) title=\(t.title ?? "")")
        publishForeign(t)
        remember(t)
        // A window that maps hidden or under the lock is not focused.
        if !t.hidden && !locked { seat?.focus(t) }
        relayout(t)
        idle?.refresh()
        listingChanged()
        if attachment(ofSheet: t) != nil { sheetAppeared(t) }
    }

    func unmapped(_ t: Toplevel) {
        x11Withdraw(t)
        dropEffect(of: t)
        if moving === t { moving = nil }
        if resizing === t { resizing = nil }
        removeNodes(t)
        withdrawForeign(t)
        seat?.toplevelGone(t)
        // Behind a shell window, which application is in front can change
        // with no change of focus.
        if let active = seat?.focused, isShellWindow(active) { focusChanged() }
        idle?.refresh()
        listingChanged()
    }

    func destroyed(_ t: Toplevel) {
        // An X window ends twice (its surface, then the window): once is enough.
        guard toplevels.contains(where: { $0 === t }) else { return }
        rememberPlace(of: t)
        if t.mapped { t.mapped = false; unmapped(t) }
        t.teardown()
        destroyTitleTexture(t)
        toplevels.removeAll { $0 === t }
        dropAttachments(of: t)
        seat?.toplevelGone(t)
        gtkToplevelChanged(t)
    }

    // MARK: - Nodes

    private func addNodes(_ t: Toplevel) {
        let kind: ShadowArt.Kind = .inactiveWindow
        let pieces = art.shadow(kind, scale: scale)
        t.shadowKind = kind
        t.shadowNodes = unsafe pieces.textures.map { tex in
            let n = unsafe stage.add(tex.map { unsafe .texture($0) } ?? .fill(wlr_render_color()), band: .windows, x: 0, y: 0)
            if unsafe tex == nil { stage.setVisible(n, false) }
            return n
        }
        t.surfaceNode = unsafe stage.add(.surface(t.surface), band: .windows, x: t.surfaceX, y: t.surfaceY)
        if t.decorated { addFrameNodes(t) }
    }

    private func addFrameNodes(_ t: Toplevel) {
        guard t.titleNode == nil else { return }
        t.titleNode = stage.add(.fill(wlr_render_color()), band: .windows, x: 0, y: 0)
        if let g = unsafe art.grip(scale: scale) {
            t.gripNode = unsafe stage.add(.texture(g), band: .windows, x: 0, y: 0,
                                   width: Int32(FrameMetrics.gripSize.width), height: Int32(FrameMetrics.gripSize.height))
        }
        t.titleArt.reset()
    }

    private func removeFrameNodes(_ t: Toplevel) {
        if let n = t.titleNode { stage.remove(n) }
        if let n = t.gripNode { stage.remove(n) }
        t.titleNode = nil; t.gripNode = nil
        destroyTitleTexture(t)
    }

    private func removeNodes(_ t: Toplevel) {
        for n in t.shadowNodes { stage.remove(n) }
        t.shadowNodes = []
        if let n = t.surfaceNode { stage.remove(n) }
        t.surfaceNode = nil
        removeFrameNodes(t)
    }

    /// The renderer is being replaced: every texture belongs to the old one.
    /// Nodes that show one show nothing until `redrawArt`.
    func dropTextures() {
        let nothing = SceneContent.fill(wlr_render_color())
        dropMenuFades()
        exposeClearHover()
        for t in toplevels {
            for n in t.shadowNodes { stage.set(n, nothing) }
            if let n = t.titleNode { stage.set(n, nothing) }
            if let n = t.gripNode { stage.set(n, nothing) }
            destroyTitleTexture(t)
            t.shadowKind = nil
        }
        for p in popups { for n in p.shadowNodes { stage.set(n, nothing) } }
        seat?.dropCursorPicture()
        surfaceRecords.dropTextures()
        art.dropTextures()
    }

    /// The new renderer is there: what `dropTextures` took away, again.
    func redrawArt() {
        for t in toplevels {
            if let n = t.gripNode, let g = unsafe art.grip(scale: scale) { unsafe stage.set(n, .texture(g)) }
            refreshArt(t)
        }
        let menu = art.shadow(.menu, scale: scale)
        for p in popups {
            for unsafe (n, tex) in unsafe zip(p.shadowNodes, menu.textures) { if let tex = unsafe tex { unsafe stage.set(n, .texture(tex)) } }
        }
        seat?.redrawCursorPicture()
    }

    private func destroyTitleTexture(_ t: Toplevel) {
        if let tex = unsafe t.titleTexture { unsafe wlr_texture_destroy(tex) }
        unsafe t.titleTexture = nil
        t.titleArt.reset()
    }

    /// A window's nodes, bottom to top.
    func nodes(of t: Toplevel) -> [StageNode] {
        var out = t.shadowNodes
        if let n = t.surfaceNode { out.append(n) }
        if let n = t.titleNode { out.append(n) }
        if let n = t.gripNode { out.append(n) }
        return out
    }

    /// Put every node of `t` where its geometry says, and its art up to date.
    package func relayout(_ t: Toplevel) {
        guard t.mapped else { return }
        positionAsSheet(t)
        if let n = t.surfaceNode { stage.move(n, x: t.surfaceX, y: t.surfaceY) }
        refreshArt(t)
        for p in popups where p.mapped && p.rootToplevel === t { place(p) }
        updateSurfaceOutputs(t)
        relayoutSheets(of: t)
        t.syncX11Position()
    }

    /// Redraw what changed of `t`'s frame and shadow, and place them.
    package func refreshArt(_ t: Toplevel) {
        guard t.mapped else { return }
        let active = seat?.focused === t
        // A window on its way to the Dock, or back, is still drawn.
        let visible = !t.concealed || t.effect != nil
        // The shadow: the active window's is larger.
        let kind: ShadowArt.Kind = active ? .activeWindow : .inactiveWindow
        let pieces = art.shadow(kind, scale: scale)
        if t.shadowKind != kind {
            for unsafe (n, tex) in unsafe zip(t.shadowNodes, pieces.textures) { if let tex = unsafe tex { unsafe stage.set(n, .texture(tex)) } }
            t.shadowKind = kind
        }
        let shadowAt = ArtTextures.shadowLayout(kind, window: t.windowRect)
        for (i, n) in t.shadowNodes.enumerated() {
            if i < 9, let r = shadowAt?.pieces[i], unsafe pieces.textures[i] != nil, r.width > 0, r.height > 0 {
                stage.frame(n, x: r.x, y: r.y, width: r.width, height: r.height)
                stage.setVisible(n, visible && !t.hideShadow)
            } else {
                stage.setVisible(n, false)
            }
        }
        if let n = t.surfaceNode { stage.setVisible(n, visible) }
        guard t.decorated, let title = t.titleNode else { return }
        // The title bar, redrawn only when its key changes.
        let key = FrameArt.Key(width: CGFloat(t.width), title: t.title ?? "", active: active, lights: t.lights,
                               scale: scale)
        if let bitmap = try? t.titleArt.get(key, { k throws(UnknownPart) in try FrameArt.titleBar(k) }),
           t.titleArt.renders != t.titleRenders {
            t.titleRenders = t.titleArt.renders
            if let tex = unsafe art.upload(bitmap) {
                unsafe stage.set(title, .texture(tex))
                if let old = unsafe t.titleTexture { unsafe wlr_texture_destroy(old) }
                unsafe t.titleTexture = unsafe tex
            }
        }
        let w = max(t.width, Int32(FrameMetrics.minimumWidth)), th = Int32(FrameMetrics.titleBarHeight)
        stage.frame(title, x: t.x, y: t.y - th, width: w, height: th)
        unsafe stage.setVisible(title, visible && t.titleTexture != nil)
        if let g = t.gripNode {
            let gs = FrameMetrics.gripSize
            stage.move(g, x: t.x + t.width - Int32(gs.width), y: t.y + t.height - Int32(gs.height))
            stage.setVisible(g, visible && !t.maximized)
        }
    }

    // MARK: - Stacking and applications

    /// To the top of the stack: one window, as a click on it does.
    package func raise(_ t: Toplevel) {
        for n in nodes(of: t) { stage.raise(n) }
        if let i = toplevels.firstIndex(where: { $0 === t }), i != toplevels.count - 1 {
            toplevels.remove(at: i)
            toplevels.append(t)
        }
        raiseSheets(of: t)
        for p in popups where p.mapped { if let n = p.node { stage.raise(n) } }
    }

    /// Every window of `t`'s application, in their order, with `t` on top:
    /// Jaguar layers applications (activating one from the Dock or ⌘-Tab
    /// brings all its windows forward).
    package func raiseApplication(of t: Toplevel) {
        for w in toplevels.filter({ $0.app == t.app && $0 !== t && $0.visible }) { raise(w) }
        raise(t)
    }

    /// The applications with windows, back to front by their frontmost window.
    package var applications: [OpaquePointer?] {
        var out: [OpaquePointer?] = unsafe []
        for t in toplevels.reversed() where unsafe t.visible && !out.contains(where: { unsafe $0 == t.client }) {
            unsafe out.append(t.client)
        }
        return unsafe out.reversed()
    }

    package func windows(of client: OpaquePointer?) -> [Toplevel] {
        toplevels.filter { unsafe $0.client == client }
    }

    /// Bring an application forward: all its windows, its frontmost focused.
    package func activate(application client: OpaquePointer?) {
        guard let client = unsafe client, let app = unsafe appNumbers[client] else { return }
        activate(app: app)
    }

    /// ⌘-Tab without a shell: the application behind the frontmost.
    package func cycleApplications(forward: Bool) {
        let apps = Array(applicationNumbers.filter { !hiddenApps.contains($0) }.reversed())
        // With an application in front that has no window, the window in
        // front is already another's.
        if windowlessFront != 0, let top = apps.last {
            activate(app: top)
            return
        }
        guard apps.count > 1 else { return }
        activate(app: forward ? apps[apps.count - 2] : apps[0])
    }

    /// Windows that have something to show, top to bottom.
    package var visibleToplevelsFrontToBack: [Toplevel] { toplevels.reversed().filter { $0.visible } }

    // MARK: - Placement (Jaguar)

    /// Where a newly mapped window goes: where it was last left, else the
    /// next step of the cascade from the top left, below the menu bar.
    private func place(_ t: Toplevel) {
        if t.fullscreen || t.maximized { return }
        let title = t.decorated ? Int32(FrameMetrics.titleBarHeight) : 0
        if let key = t.placeKey, let p = places.place(forKey: key) {
            t.x = p.x; t.y = p.y + title
            clampOnScreen(t)
            restoredCount += 1
            return
        }
        let area = usableArea
        var step = cascade
        // The cascade starts again when the next window would run off the
        // display.
        if area.x + Self.cascadeOrigin.x + step * Self.cascadeStep + t.width > area.x + area.width
            || area.y + Self.cascadeOrigin.y + step * Self.cascadeStep + t.height + title > area.y + area.height {
            step = 0
        }
        cascade = (step + 1) % Self.cascadeLength
        t.x = area.x + Self.cascadeOrigin.x + step * Self.cascadeStep
        t.y = area.y + Self.cascadeOrigin.y + step * Self.cascadeStep + title
    }

    /// The first window's frame, from the usable area's top left, and each
    /// next one's offset (a title bar's height, so every title stays
    /// readable).
    package static let cascadeOrigin = (x: Int32(20), y: Int32(8))
    package static let cascadeStep: Int32 = 23
    package static let cascadeLength: Int32 = 10

    /// Keep a title bar reachable: on some display, below the menu bar.
    private func clampOnScreen(_ t: Toplevel) {
        let w = t.windowRect
        let b = layout.bounds
        let area = usableArea(of: layout.display(for: w))
        let dx = w.x - t.x, dy = w.y - t.y
        let fx = min(max(w.x, b.x - w.width + 40), b.x + b.width - 40)
        let fy = min(max(w.y, area.y), b.y + b.height - 40)
        t.x = fx - dx; t.y = fy - dy
    }

    func rememberPlace(of t: Toplevel) {
        guard t.mapped || t.surfaceNode != nil, !t.maximized, !t.fullscreen, let key = t.placeKey else { return }
        let w = t.windowRect
        places.remember(WindowPlace(x: w.x, y: w.y), forKey: key)
    }

    // MARK: - Move

    package private(set) weak var moving: Toplevel?
    private var moveDX = 0.0, moveDY = 0.0

    func beginMove(_ t: Toplevel) {
        guard let seat, t.mapped, !t.fullscreen else { return }
        moving = t
        movesStarted += 1
        moveDX = seat.cursorX - Double(t.x)
        moveDY = seat.cursorY - Double(t.y)
        raise(t)
    }

    func updateMove(cursorX: Double, cursorY: Double) {
        guard let t = moving else { return }
        t.x = Int32((cursorX - moveDX).rounded(.down))
        t.y = Int32((cursorY - moveDY).rounded(.down))
        clampOnScreen(t)
        relayout(t)
    }

    func endMove() {
        guard let t = moving else { return }
        moving = nil
        rememberPlace(of: t)
    }

    // MARK: - Resize

    package private(set) weak var resizing: Toplevel?
    private var resizeEdges: UInt32 = 0
    private var resizeStartX = 0.0, resizeStartY = 0.0
    private var resizeStart = Rect(x: 0, y: 0, width: 0, height: 0)

    /// From the grow box (edges bottom and right) for a server-framed
    /// window, as Jaguar resizes; from whatever edges a client asks for.
    func beginResize(_ t: Toplevel, edges: UInt32) {
        guard let seat, t.mapped, !t.fullscreen else { return }
        resizing = t
        resizeEdges = edges
        resizeStartX = seat.cursorX; resizeStartY = seat.cursorY
        resizeStart = t.contentRect
        resizesStarted += 1
        t.setResizingState(true)
        raise(t)
    }

    func updateResize(cursorX: Double, cursorY: Double) {
        guard let t = resizing else { return }
        let dx = Int32((cursorX - resizeStartX).rounded()), dy = Int32((cursorY - resizeStartY).rounded())
        var w = resizeStart.width, h = resizeStart.height
        if resizeEdges & UInt32(WLR_EDGE_LEFT.rawValue) != 0 { w -= dx }
        if resizeEdges & UInt32(WLR_EDGE_RIGHT.rawValue) != 0 { w += dx }
        if resizeEdges & UInt32(WLR_EDGE_TOP.rawValue) != 0 { h -= dy }
        if resizeEdges & UInt32(WLR_EDGE_BOTTOM.rawValue) != 0 { h += dy }
        w = max(w, Self.minimumWindowWidth)
        h = max(h, Self.minimumWindowHeight)
        t.setSize(w, h)
    }

    /// The client committed the size it managed: anchored edges stay put.
    func resizeCommitted(_ t: Toplevel) {
        guard resizing === t else { return }
        if resizeEdges & UInt32(WLR_EDGE_LEFT.rawValue) != 0 { t.x = resizeStart.x + resizeStart.width - t.width }
        if resizeEdges & UInt32(WLR_EDGE_TOP.rawValue) != 0 { t.y = resizeStart.y + resizeStart.height - t.height }
    }

    func endResize() {
        guard let t = resizing else { return }
        resizing = nil
        resizeEdges = 0
        t.setResizingState(false)
        rememberPlace(of: t)
    }

    // MARK: - Zoom, minimise, fullscreen

    /// Zoom: the usable area of the window's display, frame included.
    package func setMaximized(_ t: Toplevel, _ on: Bool) {
        if !on && !t.maximized {
            t.setMaximizedState(false)
            return
        }
        if on {
            if t.restoreBox == nil { t.restoreBox = t.contentRect }
            fitZoomed(t)
            maximizeCount += 1
        } else if let box = t.restoreBox {
            t.x = box.x; t.y = box.y
            t.setSize(max(0, box.width), max(0, box.height))
            t.restoreBox = nil
        }
        t.maximized = on
        // The configure is not optional, even when the answer is no.
        t.setMaximizedState(on)
        relayout(t)
    }

    /// A zoomed window fills the usable area of its display, its title bar
    /// included when the WindowServer draws one.
    private func fitZoomed(_ t: Toplevel) {
        var box = usableArea(of: layout.display(for: t.windowRect))
        if t.decorated {
            let th = Int32(FrameMetrics.titleBarHeight)
            box = Rect(x: box.x, y: box.y + th, width: box.width, height: box.height - th)
        }
        t.x = box.x; t.y = box.y
        t.setSize(max(0, box.width), max(0, box.height))
    }

    /// Minimise is hide in Phase 2: the window leaves the screen, is told it
    /// is suspended, and keeps a slow clock. The shell's window list brings
    /// it back in Phase 4 (and `activate` does now).
    package func setMinimized(_ t: Toplevel, _ on: Bool) {
        guard t.minimized != on else { return }
        if t.isX11 { ServerLog.say("XWayland: window \(on ? "minimised" : "restored") (\(t.appID ?? "no class"))") }
        // Seen before the flag changes: a window with no picture has nothing to fly.
        let hadPicture = t.visible || t.effect != nil
        t.minimized = on
        ServerLog.trace("minimised \(t.id) \(on ? "on" : "off") picture=\(hadPicture) title=\(t.title ?? "")")
        if on { if hadPicture { beginDockEffect(t, toTile: true) } } else { beginDockEffect(t, toTile: false) }
        // What hangs from a window goes and comes with it.
        for a in attachments where a.parent === t { if let sheet = a.sheet { setMinimized(sheet, on) } }
        listingChanged()
        if t.initialized {
            t.setSuspendedState(on)
            t.suspendedSaid = on
        }
        if on {
            minimizeCount += 1
            if moving === t { moving = nil }
            if resizing === t { endResize() }
            if seat?.focused === t { seat?.focusedWindowLeft(t) }
            relayout(t)
        } else {
            relayout(t)
            raise(t)
            seat?.focus(t)
        }
        idle?.refresh()
        updateForeign(t)
    }

    package func setFullscreen(_ t: Toplevel, _ on: Bool) {
        if !on && !t.fullscreen {
            t.setFullscreenState(false)
            return
        }
        t.fullscreen = on
        if on {
            if t.restoreBox == nil { t.restoreBox = t.contentRect }
            let d = layout.display(for: t.windowRect) ?? DisplayBox(name: "", x: 0, y: 0, width: 0, height: 0)
            t.x = d.x; t.y = d.y
            t.setSize(d.width, d.height)
            if t.decorated { removeFrameNodes(t) }
        } else if let box = t.restoreBox {
            t.x = box.x; t.y = box.y
            t.setSize(max(0, box.width), max(0, box.height))
            t.restoreBox = nil
            if t.decorated && t.mapped { addFrameNodes(t); raise(t) }
        }
        t.setFullscreenState(on)
        relayout(t)
    }

    // MARK: - Decorations

    private func newXdgDecoration(_ d: UnsafeMutablePointer<wlr_xdg_toplevel_decoration_v1>) {
        let deco = unsafe XdgDecoration(d, self)
        xdgDecorations.append(deco)
        let ctx = unsafe Unmanaged.passUnretained(deco).toOpaque()
        unsafe deco.listeners.append(tw_listen(&d.pointee.events.request_mode, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let deco = unsafe Unmanaged<XdgDecoration>.fromOpaque(ctx).takeUnretainedValue()
            // Answered now only if the surface has had its first commit
            // (§2.98), else by `answerDecoration` then.
            guard let c = deco.compositor, unsafe deco.decoration.pointee.toplevel.pointee.base.pointee.initialized,
                  let t = c.toplevels.first(where: { unsafe $0.xdg == deco.decoration.pointee.toplevel }) else { return }
            c.answerDecoration(t)
        }, unsafe ctx))
        unsafe deco.listeners.append(tw_listen(&d.pointee.events.destroy, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let deco = unsafe Unmanaged<XdgDecoration>.fromOpaque(ctx).takeUnretainedValue()
            for unsafe l in unsafe deco.listeners { unsafe tw_listener_free(l) }
            unsafe deco.listeners = unsafe []
            deco.compositor?.xdgDecorationGone(deco)
        }, unsafe ctx))
        guard let t = toplevels.first(where: { unsafe $0.xdg == d.pointee.toplevel }) else { return }
        unsafe t.xdgDecoration = unsafe d
        if t.initialized { answerDecoration(t) }
    }

    private func xdgDecorationGone(_ deco: XdgDecoration) {
        xdgDecorations.removeAll { $0 === deco }
        guard let t = toplevels.first(where: { unsafe $0.xdgDecoration == deco.decoration }) else { return }
        unsafe t.xdgDecoration = nil
        unsafe setDecorated(t, kdeMode(of: t.surface) == UInt32(WLR_SERVER_DECORATION_MANAGER_MODE_SERVER.rawValue))
    }

    private func newKdeDecoration(_ d: UnsafeMutablePointer<wlr_server_decoration>) {
        let deco = unsafe KdeDecoration(d, self)
        kdeDecorations.append(deco)
        let ctx = unsafe Unmanaged.passUnretained(deco).toOpaque()
        unsafe deco.listeners.append(tw_listen(&d.pointee.events.mode, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let deco = unsafe Unmanaged<KdeDecoration>.fromOpaque(ctx).takeUnretainedValue()
            deco.compositor?.kdeModeChanged(deco)
        }, unsafe ctx))
        unsafe deco.listeners.append(tw_listen(&d.pointee.events.destroy, { ctx, _ in
            guard let ctx = unsafe ctx else { return }
            let deco = unsafe Unmanaged<KdeDecoration>.fromOpaque(ctx).takeUnretainedValue()
            for unsafe l in unsafe deco.listeners { unsafe tw_listener_free(l) }
            unsafe deco.listeners = unsafe []
            deco.compositor?.kdeDecorations.removeAll { $0 === deco }
        }, unsafe ctx))
        kdeModeChanged(deco)
    }

    private func kdeModeChanged(_ deco: KdeDecoration) {
        guard let t = toplevels.first(where: { unsafe $0.surface == deco.decoration.pointee.surface }),
              t.initialized else { return }
        answerDecoration(t)
    }

    private func kdeMode(of s: UnsafeMutablePointer<wlr_surface>) -> UInt32? {
        unsafe kdeDecorations.first { unsafe $0.decoration.pointee.surface == s }?.decoration.pointee.mode
    }

    /// Who draws `t`'s frame, decided on its first commit and whenever the
    /// client asks again: the WindowServer if the client asked for (or left
    /// to us) server-side frames through xdg-decoration, or chose server
    /// mode in KDE's protocol. A client that asks for client-side frames
    /// (an AppKit app, which draws Jaguar's frame itself) gets its way, and
    /// only the shadow from the WindowServer.
    private func answerDecoration(_ t: Toplevel) {
        var server = false
        if let d = unsafe t.xdgDecoration {
            let client = unsafe d.pointee.requested_mode == WLR_XDG_TOPLEVEL_DECORATION_V1_MODE_CLIENT_SIDE
            _ = unsafe wlr_xdg_toplevel_decoration_v1_set_mode(d, client ? WLR_XDG_TOPLEVEL_DECORATION_V1_MODE_CLIENT_SIDE
                                                                  : WLR_XDG_TOPLEVEL_DECORATION_V1_MODE_SERVER_SIDE)
            server = !client
        }
        if unsafe kdeMode(of: t.surface) == UInt32(WLR_SERVER_DECORATION_MANAGER_MODE_SERVER.rawValue) { server = true }
        setDecorated(t, server)
    }

    private func setDecorated(_ t: Toplevel, _ on: Bool) {
        guard t.decorated != on else { return }
        t.decorated = on
        // GTK makes its first commit, and may ask to be zoomed, before it
        // asks for a server frame: a zoomed window is fitted again, with or
        // without the title bar.
        if t.maximized && t.initialized { fitZoomed(t) }
        guard t.mapped else { return }
        if on && !t.fullscreen { addFrameNodes(t); raise(t) } else { removeFrameNodes(t) }
        relayout(t)
    }

    // MARK: - Popups

    func place(_ p: PopupSurface) {
        guard p.mapped, let n = p.node, let o = p.origin else { return }
        stage.move(n, x: o.x, y: o.y)
        // Jaguar's menu shadow, laid out around the popup's window (P2.10).
        let pieces = art.shadow(.menu, scale: scale)
        let at = ArtTextures.shadowLayout(.menu, window: p.windowRect(origin: o))
        for (i, sn) in p.shadowNodes.enumerated() {
            if i < 9, let r = at?.pieces[i], unsafe pieces.textures[i] != nil, r.width > 0, r.height > 0 {
                stage.frame(sn, x: r.x, y: r.y, width: r.width, height: r.height)
                stage.setVisible(sn, true)
            } else {
                stage.setVisible(sn, false)
            }
        }
    }

    /// A popup's first commit: its parent and grab are known, and it has no
    /// content yet. A menu from a layer surface (the menu bar's) opened by a
    /// press or a key is something the person waits on: C6 follows that
    /// input to the flip showing the menu's first content. A submenu or the
    /// next title's menu opened by pointing has no new input, and none is
    /// taken.
    func popupFirstCommit(_ p: PopupSurface) {
        guard unsafe p.popup.pointee.seat != nil, p.rootLayer != nil,
              let at = seat?.takeUnansweredInput() else { return }
        unsafe stage.expectReply(from: p.surface, inputAt: at)
    }

    func popupMapped(_ p: PopupSurface) {
        popupsMapped += 1
        if unsafe p.popup.pointee.seat != nil, let l = p.rootLayer {
            p.menuOf = l
            seat?.menuOpened(on: l)
        }
        guard p.node == nil, let o = p.origin else { return }
        ServerLog.trace("popup mapped rect \(o.x) \(o.y) \(p.width) \(p.height)")
        // The shadow first, so it lies under the popup in its band.
        let pieces = art.shadow(.menu, scale: scale)
        p.shadowNodes = unsafe pieces.textures.map { tex in
            let n = unsafe stage.add(tex.map { unsafe .texture($0) } ?? .fill(wlr_render_color()), band: .popups, x: 0, y: 0)
            stage.setVisible(n, false)
            return n
        }
        p.node = unsafe stage.add(.surface(p.surface), band: .popups, x: o.x, y: o.y)
        place(p)
    }

    func popupUnmapped(_ p: PopupSurface) {
        if let l = p.menuOf {
            p.menuOf = nil
            menusMayHaveClosed(on: l)
        }
        // A menu fades out: its last picture and its shadow, not the surface.
        let fade = startMenuFade(p)
        if !fade { for n in p.shadowNodes { stage.remove(n) } }
        p.shadowNodes = []
        if let n = p.node { stage.remove(n) }
        p.node = nil
    }

    func forgetPopup(_ p: PopupSurface) {
        // One that had its grab and never showed may be all that was left.
        let neverShown = unsafe p.menuOf == nil && p.popup.pointee.seat != nil ? p.rootLayer : nil
        popupUnmapped(p)
        p.teardown()
        popups.removeAll { $0 === p }
        if let neverShown { menusMayHaveClosed(on: neverShown) }
    }

    /// `l` may have no menu left. It is looked at once every request already
    /// received has been handled: a menu bar closes one menu and opens the
    /// next together, and between the two the keyboard must not go back to
    /// the application, where what is typed would land.
    private func menusMayHaveClosed(on l: LayerSurface) {
        if !closedMenus.contains(where: { $0 === l }) { closedMenus.append(l) }
        guard unsafe closedMenusSource == nil else { return }
        unsafe closedMenusSource = unsafe wl_event_loop_add_idle(wl_display_get_event_loop(session.display), { data in
            guard let data = unsafe data else { return }
            unsafe Unmanaged<Compositor>.fromOpaque(data).takeUnretainedValue().settleMenus()
        }, unsafe Unmanaged.passUnretained(self).toOpaque())
    }

    private func settleMenus() {
        unsafe closedMenusSource = nil          // an idle source goes once it has run
        let waiting = closedMenus
        closedMenus = []
        for l in waiting where layers.contains(where: { $0 === l }) {
            // Another menu of its own, shown or with its grab and about to be.
            let more = popups.contains { unsafe $0.menuOf === l || ($0.popup.pointee.seat != nil && $0.rootLayer === l) }
            if !more { seat?.menusClosed(on: l) }
        }
    }

    /// Popups with something to show, top first.
    package var visiblePopupsFrontToBack: [PopupSurface] {
        popups.reversed().filter { unsafe $0.mapped && $0.node != nil && wlr_surface_has_buffer($0.surface) }
    }

    // MARK: - Frame callbacks

    /// Tell every client whose surface was shown that the frame is done, so
    /// it draws the next; hidden windows once a second (xdg `suspended`;
    /// a FIFO client blocks in its swap without a callback, ADE U.2).
    /// Allocation-free: it walks the lists it has.
    package func sendFrameDone() {
        var now = timespec()
        unsafe clock_gettime(CLOCK_MONOTONIC, &now)
        let nowNs = UInt64(now.tv_sec) &* 1_000_000_000 &+ UInt64(now.tv_nsec)
        for t in toplevels where unsafe t.mapped && wlr_surface_has_buffer(t.surface) {
            if t.concealed || locked {
                guard nowNs &- t.hiddenFrameAt >= Self.hiddenFramePeriodNs else { continue }
                t.hiddenFrameAt = nowNs
            }
            unsafe Self.frameDone(tree: t.surface, &now)
        }
        for p in popups where p.mapped { unsafe Self.frameDone(tree: p.surface, &now) }
        for l in layers where l.mapped { unsafe Self.frameDone(tree: l.surface, &now) }
        unsafe lock?.frameDone(&now)
        if let s = unsafe seat?.cursorSurface { unsafe wlr_surface_send_frame_done(s, &now) }
    }

    /// Frame-done to a surface and every subsurface under it.
    static func frameDone(tree root: UnsafeMutablePointer<wlr_surface>, _ now: UnsafeMutablePointer<timespec>) {
        unsafe wlr_surface_for_each_surface(root, { surface, _, _, data in
            guard let surface = unsafe surface, let data = unsafe data else { return }
            unsafe wlr_surface_send_frame_done(surface, data.assumingMemoryBound(to: timespec.self))
        }, UnsafeMutableRawPointer(now))
    }

    /// Close a frame: callbacks, then flush every client's queue.
    package func endFrame() {
        // The frame that hides everything has been drawn: the lock client
        // may now be told the session is locked.
        lock?.frameDrawn()
        sendFrameDone()
        unsafe wl_display_flush_clients(session.display)
    }

    // MARK: - Surface outputs

    /// Tell `t`'s surfaces which outputs they are on (wl_surface.enter and
    /// leave), and the scale to draw at: the largest of them.
    /// Runs on every commit of a mapped window, so it allocates nothing: the
    /// new set is built in the window's own scratch array (capacity kept),
    /// and the per-surface walks take their arguments by stack pointer.
    func updateSurfaceOutputs(_ t: Toplevel) {
        let r = t.concealed ? nil : t.windowRect
        unsafe t.outputsScratch.removeAll(keepingCapacity: true)
        var best = 0.0
        for d in layout.displays {
            guard let o = unsafe session.output(named: d.name), let r else { continue }
            if min(r.x + r.width, d.x + d.width) > max(r.x, d.x), min(r.y + r.height, d.y + d.height) > max(r.y, d.y) {
                unsafe t.outputsScratch.append(o)
                best = max(best, d.scale)
            }
        }
        for unsafe o in unsafe t.outputsScratch where unsafe !t.outputsOn.contains(o) { unsafe Self.tell(t.surface, enter: true, o) }
        for unsafe o in unsafe t.outputsOn where unsafe !t.outputsScratch.contains(o) { unsafe Self.tell(t.surface, enter: false, o) }
        unsafe swap(&t.outputsOn, &t.outputsScratch)
        guard best > 0 else { return }
        unsafe withUnsafeMutablePointer(to: &best) { scale in
            unsafe wlr_surface_for_each_surface(t.surface, { s, _, _, data in
                guard let s = unsafe s, let data = unsafe data else { return }
                let scale = unsafe data.assumingMemoryBound(to: Double.self).pointee
                unsafe wlr_fractional_scale_v1_notify_scale(s, scale)
                unsafe wlr_surface_set_preferred_buffer_scale(s, Int32(scale.rounded(.up)))
            }, UnsafeMutableRawPointer(scale))
        }
    }

    static func tell(_ root: UnsafeMutablePointer<wlr_surface>, enter: Bool,
                             _ o: UnsafeMutablePointer<wlr_output>) {
        var job = unsafe OutputJob(output: o, enter: enter)
        unsafe withUnsafeMutablePointer(to: &job) { job in
            unsafe wlr_surface_for_each_surface(root, { s, _, _, data in
                guard let s = unsafe s, let data = unsafe data else { return }
                let j = unsafe data.assumingMemoryBound(to: OutputJob.self).pointee
                if unsafe j.enter { unsafe wlr_surface_send_enter(s, j.output) } else { unsafe wlr_surface_send_leave(s, j.output) }
            }, UnsafeMutableRawPointer(job))
        }
    }

    /// An output arrived or went: wlroots' layout, and everyone's outputs.
    package func outputsChanged(_ new: DisplayLayout) {
        layout = new
        if let ol = unsafe outputLayout {
            for d in layout.displays {
                if let o = unsafe session.output(named: d.name) { _ = unsafe wlr_output_layout_add(ol, o, d.x, d.y) }
            }
        }
        for t in toplevels where t.mapped { unsafe t.outputsOn.removeAll { o in unsafe !session.outputs.contains(o) }; relayout(t) }
        outputManagement?.publish()
    }

    // MARK: - Force Quit

    /// The pids behind `client`'s windows (never our own).
    package func pid(of client: OpaquePointer?) -> Int32? {
        guard let t = toplevels.first(where: { unsafe $0.client == client }) else { return nil }
        return t.processToKill
    }
}

@unsafe // a value carrying a pointer it does not own and cannot keep alive, so any user can outlive the referent
private struct OutputJob {
    let output: UnsafeMutablePointer<wlr_output>
    let enter: Bool
}
