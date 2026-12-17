// SPDX-License-Identifier: BSD-2-Clause
//
// The `otorongo-workspace-v1` client (PHASE4 S5.5): the running
// applications, for NSWorkspace. Bound only when asked for, so that an
// application that never looks is sent nothing.

import CWaylandClient
import CWaylandProtocols

/// One running application, as the WindowServer lists it.
public struct WorkspaceApplication: Equatable, Sendable {
    /// Its number: not used again while the WindowServer runs.
    public var app: UInt32
    /// The process it was first known by, 0 when not known.
    public var processID: Int32
    /// What it calls itself; proves nothing.
    public var appID: String
    public var isHidden: Bool
    /// The application in front.
    public var isActive: Bool

    public init(app: UInt32, processID: Int32, appID: String, isHidden: Bool, isActive: Bool) {
        self.app = app; self.processID = processID; self.appID = appID
        self.isHidden = isHidden; self.isActive = isActive
    }
}

/// The bound global and the listing being put together from its events.
@safe // wraps Wayland client objects it creates and destroys itself; pointer members are unsafe-typed, so each dereference is marked `unsafe`
final class WorkspaceListing {
    var proxy: OpaquePointer?
    var building: [WorkspaceApplication] = []
    var onListing: ([WorkspaceApplication]) -> Void

    init(_ onListing: @escaping ([WorkspaceApplication]) -> Void) { self.onListing = onListing }
}

extension Display {
    /// Have the running applications pushed: `onListing` has them all before
    /// this returns, and again after each change. False when the compositor
    /// doesn't offer it, or this was already asked.
    ///
    /// The first listing is waited for on a queue of its own, so nothing
    /// else is dispatched meanwhile: this may be called from inside an event
    /// handler.
    public func watchApplications(_ onListing: @escaping ([WorkspaceApplication]) -> Void) -> Bool {
        guard isConnected, workspace == nil, let name = workspaceGlobal,
              let queue = unsafe wl_display_create_queue(display) else { return false }
        defer { unsafe wl_event_queue_destroy(queue) }
        guard let wrapper = unsafe wl_proxy_create_wrapper(UnsafeMutableRawPointer(registry)) else { return false }
        unsafe wl_proxy_set_queue(OpaquePointer(wrapper), queue)
        let bound = unsafe wcBind(OpaquePointer(wrapper), name, wc_workspace_iface, 1)
        unsafe wl_proxy_wrapper_destroy(wrapper)
        guard let proxy = unsafe bound else { return false }
        let listing = WorkspaceListing(onListing)
        unsafe listing.proxy = unsafe proxy
        workspace = listing
        let l = unsafe listeners.shared("otorongo_workspace_v1") { () -> otorongo_workspace_v1_listener in
            var wl = otorongo_workspace_v1_listener()
            unsafe wl.application = { data, _, app, pid, appID, state in
                guard let data = unsafe data, let appID = unsafe appID else { return }
                unsafe Unmanaged<WorkspaceListing>.fromOpaque(data).takeUnretainedValue().building.append(
                    WorkspaceApplication(app: app, processID: pid, appID: String(cString: appID),
                                         isHidden: state & 1 != 0, isActive: state & 2 != 0))
            }
            unsafe wl.done = { data, _ in
                guard let data = unsafe data else { return }
                let me = unsafe Unmanaged<WorkspaceListing>.fromOpaque(data).takeUnretainedValue()
                let all = me.building
                me.building = []
                me.onListing(all)
            }
            return wl
        }
        unsafe wcAttach(proxy, l, Unmanaged.passUnretained(listing).toOpaque())
        let answered = unsafe wl_display_roundtrip_queue(display, queue) >= 0
        _ = unsafe wl_display_dispatch_queue_pending(display, queue)
        // From here its events come with all the others.
        unsafe wl_proxy_set_queue(proxy, nil)
        // A connection that failed is noticed by the next read of it, not
        // from here, which may be inside an event handler.
        return answered
    }
}
