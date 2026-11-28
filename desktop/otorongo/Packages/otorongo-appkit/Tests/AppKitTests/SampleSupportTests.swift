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
