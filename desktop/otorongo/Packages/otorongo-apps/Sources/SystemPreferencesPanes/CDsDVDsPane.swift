// SPDX-License-Identifier: BSD-2-Clause
//
// CDs & DVDs (PHASE6 S2), composed (`refcheck/sysprefs-cdsdvds-composed.md`).
// Jaguar asks what to do when a disc is inserted: one pop-up per kind of disc.
// The choices are kept in the defaults; nothing yet mounts discs and reads them.

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit

public enum CDsDVDsKeys {
    public static let music = "OtoDiscMusic"
    public static let picture = "OtoDiscPicture"
    public static let video = "OtoDiscVideo"
}

public struct CDsDVDsModel: Equatable {
    /// What can be done on insertion, as Jaguar words it.
    public static let actions = ["Ask what to do", "Open Finder", "Ignore"]
    public static let kinds: [(key: String, title: String)] = [
        (CDsDVDsKeys.music, "When you insert a music CD:"),
        (CDsDVDsKeys.picture, "When you insert a picture CD:"),
        (CDsDVDsKeys.video, "When you insert a video DVD:"),
    ]
    public var choices: [String: Int] = [:]

    public init() {}

    public init(_ store: PreferenceStore) {
        for k in Self.kinds { choices[k.key] = Self.clamp(store.int(k.key, default: 0)) }
    }

    public func choice(_ key: String) -> Int { choices[key] ?? 0 }

    public func write(to store: PreferenceStore) {
        for (k, v) in choices { store.set(Self.clamp(v), for: k) }
    }

    public static func clamp(_ i: Int) -> Int { min(max(i, 0), actions.count - 1) }
}

@MainActor
@Responder
public final class CDsDVDsPane: NSPreferencePane {
    public static let height: CGFloat = 190
    public private(set) var model: CDsDVDsModel
    public let store: PreferenceStore
    private(set) var popups: [String: NSPopUpButton] = [:]

    public init(store: PreferenceStore = PreferenceStore()) {
        self.store = store
        model = CDsDVDsModel(store)
        super.init()
    }

    public override func loadMainView() -> NSView {
        let c = PanePieces.canvas(height: Self.height)
        for (i, k) in CDsDVDsModel.kinds.enumerated() {
            let y = CGFloat(30 + i * 36)
            c.label(k.title, [30, y + 3, 220, 16], alignment: .right)
            let p = c.popUp(CDsDVDsModel.actions, selected: model.choice(k.key), [262, y, 190, 20])
            p.target = self
            p.action = Selector("choiceChanged:")
            p.identifier = NSUserInterfaceItemIdentifier(k.key)
            popups[k.key] = p
        }
        PanePieces.note(c, ["Discs are not read yet; the choices are kept for the disc service."], x: 262, y: 150, width: 320)
        return c
    }

    @IBAction public func choiceChanged(_ sender: Any?) {
        guard let p = sender as? NSPopUpButton, let id = p.identifier?.rawValue else { return }
        model.choices[id] = CDsDVDsModel.clamp(p.indexOfSelectedItem)
        model.write(to: store)
    }
}
