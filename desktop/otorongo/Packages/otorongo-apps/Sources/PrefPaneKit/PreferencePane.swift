// SPDX-License-Identifier: BSD-2-Clause
//
// The base of a System Preferences pane (PHASE6 P6.0a), in the shape of Cocoa's
// `NSPreferencePane`: a pane makes its `mainView` once, and is told when it is
// about to be shown, shown, about to go and gone. Panes are in the shell's
// process at first; the shape is the same for a `.prefPane` bundle run out of
// process, which is recorded in PHASE6 §4.

@_spi(Otorongo) import AppKit
import Foundation

@MainActor
open class NSPreferencePane: NSObject {
    /// The `.prefPane` bundle this pane came from; nil for a pane built in the program.
    public let bundle: Bundle?
    /// The pane's contents. Made by `loadMainView()` the first time it is wanted.
    open private(set) var mainView: NSView?
    /// Whether the padlock is open. A pane that changes the system asks for `true` before it does.
    open var isUnlocked = false { didSet { if oldValue != isUnlocked { unlockedDidChange() } } }

    public init(bundle: Bundle? = nil) {
        self.bundle = bundle
        super.init()
    }

    /// Build the pane's view, at its natural size. Called once.
    open func loadMainView() -> NSView { NSView(frame: NSRect(x: 0, y: 0, width: 595, height: 300)) }

    /// The view, made if need be, with `mainViewDidLoad()` called after the first time.
    @discardableResult
    public func ensureMainView() -> NSView {
        if let v = mainView { return v }
        let v = loadMainView()
        mainView = v
        mainViewDidLoad()
        return v
    }

    open func mainViewDidLoad() {}
    open func willSelect() {}
    open func didSelect() {}
    open func willUnselect() {}
    open func didUnselect() {}
    open func unlockedDidChange() {}

    /// Whether the pane changes anything system-wide, so that the padlock is shown at its foot.
    open var needsPadlock: Bool { false }

    /// Ask the shell to show another pane (a button that says "Open Sound…"); the shell sets it. Until it does, nothing happens.
    public var openPane: (String) -> Void = { _ in }
}
