// SPDX-License-Identifier: BSD-2-Clause
//
// While a button is held, the pointer stays with the surface that was
// pressed, and its client hears the release wherever the pointer is then.
// wlroots forgets a held button when the pointer's focus changes, so this is
// the WindowServer's to keep (PHASE4 §11).

import Testing
import CWaylandTestClient
@testable import WindowServerCore

extension Wlroots {
@Suite struct PointerGrabTests {
    @Test func aPressedSurfaceKeepsThePointerOverTheDesktop() throws {
        let h = try Harness()
        let c = try h.connect()
        let (w, t) = try h.window(c)
        h.move(to: Double(t.x) + 10, Double(t.y) + 10)
        h.press()
        h.move(to: Double(t.x) + 10, 700)
        #expect(tc_pointer_focus_is(c, w))
        #expect(tc_pointer_y(c) == 700 - Double(t.surfaceY), "motion in the pressed surface's coordinates")
        h.release()
        #expect(h.spin { tc_releases(c) == 1 })
        // Released: the pointer is where it looks, over nothing of the client's.
        #expect(h.spin { !tc_pointer_focus_is(c, w) })
    }

    @Test func aReleaseOverAFrameReachesThePressedClient() throws {
        let h = try Harness()
        let c = try h.connect()
        let (_, t) = try h.window(c)
        h.move(to: Double(t.x) + 100, Double(t.y) + 10)
        h.press()
        h.move(to: Double(t.x) + 100, Double(t.y) - 10)
        h.release()
        #expect(h.spin { tc_releases(c) == 1 })
        // The wlroots count is back at none: the next click is whole.
        h.move(to: Double(t.x) + 100, Double(t.y) + 10)
        h.click()
        #expect(h.spin { tc_buttons(c) == 2 && tc_releases(c) == 2 })
    }

    /// A drag and drop starts from a held press and runs under wlroots' own
    /// grab; the release over nothing ends it.
    @Test func aDragStartsFromAHeldPressAndEndsAtTheRelease() throws {
        let h = try Harness()
        let c = try h.connect()
        let (w, t) = try h.window(c)
        h.move(to: Double(t.x) + 10, Double(t.y) + 10)
        h.press()
        #expect(tc_start_drag(w))
        #expect(h.spin { h.seat.dragsStarted == 1 })
        h.move(to: Double(t.x) + 10, 700)
        h.release()
        #expect(h.spin { tc_drags_cancelled(c) == 1 }, "dropped on nothing")
        // The pointer works as before.
        h.move(to: Double(t.x) + 10, Double(t.y) + 10)
        h.click()
        #expect(h.spin { tc_pointer_focus_is(c, w) && tc_buttons(c) == 2 })
    }

    @Test func anotherClientHearsNothingOfAHeldPointer() throws {
        let h = try Harness()
        let a = try h.connect(), b = try h.connect()
        let (wa, ta) = try h.window(a, width: 100, height: 100)
        let (wb, tb) = try h.window(b, width: 300, height: 200)
        // The part of B that the smaller window A, behind it, doesn't reach.
        let bx = Double(tb.x) + 280, by = Double(tb.y) + 180
        // A is under B: press where only A is.
        h.move(to: Double(ta.x) + 5, Double(ta.y) + 5)
        h.press()
        h.move(to: bx, by)
        #expect(tc_pointer_focus_is(a, wa) && !tc_pointer_focus_is(b, wb))
        h.release()
        // Without another motion, the window under the pointer has it.
        #expect(h.spin { tc_pointer_focus_is(b, wb) })
        #expect(tc_releases(a) == 1 && tc_releases(b) == 0)
    }
}
}
