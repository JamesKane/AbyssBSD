// SPDX-License-Identifier: BSD-2-Clause
//
// Terminal's window and grid view: Jaguar's geometry, the selection and
// copy, and the paste a program sees.

@_spi(Otorongo) import AppKit
import Foundation
import Testing
@testable import TerminalCore
import TerminalEngine

@MainActor
@Suite struct WindowTests {
    @Test func theWindowIsTheReferencesAndHoldsEightyByTwentyFour() {
        let c = TerminalWindowController(titleOverride: "Terminal \u{2014} ttyp1")
        let frame = c.window!.frame
        #expect(frame.size == NSSize(width: 503, height: 365), "commandprompt's window: 23 rows of title and 342 of content")
        #expect(c.terminalView.cellWidth == 6 && c.terminalView.cellHeight == 14)
        #expect(c.session.screen.cols == 80 && c.session.screen.rows == 24)
    }

    @Test func aBiggerWindowGivesTheShellMoreCells() {
        let c = TerminalWindowController()
        c.window!.setContentSize(NSSize(width: 15 + 5 + 100 * 6 + 3, height: 3 + 30 * 14 + 3))
        c.terminalView.fit()
        #expect(c.session.screen.cols == 100 && c.session.screen.rows == 30)
    }

    @Test func selectingAndCopyingGivesTheText() {
        let c = TerminalWindowController()
        c.session.display(Array("$ ls /usr/local/bin\r\nfile\r\n".utf8))
        c.terminalView.selectAll(nil)
        let text = c.terminalView.selectedText
        #expect(text?.hasPrefix("$ ls /usr/local/bin\nfile") == true)
        #expect(c.terminalView.validateMenuItem(NSMenuItem(title: "Copy", action: Selector("copy:"), keyEquivalent: "")))
    }

    @Test func aShellThatEndsLeavesItsWindowSayingSo() throws {
        let c = TerminalWindowController()
        try c.startShell(command: ["/bin/sh", "-c", "exit 0"])
        for _ in 0..<40 where c.session.isRunning { c.session.pump(timeout: 25) }
        #expect(c.session.screen.lines.contains("[Process completed]"))
    }

    @Test func theMenuHasJaguarsTitles() {
        let titles = TerminalMenus.makeMainMenu().items.map(\.title)
        #expect(titles == ["Terminal", "Shell", "Edit", "Scrollback", "Window", "Help"])
    }
}
