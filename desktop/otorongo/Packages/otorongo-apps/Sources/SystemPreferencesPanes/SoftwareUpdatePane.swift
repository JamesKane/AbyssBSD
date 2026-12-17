// SPDX-License-Identifier: BSD-2-Clause
//
// Software Update (PHASE6 S2), composed (`refcheck/sysprefs-softwareupdate-composed.md`).
// Jaguar's pane has Update Software and Installed Updates tabs. Here there is
// no update service and the pane makes no network access: both tabs say that
// updates are not available, and the controls for checking are dimmed.

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit

public struct SoftwareUpdateModel: Equatable {
    public static let tabs = ["Update Software", "Installed Updates"]
    public static let notAvailable = "Software Update is not available."
    public static let noNetwork = "This system has no update service, and nothing here uses the network."
    public static let noneInstalled = "No updates are recorded as installed."
}

@MainActor
@Responder
public final class SoftwareUpdatePane: NSPreferencePane {
    public static let height: CGFloat = 270
    private(set) var tabs: NSTabView?
    private(set) var checkNow: NSButton?
    private(set) var automatically: NSButton?
    private(set) var messages: [NSTextField] = []

    public override init(bundle: Bundle? = nil) { super.init(bundle: bundle) }

    public override func loadMainView() -> NSView {
        let c = PanePieces.canvas(height: Self.height)
        let (tv, views) = PanePieces.tabs(c, SoftwareUpdateModel.tabs, [20, 20, 555, 200])
        tabs = tv
        messages = PanePieces.lines(in: views[0], [SoftwareUpdateModel.notAvailable], x: 20, y: 26, width: 500, size: 13)
        PanePieces.lines(in: views[0], [SoftwareUpdateModel.noNetwork], x: 20, y: 50, width: 500)
        let auto = NSButton(checkboxWithTitle: "Update software automatically", target: nil, action: nil)
        auto.frame = NSRect(x: 20, y: 90, width: 300, height: 18)
        auto.isEnabled = false
        views[0].addSubview(auto)
        automatically = auto
        let now = NSButton(title: "Check Now", target: nil, action: nil)
        now.frame = NSRect(x: 20, y: 124, width: 100, height: 23)
        now.isEnabled = false
        views[0].addSubview(now)
        checkNow = now
        messages += PanePieces.lines(in: views[1], [SoftwareUpdateModel.noneInstalled], x: 20, y: 26, width: 500, size: 13)
        return c
    }

    /// For tests: select a tab by index.
    public func selectTab(_ i: Int) { tabs?.selectTabViewItem(at: i) }
}
