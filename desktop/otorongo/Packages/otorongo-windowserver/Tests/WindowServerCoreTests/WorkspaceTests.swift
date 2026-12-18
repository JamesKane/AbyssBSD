// SPDX-License-Identifier: BSD-2-Clause
//
// The running applications, as any client has them (otorongo-workspace-v1,
// PHASE4 S5.5).

#if canImport(Glibc)
import Glibc
#endif
import Testing
import CWaylandTestClient
@testable import WindowServerCore

extension Wlroots {
@Suite struct WorkspaceTests {
    private struct Listed: Equatable {
        var appID: String
        var hidden = false
        var active = false
    }

    private struct Watcher {
        let h: Harness
        let client: OpaquePointer

        init(privileged: Bool = false) throws {
            h = try Harness(privileged: privileged)
            client = try h.connect()
            #expect(tc_workspace_bind(client), "an ordinary client is offered it")
        }

        var listed: [Listed] {
            (0..<tc_workspace_count(client)).map { i in
                let state = tc_workspace_state(client, i)
                return Listed(appID: String(cString: tc_workspace_app_id(client, i)),
                              hidden: state & 1 != 0, active: state & 2 != 0)
            }
        }

        func told(_ expected: [Listed]) -> Bool {
            h.spin { tc_workspace_listings(client) > 0 && listed == expected }
        }
    }

    @Test func anOrdinaryClientHearsWhatRunsWhatIsInFrontAndWhatIsHidden() throws {
        let w = try Watcher()
        #expect(w.told([]), "at once, with nothing there")
        let one = try w.h.connect()
        let (_, first) = try w.h.window(one, app: "org.otorongo.one")
        #expect(w.told([Listed(appID: "org.otorongo.one", active: true)]))
        #expect(tc_workspace_pid(w.client, 0) == getpid())
        #expect(tc_workspace_app(w.client, 0) == first.app)
        let two = try w.h.connect()
        _ = try w.h.window(two, app: "org.otorongo.two")
        #expect(w.told([Listed(appID: "org.otorongo.one"), Listed(appID: "org.otorongo.two", active: true)]))
        // The order stays when the front changes.
        w.h.compositor.activate(app: first.app)
        #expect(w.told([Listed(appID: "org.otorongo.one", active: true), Listed(appID: "org.otorongo.two")]))
        w.h.compositor.setHidden(app: first.app, true)
        #expect(w.told([Listed(appID: "org.otorongo.one", hidden: true),
                        Listed(appID: "org.otorongo.two", active: true)]))
        w.h.disconnect(two)
        #expect(w.told([Listed(appID: "org.otorongo.one", hidden: true)]))
    }

    /// Closing its windows doesn't end an application: only its connection
    /// ending does, so that a window that goes before the next comes is not
    /// a quit and a launch.
    @Test func anApplicationStaysListedUntilItsConnectionEnds() throws {
        let w = try Watcher()
        let app = try w.h.connect()
        let (window, _) = try w.h.window(app, app: "org.otorongo.splash")
        #expect(w.told([Listed(appID: "org.otorongo.splash", active: true)]))
        tc_window_destroy(window)
        #expect(w.told([Listed(appID: "org.otorongo.splash")]))
        w.h.disconnect(app)
        #expect(w.told([]))
    }

    @Test func aChangeThatSaysNothingNewIsNotSent() throws {
        let w = try Watcher()
        let app = try w.h.connect()
        let (window, _) = try w.h.window(app, app: "org.otorongo.one")
        #expect(w.told([Listed(appID: "org.otorongo.one", active: true)]))
        w.h.spin(frames: 4)
        let before = (w.h.compositor.workspacePushes, tc_workspace_listings(w.client))
        tc_window_set_title(window, "Renamed")
        _ = try w.h.window(app, title: "Two", app: "org.otorongo.one")
        w.h.spin(frames: 4)
        #expect(w.h.compositor.workspacePushes == before.0)
        #expect(tc_workspace_listings(w.client) == before.1)
    }

    @Test func theShellsProcessesAreNotApplicationsInIt() throws {
        let w = try Watcher(privileged: true)
        let shell = try w.h.connectPrivileged()
        _ = try w.h.window(shell, app: "org.otorongo.bar")
        let app = try w.h.connect()
        _ = try w.h.window(app, app: "org.otorongo.one")
        #expect(w.told([Listed(appID: "org.otorongo.one", active: true)]))
    }

    /// An application can span connections, and the one it was first known
    /// by can end: its process, whose number may be used again, mustn't be
    /// listed any longer.
    @Test func theProcessListedIsOneStillConnected() throws {
        let w = try Watcher()
        let app = try w.h.connect()
        let (_, top) = try w.h.window(app, app: "org.otorongo.one")
        #expect(w.told([Listed(appID: "org.otorongo.one", active: true)]))
        // As if the connection it was first known by were another process's,
        // since ended. (The test's clients are all this process.)
        w.h.compositor.appMemory[top.app]?.process = 0x7FFF_0000
        #expect(w.h.compositor.workspaceListing.map(\.process) == [getpid()])
    }

    /// An app id is the client's own word, of any length it can send.
    @Test func aVeryLongAppIDIsCutBetweenCharacters() throws {
        let w = try Watcher()
        let app = try w.h.connect()
        _ = try w.h.window(app, app: String(repeating: "é", count: 1000))
        #expect(w.told([Listed(appID: String(repeating: "é", count: 127), active: true)]))
    }
}
}
