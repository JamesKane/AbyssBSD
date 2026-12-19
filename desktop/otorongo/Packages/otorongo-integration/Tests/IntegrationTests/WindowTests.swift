// SPDX-License-Identifier: BSD-2-Clause
//
// An AppKit window under the real WindowServer (PHASE3 P3.4): AppKit draws
// the Aqua frame client-side, the WindowServer the shadow; the title bar
// moves the window, the grow box resizes it, the close light closes it, and
// typed keys reach the first responder.

import Testing
import Foundation

extension Sessions {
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

    // The lights sit in 15 × 15 boxes at x 8, 30 and 52, y 3 (FrameMetrics):
    // their centres, where the hover symbols cross, are 7 pixels in.
    private var lightCentres: [(x: Int, y: Int)] { [8, 30, 52].map { (ox + $0 + 7, oy + 3 + 7) } }

    private func luma(_ p: (r: Int, g: Int, b: Int)) -> Int { (2126 * p.r + 7152 * p.g + 722 * p.b) / 10000 }

    @Test func theMinimiseLightMinimisesTheWindow() throws {
        guard let s = try session() else { return }
        _ = try #require(s.shownFrame(), "the app never showed its window: \(s.appLines)")
        let c = lightCentres[1]
        try s.pointer(["m \(c.x) \(c.y)", "p", "r"])
        #expect(s.line("miniaturized") != nil, "app said: \(s.appLines)")
        // Minimise hides the window (the Dock comes in Phase 4): the desktop
        // shows where its content was, a frame later. (A capture ends the
        // session, so there is one look.)
        usleep(50_000)
        let p = try s.capture().pixel(ox + 150, oy + 120)
        #expect(p.b > p.r + 40, "the desktop where the window was \(p)")
    }

    @Test func theZoomLightFillsTheUsableArea() throws {
        guard let s = try session() else { return }
        _ = try #require(s.shownFrame(), "the app never showed its window: \(s.appLines)")
        let c = lightCentres[2]
        try s.pointer(["m \(c.x) \(c.y)", "p", "r"])
        let l = try #require(s.line("resized "), "app said: \(s.appLines)")
        let p = l.split(separator: " ").compactMap { Int($0) }
        #expect(p.count == 2 && p[0] > 900 && p[1] > 600, "zoomed to the usable area: \(l)")
        // The zoomed window's close light sits at the usable area's corner,
        // below the 22-point strip kept for the menu bar.
        usleep(50_000)
        let close = try s.capture().pixel(15, 22 + 10)
        #expect(close.r > close.g + 40, "close light at the top left \(close)")
    }

    /// The lights as they are with the pointer away (one session), and with
    /// it at `at`, after `then` (another): a capture ends its session. The
    /// two are independent, so they run at once; one after the other they
    /// took nearly the whole second a test may take.
    private func lights(pointerAt at: (x: Int, y: Int), then: [String] = [])
        throws -> (away: Capture, there: Capture)? {
        guard Binaries.missing == nil, let first = try session(), let second = try session() else { return nil }
        let sessions = [first, second]
        let moves = [["m \(ox + 200) \(oy + 120)"], ["m \(at.x) \(at.y)"] + then]
        let looks = Looks()
        DispatchQueue.concurrentPerform(iterations: 2) { i in
            looks.set(i, Result {
                let s = sessions[i]
                guard s.shownFrame() != nil else { throw SessionError("the app never showed its window: \(s.appLines)") }
                try s.pointer(moves[i])
                usleep(30_000)
                return try s.capture()
            })
        }
        return (try looks.get(0), try looks.get(1))
    }

    @Test func hoveringAnyLightShowsAllThreeSymbols() throws {
        guard let (away, there) = try lights(pointerAt: (lightCentres[1].x, lightCentres[1].y + 4)) else { return }
        for (i, c) in lightCentres.enumerated() {
            let a = luma(away.pixel(c.x, c.y)), b = luma(there.pixel(c.x, c.y))
            #expect(b < a - 30, "light \(i): its symbol darkens the centre (\(a) → \(b))")
        }
    }

    @Test func aPressedLightIsDarker() throws {
        // A point of the close light's gel away from the symbol's strokes,
        // compared hovered (away: the pointer is not over it, so compare
        // pressed against the plain light) and pressed.
        let c = lightCentres[0], gel = (x: c.x, y: c.y + 4)
        guard let (plain, pressed) = try lights(pointerAt: gel, then: ["p"]) else { return }
        let a = luma(plain.pixel(gel.x, gel.y)), b = luma(pressed.pixel(gel.x, gel.y))
        #expect(b < a - 10, "pressed is darker: \(a) → \(b)")
    }

    @Test func releasingOffAPressedLightDoesNothing() throws {
        guard let s = try session() else { return }
        _ = try #require(s.shownFrame(), "the app never showed its window: \(s.appLines)")
        let c = lightCentres[0]
        try s.pointer(["m \(c.x) \(c.y)", "p", "m \(ox + 200) \(oy + 120)", "r"])
        #expect(s.line("closed", within: 0.2) == nil, "released off the light, nothing closes: \(s.appLines)")
        let close = try s.capture().pixel(c.x - 4, c.y)
        #expect(close.r > close.g + 40, "the window is still there \(close)")
    }

    @Test func typedKeysReachTheFirstResponder() throws {
        guard let s = try session() else { return }
        _ = try #require(s.shownFrame(), "the app never showed its window: \(s.appLines)")
        // A new window has the keyboard at once, as in Jaguar: no click.
        try s.type("abc")
        _ = s.line("key c")
        #expect(s.appLines.filter { $0.hasPrefix("key ") } == ["key a", "key b", "key c"], "app said: \(s.appLines)")
    }

    // MARK: Menus (MenuTracking's Wayland seam: xdg_popups)

    /// Click into the window, type "m", and return the menu's top-left on
    /// the screen.
    private func openMenu(_ s: Session) throws -> (x: Int, y: Int)? {
        try s.pointer(["m \(ox + 150) \(oy + 120)", "p", "r"])
        try s.type("m")
        guard let l = s.line("menu at ") else { return nil }
        let p = l.split(separator: " ").compactMap { Int($0) }
        return p.count == 2 ? (ox + p[0], oy + p[1]) : nil
    }

    @Test func aMenuOpensAsAPopupAndAClickChooses() throws {
        guard let s = try session() else { return }
        _ = try #require(s.shownFrame(), "the app never showed its window: \(s.appLines)")
        let m = try #require(try openMenu(s), "no menu: \(s.appLines)")
        // Beta is the second row: padding 4, rows 19 points high.
        let beta = m.y + 4 + 19 + 9
        try s.pointer(["m \(m.x + 40) \(beta)", "m \(m.x + 41) \(beta)", "p", "r"])
        #expect(s.line("chose ") == "chose Beta", "app said: \(s.appLines)")
    }

    /// An NSPopUpButton opens its menu as a popup on a press, and a click
    /// on a row selects it and sends the button's action.
    @Test func aPopUpButtonChoosesByClick() throws {
        guard let s = try session() else { return }
        _ = try #require(s.shownFrame(), "the app never showed its window: \(s.appLines)")
        // The button: 160…280 across, 27…50 down from the content's top-left,
        // which is 23 points (the title bar) below the window's.
        try s.pointer(["m \(ox + 200) \(oy + 23 + 38)", "p", "r"])
        let l = try #require(s.line("popup menu at "), "no menu: \(s.appLines)")
        let p = l.split(separator: " ").compactMap { Int($0) }
        try #require(p.count == 2)
        // Yen is the third row: padding 4, rows 19 points high.
        let yen = oy + p[1] + 4 + 2 * 19 + 9
        try s.pointer(["m \(ox + p[0] + 40) \(yen)", "m \(ox + p[0] + 41) \(yen)", "p", "r"])
        #expect(s.line("popup Y") == "popup Yen", "app said: \(s.appLines)")
    }

    /// An open menu lies over Jaguar's menu shadow, drawn by the
    /// WindowServer (PHASE2 P2.10): just below its last row the window's
    /// white is darkened, well below it is not.
    @Test func anOpenMenuHasTheMenuShadow() throws {
        guard let s = try session() else { return }
        _ = try #require(s.shownFrame(), "the app never showed its window: \(s.appLines)")
        let m = try #require(try openMenu(s), "no menu: \(s.appLines)")
        let cap = try s.capture()
        // OTO_MENU_CAPTURE=<file.ppm> keeps the capture, to look at.
        if let out = ProcessInfo.processInfo.environment["OTO_MENU_CAPTURE"] {
            var ppm = Array("P6\n\(cap.width) \(cap.height)\n255\n".utf8)
            ppm += cap.rgb
            FileManager.default.createFile(atPath: out, contents: Data(ppm))
        }
        // Three rows of 19 points and 4 of padding above and below.
        let bottom = m.y + 4 + 3 * 19 + 4
        let under = cap.pixel(m.x + 40, bottom + 2), clear = cap.pixel(m.x + 40, bottom + 20)
        #expect(clear.r > 0xF0 && clear.g > 0xF0, "the window's white well below: \(clear)")
        #expect(under.r < clear.r - 8, "the shadow just below the menu: \(under) against \(clear)")
    }

    @Test func theKeyboardChoosesInAMenu() throws {
        guard let s = try session() else { return }
        _ = try #require(s.shownFrame(), "the app never showed its window: \(s.appLines)")
        _ = try #require(try openMenu(s), "no menu: \(s.appLines)")
        try s.keys([108, 108, 28])                  // Down, Down, Return
        #expect(s.line("chose ") == "chose Beta", "app said: \(s.appLines)")
    }

    // MARK: The run loop after dispatchMain()

    /// AppKit run from an async main: the main actor's loop is not the main
    /// queue's, so the Wayland connection must be served on that loop.
    @Test func anAsyncMainIsServedToo() throws {
        guard Binaries.missing == nil else { return }
        let s = try Session(Binaries.windowServer!, Binaries.app!, appEnvironment: ["OTO_IT_ASYNC": "1"])
        _ = try #require(s.shownFrame(), "the app never showed its window: \(s.appLines)")
        try s.pointer(["m \(ox + 150) \(oy + 120)", "p", "r"])
        try s.type("xy")
        _ = s.line("key y")
        #expect(s.appLines.filter { $0.hasPrefix("key ") } == ["key x", "key y"], "app said: \(s.appLines)")
    }
}
}

/// Two threads' results, one slot each.
private final class Looks: @unchecked Sendable {
    private let lock = NSLock()
    private var results: [Int: Result<Capture, any Error>] = [:]
    func set(_ i: Int, _ r: Result<Capture, any Error>) { lock.withLock { results[i] = r } }
    func get(_ i: Int) throws -> Capture { try lock.withLock { try results[i]!.get() } }
}
