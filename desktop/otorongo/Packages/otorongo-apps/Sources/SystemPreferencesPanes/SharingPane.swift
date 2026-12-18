// SPDX-License-Identifier: BSD-2-Clause
//
// Sharing (PHASE6 S2), composed (`refcheck/sysprefs-sharing-composed.md`): the
// computer's name and the list of services, of which Remote Login is the one
// there is. Both are system-wide, so they go to `settings-helper` as typed
// plans through an injected sender, and only while the padlock is open. The
// pane does not read the state back from the system: the helper's answer is
// shown, and a refused change puts the checkbox back.

@_spi(Otorongo) import AppKit
import Foundation
import OtoIPC
import PrefPaneKit

/// How the pane asks the helper; a test supplies its own.
public protocol SettingsSending {
    func send(_ plan: SettingsPlan) -> (HelperStatus, String)
}

/// The real helper, through its socket.
public struct HelperSender: SettingsSending {
    public init() {}
    public func send(_ plan: SettingsPlan) -> (HelperStatus, String) {
        do { return try SettingsClient.request(plan) } catch { return (.failed, "The settings helper could not be reached.") }
    }
}

public struct SharingModel {
    public var computerName: String
    public var remoteLogin = false
    public private(set) var status = ""
    private let sender: SettingsSending

    public init(computerName: String, sender: SettingsSending) {
        self.computerName = computerName
        self.sender = sender
    }

    /// Ask for the name. A name the helper would refuse is not sent. Returns whether it was applied.
    @discardableResult
    public mutating func rename(_ name: String, original: String? = nil) -> Bool {
        let n = name.trimmingCharacters(in: .whitespaces)
        guard PlanWire.isValidHostName(n) else {
            status = "That is not a valid computer name (letters, digits, and hyphens)."
            return false
        }
        let (s, m) = sender.send(.setHostName(n))
        if s == .done { computerName = n; status = "Computer name changed." } else { status = Self.say(s, m) }
        return s == .done
    }

    /// Ask for Remote Login on or off. Returns whether it was applied; if not, the state stays.
    @discardableResult
    public mutating func setRemoteLogin(_ on: Bool) -> Bool {
        let (s, m) = sender.send(.setSharing(.remoteLogin, enabled: on))
        if s == .done { remoteLogin = on; status = on ? "Remote Login is on." : "Remote Login is off." } else { status = Self.say(s, m) }
        return s == .done
    }

    static func say(_ s: HelperStatus, _ m: String) -> String {
        switch s {
        case .done: return m
        case .notPermitted: return "Not permitted: you must be an administrator."
        case .invalid: return "The request was not valid."
        case .failed: return m.isEmpty ? "The change failed." : "The change failed: \(m)"
        }
    }
}

@MainActor
@Responder
public final class SharingPane: NSPreferencePane, NSControlTextEditingDelegate {
    public static let height: CGFloat = 330
    static let lockedText = "The lock is shut. Click it to make changes."
    public private(set) var model: SharingModel
    private(set) var nameField: NSTextField?
    private(set) var remoteLoginBox: NSButton?
    private var statusLabel: NSTextField?

    public init(sender: SettingsSending = HelperSender(), computerName: String = ProcessInfo.processInfo.hostName) {
        model = SharingModel(computerName: computerName, sender: sender)
        super.init()
    }

    public override var needsPadlock: Bool { true }

    public override func loadMainView() -> NSView {
        let c = PanePieces.canvas(height: Self.height)
        c.label("Computer Name:", [26, 28, 120, 16], alignment: .right)
        let f = PanePieces.field(c, model.computerName, [154, 25, 260, 22], editable: true)
        f.target = self
        f.action = Selector("nameEntered:")
        nameField = f
        PanePieces.button(c, "Set", [424, 24, 60, 23], target: self, action: "nameEntered:")
        c.label("Other computers on the network can reach this one by its name.", [154, 53, 420, 14], size: 11)
        c.separator([26, 90, 543, 1])
        c.label("Services:", [26, 108, 120, 16], alignment: .right)
        let box = NSBox(frame: .zero)
        box.boxType = .primary
        box.titlePosition = .noTitle
        c.place(box, [154, 104, 415, 70])
        remoteLoginBox = c.checkbox("Remote Login", on: model.remoteLogin, [168, 116, 200, 18], target: self, action: Selector("remoteLoginChanged:"))
        c.label("Allow others to log in to this computer from the network.", [186, 138, 380, 14], size: 11)
        statusLabel = c.label("", [154, 190, 420, 14], size: 11)
        PanePieces.note(c, ["Changes need an administrator, and the lock to be open.",
                            "The state of Remote Login is not read back from the system."], x: 26, y: 280, width: 543)
        unlockedDidChange()
        return c
    }

    public override func unlockedDidChange() {
        nameField?.isEnabled = isUnlocked
        remoteLoginBox?.isEnabled = isUnlocked
    }

    @IBAction public func nameEntered(_ sender: Any?) {
        guard isUnlocked else { statusLabel?.stringValue = Self.lockedText; return }
        guard let f = nameField else { return }
        if !model.rename(f.stringValue) { statusLabel?.stringValue = model.status; return }
        f.stringValue = model.computerName
        statusLabel?.stringValue = model.status
    }

    @IBAction public func remoteLoginChanged(_ sender: Any?) {
        guard let b = sender as? NSButton else { return }
        guard isUnlocked else {
            b.state = model.remoteLogin ? .on : .off
            statusLabel?.stringValue = Self.lockedText
            return
        }
        if !model.setRemoteLogin(b.state == .on) { b.state = model.remoteLogin ? .on : .off }
        statusLabel?.stringValue = model.status
    }

    /// For tests: the status line.
    public var statusText: String { statusLabel?.stringValue ?? "" }
}
