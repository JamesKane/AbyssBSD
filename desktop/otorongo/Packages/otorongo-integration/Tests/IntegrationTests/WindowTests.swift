// SPDX-License-Identifier: BSD-2-Clause
//
// An AppKit window under the real WindowServer (PHASE3 P3.4): AppKit draws
// the Aqua frame client-side, the WindowServer the shadow; the title bar
// moves the window, the grow box resizes it, the close light closes it, and
// typed keys reach the first responder.

import Testing
import Foundation

@Suite(.serialized) struct WindowTests {
    let ox = Session.windowOrigin.x, oy = Session.windowOrigin.y

    private func session() throws -> Session? {
        if let why = Binaries.missing {
            print("IntegrationTests skipped: \(why)")
            return nil
        }
        return try Session(Binaries.windowServer!, Binaries.app!)
    }

    @Test func aWindowShowsAppKitsFrameAndTheServersShadow() throws {
        guard let s = try session() else { return }
        let f = try #require(s.shownFrame(), "the app never showed its window: \(s.appLines)")
        #expect(f.w == 300 && f.h == 223, "frame = 300 × (200 + 23-point title bar)")
        let cap = try s.capture()
        let desktop = cap.pixel(600, 600)
        // The close light, drawn by AppKit, at its place in the title bar.
        let close = cap.pixel(ox + 15, oy + 10)
        #expect(close.r > close.g + 40 && close.r > close.b + 40, "close light \(close)")
        // The title bar's pinstripes: light grey, not the desktop.
        let bar = cap.pixel(ox + 220, oy + 6)
        #expect(bar.r > 200 && bar.g > 200 && bar.b > 200, "title bar \(bar)")
        // The content view's white.
        let content = cap.pixel(ox + 150, oy + 120)
        #expect(content.r > 250 && content.g > 250 && content.b > 250, "content \(content)")
        // The WindowServer's shadow below the window, darker than the
        // desktop; none above it.
        let below = cap.pixel(ox + 150, oy + f.h + 6)
        #expect(below.b < desktop.b - 20, "shadow below \(below) vs desktop \(desktop)")
        let above = cap.pixel(ox + 150, oy - 3)
        #expect(abs(above.b - desktop.b) <= 3, "nothing above \(above) vs desktop \(desktop)")
    }

    @Test func dragsOnTheTitleBarMoveTheWindow() throws {
        guard let s = try session() else { return }
        _ = try #require(s.shownFrame(), "the app never showed its window: \(s.appLines)")
        try s.pointer(["m \(ox + 200) \(oy + 11)", "p", "m \(ox + 300) \(oy + 111)", "m \(ox + 300) \(oy + 111)", "r"])
        let cap = try s.capture()
        let moved = cap.pixel(ox + 100 + 15, oy + 100 + 10)
        #expect(moved.r > moved.g + 40, "the close light 100 points further on \(moved)")
        let old = cap.pixel(ox + 15, oy + 10)
        #expect(old.b > old.r + 40, "the desktop where the window was \(old)")
    }

    @Test func dragsOnTheGrowBoxResizeTheWindow() throws {
        guard let s = try session() else { return }
        let f = try #require(s.shownFrame(), "the app never showed its window: \(s.appLines)")
        let gx = ox + f.w - 5, gy = oy + f.h - 5
        try s.pointer(["m \(gx) \(gy)", "p", "m \(gx + 60) \(gy + 40)", "m \(gx + 60) \(gy + 40)", "r"])
        let resized = try #require(s.line("resized 360 263"), "app said: \(s.appLines)")
        #expect(resized == "resized 360 263")
    }

    @Test func theCloseLightClosesTheWindow() throws {
        guard let s = try session() else { return }
        _ = try #require(s.shownFrame(), "the app never showed its window: \(s.appLines)")
        try s.pointer(["m \(ox + 15) \(oy + 10)", "p", "r"])
        #expect(s.line("closed") != nil, "app said: \(s.appLines)")
    }

    @Test func typedKeysReachTheFirstResponder() throws {
        guard let s = try session() else { return }
        _ = try #require(s.shownFrame(), "the app never showed its window: \(s.appLines)")
        // A click gives the window the keyboard (the WindowServer focuses on
        // click, PHASE2 P2.5).
        try s.pointer(["m \(ox + 150) \(oy + 120)", "p", "r"])
        try s.type("abc")
        _ = s.line("key c")
        #expect(s.appLines.filter { $0.hasPrefix("key ") } == ["key a", "key b", "key c"], "app said: \(s.appLines)")
    }
}
