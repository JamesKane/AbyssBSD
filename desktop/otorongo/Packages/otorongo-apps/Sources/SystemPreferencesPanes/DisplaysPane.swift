// SPDX-License-Identifier: BSD-2-Clause
//
// Displays (PHASE6 S2), laid out from the references `display-1` (the Display
// tab: resolutions, colours, refresh rate, two checkboxes) and `display-2`
// (the Color tab: the profile list and Calibrate).
//
// The pane keeps what the user chose and **does not change the real display
// mode**: that is the compositor's, and no request for it exists yet. The
// resolutions listed are the modes the shell is told of (the screen's current
// size, today). Jaguar had no defaults keys for this; the keys are ours.

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit

public enum DisplaysKeys {
    public static let resolution = "OtoDisplayResolution"        // "1024x768"
    public static let colors = "OtoDisplayColorDepth"            // 16 (Thousands) or 32 (Millions)
    public static let refresh = "OtoDisplayRefreshRate"          // Hertz
    public static let recommendedOnly = "OtoDisplayShowRecommended"
    public static let inMenuBar = "OtoDisplayShowInMenuBar"
    public static let profile = "OtoDisplayProfile"              // index into `DisplaysModel.profiles`
}

public struct DisplayMode: Equatable, Sendable {
    public var width: Int
    public var height: Int
    public init(_ width: Int, _ height: Int) { self.width = width; self.height = height }
    /// "1024 x 768", as the list shows it.
    public var title: String { "\(width) x \(height)" }
    var key: String { "\(width)x\(height)" }
}

public struct DisplaysModel: Equatable {
    public static let depths = [16, 32]
    public static let depthTitles = ["Thousands", "Millions"]
    public static let profiles = ["Display", "Generic RGB Profile", "sRGB Profile"]
    public static let fallbackMode = DisplayMode(1024, 768)

    /// The modes on offer, in the order of the list.
    public var modes: [DisplayMode]
    public var selectedMode = 0
    public var depth = 32
    /// The rates the selected mode allows; the pop-up is disabled when there is only one.
    public var rates = [60]
    public var refresh = 60
    public var recommendedOnly = true
    public var inMenuBar = false
    public var profile = 0

    public init(modes: [DisplayMode] = [DisplaysModel.fallbackMode]) {
        self.modes = modes.isEmpty ? [Self.fallbackMode] : modes
    }

    public init(_ store: PreferenceStore, modes: [DisplayMode] = [DisplaysModel.fallbackMode]) {
        self.init(modes: modes)
        let saved = store.string(DisplaysKeys.resolution, default: "")
        selectedMode = self.modes.firstIndex { $0.key == saved } ?? 0
        let d = store.int(DisplaysKeys.colors, default: 32)
        depth = Self.depths.contains(d) ? d : 32
        refresh = rates.contains(store.int(DisplaysKeys.refresh, default: 60)) ? store.int(DisplaysKeys.refresh, default: 60) : rates[0]
        recommendedOnly = store.bool(DisplaysKeys.recommendedOnly, default: true)
        inMenuBar = store.bool(DisplaysKeys.inMenuBar, default: false)
        profile = min(max(store.int(DisplaysKeys.profile, default: 0), 0), Self.profiles.count - 1)
    }

    public func write(to store: PreferenceStore) {
        store.set(modes[selectedMode].key, for: DisplaysKeys.resolution)
        store.set(depth, for: DisplaysKeys.colors)
        store.set(refresh, for: DisplaysKeys.refresh)
        store.set(recommendedOnly, for: DisplaysKeys.recommendedOnly)
        store.set(inMenuBar, for: DisplaysKeys.inMenuBar)
        store.set(profile, for: DisplaysKeys.profile)
    }

    public var depthIndex: Int { Self.depths.firstIndex(of: depth) ?? 1 }
    public var rateTitles: [String] { rates.map { "\($0) Hertz" } }
    public var canChooseRefresh: Bool { rates.count > 1 }

    /// The modes this process can tell of: the screen's size as it is now.
    @MainActor
    public static func currentModes() -> [DisplayMode] {
        guard let f = NSScreen.main?.frame, f.width >= 1, f.height >= 1 else { return [fallbackMode] }
        return [DisplayMode(Int(f.width), Int(f.height))]
    }
}

@MainActor
@Responder
public final class DisplaysPane: NSPreferencePane, PaneTabSelecting {
    public static let height: CGFloat = 411 - 79
    public private(set) var model: DisplaysModel
    public let store: PreferenceStore
    public private(set) var tabView: NSTabView?
    public private(set) var colors: NSPopUpButton?
    public private(set) var refresh: NSPopUpButton?
    public private(set) var recommended: NSButton?
    public private(set) var menuBar: NSButton?
    public private(set) var resolutionList: NSTableView?
    public private(set) var profileList: NSTableView?
    public private(set) var calibrateButton: NSButton?
    private let source = HardwareListSource()

    public init(store: PreferenceStore = PreferenceStore(), modes: [DisplayMode] = DisplaysModel.currentModes()) {
        self.store = store
        model = DisplaysModel(store, modes: modes)
        super.init()
    }

    public override func loadMainView() -> NSView {
        let c = PaneCanvas(height: Self.height)
        let tv = NSTabView(frame: .zero)
        tv.tabViewType = .topTabsBezelBorder
        c.place(tv, [33, 94, 558, 303])
        tabView = tv

        // The tab view's content starts 5 px in and 31 down.
        let display = Self.content(origin: [38, 125], size: [547, 267])
        let color = Self.content(origin: [38, 125], size: [547, 267])
        for (label, view) in [("Display", display), ("Color", color)] {
            let item = NSTabViewItem(identifier: label)
            item.label = label
            item.view = view
            tv.addTabViewItem(item)
        }

        // Display tab.
        display.label("Resolutions:", [68, 148, 120, 16])
        source.rows = { [weak self] in self?.model.modes.map(\.title) ?? [] }
        source.onSelect = { [weak self] row in self?.chooseMode(row) }
        let list = Self.list(display, [68, 174, 196, 184], source: source)
        resolutionList = list
        list.selectRowIndexes(IndexSet(integer: model.selectedMode), byExtendingSelection: false)

        display.label("Colors:", [276, 149, 83, 16], alignment: .right)
        let cp = display.popUp(DisplaysModel.depthTitles, selected: model.depthIndex, [369, 149, 181, 23])
        cp.target = self; cp.action = Selector("colorsChanged:")
        colors = cp
        display.label("Refresh Rate:", [276, 182, 83, 16], alignment: .right)
        let rp = display.popUp(model.rateTitles, selected: model.rates.firstIndex(of: model.refresh) ?? 0, [369, 182, 181, 23])
        rp.target = self; rp.action = Selector("refreshChanged:")
        rp.isEnabled = model.canChooseRefresh
        refresh = rp
        display.separator([275, 221, 279, 1])
        let rec = display.checkbox("Show modes recommended by display", on: model.recommendedOnly,
                                   [276, 238, 280, 18], target: self, action: Selector("recommendedChanged:"))
        recommended = rec
        display.label("Additional modes are provided by the video", [296, 259, 270, 14], size: 11)
        display.label("card and may not be supported by the display.", [296, 273, 270, 14], size: 11)
        menuBar = display.checkbox("Show displays in menu bar", on: model.inMenuBar,
                                   [276, 301, 280, 18], target: self, action: Selector("menuBarChanged:"))

        // Color tab.
        color.label("Display Profile", [65, 142, 150, 16])
        profileSource.rows = { DisplaysModel.profiles }
        profileSource.onSelect = { [weak self] row in self?.chooseProfile(row) }
        let plist = Self.list(color, [61, 163, 241, 104], source: profileSource)
        profileList = plist
        plist.selectRowIndexes(IndexSet(integer: model.profile), byExtendingSelection: false)
        let b = NSButton(title: "Calibrate", target: self, action: Selector("calibrate:"))
        calibrateButton = color.place(b, [61, 280, 98, 22])
        return c
    }

    private let profileSource = HardwareListSource()

    /// A tab's content, in the reference's own pixels: `origin` is where it is in the image.
    private static func content(origin: [CGFloat], size: [CGFloat]) -> PaneCanvas {
        let v = PaneCanvas(width: size[0], height: size[1])
        v.origin = NSPoint(x: origin[0], y: origin[1])
        return v
    }

    /// A list of one column in a bezelled scroll view: white paper, a grey selection, no header.
    private static func list(_ c: PaneCanvas, _ r: [CGFloat], source: HardwareListSource) -> NSTableView {
        // Sized first: a table put in a zero-sized scroll view cannot lay itself out.
        let scroll = NSScrollView(frame: c.local(r))
        scroll.hasVerticalScroller = true
        scroll.borderType = .bezelBorder
        scroll.drawsBackground = true
        scroll.backgroundColor = .white
        let t = NSTableView(frame: .zero)
        t.headerView = nil
        t.rowHeight = 17
        t.intercellSpacing = NSSize(width: 0, height: 0)
        t.allowsMultipleSelection = false
        t.allowsEmptySelection = false
        let col = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("title"))
        col.minWidth = 40
        col.isEditable = false
        let cell = NSTextFieldCell(textCell: "")
        cell.font = NSFont.systemFont(ofSize: 13)
        col.dataCell = cell
        t.addTableColumn(col)
        t.dataSource = source
        t.delegate = source
        scroll.documentView = t
        c.place(scroll, r)
        return t
    }

    public func selectTab(_ index: Int) { tabView?.selectTabViewItem(at: index) }

    func save() { model.write(to: store) }

    func chooseMode(_ row: Int) {
        guard model.modes.indices.contains(row) else { return }
        model.selectedMode = row
        save()
    }

    func chooseProfile(_ row: Int) {
        guard DisplaysModel.profiles.indices.contains(row) else { return }
        model.profile = row
        save()
    }

    @IBAction public func colorsChanged(_ sender: Any?) {
        guard let p = sender as? NSPopUpButton, DisplaysModel.depths.indices.contains(p.indexOfSelectedItem) else { return }
        model.depth = DisplaysModel.depths[p.indexOfSelectedItem]
        save()
    }

    @IBAction public func refreshChanged(_ sender: Any?) {
        guard let p = sender as? NSPopUpButton, model.rates.indices.contains(p.indexOfSelectedItem) else { return }
        model.refresh = model.rates[p.indexOfSelectedItem]
        save()
    }

    @IBAction public func recommendedChanged(_ sender: Any?) {
        guard let b = sender as? NSButton else { return }
        model.recommendedOnly = b.state == .on
        save()
    }

    @IBAction public func menuBarChanged(_ sender: Any?) {
        guard let b = sender as? NSButton else { return }
        model.inMenuBar = b.state == .on
        save()
    }

    /// The calibration assistant is not built; the button is there as the reference has it.
    @IBAction public func calibrate(_ sender: Any?) {}
}

/// Rows of text for a one-column list, reporting the row the user chose.
@MainActor
final class HardwareListSource: NSObject, NSTableViewDataSource, NSTableViewDelegate {
    var rows: () -> [String] = { [] }
    var onSelect: (Int) -> Void = { _ in }

    func numberOfRows(in tableView: NSTableView) -> Int { rows().count }

    func tableView(_ tableView: NSTableView, objectValueFor tableColumn: NSTableColumn?, row: Int) -> Any? {
        let r = rows()
        return r.indices.contains(row) ? r[row] : nil
    }

    func tableViewSelectionDidChange(_ notification: Notification) {
        guard let t = notification.object as? NSTableView, t.selectedRow >= 0 else { return }
        onSelect(t.selectedRow)
    }
}
