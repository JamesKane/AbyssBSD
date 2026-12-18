// SPDX-License-Identifier: BSD-2-Clause
//
// General (PHASE6 S2), laid out from the reference `appearance-1`: the look of
// buttons, menus and windows (Blue or Graphite, which running programs follow at once), the
// highlight colour, where scroll arrows go and what a click in the bar does,
// how many recent items the Apple menu keeps, and font smoothing.
//
// What it sets is the user's, kept in the defaults under Jaguar's keys. The
// toolkit reads the scroll-bar choices; the rest is stored for the parts that
// will use it.

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit

public enum GeneralKeys {
    public static let appearance = "AppleAquaColorVariant"        // 1 Blue, 6 Graphite
    public static let appearanceChanged = Notification.Name("AppleAquaColorVariantChanged")
    public static let highlightChanged = Notification.Name("AppleHighlightColorChanged")
    public static let highlight = "AppleHighlightColor"
    public static let scrollArrows = "AppleScrollBarVariant"      // DoubleMax (together) | DoubleMin | Single
    public static let pageClick = "AppleScrollerPagingBehavior"   // 0 next page, 1 scroll here
    public static let recentApplications = "NSRecentApplications"
    public static let recentDocuments = "NSRecentDocuments"
    public static let smoothing = "AppleFontSmoothing"            // 0 off, 1 light, 2 medium, 3 strong
    public static let smoothingLimit = "AppleAntiAliasingThreshold"
}

public struct GeneralModel: Equatable {
    public static let appearances = ["Blue", "Graphite"]
    /// What the change notification carries (the toolkit's `ColorVariant` raw values).
    public static let variantNames = ["blue", "graphite"]
    public static let highlights = ["Blue", "Gold", "Graphite", "Green", "Purple", "Red", "Silver", "Other\u{2026}"]
    public static let recents = ["None", "5", "10", "15", "20", "30", "50"]
    public static let smoothingStyles = ["Standard \u{2013} best for CRT", "Light", "Medium \u{2013} best for Flat Panel", "Strong"]
    public static let sizes = ["4", "5", "6", "7", "8", "9", "10", "12"]

    public var appearance = 0
    public var highlight = 0
    /// true: both arrows together; false: one at each end.
    public var arrowsTogether = true
    public var scrollsToHere = false
    public var recentApplications = 10
    public var recentDocuments = 10
    public var smoothing = 0
    public var smoothingLimit = 8

    public init() {}

    public init(_ store: PreferenceStore) {
        appearance = store.int(GeneralKeys.appearance, default: 1) == 6 ? 1 : 0
        highlight = min(max(store.int(GeneralKeys.highlight, default: 0), 0), Self.highlights.count - 1)
        arrowsTogether = store.string(GeneralKeys.scrollArrows, default: "DoubleMax") != "DoubleMin"
        scrollsToHere = store.int(GeneralKeys.pageClick, default: 0) == 1
        recentApplications = store.int(GeneralKeys.recentApplications, default: 10)
        recentDocuments = store.int(GeneralKeys.recentDocuments, default: 10)
        smoothing = min(max(store.int(GeneralKeys.smoothing, default: 0), 0), Self.smoothingStyles.count - 1)
        smoothingLimit = store.int(GeneralKeys.smoothingLimit, default: 8)
    }

    public func write(to store: PreferenceStore) {
        store.set(appearance == 1 ? 6 : 1, for: GeneralKeys.appearance)
        store.set(highlight, for: GeneralKeys.highlight)
        store.set(arrowsTogether ? "DoubleMax" : "DoubleMin", for: GeneralKeys.scrollArrows)
        store.set(scrollsToHere ? 1 : 0, for: GeneralKeys.pageClick)
        store.set(recentApplications, for: GeneralKeys.recentApplications)
        store.set(recentDocuments, for: GeneralKeys.recentDocuments)
        store.set(smoothing, for: GeneralKeys.smoothing)
        store.set(smoothingLimit, for: GeneralKeys.smoothingLimit)
    }

    static func recentIndex(_ n: Int) -> Int { recents.firstIndex(of: n == 0 ? "None" : String(n)) ?? 2 }
    static func recentValue(_ i: Int) -> Int { Int(recents[i]) ?? 0 }
}

@MainActor
@Responder
public final class GeneralPane: NSPreferencePane {
    public static let height: CGFloat = 481 - 23 - 56 + 56   // the window's content, the toolbar's strip included
    public private(set) var model: GeneralModel
    public let store: PreferenceStore
    private let arrows = RadioGroup(), paging = RadioGroup()
    private var popups: [String: NSPopUpButton] = [:]

    public init(store: PreferenceStore = PreferenceStore()) {
        self.store = store
        model = GeneralModel(store)
        super.init()
    }

    public override func loadMainView() -> NSView {
        let c = PaneCanvas(height: 481 - 23 - 56)
        c.label("Appearance:", [26, 97, 214, 16], alignment: .right)
        popups["appearance"] = c.popUp(GeneralModel.appearances, selected: model.appearance, [248, 95, 138, 23])
        c.label("For the overall look of buttons, menus and windows", [248, 121, 330, 14], size: 11)
        c.label("Highlight Color:", [26, 153, 214, 16], alignment: .right)
        popups["highlight"] = c.popUp(GeneralModel.highlights, selected: model.highlight, [248, 151, 138, 23])
        c.label("For selected text and lists", [248, 177, 330, 14], size: 11)
        c.separator([26, 200, 570, 1])
        c.label("Place scroll arrows:", [26, 217, 214, 16], alignment: .right)
        for (i, t) in ["At top and bottom", "Together"].enumerated() {
            let b = c.radio(t, on: (i == 1) == model.arrowsTogether, [247, 217 + CGFloat(i) * 21, 200, 18], target: self, action: Selector("arrowsChosen:"))
            arrows.add(b)
        }
        c.label("Click in the scroll bar to:", [26, 271, 214, 16], alignment: .right)
        for (i, t) in ["Jump to the next page", "Scroll to here"].enumerated() {
            let b = c.radio(t, on: (i == 1) == model.scrollsToHere, [247, 271 + CGFloat(i) * 21, 200, 18], target: self, action: Selector("pagingChosen:"))
            paging.add(b)
        }
        c.separator([26, 319, 570, 1])
        c.label("Number of Recent Items:", [26, 337, 214, 16], alignment: .right)
        popups["apps"] = c.popUp(GeneralModel.recents, selected: GeneralModel.recentIndex(model.recentApplications), [251, 334, 80, 23])
        c.label("Applications", [339, 337, 150, 16])
        popups["docs"] = c.popUp(GeneralModel.recents, selected: GeneralModel.recentIndex(model.recentDocuments), [251, 362, 80, 23])
        c.label("Documents", [339, 364, 150, 16])
        c.separator([26, 396, 570, 1])
        c.label("Font smoothing style:", [26, 412, 214, 16], alignment: .right)
        popups["smoothing"] = c.popUp(GeneralModel.smoothingStyles, selected: model.smoothing, [251, 411, 238, 23])
        c.label("Turn off text smoothing for font sizes", [26, 445, 290, 16], alignment: .right)
        popups["limit"] = c.popUp(GeneralModel.sizes, selected: GeneralModel.sizes.firstIndex(of: String(model.smoothingLimit)) ?? 4, [324, 443, 48, 23])
        c.label("and smaller.", [380, 445, 100, 16])
        for (key, p) in popups {
            p.target = self
            p.action = Selector("popUpChanged:")
            p.identifier = NSUserInterfaceItemIdentifier(key)
        }
        arrows.onChange = { [weak self] in self?.model.arrowsTogether = $0 == 1; self?.save() }
        paging.onChange = { [weak self] in self?.model.scrollsToHere = $0 == 1; self?.save() }
        return c
    }

    func save() { model.write(to: store) }

    @IBAction public func arrowsChosen(_ sender: Any?) { arrows.choose(sender) }
    @IBAction public func pagingChosen(_ sender: Any?) { paging.choose(sender) }

    @IBAction public func popUpChanged(_ sender: Any?) {
        guard let p = sender as? NSPopUpButton, let key = p.identifier?.rawValue else { return }
        let i = p.indexOfSelectedItem
        switch key {
        case "appearance":
            model.appearance = i
            // Running programs follow at once: the new variant's name is the notification's object
            // (AppKit's ColorVariantFollower). Saved first, so a program launched now reads it too.
            save()
            DistributedNotificationCenter.default().post(name: GeneralKeys.appearanceChanged,
                                                         object: GeneralModel.variantNames[i])
            return
        case "highlight":
            model.highlight = i
            save()
            DistributedNotificationCenter.default().post(name: GeneralKeys.highlightChanged, object: NSNumber(value: i))
            return
        case "apps": model.recentApplications = GeneralModel.recentValue(i)
        case "docs": model.recentDocuments = GeneralModel.recentValue(i)
        case "smoothing": model.smoothing = i
        case "limit": model.smoothingLimit = Int(GeneralModel.sizes[i]) ?? 8
        default: return
        }
        save()
    }

    /// For tests: the popup for a key, once the view is made.
    public func popUp(_ key: String) -> NSPopUpButton? { popups[key] }
    public var arrowButtons: [NSButton] { arrows.buttons }
    public var pagingButtons: [NSButton] { paging.buttons }
}
