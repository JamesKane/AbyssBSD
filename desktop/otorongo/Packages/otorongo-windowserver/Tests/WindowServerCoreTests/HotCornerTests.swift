// SPDX-License-Identifier: BSD-2-Clause
//
// Hot corners (PHASE7 S7): the tracker and the settings alone, then on a real headless WindowServer with the
// clock and the lock moved by hand. Nothing waits: the dwell timer is never armed in a way a test sees, the test
// calls `hotCornerDwellElapsed` after moving its own clock.

import Foundation
import Testing
import CWlroots
import CWaylandTestClient
@testable import WindowServerCore

@Suite struct HotCornerTrackerTests {
    private let screen = Rect(x: 0, y: 0, width: 1024, height: 768)

    @Test func theFourCornersAreTheFourPixelsAtTheEdges() {
        let c = { HotCornerTracker.corner(atX: $0, y: $1, in: screen) }
        #expect(c(0, 0) == .topLeft && c(1023, 0) == .topRight)
        #expect(c(0, 767) == .bottomLeft && c(1023, 767) == .bottomRight)
        #expect(c(512, 0) == nil && c(0, 300) == nil && c(100, 100) == nil && c(10, 10) == nil)
    }

    @Test func aCornerActsOnceAfterTheDwellAndAgainOnlyAfterLeaving() {
        var t = HotCornerTracker()
        let arrived = t.moved(to: .topLeft, now: 1_000)
        let again = t.moved(to: .topLeft, now: 2_000)                    // still there: not a new arrival
        #expect(arrived && !again)
        let early = t.due(now: 1_000 + HotCornerTracker.dwell - 1)
        #expect(early == nil && t.remaining(now: 1_000) == HotCornerTracker.dwell)
        let first = t.due(now: 1_000 + HotCornerTracker.dwell)
        let second = t.due(now: 9_000_000_000)
        #expect(first == .topLeft && second == nil && t.remaining(now: 9_000_000_000) == nil)
        t.moved(to: nil, now: 9_000_000_001)
        let back = t.moved(to: .topLeft, now: 9_000_000_002)
        let third = t.due(now: 9_000_000_002 + HotCornerTracker.dwell)
        #expect(back && third == .topLeft)
    }

    @Test func passingThroughACornerIntoAnotherRestartsTheDwell() {
        var t = HotCornerTracker()
        t.moved(to: .topLeft, now: 0)
        t.moved(to: nil, now: 100_000_000)
        t.moved(to: .bottomLeft, now: 200_000_000)
        let early = t.due(now: 400_000_000)                               // 0.2 s here, not 0.4 s
        let late = t.due(now: 500_000_000)
        #expect(early == nil && late == .bottomLeft)
    }

    @Test func settingsReadThePanesFile() {
        func plist(_ body: String) -> Data {
            Data("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict>\(body)</dict></plist>".utf8)
        }
        let s = HotCornerSettings(plist: plist("""
            <key>askForPassword</key><integer>1</integer><key>cornerTopLeft</key><integer>1</integer>
            <key>cornerTopRight</key><integer>2</integer><key>cornerBottomLeft</key><integer>3</integer>
            """))
        #expect(s.action(for: .topLeft) == .screenEffect && s.action(for: .topRight) == .none)
        #expect(s.action(for: .bottomLeft) == .expose && s.action(for: .bottomRight) == .none)
        // The effect is the lock, which with no password asked has nothing to guard.
        let open = HotCornerSettings(plist: plist("<key>cornerTopLeft</key><integer>1</integer>"))
        #expect(open.action(for: .topLeft) == .none)
        #expect(s.neverCorners == [false, true, false, false] && s.holdsBackIdle(.topRight) && !s.holdsBackIdle(.topLeft))
        #expect(HotCornerSettings(plist: nil) == HotCornerSettings())
        #expect(HotCornerSettings(plist: Data("not a plist".utf8)) == HotCornerSettings())
        #expect(HotCornerSettings.path(home: "/h", environment: [:]) == "/h/.config/org.otorongo.screensaver.plist")
        #expect(HotCornerSettings.path(home: "/h", environment: ["XDG_CONFIG_HOME": "/x"]) == "/x/org.otorongo.screensaver.plist")
    }
}

extension Wlroots {
@Suite struct HotCornerTests {
    private final class Clock: @unchecked Sendable { var ns: UInt64 = 1_000_000_000 }

    private struct Desk {
        let h: Harness
        let clock = Clock()
        var comp: Compositor { h.compositor }
        let locks = Counter()
        final class Counter: @unchecked Sendable { var n = 0 }

        init(_ settings: HotCornerSettings) throws {
            h = try Harness()
            _ = h.keyboard
            _ = h.pointer
            let clock = self.clock, locks = self.locks
            h.compositor.hotCornerSettings = { settings }
            h.compositor.hotCornerClock = { clock.ns }
            h.compositor.hotCornerLock = { locks.n += 1 }
        }
        var right: Double { Double(comp.layout.bounds.width) - 1 }
        var bottom: Double { Double(comp.layout.bounds.height) - 1 }
        func rest(_ ms: UInt64) { clock.ns += ms * 1_000_000; comp.hotCornerDwellElapsed() }
    }

    private let guarded = HotCornerSettings(corners: [.screenEffect, .expose, .none, .screenEffect], asksForPassword: true)

    @Test func restingInACornerStartsTheEffectOnceAfterTheDwell() throws {
        let d = try Desk(guarded)
        d.h.move(to: 0, 0)
        d.rest(299)
        #expect(d.locks.n == 0)
        d.rest(1)
        #expect(d.locks.n == 1 && d.comp.hotCornerFires.map(\.0) == [.topLeft])
        d.rest(1000)                                       // still there: not again
        #expect(d.locks.n == 1)
        d.h.move(to: 300, 300)
        d.h.move(to: 0, 0)
        d.rest(300)
        #expect(d.locks.n == 2)
    }

    @Test func leavingBeforeTheDwellActsOnNothing() throws {
        let d = try Desk(guarded)
        d.h.move(to: 0, 0)
        d.rest(200)
        d.h.move(to: 300, 300)
        d.rest(1000)
        #expect(d.locks.n == 0 && d.comp.hotCornerFires.isEmpty)
    }

    @Test func aCornerSetToNothingOrNeverDoesNothing() throws {
        let d = try Desk(guarded)
        d.h.move(to: 0, d.bottom)                          // bottom left: none
        d.rest(1000)
        #expect(d.locks.n == 0)
        let open = try Desk(HotCornerSettings(corners: [.screenEffect, .none, .none, .none], asksForPassword: false))
        open.h.move(to: 0, 0)
        open.rest(1000)
        #expect(open.locks.n == 0)
    }

    @Test func aNeverCornerHoldsBackTheIdleLockWhileThePointerIsInIt() throws {
        let never = HotCornerSettings(corners: [.none, .none, .none, .none], asksForPassword: true,
                                      neverCorners: [false, true, false, false])
        let d = try Desk(never)
        #expect(d.comp.idle?.inhibited == false)
        d.h.move(to: d.right, 0)                           // top right: never
        #expect(d.comp.idle?.inhibited == true)
        d.h.move(to: 0, 0)                                 // top left: an ordinary corner
        #expect(d.comp.idle?.inhibited == false)
        d.h.move(to: d.right, 0)
        d.h.move(to: 300, 300)
        #expect(d.comp.idle?.inhibited == false)
    }

    @Test func theBottomRightCornerLocksToo() throws {
        let d = try Desk(guarded)
        d.h.move(to: d.right, d.bottom)
        d.rest(300)
        #expect(d.comp.hotCornerFires.map(\.0) == [.bottomRight] && d.locks.n == 1)
    }

    @Test func aCornerSetToExposeOpensItAndAnotherDwellDoesNotToggleItBack() throws {
        let d = try Desk(guarded)
        let client = try d.h.connect()
        _ = try d.h.window(client, width: 400, height: 300, title: "Alpha", app: "org.otorongo.a")
        d.comp.effectSettings = EffectSettings(reduce: true)
        d.h.move(to: d.right, 0)
        d.rest(300)
        #expect(d.comp.exposeIsOpen && d.locks.n == 0)
        // With Exposé up the corner is not watched: resting there picks nothing and closes nothing.
        d.rest(2000)
        #expect(d.comp.exposeIsOpen && d.comp.hotCornerFires.count == 1)
    }

    @Test func aSettingChangedWhileAwayIsSeenOnTheNextArrival() throws {
        var s = guarded
        let d = try Desk(s)
        d.h.move(to: 0, 0)
        d.rest(300)
        #expect(d.locks.n == 1)
        d.h.move(to: 300, 300)
        s.corners[0] = .none
        d.comp.hotCornerSettings = { s }
        d.h.move(to: 0, 0)
        d.rest(300)
        #expect(d.locks.n == 1)
    }
}
}
