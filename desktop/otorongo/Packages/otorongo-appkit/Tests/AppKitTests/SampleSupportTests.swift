// SPDX-License-Identifier: BSD-2-Clause
//
// What the Currency Converter sample (PHASE3 P3.9) asks of AppKit beyond
// the controls: hiding and unhiding, the standard About panel, and the
// field editor's Edit-menu validation.

import Testing
import Foundation
@testable @_spi(Otorongo) import AppKit

@MainActor @Suite(.serialized) struct SampleSupportTests {
    @Test func hideOrdersOutEveryVisibleWindowAndUnhideBringsThemBack() {
        _ = freshApp()
        let a = window(), b = window(), hidden = window()
        a.orderFront(nil); b.makeKeyAndOrderFront(nil)
        NSApp.hide(nil)
        #expect(NSApp.isHidden && !a.isVisible && !b.isVisible && !hidden.isVisible)
        NSApp.unhide(nil)
        #expect(!NSApp.isHidden && a.isVisible && b.isVisible && !hidden.isVisible)
        #expect(NSApp.keyWindow === b, "the last one is key again")
    }

    /// Where the system hides apps, AppKit asks it and leaves the windows
    /// ordered in, and takes its word for what happened.
    @Test func whereTheSystemHidesAppsItIsAskedAndBelieved() {
        let system = freshApp()
        system.hidesApplications = true
        let heard = HideListener()
        NSApp.delegate = heard
        let a = window()
        a.orderFront(nil)
        let backend = system.backends.last!
        NSApp.hide(nil)
        #expect(NSApp.isHidden && !a.isVisible && backend.isShown, "ordered in, not on screen")
        NSApp._systemHidApplication(true)            // the answer
        #expect(heard.said == ["will hide", "did hide"])
        // Show All, in the menu bar.
        NSApp._systemHidApplication(false)
        #expect(!NSApp.isHidden && a.isVisible && backend.isShown)
        #expect(heard.said.suffix(2) == ["will unhide", "did unhide"])
        NSApp.hide(nil)
        NSApp._systemHidApplication(true)
        NSApp.unhideWithoutActivation()
        NSApp._systemHidApplication(false)
        NSApp.hide(nil)
        NSApp._systemHidApplication(true)
        NSApp.unhide(nil)
        NSApp._systemHidApplication(false)
        #expect(system.hideRequests.map(\.hidden) == [true, true, false, true, false])
        #expect(system.hideRequests.filter { !$0.hidden }.map(\.activate) == [false, true])
    }

    /// Hidden and shown again before the first answer is in: that answer
    /// doesn't hide it again.
    @Test func aLateAnswerDoesNotUndoALaterRequest() {
        let system = freshApp()
        system.hidesApplications = true
        let heard = HideListener()
        NSApp.delegate = heard
        NSApp.hide(nil)
        NSApp.unhide(nil)
        NSApp._systemHidApplication(true)
        #expect(!NSApp.isHidden)
        NSApp._systemHidApplication(false)
        #expect(!NSApp.isHidden)
        #expect(heard.said == ["will hide", "did hide", "will unhide", "did unhide"])
    }

    @Test func theStandardAboutPanelNamesTheApplication() throws {
        _ = freshApp()
        NSApp.orderFrontStandardAboutPanel(nil)
        let panel = try #require(NSApp.windows.first { $0 is NSPanel })
        #expect(panel.isVisible)
        let texts = panel.contentView?.subviews.compactMap { ($0 as? NSTextField)?.stringValue } ?? []
        #expect(texts.first == (Bundle.main.infoDictionary?["CFBundleName"] as? String
                                ?? ProcessInfo.processInfo.processName))
        // Asked again, the same panel comes forward.
        NSApp.orderFrontStandardAboutPanel(nil)
        #expect(NSApp.windows.filter { $0 is NSPanel }.count == 1)
    }

    /// A panel that isn't released when closed works again when reopened:
    /// events find it by its window number.
    @Test func theAboutPanelWorksAgainAfterClosing() throws {
        _ = freshApp()
        NSApp.orderFrontStandardAboutPanel(nil)
        let panel = try #require(NSApp.windows.first { $0 is NSPanel && $0.isVisible })
        let close = NSPoint(x: 15, y: panel.frame.height - 10)
        click(close, in: panel)
        #expect(!panel.isVisible)
        NSApp.orderFrontStandardAboutPanel(nil)
        #expect(panel.isVisible)
        #expect(NSApp.window(withWindowNumber: panel.windowNumber) === panel)
        click(close, in: panel)
        #expect(!panel.isVisible, "the second click never reached the panel")
    }

    @Test func theFieldEditorEnablesTheEditMenuAsCocoaDoes() throws {
        _ = freshApp()
        let w = window()
        let field = NSTextField(frame: NSRect(x: 10, y: 10, width: 120, height: 22))
        w.contentView?.addSubview(field)
        w.makeKeyAndOrderFront(nil)
        _ = w.makeFirstResponder(field)
        func enabled(_ action: String) -> Bool {
            field.validateMenuItem(NSMenuItem(title: action, action: Selector(action), keyEquivalent: ""))
        }
        #expect(!enabled("selectAll:") && !enabled("copy:") && !enabled("cut:"), "an empty field")
        field.stringValue = "1.5"
        _ = w.makeFirstResponder(field)
        field.selectAll(nil)
        #expect(enabled("selectAll:") && enabled("copy:") && enabled("cut:"), "text, all selected")

        let secure = NSSecureTextField(frame: NSRect(x: 10, y: 40, width: 120, height: 22))
        w.contentView?.addSubview(secure)
        secure.stringValue = "secret"
        _ = w.makeFirstResponder(secure)
        secure.selectAll(nil)
        #expect(!secure.validateMenuItem(NSMenuItem(title: "Copy", action: Selector("copy:"), keyEquivalent: "")),
                "a secure field never copies")
    }
}

@MainActor private final class HideListener: NSObject, NSApplicationDelegate {
    var said: [String] = []
    func applicationWillHide(_ notification: Notification) { said.append("will hide") }
    func applicationDidHide(_ notification: Notification) { said.append("did hide") }
    func applicationWillUnhide(_ notification: Notification) { said.append("will unhide") }
    func applicationDidUnhide(_ notification: Notification) { said.append("did unhide") }
}
