// SPDX-License-Identifier: BSD-2-Clause
//
// Speech (PHASE6 S2), composed (`refcheck/sysprefs-speech-composed.md`).
// Jaguar's pane has Speech Recognition and Text to Speech tabs. Recognition is
// not built. For Text to Speech the voice and the speaking rate are kept in
// the defaults; no speech synthesiser reads them yet.

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit

public enum SpeechKeys {
    public static let voice = "OtoSpeechVoice"
    public static let rate = "OtoSpeechRate"   // 0...1, slow to fast
}

public struct SpeechModel: Equatable {
    public static let tabs = ["Speech Recognition", "Text to Speech"]
    public static let voices = ["Default", "Female", "Male"]
    public var voice = 0
    public var rate = 0.5

    public init() {}
    public init(_ s: PreferenceStore) {
        voice = min(max(s.int(SpeechKeys.voice, default: 0), 0), Self.voices.count - 1)
        rate = Self.clamp(s.double(SpeechKeys.rate, default: 0.5))
    }
    public func write(to s: PreferenceStore) {
        s.set(voice, for: SpeechKeys.voice)
        s.set(rate, for: SpeechKeys.rate)
    }
    public static func clamp(_ v: Double) -> Double { v.isFinite ? min(max(v, 0), 1) : 0.5 }
}

@MainActor
@Responder
public final class SpeechPane: NSPreferencePane {
    public static let height: CGFloat = 250
    public private(set) var model: SpeechModel
    public let store: PreferenceStore
    private(set) var tabs: NSTabView?
    private(set) var voicePopup: NSPopUpButton?
    private(set) var rateSlider: NSSlider?

    public init(store: PreferenceStore = PreferenceStore()) {
        self.store = store
        model = SpeechModel(store)
        super.init()
    }

    public override func loadMainView() -> NSView {
        let c = PanePieces.canvas(height: Self.height)
        let (tv, views) = PanePieces.tabs(c, SpeechModel.tabs, [20, 20, 555, 190])
        tabs = tv
        PanePieces.lines(in: views[0], ["Speech recognition is not built."], x: 20, y: 30, width: 500, size: 13)
        let vl = NSTextField(labelWithString: "Voice:")
        vl.font = NSFont.systemFont(ofSize: 13)
        vl.alignment = .right
        vl.frame = NSRect(x: 20, y: 33, width: 110, height: 16)
        views[1].addSubview(vl)
        let p = NSPopUpButton(frame: NSRect(x: 140, y: 30, width: 200, height: 20), pullsDown: false)
        p.addItems(withTitles: SpeechModel.voices)
        p.selectItem(at: model.voice)
        p.target = self
        p.action = Selector("voiceChanged:")
        views[1].addSubview(p)
        voicePopup = p
        let rl = NSTextField(labelWithString: "Speaking Rate:")
        rl.font = NSFont.systemFont(ofSize: 13)
        rl.alignment = .right
        rl.frame = NSRect(x: 20, y: 73, width: 110, height: 16)
        views[1].addSubview(rl)
        let s = NSSlider(value: model.rate, minValue: 0, maxValue: 1, target: self, action: Selector("rateChanged:"))
        s.frame = NSRect(x: 140, y: 70, width: 240, height: 21)
        views[1].addSubview(s)
        rateSlider = s
        PanePieces.lines(in: views[1], ["Nothing speaks yet; the choices are kept for a synthesiser."],
                         x: 140, y: 110, width: 400)
        tv.selectTabViewItem(at: 1)
        return c
    }

    @IBAction public func voiceChanged(_ sender: Any?) {
        guard let p = sender as? NSPopUpButton else { return }
        model.voice = min(max(p.indexOfSelectedItem, 0), SpeechModel.voices.count - 1)
        model.write(to: store)
    }

    @IBAction public func rateChanged(_ sender: Any?) {
        guard let s = sender as? NSSlider else { return }
        model.rate = SpeechModel.clamp(s.doubleValue)
        model.write(to: store)
    }

    public func selectTab(_ i: Int) { tabs?.selectTabViewItem(at: i) }
}
