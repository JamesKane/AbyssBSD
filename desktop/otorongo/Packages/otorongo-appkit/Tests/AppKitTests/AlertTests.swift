// SPDX-License-Identifier: BSD-2-Clause
//
// NSAlert and the modal loop under it (PHASE4 S5). The loop is run for real,
// and ended by a zero-delay timer that acts as the person would, so each test
// takes a few milliseconds.

import Foundation
import Testing
@_spi(Otorongo) @testable import AppKit

@MainActor @Suite(.serialized) struct AlertTests {
    private func alert(_ titles: String...) -> NSAlert {
        _ = freshApp()
        let alert = NSAlert()
        alert.messageText = "Are you sure you want to log out?"
        alert.informativeText = "Your work will be saved."
        for title in titles { alert.addButton(withTitle: title) }
        return alert
    }

    @Test func theDefaultsAreThePagesAndButtonsAreAddedFromTheRight() {
        let alert = alert("Log Out", "Cancel", "Don't Save", "More")
        #expect(alert.alertStyle == .warning && alert.icon == nil)
        #expect(alert.buttons.map(\.title) == ["Log Out", "Cancel", "Don't Save", "More"])
        #expect(alert.buttons.map(\.tag) == [1000, 1001, 1002, 1003])
        #expect(alert.buttons.map(\.keyEquivalent) == ["\r", "\u{1b}", "d", ""])
        #expect(alert.buttons[2].keyEquivalentModifierMask == .command)
        // The first of them being "Don't Save" it is Return's only.
        let first = NSAlert()
        #expect(first.addButton(withTitle: "Don't Save").keyEquivalent == "\r")
        #expect(NSApplication.ModalResponse.alertFirstButtonReturn != .alertSecondButtonReturn)
    }

    /// Jaguar's `logout`: 417 wide, the icon 54 at 17, 14, the default 99
    /// wide with its edge 21 in, Cancel 90 wide, the words from 104.
    @Test func itIsLaidOutAsTheFinderAlertIs() throws {
        let alert = alert("Log Out", "Cancel")
        let window = alert.window
        #expect(window is NSPanel && window.contentView?.frame.size == NSSize(width: 417, height: 128))
        #expect(alert.buttons[0].frame == NSRect(x: 303, y: 12, width: 99, height: 32))
        #expect(alert.buttons[1].frame == NSRect(x: 211, y: 12, width: 90, height: 32))
        let content = try #require(window.contentView)
        let picture = try #require(content.subviews.compactMap { $0 as? NSImageView }.first)
        #expect(picture.frame == NSRect(x: 17, y: 128 - 68, width: 54, height: 54))
        let words = content.subviews.compactMap { $0 as? NSTextField }
        #expect(words.map(\.stringValue) == ["Are you sure you want to log out?", "Your work will be saved."])
        #expect(words.allSatisfy { $0.frame.minX == 102 })
    }

    @Test func longWordsMakeItTallerAndNoButtonsMakesOK() {
        _ = freshApp()
        let alert = NSAlert()
        alert.messageText = String(repeating: "wordy ", count: 40)
        let tall = alert.window.contentView!.frame.height
        #expect(tall > 128)
        #expect(alert.buttons.map(\.title) == ["OK"])
        #expect(alert.buttons[0].frame.width == 99)
    }

    @Test func aClickOnTheFirstButtonReturnsTheFirstResponse() {
        let alert = alert("Log Out", "Cancel")
        _onNextLoopTurn { alert.buttons[0].performClick(nil) }
        #expect(alert.runModal() == .alertFirstButtonReturn)
        #expect(NSApp.modalWindow == nil && !alert.window.isVisible)
    }

    @Test func aClickOnTheSecondOneReturnsTheSecond() {
        let alert = alert("Log Out", "Cancel")
        _onNextLoopTurn { alert.buttons[1].performClick(nil) }
        #expect(alert.runModal() == .alertSecondButtonReturn)
    }

    @Test func returnAndEscapeAreTheDefaultAndTheCancel() {
        let alert = alert("Log Out", "Cancel")
        let panel = alert.window
        _onNextLoopTurn { NSApp.sendEvent(key("\u{1b}", in: panel)) }
        #expect(alert.runModal() == .alertSecondButtonReturn)
        _onNextLoopTurn { NSApp.sendEvent(key("\r", in: panel)) }
        #expect(alert.runModal() == .alertFirstButtonReturn)
    }

    @Test func aTagTheProgramGaveIsTheResponse() {
        let alert = alert("One")
        alert.buttons[0].tag = 77
        _onNextLoopTurn { alert.buttons[0].performClick(nil) }
        #expect(alert.runModal().rawValue == 77)
    }

    @Test func onlyTheModalWindowHearsThePointerWhileItRuns() {
        let alert = alert("OK")
        let other = window()
        let button = NSButton(frame: NSRect(x: 10, y: 10, width: 80, height: 24))
        var hits = 0
        let counter = Counter { hits += 1 }
        button.target = counter
        button.action = Selector("hit:")
        other.contentView?.addSubview(button)
        other.makeKeyAndOrderFront(nil)
        let at = button.convert(NSPoint(x: 20, y: 10), to: nil)
        click(at, in: other)
        #expect(hits == 1, "it hears before")
        _onNextLoopTurn {
            #expect(NSApp.modalWindow === alert.window)
            click(at, in: other)
            #expect(hits == 1, "the window behind is deaf")
            alert.buttons[0].performClick(nil)
        }
        alert.runModal()
        other.makeKeyAndOrderFront(nil)
        click(at, in: other)
        #expect(hits == 2, "and hears again after")
    }

    @Test func theLoopIsStoppedWithACodeOrAborted() {
        let alert = alert("OK")
        _onNextLoopTurn { NSApp.stopModal(withCode: .OK) }
        #expect(alert.runModal() == .OK)
        _onNextLoopTurn { NSApp.stopModal() }
        #expect(alert.runModal() == .stop)
        _onNextLoopTurn { NSApp.abortModal() }
        #expect(alert.runModal() == .abort)
    }

    @Test func stoppingWithNoLoopIsNothing() {
        _ = freshApp()
        NSApp.stopModal()
        NSApp.abortModal()
        #expect(NSApp.modalWindow == nil)
    }
}

@Responder
private final class Counter: NSObject {
    let body: () -> Void
    init(_ body: @escaping () -> Void) { self.body = body }
    @IBAction func hit(_ sender: Any?) { body() }
}
