// SPDX-License-Identifier: BSD-2-Clause
//
// The running applications, as every client may have them
// (otorongo-workspace-v1, PHASE4 S5.5, **Proposed**): NSWorkspace's list.
// Its members are the applications the WindowServer keeps something about
// (`appMemory`): from the first window on screen, or the first word of
// where its menus are, until the last connection ends.

import CWlroots

/// One application in the listing.
struct WorkspaceEntry: Equatable {
    var app: UInt32
    var process: Int32
    var appID: String
    var hidden: Bool
    var active: Bool
}

extension Compositor {
    var workspaceListing: [WorkspaceEntry] {
        let front = frontApplication
        return appMemory.keys.sorted().compactMap { app in
            guard let memory = appMemory[app], !isShellApplication(app) else { return nil }
            return WorkspaceEntry(app: app, process: connectedProcess(of: app, first: memory.process),
                                  appID: Self.sentAppID(memory.appID),
                                  hidden: hiddenApps.contains(app), active: app == front)
        }
    }

    /// The process `app` is listed by: the one it was first known by while a
    /// connection of that process's remains, else another's. Never one with
    /// none, whose number may be somebody else's by now.
    private func connectedProcess(of app: UInt32, first: Int32) -> Int32 {
        let connected = appNumbers.compactMap { client, n in n == app ? Int32(tw_client_process(client)) : nil }
            .filter { $0 > 0 }
        return connected.contains(first) ? first : connected.min() ?? 0
    }

    private func isShellApplication(_ app: UInt32) -> Bool {
        guard let privileged else { return false }
        return appNumbers.contains { $0.value == app && tw_client_is_privileged(privileged, $0.key) }
    }

    func makeWorkspace() {
        workspace = tw_workspace_create(session.display, Unmanaged.passUnretained(self).toOpaque()) { ctx, resource in
            guard let ctx, let resource else { return }
            let c = Unmanaged<Compositor>.fromOpaque(ctx).takeUnretainedValue()
            c.send(c.workspaceListing, to: resource)
            // What this one has may differ from what was last pushed: the
            // next change is sent to all, whatever it comes to.
            c.lastWorkspaceListing = nil
        }
        if workspace == nil { ServerLog.say("otorongo_workspace_v1: could not create the global") }
    }

    private func send(_ listing: [WorkspaceEntry], to resource: UnsafeMutablePointer<wl_resource>) {
        for e in listing {
            tw_workspace_send_application(resource, e.app, e.process, e.appID,
                                          (e.hidden ? 1 : 0) | (e.active ? 2 : 0))
        }
        tw_workspace_send_done(resource)
    }

    /// The listing may have changed. It is compared once everything already
    /// received has been handled, and sent only if it differs: a retitled
    /// window wakes nobody.
    func workspaceChanged() {
        guard workspaceSource == nil, let workspace, tw_workspace_each(workspace, nil, nil) > 0 else { return }
        workspaceSource = wl_event_loop_add_idle(wl_display_get_event_loop(session.display), { data in
            guard let data else { return }
            Unmanaged<Compositor>.fromOpaque(data).takeUnretainedValue().pushWorkspace()
        }, Unmanaged.passUnretained(self).toOpaque())
    }

    private func pushWorkspace() {
        workspaceSource = nil          // an idle source goes once it has run
        let listing = workspaceListing
        guard listing != lastWorkspaceListing, let workspace else { return }
        lastWorkspaceListing = listing
        struct Push { let compositor: Compositor; let listing: [WorkspaceEntry] }
        var push = Push(compositor: self, listing: listing)
        withUnsafeMutablePointer(to: &push) { p in
            _ = tw_workspace_each(workspace, { ctx, resource in
                guard let ctx, let resource else { return }
                let push = ctx.assumingMemoryBound(to: Push.self).pointee
                push.compositor.send(push.listing, to: resource)
            }, p)
        }
        workspacePushes += 1
    }
}
