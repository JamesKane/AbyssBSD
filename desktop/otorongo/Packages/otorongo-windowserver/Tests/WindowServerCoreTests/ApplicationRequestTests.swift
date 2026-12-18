// SPDX-License-Identifier: BSD-2-Clause
//
// An application hiding and showing itself (otorongo-application-v1, PHASE4
// S2.7), and hearing when the shell does.

import Testing
import Foundation
import CWaylandTestClient
@testable import WindowServerCore

extension Wlroots {
@Suite struct ApplicationRequestTests {
    /// An application behind, and one in front that has bound the protocol.
    private struct Pair {
        let h: Harness
        let back: OpaquePointer, front: OpaquePointer
        let frontWindow: OpaquePointer
        let backTop: Toplevel, frontTop: Toplevel

        init() throws {
            h = try Harness()
            back = try h.connect()
            front = try h.connect()
            (_, backTop) = try h.window(back, app: "org.otorongo.back")
            (frontWindow, frontTop) = try h.window(front, app: "org.otorongo.front")
            _ = h.keyboard
            #expect(tc_application_bind(front))
            let front = front
            #expect(h.spin { tc_application_hidden(front) == 0 }, "told on binding")
        }

        /// Wait for the `n`th event in all, and what it says.
        func answer(_ n: Int32) -> Int32 {
            let front = front
            #expect(h.spin { tc_application_events(front) >= n })
            h.spin(frames: 2)
            #expect(tc_application_events(front) == n, "exactly one answer each")
            return tc_application_hidden(front)
        }
    }

    @Test func hidingTakesTheWindowsDownAndMovesOn() throws {
        let p = try Pair()
        tc_application_hide(p.front)
        #expect(p.answer(2) == 1)
        #expect(p.h.compositor.hiddenApps == [p.frontTop.app])
        #expect(p.frontTop.mapped && !p.frontTop.visible)
        #expect(p.h.seat.focused === p.backTop)
    }

    @Test func everyRequestIsAnsweredEvenOneThatChangesNothing() throws {
        let p = try Pair()
        tc_application_unhide(p.front, false)
        #expect(p.answer(2) == 0)
        tc_application_hide(p.front)
        tc_application_hide(p.front)
        #expect(p.answer(4) == 1)
    }

    @Test func unhideBringsItForwardOnlyWhenAsked() throws {
        let p = try Pair()
        tc_application_hide(p.front)
        #expect(p.answer(2) == 1)
        tc_application_unhide(p.front, false)
        #expect(p.answer(3) == 0)
        #expect(p.frontTop.visible && p.h.seat.focused === p.backTop)
        tc_application_hide(p.front)
        #expect(p.answer(4) == 1)
        tc_application_unhide(p.front, true)
        #expect(p.answer(5) == 0)
        #expect(p.h.spin { p.h.seat.focused === p.frontTop })
        #expect(p.h.compositor.visibleToplevelsFrontToBack.first === p.frontTop)
    }

    @Test func theShellsHideAndShowAllAreHeard() throws {
        let p = try Pair()
        p.h.compositor.setHidden(app: p.frontTop.app, true)
        #expect(p.answer(2) == 1)
        p.h.compositor.showAll()
        #expect(p.answer(3) == 0)
    }

    /// What the server says in answer to a request goes out as soon as the
    /// request is handled, not at the end of the next frame: while it waits
    /// for a frame, a client's round trip mustn't cost one.
    @Test func anAnswerDoesNotWaitForAFrame() throws {
        let p = try Pair()
        tc_application_hide(p.front)
        _ = tc_pump(p.front)                       // sent
        let server = p.h.server
        var heard = false
        for _ in 0..<50 where !heard {
            server.session.dispatchPending()       // no frame is served
            _ = tc_pump(p.front)
            heard = tc_application_hidden(p.front) == 1
            usleep(1_000)
        }
        #expect(heard)
    }

    @Test func showAllWithNothingInFrontBringsTheTopWindowForward() throws {
        let p = try Pair()
        p.h.compositor.setHidden(app: p.backTop.app, true)
        tc_application_hide(p.front)
        #expect(p.answer(2) == 1)
        #expect(p.h.spin { p.h.compositor.frontApplication == 0 })
        p.h.compositor.showAll()
        #expect(p.h.spin { p.h.seat.focused === p.frontTop })
    }

    /// A launcher's child joins its application, hidden or not, and learns
    /// which; then both connections hear alike.
    @Test func aJoiningConnectionLearnsTheApplicationIsHidden() throws {
        let p = try Pair()
        let child = try p.h.connect()
        _ = try p.h.window(child, app: "org.otorongo.front")
        #expect(tc_application_bind(child))
        #expect(p.h.spin { tc_application_hidden(child) == 0 })
        tc_application_hide(p.front)
        #expect(p.answer(2) == 1)
        let top = try #require(p.h.compositor.toplevels.last)
        #expect(tc_application_hidden(child) == 0, "still its own application")
        p.h.compositor.join(client: top.client, to: p.frontTop.app)
        #expect(p.h.spin { tc_application_hidden(child) == 1 })
        tc_application_unhide(child, false)
        #expect(p.answer(3) == 0)
        #expect(p.h.spin { tc_application_hidden(child) == 0 })
    }

    /// Asked with no window yet: its first one is not shown.
    @Test func aWindowMappedWhileHiddenStaysDown() throws {
        let p = try Pair()
        tc_application_hide(p.front)
        #expect(p.answer(2) == 1)
        let (_, second) = try p.h.window(p.front, title: "Second", app: "org.otorongo.front")
        #expect(!second.visible && p.h.seat.focused === p.backTop)
    }
}
}
