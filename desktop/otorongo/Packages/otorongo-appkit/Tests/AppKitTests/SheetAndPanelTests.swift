// SPDX-License-Identifier: BSD-2-Clause
//
// PHASE5 T3: sheets, and the open and save panels.

import Foundation
import Testing
@testable @_spi(Otorongo) import AppKit

@MainActor
private func tempTree() -> URL {
    // Under a folder of its own: a panel lists its folder's parent, and a shared one is large.
    let base = URL(fileURLWithPath: NSHomeDirectory()).appendingPathComponent(".cache/otorongo-tmp/panel-\(UUID().uuidString)/Root")
    let fm = FileManager.default
    try? fm.createDirectory(at: base.appendingPathComponent("Docs/Inner"), withIntermediateDirectories: true)
    fm.createFile(atPath: base.appendingPathComponent("Docs/a.txt").path, contents: Data("a".utf8))
    fm.createFile(atPath: base.appendingPathComponent("Docs/b.rtf").path, contents: Data("b".utf8))
    fm.createFile(atPath: base.appendingPathComponent("Docs/.hidden").path, contents: Data())
    return base
}

@MainActor @Suite(.serialized)
struct SheetTests {
    @Test func aSheetHangsFromTheTitleBarAndEndsWithItsResponse() {
        _ = freshApp()
        let parent = window(NSSize(width: 400, height: 300))
        parent.makeKeyAndOrderFront(nil)
        let sheet = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 200, height: 100), styleMask: [.titled], backing: .buffered, defer: false)
        var got: NSApplication.ModalResponse?
        parent.beginSheet(sheet) { got = $0 }
        #expect(sheet.isSheet && sheet.sheetParent === parent && parent.attachedSheet === sheet)
        // Content size is kept, with no title bar; centred under the parent's.
        #expect(sheet.frame.size == NSSize(width: 200, height: 100))
        #expect(sheet.frame.midX == parent.frame.midX)
        #expect(sheet.frame.maxY == parent.frame.maxY - 23)
        #expect(sheet.isVisible && sheet.isKeyWindow)
        parent.endSheet(sheet, returnCode: .OK)
        #expect(got == .OK && !sheet.isSheet && parent.attachedSheet == nil && !sheet.isVisible)
        // The title bar's room is back.
        #expect(sheet.frame.height == 123)
    }

    @Test func theSheetFollowsItsParent() {
        _ = freshApp()
        let parent = window(NSSize(width: 400, height: 300))
        parent.makeKeyAndOrderFront(nil)
        let sheet = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 200, height: 100), styleMask: [.titled], backing: .buffered, defer: false)
        parent.beginSheet(sheet)
        parent.setFrameOrigin(NSPoint(x: 300, y: 250))
        #expect(sheet.frame.midX == parent.frame.midX && sheet.frame.maxY == parent.frame.maxY - 23)
        parent.endSheet(sheet)
    }

    @Test func theParentHearsNothingWhileASheetHangs() {
        _ = freshApp()
        let parent = window(NSSize(width: 400, height: 300))
        let probe = Probe("p", NSRect(x: 0, y: 0, width: 400, height: 300))
        parent.contentView?.addSubview(probe)
        parent.makeKeyAndOrderFront(nil)
        let sheet = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 200, height: 100), styleMask: [.titled], backing: .buffered, defer: false)
        parent.beginSheet(sheet)
        click(NSPoint(x: 50, y: 50), in: parent)
        #expect(probe.log.filter { $0.hasPrefix("down") }.isEmpty)
        parent.endSheet(sheet)
        click(NSPoint(x: 50, y: 50), in: parent)
        #expect(probe.log.filter { $0.hasPrefix("down") }.count == 1)
    }

    @Test func aSecondSheetWaitsForTheFirst() {
        _ = freshApp()
        let parent = window()
        parent.makeKeyAndOrderFront(nil)
        let a = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 100, height: 60), styleMask: [.titled], backing: .buffered, defer: false)
        let b = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 100, height: 60), styleMask: [.titled], backing: .buffered, defer: false)
        var order: [String] = []
        parent.beginSheet(a) { _ in order.append("a") }
        parent.beginSheet(b) { _ in order.append("b") }
        #expect(parent.attachedSheet === a && !b.isSheet)
        parent.endSheet(a)
        #expect(parent.attachedSheet === b && order == ["a"])
        parent.endSheet(b)
        #expect(order == ["a", "b"])
    }

    @Test func aBackendThatKeepsSheetsIsToldAndLetGo() {
        let provider = freshApp()
        let parent = window()
        parent.makeKeyAndOrderFront(nil)
        let sheet = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 100, height: 60), styleMask: [.titled], backing: .buffered, defer: false)
        (sheet._backend as? OffscreenWindowBackend)?.keepsSheets = true
        parent.beginSheet(sheet)
        #expect((sheet._backend as? OffscreenWindowBackend)?.sheetParentBackend != nil)
        parent.endSheet(sheet)
        #expect((sheet._backend as? OffscreenWindowBackend)?.sheetParentBackend == nil)
        _ = provider
    }

    @Test func closingTheParentEndsItsSheetWithCancel() {
        _ = freshApp()
        let parent = window()
        parent.makeKeyAndOrderFront(nil)
        let sheet = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 100, height: 60), styleMask: [.titled], backing: .buffered, defer: false)
        var got: NSApplication.ModalResponse?
        parent.beginSheet(sheet) { got = $0 }
        parent.close()
        #expect(got == .cancel && !sheet.isSheet)
    }

    @Test func anAlertAsASheetAnswersThroughItsHandler() {
        _ = freshApp()
        let parent = window()
        parent.makeKeyAndOrderFront(nil)
        let alert = NSAlert()
        alert.messageText = "Save changes?"
        alert.addButton(withTitle: "Save")
        let cancel = alert.addButton(withTitle: "Cancel")
        var got: NSApplication.ModalResponse?
        alert.beginSheetModal(for: parent) { got = $0 }
        #expect(parent.attachedSheet === alert.window)
        _ = cancel.sendAction(cancel.action, to: cancel.target)
        #expect(got == .alertSecondButtonReturn && parent.attachedSheet == nil)
    }
}

@MainActor @Suite(.serialized)
final class PanelTests {
    let base = tempTree()
    deinit { try? FileManager.default.removeItem(at: base.deletingLastPathComponent()) }

    @Test func theOpenPanelListsTheFolderBesideItsParentWithTheFolderChosen() {
        _ = freshApp()
        let panel = NSOpenPanel()
        panel.directoryURL = base.appendingPathComponent("Docs")
        panel.layoutPanel()
        let b = panel._browser
        // Column 0 is the parent's, "Docs" chosen in it; column 1 is Docs'.
        #expect(b.lastColumn == 1 && b.selectedRow(inColumn: 0) >= 0)
        let names = (0..<b.numberOfRows(inColumn: 1)).compactMap { (b.item(atRow: $0, inColumn: 1) as? _PanelNode)?.name }
        #expect(names == ["a.txt", "b.rtf", "Inner"] || names == ["a.txt", "b.rtf", "Inner"].sorted { $0.localizedStandardCompare($1) == .orderedAscending })
        #expect(!names.contains(".hidden"))
        #expect(panel._okButton?.isEnabled == false)       // a folder is chosen: not wanted
        #expect(panel._fromPopUp.titleOfSelectedItem == "Docs")
    }

    @Test func choosingAFileEnablesOpenAndAnswersItsURL() {
        _ = freshApp()
        let panel = NSOpenPanel()
        panel.directoryURL = base.appendingPathComponent("Docs")
        panel.layoutPanel()
        let b = panel._browser
        let row = (0..<b.numberOfRows(inColumn: 1)).first { (b.item(atRow: $0, inColumn: 1) as? _PanelNode)?.name == "a.txt" }!
        b.selectRow(row, inColumn: 1)
        panel.browserChose(nil)
        #expect(panel._okButton?.isEnabled == true)
        panel.ok(nil)
        #expect(panel.urls.map(\.lastPathComponent) == ["a.txt"] && panel.url?.lastPathComponent == "a.txt")
    }

    @Test func filesOfOtherTypesAreGreyAndCannotBeChosen() {
        _ = freshApp()
        let panel = NSOpenPanel()
        panel.allowedFileTypes = ["txt"]
        panel.directoryURL = base.appendingPathComponent("Docs")
        panel.layoutPanel()
        let b = panel._browser
        let items = (0..<b.numberOfRows(inColumn: 1)).compactMap { b.item(atRow: $0, inColumn: 1) as? _PanelNode }
        let rtf = items.first { $0.name == "b.rtf" }!, txt = items.first { $0.name == "a.txt" }!
        #expect(panel.browser(b, isEnabledItem: rtf) == false && panel.browser(b, isEnabledItem: txt))
        #expect(panel.browser(b, isEnabledItem: items.first { $0.isDirectory }!))
    }

    @Test func aPathTypedInGoToOpensAFolderOrChoosesAFile() {
        _ = freshApp()
        let panel = NSOpenPanel()
        panel.directoryURL = base
        panel.layoutPanel()
        panel._field.stringValue = base.appendingPathComponent("Docs").path
        panel.ok(nil)
        #expect(panel._directory.lastPathComponent == "Docs" && panel.urls.isEmpty && panel._field.stringValue.isEmpty)
        panel._field.stringValue = "a.txt"
        panel.ok(nil)
        #expect(panel.urls.map(\.lastPathComponent) == ["a.txt"])
    }

    @Test func theFromPopUpGoesUpAFolder() {
        _ = freshApp()
        let panel = NSOpenPanel()
        panel.directoryURL = base.appendingPathComponent("Docs")
        panel.layoutPanel()
        panel._fromPopUp.selectItem(at: 1)
        panel.chooseFolder(nil)
        #expect(panel._directory.path == base.standardizedFileURL.path)
    }

    @Test func theSavePanelAnswersTheNameInTheFolderWithItsType() {
        _ = freshApp()
        let panel = NSSavePanel()
        panel.directoryURL = base
        panel.allowedFileTypes = ["rtf"]
        panel.layoutPanel()
        #expect(panel._okButton?.isEnabled == false)
        panel.nameFieldStringValue = "Letter"
        panel.validate()
        #expect(panel._okButton?.isEnabled == true)
        panel.ok(nil)
        #expect(panel.url?.lastPathComponent == "Letter.rtf" && panel.url?.deletingLastPathComponent().path == base.standardizedFileURL.path)
    }

    @Test func aSavePanelAsASheetAnswersThroughItsHandler() {
        _ = freshApp()
        let parent = window()
        parent.makeKeyAndOrderFront(nil)
        let panel = NSSavePanel()
        panel.directoryURL = base
        panel.nameFieldStringValue = "Note.txt"
        var got: NSApplication.ModalResponse?
        panel.beginSheetModal(for: parent) { got = $0 }
        #expect(parent.attachedSheet === panel)
        panel.ok(nil)
        #expect(got == .OK && panel.url?.lastPathComponent == "Note.txt" && parent.attachedSheet == nil)
    }

    @Test func cancelAnswersCancelAndNoURL() {
        _ = freshApp()
        let parent = window()
        parent.makeKeyAndOrderFront(nil)
        let panel = NSOpenPanel()
        var got: NSApplication.ModalResponse?
        panel.beginSheetModal(for: parent) { got = $0 }
        panel.cancel(nil)
        #expect(got == .cancel && panel.urls.isEmpty && panel.url == nil)
    }
}

@MainActor @Suite(.serialized)
struct DrawerTests {
    /// `open:`, `close:` and `toggle:` are actions, as in Cocoa.
    @Test func itsActionsAreReachableBySelector() {
        _ = freshApp()
        let drawer = NSDrawer(contentSize: NSSize(width: 100, height: 100), preferredEdge: .maxX)
        for action in ["open:", "close:", "toggle:"] {
            #expect(drawer.responds(to: Selector(action)), "\(action)")
        }
    }

    @Test func aDrawerHangsFromTheRightSideAndFollowsItsParent() {
        _ = freshApp()
        let parent = window(NSSize(width: 400, height: 300))
        parent.makeKeyAndOrderFront(nil)
        let drawer = NSDrawer(contentSize: NSSize(width: 150, height: 200), preferredEdge: .maxX)
        drawer.parentWindow = parent
        drawer.open()
        let panel = drawer.contentView!.window!
        #expect(drawer.state == .open && panel.isVisible)
        #expect(panel.frame.minX == parent.frame.maxX && panel.frame.maxY == parent.frame.maxY - 23)
        parent.setFrameOrigin(NSPoint(x: 100, y: 120))
        #expect(panel.frame.minX == parent.frame.maxX && panel.frame.maxY == parent.frame.maxY - 23)
        drawer.close()
        #expect(drawer.state == .closed && !panel.isVisible)
    }

    @Test func theLeftEdgeAndTheOffsetPlaceIt() {
        _ = freshApp()
        let parent = window(NSSize(width: 400, height: 300))
        parent.makeKeyAndOrderFront(nil)
        let drawer = NSDrawer(contentSize: NSSize(width: 120, height: 100), preferredEdge: .minX)
        drawer.parentWindow = parent
        drawer.leadingOffset = 10
        drawer.toggle(nil)
        let panel = drawer.contentView!.window!
        #expect(panel.frame.maxX == parent.frame.minX && panel.frame.maxY == parent.frame.maxY - 33)
        drawer.toggle(nil)
        #expect(drawer.state == .closed)
    }

    @Test func aDelegateMayRefuse() {
        _ = freshApp()
        final class No: NSDrawerDelegate { func drawerShouldOpen(_ sender: NSDrawer) -> Bool { false } }
        let parent = window()
        parent.makeKeyAndOrderFront(nil)
        let no = No()
        let drawer = NSDrawer(contentSize: NSSize(width: 100, height: 100), preferredEdge: .maxX)
        drawer.parentWindow = parent
        drawer.delegate = no
        drawer.open()
        #expect(drawer.state == .closed)
    }
}
