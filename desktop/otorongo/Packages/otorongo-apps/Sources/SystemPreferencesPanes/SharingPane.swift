// SPDX-License-Identifier: BSD-2-Clause
//
// Sharing (PHASE6 S2), composed (`refcheck/sysprefs-sharing-composed.md`): the
// computer's name and the list of services, of which Remote Login is the one
// there is. Both are system-wide, so they go to `settings-helper` as typed
// plans through an injected sender, and only while the padlock is open. The
// state is read from the system when the pane opens and after a change; a
// refused change puts the checkbox back. While Remote Login is on, the pane
// says what to type at the other computer, and the key it will be shown.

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
    private let key: SettingsKey
    /// `key` is the pane's padlock's.
    public init(key: SettingsKey) { self.key = key }
    public func send(_ plan: SettingsPlan) -> (HelperStatus, String) {
        do { return try SettingsClient.request(plan, key: key.bytes) } catch { return (.failed, "The settings helper could not be reached.") }
    }
}

public struct SharingModel {
    public var computerName: String
    public private(set) var state: SharingState
    public var remoteLogin: Bool { state.remoteLogin }
    public private(set) var status = ""
    /// The helper's last answer was that the padlock is shut.
    public private(set) var wasLocked = false
    private let sender: SettingsSending
    private let reader: SharingReading
    private let user: String

    public init(computerName: String, sender: SettingsSending, reader: SharingReading, user: String = NSUserName()) {
        self.computerName = computerName
        self.sender = sender
        self.reader = reader
        self.user = user
        state = reader.read()
    }

    /// What to do at the other computer, while Remote Login is on.
    public var instructions: [String] {
        guard remoteLogin else { return ["Allow others to log in to this computer from the network.", ""] }
        return ["To log in from another computer, type: ssh \(user)@\(state.address ?? computerName)",
                state.fingerprint.map { "Its key: \($0)" } ?? ""]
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
        wasLocked = s == .locked
        if s == .done { computerName = n; status = "Computer name changed." } else { status = Self.say(s, m) }
        return s == .done
    }

    /// Ask for Remote Login on or off. Returns whether it was applied; if not, the state stays.
    @discardableResult
    public mutating func setRemoteLogin(_ on: Bool) -> Bool {
        let (s, m) = sender.send(.setSharing(.remoteLogin, enabled: on))
        wasLocked = s == .locked
        if s == .done { state = reader.read(); state.remoteLogin = on; status = on ? "Remote Login is on." : "Remote Login is off." } else { status = Self.say(s, m) }
        return s == .done
    }

    static func say(_ s: HelperStatus, _ m: String) -> String {
        switch s {
        case .done: return m
        case .notPermitted: return "Not permitted: you must be an administrator."
        case .invalid, .denied: return "The request was not valid."
        case .locked: return "The lock has shut. Click it to make changes."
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
    private(set) var strip: PaneLockStrip?
    private(set) var instructionLabels: [NSTextField] = []
    private(set) lazy var padlock = PanePadlock(pane: self, service: padlockService, key: key)
    private let padlockService: any PadlockService
    private let key: SettingsKey

    /// Without a `sender` the changes go to the helper, with the padlock's key.
    public init(sender: SettingsSending? = nil, reader: SharingReading = SystemSharing(),
                computerName: String = ProcessInfo.processInfo.hostName, padlock service: any PadlockService = HelperPadlock()) {
        let key = SettingsKey()
        self.key = key
        padlockService = service
        model = SharingModel(computerName: computerName, sender: sender ?? HelperSender(key: key), reader: reader)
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
        c.place(box, [154, 104, 415, 88])
        remoteLoginBox = c.checkbox("Remote Login", on: model.remoteLogin, [168, 116, 200, 18], target: self, action: Selector("remoteLoginChanged:"))
        instructionLabels = model.instructions.enumerated().map { i, line in
            c.label(line, [186, 138 + CGFloat(i) * 18, 380, 14], size: 11)
        }
        statusLabel = c.label("", [154, 208, 420, 14], size: 11)
        PanePieces.note(c, ["Changes need an administrator, and the lock to be open."], x: 26, y: 280, width: 543)
        let s = PaneLockStrip(frame: .zero)
        s.onToggle = { [weak self, weak s] in if let s { self?.padlock.clicked(in: s) } }
        c.place(s, [39, 300, 420, 24])
        strip = s
        unlockedDidChange()
        return c
    }

    public override func unlockedDidChange() {
        nameField?.isEnabled = isUnlocked
        remoteLoginBox?.isEnabled = isUnlocked
        strip?.isUnlocked = isUnlocked
        if isUnlocked, statusLabel?.stringValue == Self.lockedText { statusLabel?.stringValue = "" }
    }

    @IBAction public func nameEntered(_ sender: Any?) {
        guard isUnlocked else { statusLabel?.stringValue = Self.lockedText; return }
        guard let f = nameField else { return }
        if !model.rename(f.stringValue) {
            statusLabel?.stringValue = model.status
            if model.wasLocked { padlock.wasRefused() }
            return
        }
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
        for (label, line) in zip(instructionLabels, model.instructions) { label.stringValue = line }
        statusLabel?.stringValue = model.status
        if model.wasLocked { padlock.wasRefused() }
    }

    /// For tests: the status line.
    public var statusText: String { statusLabel?.stringValue ?? "" }
}
