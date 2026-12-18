// SPDX-License-Identifier: BSD-2-Clause
//
// Dock (PHASE6 S2). The gallery has no picture of it, so it is composed
// (REFERENCE-SCREENS §5 step 3) from controls that passed their own checks, in
// General's rhythm: a right-aligned caption column and the controls beside it.
//
// What it sets is kept in the Dock's own preferences domain, `org.otorongo.dock`,
// under Jaguar's `com.apple.dock` names (`tilesize`, `magnification`, `largesize`,
// `orientation`, `mineffect`, `launchanim`, `autohide`). The Dock program reads them at start; a change
// is saved, then posted through `notifyd` as `org.otorongo.dock.prefchanged` with the whole choice as one
// line of text (`DockModel.encoded`), which a running Dock takes (`DockSettings` in DockCore reads it).
// `autohide` is followed live by the Dock (DockCore's `DockAutoHide`).

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit

public enum DockKeys {
    public static let domain = "org.otorongo.dock"
    public static let tileSize = "tilesize"
    public static let magnification = "magnification"
    public static let largeSize = "largesize"
    public static let orientation = "orientation"         // left | bottom | right
    public static let minimizeEffect = "mineffect"        // genie | scale
    public static let launchAnimation = "launchanim"
    public static let autohide = "autohide"
    /// Posted through `notifyd` after a save, the whole choice (`DockModel.encoded`) as the object.
    public static let changed = Notification.Name("org.otorongo.dock.prefchanged")
}

public struct DockModel: Equatable {
    public static let sizeRange = 16...128
    public static let positions = ["left", "bottom", "right"]
    public static let positionTitles = ["Left", "Bottom", "Right"]
    public static let effects = ["genie", "scale"]
    public static let effectTitles = ["Genie Effect", "Scale Effect"]

    public var tileSize = 64
    public var magnification = false
    public var largeSize = 128
    public var position = 1
    public var effect = 0
    public var animatesLaunch = true
    public var autohides = false

    public init() {}

    public init(_ s: PreferenceStore) {
        tileSize = Self.clamp(s.int(DockKeys.tileSize, default: 64))
        magnification = s.bool(DockKeys.magnification, default: false)
        largeSize = Self.clamp(s.int(DockKeys.largeSize, default: 128))
        position = Self.positions.firstIndex(of: s.string(DockKeys.orientation, default: "bottom")) ?? 1
        effect = Self.effects.firstIndex(of: s.string(DockKeys.minimizeEffect, default: "genie")) ?? 0
        animatesLaunch = s.bool(DockKeys.launchAnimation, default: true)
        autohides = s.bool(DockKeys.autohide, default: false)
    }

    public func write(to s: PreferenceStore) {
        s.set(tileSize, for: DockKeys.tileSize)
        s.set(magnification, for: DockKeys.magnification)
        s.set(largeSize, for: DockKeys.largeSize)
        s.set(Self.positions[position], for: DockKeys.orientation)
        s.set(Self.effects[effect], for: DockKeys.minimizeEffect)
        s.set(animatesLaunch, for: DockKeys.launchAnimation)
        s.set(autohides, for: DockKeys.autohide)
    }

    static func clamp(_ v: Int) -> Int { min(max(v, sizeRange.lowerBound), sizeRange.upperBound) }

    /// What is posted to the running Dock: every key as `key=value`, `;` between.
    public var encoded: String {
        [(DockKeys.tileSize, "\(tileSize)"), (DockKeys.magnification, magnification ? "1" : "0"),
         (DockKeys.largeSize, "\(largeSize)"), (DockKeys.orientation, Self.positions[position]),
         (DockKeys.minimizeEffect, Self.effects[effect]), (DockKeys.launchAnimation, animatesLaunch ? "1" : "0"),
         (DockKeys.autohide, autohides ? "1" : "0")].map { "\($0)=\($1)" }.joined(separator: ";")
    }
}

@MainActor
@Responder
public final class DockPane: NSPreferencePane {
    public static let height: CGFloat = 330
    public private(set) var model: DockModel
    public let store: PreferenceStore
    public private(set) var sizeSlider: NSSlider?
    public private(set) var magnificationSlider: NSSlider?
    public private(set) var magnificationCheckbox: NSButton?
    public private(set) var effectPopUp: NSPopUpButton?
    public private(set) var animateCheckbox: NSButton?
    public private(set) var autohideCheckbox: NSButton?
    private let position = RadioGroup()

    /// The Dock reads its own domain, so that is where a pane made without a store writes.
    public init(store: PreferenceStore = PreferenceStore(suiteName: DockKeys.domain)) {
        self.store = store
        model = DockModel(store)
        super.init()
    }

    public override func loadMainView() -> NSView {
        let c = PaneCanvas(height: Self.height)
        let range = Double(DockModel.sizeRange.lowerBound)...Double(DockModel.sizeRange.upperBound)
        c.label("Dock Size:", [26, 100, 214, 16], alignment: .right)
        let size = NSSlider(value: Double(model.tileSize), minValue: range.lowerBound, maxValue: range.upperBound, target: self, action: Selector("sizeChanged:"))
        c.place(size, [248, 97, 230, 21])
        sizeSlider = size
        c.label("Small", [248, 121, 60, 14], size: 11)
        c.label("Large", [418, 121, 60, 14], size: 11, alignment: .right)

        c.label("Magnification:", [26, 160, 214, 16], alignment: .right)
        let on = c.checkbox("On", on: model.magnification, [248, 159, 80, 18], target: self, action: Selector("magnificationChanged:"))
        magnificationCheckbox = on
        let mag = NSSlider(value: Double(model.largeSize), minValue: range.lowerBound, maxValue: range.upperBound, target: self, action: Selector("largeChanged:"))
        mag.isEnabled = model.magnification
        c.place(mag, [248, 183, 230, 21])
        magnificationSlider = mag
        c.label("Min", [248, 207, 60, 14], size: 11)
        c.label("Max", [418, 207, 60, 14], size: 11, alignment: .right)
        c.separator([26, 238, 570, 1])

        c.label("Position on screen:", [26, 258, 214, 16], alignment: .right)
        for (i, t) in DockModel.positionTitles.enumerated() {
            position.add(c.radio(t, on: i == model.position, [248 + CGFloat(i) * 78, 257, 76, 18], target: self, action: Selector("positionChosen:")))
        }
        position.onChange = { [weak self] in self?.model.position = $0; self?.save() }

        c.label("Minimize using:", [26, 297, 214, 16], alignment: .right)
        let p = c.popUp(DockModel.effectTitles, selected: model.effect, [248, 294, 150, 23])
        p.target = self
        p.action = Selector("effectChanged:")
        effectPopUp = p

        animateCheckbox = c.checkbox("Animate opening applications", on: model.animatesLaunch, [248, 336, 300, 18], target: self, action: Selector("animateChanged:"))
        autohideCheckbox = c.checkbox("Automatically hide and show the Dock", on: model.autohides, [248, 360, 320, 18], target: self, action: Selector("autohideChanged:"))
        return c
    }

    /// Saved first, so a Dock started now reads it too; then the running one is told.
    func save() {
        model.write(to: store)
        DistributedNotificationCenter.default().post(name: DockKeys.changed, object: model.encoded)
    }

    @IBAction public func sizeChanged(_ sender: Any?) {
        guard let s = sender as? NSSlider else { return }
        model.tileSize = DockModel.clamp(Int(s.doubleValue.rounded()))
        save()
    }

    @IBAction public func largeChanged(_ sender: Any?) {
        guard let s = sender as? NSSlider else { return }
        model.largeSize = DockModel.clamp(Int(s.doubleValue.rounded()))
        save()
    }

    @IBAction public func magnificationChanged(_ sender: Any?) {
        guard let b = sender as? NSButton else { return }
        model.magnification = b.state == .on
        magnificationSlider?.isEnabled = model.magnification
        save()
    }

    @IBAction public func positionChosen(_ sender: Any?) { position.choose(sender) }

    @IBAction public func effectChanged(_ sender: Any?) {
        guard let p = sender as? NSPopUpButton else { return }
        model.effect = min(max(p.indexOfSelectedItem, 0), DockModel.effects.count - 1)
        save()
    }

    @IBAction public func animateChanged(_ sender: Any?) {
        guard let b = sender as? NSButton else { return }
        model.animatesLaunch = b.state == .on
        save()
    }

    @IBAction public func autohideChanged(_ sender: Any?) {
        guard let b = sender as? NSButton else { return }
        model.autohides = b.state == .on
        save()
    }

    public var positionButtons: [NSButton] { position.buttons }
}
