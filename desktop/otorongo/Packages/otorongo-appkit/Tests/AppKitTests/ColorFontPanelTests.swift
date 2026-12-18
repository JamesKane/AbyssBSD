// SPDX-License-Identifier: BSD-2-Clause
//
// PHASE5 T3: the colour and font panels.

import Foundation
import Testing
@testable @_spi(Otorongo) import AppKit

@Responder
@MainActor
final class Catcher: NSObject {
    var colours: [NSColor] = []
    var fonts = 0
    @IBAction func changeColor(_ sender: Any?) { if let p = sender as? NSColorPanel { colours.append(p.color) } }
    @IBAction func changeFont(_ sender: Any?) { fonts += 1 }
}

@MainActor @Suite(.serialized)
struct ColorPanelTests {
    @Test func aChangeGoesToTheTargetAndTheNotification() {
        _ = freshApp()
        let panel = NSColorPanel()
        let t = Catcher()
        panel.target = t
        panel.action = Selector("changeColor:")
        final class Count: @unchecked Sendable { var n = 0 }
        let posted = Count()
        let o = NotificationCenter.default.addObserver(forName: NSColorPanel.colorDidChangeNotification, object: panel, queue: nil) { _ in posted.n += 1 }
        defer { NotificationCenter.default.removeObserver(o) }
        panel.color = NSColor(calibratedRed: 1, green: 0, blue: 0, alpha: 1)
        #expect(posted.n == 1 && t.colours.count == 1)
        #expect(panel.color._rgba.r == 1)
    }

    @Test func slidersFieldsAndHexAgree() {
        _ = freshApp()
        let panel = NSColorPanel()
        panel.color = NSColor(calibratedRed: 0, green: 0, blue: 0, alpha: 1)
        let views = panel.contentView!._allSubviews
        let sliders = views.compactMap { $0 as? NSSlider }
        let fields = views.compactMap { $0 as? NSTextField }.filter { $0.isEditable }
        sliders[1].doubleValue = 128
        _ = sliders[1].sendAction(sliders[1].action, to: sliders[1].target)
        #expect(abs(panel.color._rgba.g - 128.0 / 255) < 0.001)
        let hex = fields.first { $0.stringValue.hasPrefix("#") }!
        #expect(hex.stringValue == "#008000")
        hex.stringValue = "#FF8040"
        _ = hex.sendAction(hex.action, to: hex.target)
        #expect(abs(panel.color._rgba.r - 1) < 0.001 && abs(panel.color._rgba.b - 64.0 / 255) < 0.001)
        #expect(sliders[0].doubleValue == 255)
        hex.stringValue = "nope"
        _ = hex.sendAction(hex.action, to: hex.target)
        #expect(hex.stringValue == "#FF8040")
    }

    @Test func anActiveWellTakesWhatThePanelMakes() {
        _ = freshApp()
        let w = window()
        let well = NSColorWell(frame: NSRect(x: 0, y: 0, width: 44, height: 23))
        w.contentView!.addSubview(well)
        well.color = NSColor(calibratedRed: 0, green: 1, blue: 0, alpha: 1)
        well.activate(true)
        #expect(NSColorPanel.shared.color._rgba.g == 1 && NSColorPanel.shared.isVisible)
        NSColorPanel.shared.color = NSColor(calibratedRed: 0, green: 0, blue: 1, alpha: 1)
        #expect(well.color._rgba.b == 1)
        well.deactivate()
        NSColorPanel.shared.orderOut(nil)
    }
}

@MainActor @Suite(.serialized)
struct FontPanelTests {
    @Test func theListsShowTheFontAndChoosingConvertsIt() {
        _ = freshApp()
        let panel = NSFontPanel()
        let t = Catcher()
        let manager = NSFontManager.shared()
        manager.target = t
        defer { manager.target = nil }
        panel.setPanelFont(.systemFont(ofSize: 13), isMultiple: false)
        let tables = panel.contentView!._allSubviews.compactMap { $0 as? NSTableView }
        #expect(tables.count == 3 && tables[0].selectedRow == 0 && tables[2].selectedRow == Int(NSFontPanel.sizes.firstIndex(of: 13)!))
        // Pick 24 pt.
        tables[2].selectRowIndexes(IndexSet(integer: NSFontPanel.sizes.firstIndex(of: 24)!), byExtendingSelection: false)
        #expect(t.fonts == 1 && panel.panelFont.pointSize == 24)
        // Pick Bold.
        tables[1].selectRowIndexes(IndexSet(integer: 1), byExtendingSelection: false)
        #expect(panel.panelFont.isBold && panel.panelFont.pointSize == 24)
        // A family.
        tables[0].selectRowIndexes(IndexSet(integer: 1), byExtendingSelection: false)
        #expect(panel.panelFont.familyName == "Monaco")
    }

    @Test func aTypedSizeConverts() {
        _ = freshApp()
        let panel = NSFontPanel()
        panel.setPanelFont(.systemFont(ofSize: 13), isMultiple: false)
        let field = panel.contentView!._allSubviews.compactMap { $0 as? NSTextField }.first { $0.isEditable }!
        field.stringValue = "17"
        _ = field.sendAction(field.action, to: field.target)
        #expect(panel.panelFont.pointSize == 17)
        field.stringValue = "0"
        _ = field.sendAction(field.action, to: field.target)
        #expect(panel.panelFont.pointSize == 17 && field.stringValue == "17")
    }
}

@MainActor @Suite(.serialized)
struct UtilityWindowTests {
    @Test func aUtilityWindowHasASeventeenRowBarAndSmallLights() {
        let panel = NSFontPanel()
        #expect(panel.frame.size == NSSize(width: 300, height: 222))   // font-1
        #expect(panel._titleBarHeight == 17)
        #expect(NSWindow.contentRect(forFrameRect: panel.frame, styleMask: panel.styleMask).height == 205)
        let plain = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 100, height: 100), styleMask: [.titled], backing: .buffered, defer: false)
        #expect(plain._titleBarHeight == 23)
    }
}
