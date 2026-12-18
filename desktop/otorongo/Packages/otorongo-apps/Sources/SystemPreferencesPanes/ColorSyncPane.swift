// SPDX-License-Identifier: BSD-2-Clause
//
// ColorSync (PHASE6 S2), composed (`refcheck/sysprefs-colorsync-composed.md`).
// Jaguar's pane has Profiles and Workflow tabs. Here the default RGB profile is
// chosen from the profiles the system offers (sRGB is the only one built in)
// and kept in the defaults; no colour matching reads it yet.

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit

public enum ColorSyncKeys {
    public static let rgb = "OtoColorSyncRGB"
}

public struct ColorSyncModel: Equatable {
    public static let tabs = ["Profiles", "Workflow"]
    public static let profiles = ["sRGB IEC61966-2.1", "Generic RGB Profile"]
    public static let notBuilt = "Colour matching is not built; the choice is kept only."
    public var rgb = 0

    public init() {}
    public init(_ store: PreferenceStore) { rgb = Self.clamp(store.int(ColorSyncKeys.rgb, default: 0)) }
    public func write(to store: PreferenceStore) { store.set(Self.clamp(rgb), for: ColorSyncKeys.rgb) }
    public static func clamp(_ i: Int) -> Int { min(max(i, 0), profiles.count - 1) }
}

@MainActor
@Responder
public final class ColorSyncPane: NSPreferencePane {
    public static let height: CGFloat = 250
    public private(set) var model: ColorSyncModel
    public let store: PreferenceStore
    private(set) var tabs: NSTabView?
    private(set) var rgbPopup: NSPopUpButton?

    public init(store: PreferenceStore = PreferenceStore()) {
        self.store = store
        model = ColorSyncModel(store)
        super.init()
    }

    public override func loadMainView() -> NSView {
        let c = PanePieces.canvas(height: Self.height)
        let (tv, views) = PanePieces.tabs(c, ColorSyncModel.tabs, [20, 20, 555, 190])
        tabs = tv
        let label = NSTextField(labelWithString: "RGB Default:")
        label.font = NSFont.systemFont(ofSize: 13)
        label.alignment = .right
        label.frame = NSRect(x: 20, y: 34, width: 110, height: 16)
        views[0].addSubview(label)
        let p = NSPopUpButton(frame: NSRect(x: 140, y: 30, width: 240, height: 20), pullsDown: false)
        p.addItems(withTitles: ColorSyncModel.profiles)
        p.selectItem(at: model.rgb)
        p.target = self
        p.action = Selector("profileChanged:")
        views[0].addSubview(p)
        rgbPopup = p
        PanePieces.lines(in: views[0], [ColorSyncModel.notBuilt], x: 140, y: 70, width: 400)
        PanePieces.lines(in: views[1], ["Workflow options are not built."], x: 20, y: 30, width: 500, size: 13)
        return c
    }

    @IBAction public func profileChanged(_ sender: Any?) {
        guard let p = sender as? NSPopUpButton else { return }
        model.rgb = ColorSyncModel.clamp(p.indexOfSelectedItem)
        model.write(to: store)
    }

    public func selectTab(_ i: Int) { tabs?.selectTabViewItem(at: i) }
}
