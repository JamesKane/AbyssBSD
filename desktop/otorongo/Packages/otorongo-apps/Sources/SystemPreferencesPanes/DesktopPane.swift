// SPDX-License-Identifier: BSD-2-Clause
//
// Desktop (PHASE6 S2). The gallery has no picture of it, so it is composed
// (REFERENCE-SCREENS §5 step 3) from controls that passed their own checks: a
// well showing what is chosen, a list of collections, a button that picks a
// folder, and a check box with a pop-up for changing the picture on a schedule.
//
// What it sets is the user's, kept in the defaults: the collection's name, or
// the chosen folder's path, and the schedule. Nothing draws the picture on the
// desktop from these yet (the Finder's desktop uses the theme's own wallpaper).

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit

public enum DesktopKeys {
    public static let collection = "DesktopCollection"          // a name in `DesktopModel.collections`
    public static let picturePath = "DesktopPicturePath"        // a folder or file the user chose; empty for the collection's own
    public static let change = "DesktopChangePicture"
    public static let interval = "DesktopChangeInterval"        // seconds; 0 at login, -1 on waking
    public static let random = "DesktopRandomOrder"
}

public struct DesktopModel: Equatable {
    public static let collections = ["Apple Background Pictures", "Nature", "Abstract", "Solid Colors", "Pictures Folder"]
    public static let intervalTitles = ["When logging in", "Every 5 seconds", "Every minute", "Every 5 minutes", "Every 15 minutes",
                                        "Every 30 minutes", "Every hour", "Every day", "When waking from sleep"]
    public static let intervals = [0, 5, 60, 300, 900, 1800, 3600, 86400, -1]

    public var collection = 0
    public var path = ""
    public var changes = false
    public var interval = 0
    public var random = false

    public init() {}

    public init(_ s: PreferenceStore) {
        collection = Self.collections.firstIndex(of: s.string(DesktopKeys.collection, default: Self.collections[0])) ?? 0
        path = s.string(DesktopKeys.picturePath, default: "")
        changes = s.bool(DesktopKeys.change, default: false)
        interval = Self.intervals.firstIndex(of: s.int(DesktopKeys.interval, default: 0)) ?? 0
        random = s.bool(DesktopKeys.random, default: false)
    }

    public func write(to s: PreferenceStore) {
        s.set(Self.collections[collection], for: DesktopKeys.collection)
        s.set(path, for: DesktopKeys.picturePath)
        s.set(changes, for: DesktopKeys.change)
        s.set(Self.intervals[interval], for: DesktopKeys.interval)
        s.set(random, for: DesktopKeys.random)
    }

    /// What the well's caption says: the folder's name when one was chosen, else the collection's.
    public var caption: String {
        guard !path.isEmpty else { return Self.collections[collection] }
        return path.split(separator: "/").last.map(String.init) ?? path
    }

    /// Choosing a folder makes it the "Pictures Folder" collection.
    public mutating func choose(folder: String) {
        path = folder
        collection = Self.collections.count - 1
    }
}

@MainActor
@Responder
public final class DesktopPane: NSPreferencePane, NSTableViewDataSource, NSTableViewDelegate {
    public static let height: CGFloat = 330
    public private(set) var model: DesktopModel
    public let store: PreferenceStore
    /// How the pane asks for a folder; a test supplies its own. Nil: the user cancelled.
    public var chooseFolder: @MainActor () -> String? = {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.prompt = "Choose"
        return panel.runModal() == .OK ? panel.urls.first?.path : nil
    }
    public let list = NSTableView(frame: .zero)
    public private(set) var caption: NSTextField?
    public private(set) var changeCheckbox: NSButton?
    public private(set) var randomCheckbox: NSButton?
    public private(set) var intervalPopUp: NSPopUpButton?

    public init(store: PreferenceStore = PreferenceStore()) {
        self.store = store
        model = DesktopModel(store)
        super.init()
    }

    public override func loadMainView() -> NSView {
        let c = PaneCanvas(height: Self.height)
        c.label("Desktop Picture:", [40, 97, 250, 16])
        c.place(PictureWell(frame: .zero), [40, 119, 250, 156])
        caption = c.label(model.caption, [40, 282, 250, 14], size: 11, alignment: .center)
        c.label("Collection:", [320, 97, 255, 16])
        let scroll = NSScrollView(frame: .zero)
        scroll.borderType = .bezelBorder
        scroll.hasVerticalScroller = true
        scroll.drawsBackground = true
        scroll.backgroundColor = .white
        c.place(scroll, [320, 119, 255, 156])
        list.headerView = nil
        list.rowHeight = 17
        list.intercellSpacing = NSSize(width: 0, height: 0)
        let col = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("name"))
        col.width = 230
        let cell = NSTextFieldCell(textCell: "")
        cell.font = NSFont.systemFont(ofSize: 13)
        col.dataCell = cell
        col.isEditable = false
        list.addTableColumn(col)
        list.dataSource = self
        list.delegate = self
        scroll.documentView = list
        list.reloadData()
        list.selectRowIndexes(IndexSet(integer: model.collection), byExtendingSelection: false)
        c.place(NSButton(title: "Choose Folder\u{2026}", target: self, action: Selector("chooseFolderClicked:")), [320, 282, 128, 23])
        c.separator([26, 322, 570, 1])
        changeCheckbox = c.checkbox("Change picture:", on: model.changes, [40, 343, 140, 18], target: self, action: Selector("changeToggled:"))
        let p = c.popUp(DesktopModel.intervalTitles, selected: model.interval, [190, 340, 190, 23])
        p.target = self
        p.action = Selector("intervalChanged:")
        p.isEnabled = model.changes
        intervalPopUp = p
        randomCheckbox = c.checkbox("Random order", on: model.random, [190, 372, 190, 18], target: self, action: Selector("randomToggled:"))
        randomCheckbox?.isEnabled = model.changes
        return c
    }

    func save() {
        model.write(to: store)
        caption?.stringValue = model.caption
    }

    @IBAction public func chooseFolderClicked(_ sender: Any?) {
        guard let path = chooseFolder() else { return }
        model.choose(folder: path)
        list.selectRowIndexes(IndexSet(integer: model.collection), byExtendingSelection: false)
        save()
    }

    @IBAction public func changeToggled(_ sender: Any?) {
        guard let b = sender as? NSButton else { return }
        model.changes = b.state == .on
        intervalPopUp?.isEnabled = model.changes
        randomCheckbox?.isEnabled = model.changes
        save()
    }

    @IBAction public func intervalChanged(_ sender: Any?) {
        guard let p = sender as? NSPopUpButton else { return }
        model.interval = min(max(p.indexOfSelectedItem, 0), DesktopModel.intervals.count - 1)
        save()
    }

    @IBAction public func randomToggled(_ sender: Any?) {
        guard let b = sender as? NSButton else { return }
        model.random = b.state == .on
        save()
    }

    // MARK: The list

    public func numberOfRows(in tableView: NSTableView) -> Int { DesktopModel.collections.count }

    public func tableView(_ tableView: NSTableView, objectValueFor tableColumn: NSTableColumn?, row: Int) -> Any? {
        DesktopModel.collections[row]
    }

    public func tableViewSelectionDidChange(_ notification: Notification) {
        let r = list.selectedRow
        guard r >= 0, r != model.collection else { return }
        model.collection = r
        // A collection of the theme's own replaces a folder chosen before.
        if r != DesktopModel.collections.count - 1 { model.path = "" }
        save()
    }
}

/// The well: a sunken field, in the colour of the desktop until a picture is drawn in it.
@MainActor
final class PictureWell: NSView {
    override var isFlipped: Bool { true }
    override func draw(_ dirtyRect: NSRect) {
        NSColor(calibratedWhite: 124 / 255, alpha: 1).setFill()
        bounds.fill()
        NSColor(calibratedRed: 81 / 255, green: 137 / 255, blue: 204 / 255, alpha: 1).setFill()
        bounds.insetBy(dx: 1, dy: 1).fill()
    }
}
