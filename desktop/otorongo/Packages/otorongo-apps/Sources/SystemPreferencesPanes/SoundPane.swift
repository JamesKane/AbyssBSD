// SPDX-License-Identifier: BSD-2-Clause
//
// Sound (PHASE6 S2), composed (`refcheck/sysprefs-sound-composed.md`; the
// gallery's `volume` is the volume menu extra, not this pane). Jaguar has
// three tabs, Sound Effects, Output and Input. What exists here is the output
// volume and mute, kept in the defaults; the tabs for what is not built say
// so. The stored volume is not yet read by a sound server.

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit

public enum SoundKeys {
    public static let volume = "OtoOutputVolume"   // 0...1
    public static let muted = "OtoOutputMuted"
}

public struct SoundModel: Equatable {
    public var volume = 0.5
    public var muted = false

    public init() {}

    public init(_ store: PreferenceStore) {
        volume = Self.clamp(store.double(SoundKeys.volume, default: 0.5))
        muted = store.bool(SoundKeys.muted, default: false)
    }

    public func write(to store: PreferenceStore) {
        store.set(volume, for: SoundKeys.volume)
        store.set(muted, for: SoundKeys.muted)
    }

    public static func clamp(_ v: Double) -> Double { v.isFinite ? min(max(v, 0), 1) : 0.5 }
}

@MainActor
@Responder
public final class SoundPane: NSPreferencePane {
    public static let height: CGFloat = 300
    public private(set) var model: SoundModel
    public let store: PreferenceStore
    private(set) var slider: NSSlider?
    private(set) var muteBox: NSButton?
    private(set) var tabs: NSTabView?

    public init(store: PreferenceStore = PreferenceStore()) {
        self.store = store
        model = SoundModel(store)
        super.init()
    }

    public override func loadMainView() -> NSView {
        let c = PanePieces.canvas(height: Self.height)
        let (tv, views) = PanePieces.tabs(c, ["Sound Effects", "Output", "Input"], [20, 20, 555, 150])
        tabs = tv
        PanePieces.lines(in: views[0], ["Alert sounds are not built.", "The volume below is the whole of what you can set."],
                         x: 20, y: 30, width: 500, size: 13)
        PanePieces.lines(in: views[1], ["The default output device is used.", "Choosing another device is not built."],
                         x: 20, y: 30, width: 500, size: 13)
        PanePieces.lines(in: views[2], ["Sound input is not built."], x: 20, y: 30, width: 500, size: 13)
        tv.selectTabViewItem(at: 1)
        c.separator([26, 190, 543, 1])
        c.label("Output volume:", [26, 212, 110, 16], alignment: .right)
        let s = NSSlider(value: model.volume, minValue: 0, maxValue: 1, target: self, action: Selector("volumeChanged:"))
        slider = c.place(s, [146, 209, 240, 21])
        muteBox = c.checkbox("Mute", on: model.muted, [404, 211, 80, 18], target: self, action: Selector("muteChanged:"))
        PanePieces.note(c, ["The volume is kept for the sound system; nothing reads it yet."], x: 146, y: 245, width: 420)
        return c
    }

    func save() { model.write(to: store) }

    @IBAction public func volumeChanged(_ sender: Any?) {
        guard let s = sender as? NSSlider else { return }
        model.volume = SoundModel.clamp(s.doubleValue)
        save()
    }

    @IBAction public func muteChanged(_ sender: Any?) {
        guard let b = sender as? NSButton else { return }
        model.muted = b.state == .on
        save()
    }
}
