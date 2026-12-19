// SPDX-License-Identifier: BSD-2-Clause
//
// The real menu bar (SystemUIServer, PHASE4 S2.5) over Currency Converter
// under a headless WindowServer. The fonts are substitutes, so the pointer
// is only sent where text widths don't matter: the system menu, just right
// of it (the application menu), and rows of an open menu; the other menus
// are reached with the arrows.

import Testing
import Foundation

extension Sessions {
@Suite(.serialized) struct LiveMenuBarTests {
    /// The bar, with Currency Converter in front and its menus on the bar.
    private func session() throws -> (Session, app: Process)? {
        let missing = (Binaries.missing.map { [$0] } ?? [])
            + (Binaries.menuBar == nil ? ["SystemUIServer (build otorongo-shell)"] : [])
            + (Binaries.currencyConverter == nil ? ["CurrencyConverter (build otorongo-samples)"] : [])
        if !missing.isEmpty {
            print("LiveMenuBarTests skipped: \(missing.joined(separator: "; "))")
            return nil
        }
        // No menu extras: their own test starts them.
        let s = try Session(Binaries.windowServer!, Binaries.menuBar!,
                            appEnvironment: ["OTO_MENUBAR_TRACE": "1", "OTO_MENUBAR_EXTRAS": ""],
                            privileged: true, shellApp: true)
        // Both start at once, to keep each test short: the bar hears of the
        // application in front whichever of the two is first.
        let app = try s.launch(Binaries.currencyConverter!)
        try #require(s.said("menubar: titles CurrencyConverter | Edit | Window"), "the bar said: \(s.appLines)")
        return (s, app)
    }

    /// The application menu's title starts at x 45; its menu hangs there.
    private let title = "m 52 10"
    /// A row of the application menu: About, a separator, Hide, a separator,
    /// Quit.
    private let hideY: Int = 22 + 4 + 19 + 12 + 9
    private var hideRow: String { "m 100 \(hideY)" }
    private var quitRow: String { "m 100 \(hideY + 19 + 12)" }

    @Test func theFrontApplicationsMenuOpensAndItsCommandActs() throws {
        guard let (s, app) = try session() else { return }
        try s.pointer([title, "p", "r"])
        #expect(s.said("menubar: open 1"), "\(s.appLines)")
        try s.pointer([quitRow, "p", "r"])
        #expect(s.said("menubar: chose Quit CurrencyConverter"), "\(s.appLines)")
        #expect(Session.wait(10) { !app.isRunning }, "the application is still running")
        #expect(s.said("menubar: titles Finder"), "\(s.appLines)")
    }

    /// → and ← open neighbouring menus with the button up (a second popup
    /// with no new press), and the keys stay the bar's from one to the next,
    /// even those typed before the next menu is on screen.
    @Test func theArrowsWalkTheBarAndChoose() throws {
        guard let (s, _) = try session() else { return }
        try s.pointer([title, "p", "r"])
        try #require(s.said("menubar: open 1"), "\(s.appLines)")
        try s.keys([106])                       // →
        #expect(s.said("menubar: open 2"), "\(s.appLines)")
        // At once, with Edit's menu perhaps not yet on screen: on to Window,
        // up to its last item and Return. (Edit's own are disabled with
        // nothing being edited.)
        try s.keys([106, 103, 28])              // → ↑ Return
        #expect(s.said("menubar: open 3"), "\(s.appLines)")
        #expect(s.said("menubar: chose Minimize"), "\(s.appLines)")
    }

    @Test func aPressOnTheOpenTitleClosesItAndTheNextOpensItAgain() throws {
        guard let (s, _) = try session() else { return }
        try s.pointer([title, "p", "r"])
        try #require(s.said("menubar: open 1"), "\(s.appLines)")
        try s.pointer(["p", "r"])
        #expect(s.said("menubar: closed"), "\(s.appLines)")
        try s.pointer(["p", "r"])
        #expect(s.said("menubar: open 1", times: 2), "\(s.appLines)")
    }

    /// The bar starts its extras' helpers; the clock's item comes to the
    /// right end and its menu opens there. (On Linux, and with no mixer,
    /// there is no volume item.)
    @Test func theClockComesToTheRightEndAndOpens() throws {
        if Binaries.missing != nil || Binaries.menuBar == nil { return }
        let s = try Session(Binaries.windowServer!, Binaries.menuBar!, appEnvironment: ["OTO_MENUBAR_TRACE": "1"],
                            privileged: true, shellApp: true)
        // The wait covers the bar's own start, as long as the other tests
        // give it: with 0.6 it failed with nothing said yet when other
        // suites ran beside it.
        let shown = Session.wait(10) { s.appLines.contains { Self.isClock($0) } }
        try #require(shown, "no clock: \(s.appLines)")
        // The clock is last: 12 from the display's edge, and wider than this.
        try s.pointer(["m \(1024 - 12 - 20) 10", "p", "r"])
        // The system menu is 0 and the name (Finder, with nothing in front)
        // 1; the clock follows.
        #expect(s.said("menubar: open 2"), "\(s.appLines)")
    }

    /// "menubar: extras Wed 4:10 PM".
    private static func isClock(_ line: String) -> Bool {
        line.hasPrefix("menubar: extras ") && (line.hasSuffix(" AM") || line.hasSuffix(" PM"))
    }

    /// With no shell that takes switching (the Dock does), the WindowServer
    /// cycles the applications itself, and the bar follows.
    @Test func commandTabBringsTheOtherApplicationForward() throws {
        guard let (s, _) = try session() else { return }
        let present = try #require(Binaries.present, "build otorongo-windowserver")
        try s.launch(present, ["2000"])
        try #require(s.said("menubar: titles Present"), "\(s.appLines)")
        try s.keys([15], modifiers: 64)         // ⌘-Tab
        #expect(s.said("menubar: titles CurrencyConverter | Edit | Window", times: 2), "\(s.appLines)")
    }

    /// An idle bar, an AppKit app like any other, sits still. (On FreeBSD
    /// Foundation's own wait spins: AppKit's RunLoopWait.swift.)
    @Test func theIdleBarUsesNextToNoProcessor() throws {
        if Binaries.missing != nil || Binaries.menuBar == nil { return }
        let s = try Session(Binaries.windowServer!, Binaries.menuBar!,
                            appEnvironment: ["OTO_MENUBAR_TRACE": "1", "OTO_MENUBAR_EXTRAS": ""],
                            privileged: true, shellApp: true)
        try #require(s.said("menubar: ready"), "the bar said: \(s.appLines)")
        func used() -> Double {
            let p = Process(), out = Pipe()
            p.executableURL = URL(fileURLWithPath: "/bin/ps")
            p.arguments = ["-o", "time=", "-p", "\(s.appPID)"]
            p.standardOutput = out
            guard (try? p.start()) != nil else { return 0 }
            let text = String(decoding: out.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
            p.awaitExit()
            // [[hh:]mm:]ss[.cc]
            return text.split(separator: ":").reduce(0) {
                $0 * 60 + (Double($1.trimmingCharacters(in: .whitespacesAndNewlines)) ?? 0)
            }
        }
        usleep(120_000)          // past its first drawing
        let before = used()
        usleep(180_000)
        // Spinning is 0.18. (Linux's ps counts whole seconds: there this
        // only catches a long spin.)
        #expect(used() - before < 0.09, "the bar is spinning")
    }

    /// The system menu, at the left end.
    private let systemTitle = "m 27 10"

    /// About This Computer is a window of the bar's own: it takes the
    /// keyboard, and the application stays in front with its menus.
    @Test func aboutThisComputerLeavesTheApplicationInFront() throws {
        guard let (s, _) = try session() else { return }
        try s.pointer([systemTitle, "p", "r"])
        try #require(s.said("menubar: open 0"), "\(s.appLines)")
        try s.keys([108, 28])                   // ↓ Return: the first item
        #expect(s.said("menubar: key About This Computer"), "\(s.appLines)")
        // Its menus are still there to use.
        try s.pointer([title, "p", "r"])
        #expect(s.said("menubar: open 1"), "\(s.appLines)")
        #expect(s.appLines.filter { $0.hasPrefix("menubar: titles") }.last
                == "menubar: titles CurrencyConverter | Edit | Window", "\(s.appLines)")
    }

    /// Log Out asks, and Return agrees (there is no loginwindow here to end
    /// the session: the smoke run has one).
    @Test func logOutAsksInAPanelThatHasTheKeys() throws {
        guard let (s, _) = try session() else { return }
        try s.pointer([systemTitle, "p", "r"])
        try #require(s.said("menubar: open 0"), "\(s.appLines)")
        try s.keys([103, 28])                   // ↑ Return: the last item
        // Twice: AppKit makes it key as it orders it in, and again when the
        // WindowServer, having mapped it, gives it the keyboard.
        try #require(s.said("menubar: key Log Out", times: 2), "\(s.appLines)")
        #expect(!s.appLines.contains("menubar: logging out"))
        try s.keys([28])
        #expect(s.said("menubar: logging out"), "\(s.appLines)")
    }

    /// Jaguar's other way: press on the title, drag to an item, let go. Hide
    /// takes the application off the screen and out of the bar.
    @Test func pressDragAndReleaseChooses() throws {
        guard let (s, _) = try session() else { return }
        try s.pointer([title, "p"])
        try #require(s.said("menubar: open 1"), "\(s.appLines)")
        try s.pointer([hideRow, "m 102 \(hideY)", "r"])
        #expect(s.said("menubar: chose Hide CurrencyConverter"), "\(s.appLines)")
        #expect(s.said("menubar: titles Finder"), "\(s.appLines)")
    }
}
}
