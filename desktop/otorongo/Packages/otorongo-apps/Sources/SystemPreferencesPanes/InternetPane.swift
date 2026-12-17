// SPDX-License-Identifier: BSD-2-Clause
//
// Internet (PHASE6 S2), composed (`refcheck/sysprefs-internet-composed.md`).
// Jaguar's pane has iTools, Email, iDisk and Web tabs. The iTools and iDisk
// services belong to Apple and are not built; the Email address and the Web
// home page are kept in the defaults for the applications that ask for them.

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit

public enum InternetKeys {
    public static let email = "OtoInternetEmail"
    public static let homePage = "OtoInternetHomePage"
}

public struct InternetModel: Equatable {
    public static let tabs = ["iTools", "Email", "iDisk", "Web"]
    public static let noService = "The iTools service is not available."
    public var email = ""
    public var homePage = "about:blank"

    public init() {}
    public init(_ s: PreferenceStore) {
        email = s.string(InternetKeys.email, default: "")
        homePage = s.string(InternetKeys.homePage, default: "about:blank")
    }
    public func write(to s: PreferenceStore) {
        s.set(email, for: InternetKeys.email)
        s.set(homePage, for: InternetKeys.homePage)
    }
}

@MainActor
@Responder
public final class InternetPane: NSPreferencePane {
    public static let height: CGFloat = 250
    public private(set) var model: InternetModel
    public let store: PreferenceStore
    private(set) var tabs: NSTabView?
    private(set) var emailField: NSTextField?
    private(set) var homeField: NSTextField?

    public init(store: PreferenceStore = PreferenceStore()) {
        self.store = store
        model = InternetModel(store)
        super.init()
    }

    private func row(_ v: NSView, _ title: String, _ text: String, y: CGFloat, action: String) -> NSTextField {
        let l = NSTextField(labelWithString: title)
        l.font = NSFont.systemFont(ofSize: 13)
        l.alignment = .right
        l.frame = NSRect(x: 20, y: y + 3, width: 110, height: 16)
        v.addSubview(l)
        let f = NSTextField(frame: NSRect(x: 140, y: y, width: 300, height: 22))
        f.stringValue = text
        f.isBezeled = true
        f.isEditable = true
        f.font = NSFont.systemFont(ofSize: 13)
        f.target = self
        f.action = Selector(action)
        v.addSubview(f)
        return f
    }

    public override func loadMainView() -> NSView {
        let c = PanePieces.canvas(height: Self.height)
        let (tv, views) = PanePieces.tabs(c, InternetModel.tabs, [20, 20, 555, 190])
        tabs = tv
        PanePieces.lines(in: views[0], [InternetModel.noService], x: 20, y: 30, width: 500, size: 13)
        emailField = row(views[1], "Email Address:", model.email, y: 30, action: "emailChanged:")
        PanePieces.lines(in: views[1], ["Kept for applications that ask for it."], x: 140, y: 62, width: 400)
        PanePieces.lines(in: views[2], ["iDisk is not available."], x: 20, y: 30, width: 500, size: 13)
        homeField = row(views[3], "Home Page:", model.homePage, y: 30, action: "homeChanged:")
        tv.selectTabViewItem(at: 1)
        return c
    }

    @IBAction public func emailChanged(_ sender: Any?) {
        guard let f = sender as? NSTextField else { return }
        model.email = f.stringValue
        model.write(to: store)
    }

    @IBAction public func homeChanged(_ sender: Any?) {
        guard let f = sender as? NSTextField else { return }
        model.homePage = f.stringValue
        model.write(to: store)
    }

    public func selectTab(_ i: Int) { tabs?.selectTabViewItem(at: i) }
}
