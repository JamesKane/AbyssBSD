// SPDX-License-Identifier: BSD-2-Clause
//
// Screen Effects (PHASE6 S2), laid out from the references `screensaver-1` to
// `screensaver-3`: the list of effects with a preview, the time until one
// starts and whether waking it asks for a password, and the four hot corners.
//
// What it sets is the user's, kept in the defaults under Jaguar's
// `com.apple.screensaver` names where it had them. The effects themselves are
// not built: the preview is the black square the reference shows before one
// runs, and Configure and Test hand their request to a closure that the shell
// (or later the effects) sets.

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit

public enum ScreenEffectsKeys {
    /// The defaults domain, a property list in the user's configuration folder like the Dock's, so that the
    /// menu bar's process can read it: it locks the screen when the idle time passes and a password is asked for.
    public static let domain = "org.otorongo.screensaver"
    public static let module = "moduleName"
    public static let idleTime = "idleTime"                  // seconds; 0 is Never
    public static let askForPassword = "askForPassword"      // 0 no, 1 the user's account password
    /// 0 nothing, 1 start the effect here, 2 never start it here. Top left, top right, bottom left, bottom right.
    public static let corners = ["cornerTopLeft", "cornerTopRight", "cornerBottomLeft", "cornerBottomRight"]
}

public struct ScreenEffectsModel: Equatable {
    public static let modules = ["Computer Name", "Flurry", "Abstract", "Beach", "Cosmos", "Forest", "Pictures Folder", ".Mac", "Random"]
    /// The slider's thirteen stops: 5 to 60 minutes in fives, then Never.
    public static let stops = 13
    public static let tickLabels: [(stop: Int, text: String)] =
        [(0, "5 min"), (1, "10"), (3, "20"), (5, "30"), (7, "40"), (9, "50"), (11, "60"), (12, "Never")]

    public var module = 1
    public var stop = 3
    public var asksForPassword = false
    public var corners = [0, 0, 0, 0]

    public init() {}

    public init(_ store: PreferenceStore) {
        let name = store.string(ScreenEffectsKeys.module, default: Self.modules[1])
        module = Self.modules.firstIndex(of: name) ?? 1
        stop = Self.stop(forSeconds: store.int(ScreenEffectsKeys.idleTime, default: 1200))
        asksForPassword = store.int(ScreenEffectsKeys.askForPassword, default: 0) == 1
        corners = ScreenEffectsKeys.corners.map { min(max(store.int($0, default: 0), 0), 2) }
    }

    public func write(to store: PreferenceStore) {
        store.set(Self.modules[module], for: ScreenEffectsKeys.module)
        store.set(seconds, for: ScreenEffectsKeys.idleTime)
        store.set(asksForPassword ? 1 : 0, for: ScreenEffectsKeys.askForPassword)
        for (k, v) in zip(ScreenEffectsKeys.corners, corners) { store.set(v, for: k) }
    }

    /// Seconds until the effect starts; 0 for Never.
    public var seconds: Int { stop >= Self.stops - 1 ? 0 : (stop + 1) * 300 }

    /// The stop nearest to a stored time; 0 seconds (and anything past an hour) is Never.
    public static func stop(forSeconds s: Int) -> Int {
        if s <= 0 || s > 3600 { return stops - 1 }
        return min(max((s + 150) / 300 - 1, 0), stops - 2)
    }
}

@MainActor
@Responder
public final class ScreenEffectsPane: NSPreferencePane, PaneTabSelecting, NSTableViewDataSource, NSTableViewDelegate {
    public static let height: CGFloat = 450 - 23 - 79
    public private(set) var model: ScreenEffectsModel
    public let store: PreferenceStore
    /// Configure and Test: nothing to run until the effects are built; the shell may set these.
    public var onConfigure: (String) -> Void = { _ in }
    public var onTest: (String) -> Void = { _ in }
    public private(set) var tabs: NSTabView?
    public let list = NSTableView(frame: .zero)
    public private(set) var slider: NSSlider?
    private(set) var cornerBoxes: [CornerBox] = []
    private let password = RadioGroup()

    public init(store: PreferenceStore = PreferenceStore(suiteName: ScreenEffectsKeys.domain)) {
        self.store = store
        model = ScreenEffectsModel(store)
        super.init()
    }

    public override func loadMainView() -> NSView {
        let c = PaneCanvas(height: Self.height)
        let (tv, pages) = makeTabs(on: c, frame: [51, 92, 522, 320], labels: ["Screen Effects", "Activation", "Hot Corners"])
        tabs = tv
        effectsPage(pages[0])
        activationPage(pages[1])
        cornersPage(pages[2])
        return c
    }

    private func effectsPage(_ p: PaneCanvas) {
        p.label("Screen Effects", [93, 138, 150, 16])
        p.label("Preview", [309, 138, 100, 16])
        let scroll = NSScrollView(frame: .zero)
        scroll.borderType = .bezelBorder
        scroll.hasVerticalScroller = true
        scroll.drawsBackground = true
        scroll.backgroundColor = .white
        p.place(scroll, [90, 156, 200, 182])
        list.headerView = nil
        list.rowHeight = 17
        list.intercellSpacing = NSSize(width: 0, height: 0)
        let col = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("name"))
        col.width = 180
        let cell = NSTextFieldCell(textCell: "")
        cell.font = NSFont.systemFont(ofSize: 13)
        col.dataCell = cell
        col.isEditable = false
        list.addTableColumn(col)
        list.dataSource = self
        list.delegate = self
        scroll.documentView = list
        list.reloadData()
        list.selectRowIndexes(IndexSet(integer: model.module), byExtendingSelection: false)

        p.place(PreviewView(frame: .zero), [310, 156, 223, 143])
        p.place(NSButton(title: "Configure", target: self, action: Selector("configure:")), [310, 316, 90, 23])
        p.place(NSButton(title: "Test", target: self, action: Selector("test:")), [443, 316, 90, 23])
        p.label("Use Energy Saver to increase the life of your display.", [55, 346, 514, 14], size: 11, alignment: .center)
        p.place(NSButton(title: "Open Energy Saver", target: self, action: Selector("openEnergySaver:")), [238, 367, 146, 23])
    }

    private func activationPage(_ p: PaneCanvas) {
        p.label("Time until screen effect starts:", [55, 138, 514, 16], alignment: .center)
        let s = NSSlider(value: Double(model.stop), minValue: 0, maxValue: Double(ScreenEffectsModel.stops - 1), target: self, action: Selector("idleChanged:"))
        s.numberOfTickMarks = ScreenEffectsModel.stops
        s.allowsTickMarkValuesOnly = true
        s.limitValue = 0   // the track is graduated from its start, as `screensaver-2` shows it
        p.place(s, [131, 163, 350, 25])
        slider = s
        let first: CGFloat = 139, last: CGFloat = 477
        for t in ScreenEffectsModel.tickLabels {
            let x = first + (last - first) * CGFloat(t.stop) / CGFloat(ScreenEffectsModel.stops - 1)
            p.label(t.text, [x - 30, 194, 60, 14], size: 11, alignment: .center)
        }
        p.label("Password to use when waking the screen effect:", [55, 258, 514, 16], alignment: .center)
        for (i, t) in ["Do not ask for a password", "Use my user account password"].enumerated() {
            password.add(p.radio(t, on: (i == 1) == model.asksForPassword, [204, 279 + CGFloat(i) * 20, 250, 18], target: self, action: Selector("passwordChosen:")))
        }
        password.onChange = { [weak self] in self?.model.asksForPassword = $0 == 1; self?.save() }
    }

    private func cornersPage(_ p: PaneCanvas) {
        let v = HotCornersView(frame: NSRect(x: 0, y: 0, width: 291, height: 217))
        p.place(v, [166, 136, 291, 217])
        cornerBoxes = v.boxes
        for (i, b) in v.boxes.enumerated() {
            b.mode = model.corners[i]
            b.onChange = { [weak self] in self?.model.corners[i] = $0; self?.save() }
        }
        let notes = ["Mark a corner with a check to activate the screen effect when the mouse enters that corner.",
                     "Mark a corner with a minus to prevent the screen effect from activating when the mouse",
                     "enters that corner."]
        for (i, t) in notes.enumerated() { p.label(t, [83, 363 + CGFloat(i) * 13, 480, 13], size: 10) }
    }

    func save() { model.write(to: store) }

    public func selectTab(_ index: Int) { ensureMainView(); tabs?.selectTabViewItem(at: index) }

    // MARK: Actions

    @IBAction public func idleChanged(_ sender: Any?) {
        guard let s = sender as? NSSlider else { return }
        model.stop = min(max(Int(s.doubleValue.rounded()), 0), ScreenEffectsModel.stops - 1)
        save()
    }

    @IBAction public func passwordChosen(_ sender: Any?) { password.choose(sender) }
    @IBAction public func configure(_ sender: Any?) { onConfigure(ScreenEffectsModel.modules[model.module]) }
    @IBAction public func test(_ sender: Any?) { onTest(ScreenEffectsModel.modules[model.module]) }
    @IBAction public func openEnergySaver(_ sender: Any?) { openPane("energySaver") }

    public var passwordButtons: [NSButton] { password.buttons }

    // MARK: The list

    public func numberOfRows(in tableView: NSTableView) -> Int { ScreenEffectsModel.modules.count }

    public func tableView(_ tableView: NSTableView, objectValueFor tableColumn: NSTableColumn?, row: Int) -> Any? {
        ScreenEffectsModel.modules[row]
    }

    public func tableViewSelectionDidChange(_ notification: Notification) {
        let r = list.selectedRow
        guard r >= 0, r != model.module else { return }
        model.module = r
        save()
    }
}

/// Where an effect would show: black until one is built.
@MainActor
final class PreviewView: NSView {
    override var isFlipped: Bool { true }
    override func draw(_ dirtyRect: NSRect) {
        NSColor.black.setFill()
        bounds.fill()
    }
}
