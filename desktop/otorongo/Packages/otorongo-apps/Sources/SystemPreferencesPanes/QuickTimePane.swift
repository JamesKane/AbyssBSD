// SPDX-License-Identifier: BSD-2-Clause
//
// QuickTime (PHASE6 S2), composed (`refcheck/sysprefs-quicktime-composed.md`).
// Jaguar's pane has Plug-In, Connection, Streaming and Media Keys tabs. What
// is kept here is the connection speed and "Play movies automatically"; the
// media player reads neither yet.

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit

public enum QuickTimeKeys {
    public static let speed = "OtoQuickTimeSpeed"
    public static let autoplay = "OtoQuickTimeAutoplay"
}

public struct QuickTimeModel: Equatable {
    public static let tabs = ["Plug-In", "Connection", "Streaming", "Media Keys"]
    public static let speeds = ["56K Modem/ISDN", "Intranet/LAN", "DSL/Cable"]
    public var speed = 2
    public var autoplay = true

    public init() {}
    public init(_ s: PreferenceStore) {
        speed = Self.clamp(s.int(QuickTimeKeys.speed, default: 2))
        autoplay = s.bool(QuickTimeKeys.autoplay, default: true)
    }
    public func write(to s: PreferenceStore) {
        s.set(Self.clamp(speed), for: QuickTimeKeys.speed)
        s.set(autoplay, for: QuickTimeKeys.autoplay)
    }
    public static func clamp(_ i: Int) -> Int { min(max(i, 0), speeds.count - 1) }
}

@MainActor
@Responder
public final class QuickTimePane: NSPreferencePane {
    public static let height: CGFloat = 250
    public private(set) var model: QuickTimeModel
    public let store: PreferenceStore
    private(set) var tabs: NSTabView?
    private(set) var speedPopup: NSPopUpButton?
    private(set) var autoplayBox: NSButton?

    public init(store: PreferenceStore = PreferenceStore()) {
        self.store = store
        model = QuickTimeModel(store)
        super.init()
    }

    public override func loadMainView() -> NSView {
        let c = PanePieces.canvas(height: Self.height)
        let (tv, views) = PanePieces.tabs(c, QuickTimeModel.tabs, [20, 20, 555, 190])
        tabs = tv
        let box = NSButton(checkboxWithTitle: "Play movies automatically when they are loaded", target: self,
                           action: Selector("autoplayChanged:"))
        box.state = model.autoplay ? .on : .off
        box.frame = NSRect(x: 20, y: 30, width: 400, height: 18)
        views[0].addSubview(box)
        autoplayBox = box
        let l = NSTextField(labelWithString: "Connection Speed:")
        l.font = NSFont.systemFont(ofSize: 13)
        l.alignment = .right
        l.frame = NSRect(x: 20, y: 33, width: 130, height: 16)
        views[1].addSubview(l)
        let p = NSPopUpButton(frame: NSRect(x: 160, y: 30, width: 200, height: 20), pullsDown: false)
        p.addItems(withTitles: QuickTimeModel.speeds)
        p.selectItem(at: model.speed)
        p.target = self
        p.action = Selector("speedChanged:")
        views[1].addSubview(p)
        speedPopup = p
        PanePieces.lines(in: views[2], ["Streaming is not built."], x: 20, y: 30, width: 500, size: 13)
        PanePieces.lines(in: views[3], ["Media keys are not built."], x: 20, y: 30, width: 500, size: 13)
        PanePieces.note(c, ["The media player does not read these yet."], x: 24, y: 218, width: 400)
        return c
    }

    @IBAction public func autoplayChanged(_ sender: Any?) {
        guard let b = sender as? NSButton else { return }
        model.autoplay = b.state == .on
        model.write(to: store)
    }

    @IBAction public func speedChanged(_ sender: Any?) {
        guard let p = sender as? NSPopUpButton else { return }
        model.speed = QuickTimeModel.clamp(p.indexOfSelectedItem)
        model.write(to: store)
    }

    public func selectTab(_ i: Int) { tabs?.selectTabViewItem(at: i) }
}
