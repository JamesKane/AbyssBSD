// SPDX-License-Identifier: BSD-2-Clause
//
// The padlock's part that decides (PHASE6 P6.0b): a click on a shut lock asks
// for an administrator's name and password in a sheet, and `settings-helper`
// answers with the key that the pane's changes then carry; a click on an open
// one gives the key up. The pane only shows what the helper holds: a change
// without a key is refused there, whatever the pane believes.
//
// The sheet is composed (no capture of Jaguar's): its words are Otorongo's.

@_spi(Otorongo) import AppKit
import Foundation
import OtoIPC
import PrefPaneKit

/// The key of an open padlock, shared by the lock and what sends the pane's changes; empty while it is shut.
public final class SettingsKey {
    public internal(set) var bytes: [UInt8] = []
    public init() {}
}

/// How the padlock talks to the helper; a test supplies its own.
public protocol PadlockService: Sendable {
    /// Blocks while the password is checked.
    func unlock(user: String, password: String) -> (HelperStatus, String, key: [UInt8])
    func lock(key: [UInt8])
}

/// The real helper, through its socket.
public struct HelperPadlock: PadlockService {
    public init() {}
    public func unlock(user: String, password: String) -> (HelperStatus, String, key: [UInt8]) {
        do { return try SettingsClient.unlock(user: user, password: password) } catch {
            return (.failed, "The settings helper could not be reached.", [])
        }
    }
    public func lock(key: [UInt8]) { try? SettingsClient.lock(key: key) }
}

@MainActor
public final class PanePadlock {
    let service: any PadlockService
    let key: SettingsKey
    private weak var pane: NSPreferencePane?
    private(set) var sheet: PasswordSheet?
    /// Runs work that blocks and hands its answer back on the main thread. A test runs it in place.
    var inBackground: (@escaping @Sendable () -> (HelperStatus, String, key: [UInt8]),
                       @escaping @MainActor @Sendable (HelperStatus, String, [UInt8]) -> Void) -> Void = { work, done in
        DispatchQueue.global().async {
            let (status, message, key) = work()
            DispatchQueue.main.async { MainActor.assumeIsolated { done(status, message, key) } }
        }
    }

    init(pane: NSPreferencePane, service: any PadlockService, key: SettingsKey) {
        self.pane = pane
        self.service = service
        self.key = key
    }

    /// The lock in `strip` was clicked.
    func clicked(in strip: NSView) {
        guard let pane else { return }
        if pane.isUnlocked { shut(); return }
        guard sheet == nil, let window = strip.window else { return }
        let s = PasswordSheet(user: NSUserName())
        s.onSubmit = { [weak self] user, password in self?.check(user, password) }
        sheet = s
        window.beginSheet(s.window) { [weak self] _ in
            s.forget()
            self?.sheet = nil
        }
        s.window.makeFirstResponder(s.passwordField)
    }

    /// Give the key up.
    func shut() {
        let old = key.bytes
        key.bytes = []
        pane?.isUnlocked = false
        if !old.isEmpty { forget(old) }
    }

    private func forget(_ old: [UInt8]) {
        let service = service
        inBackground({ service.lock(key: old); return (.done, "", []) }, { _, _, _ in })
    }

    /// The helper no longer knows the key (it was started again): the lock is shut.
    func wasRefused() {
        key.bytes = []
        pane?.isUnlocked = false
    }

    private func check(_ user: String, _ password: String) {
        guard let asked = sheet else { return }
        asked.isChecking = true
        let service = service
        inBackground({ service.unlock(user: user, password: password) }, { [weak self] status, message, key in
            guard let self else { return }
            // Cancelled meanwhile: what was opened is shut again.
            guard let s = self.sheet, s === asked else {
                if status == .done { self.forget(key) }
                return
            }
            s.isChecking = false
            guard status == .done else { s.refuse(Self.say(status, message, user: user)); return }
            self.key.bytes = key
            s.end(.OK)
            self.pane?.isUnlocked = true
        })
    }

    static func say(_ s: HelperStatus, _ message: String, user: String) -> String {
        switch s {
        case .denied where message == "not an administrator": "\(user) is not an administrator of this computer."
        case .denied: "The name or the password is not right. Try again."
        case .notPermitted: "Not permitted: you must be an administrator."
        case .failed: message.isEmpty ? "The password could not be checked." : message
        case .done, .invalid, .locked: "The request was not valid."
        }
    }
}

/// The sheet that asks for a name and a password.
@MainActor
@Responder
final class PasswordSheet: NSObject {
    let window: NSWindow
    let nameField: NSTextField
    let passwordField: NSTextField
    let okButton: NSButton
    let cancelButton: NSButton
    private let status: NSTextField
    var onSubmit: (String, String) -> Void = { _, _ in }
    var statusText: String { status.stringValue }

    init(user: String) {
        let width: CGFloat = 420, height: CGFloat = 186
        let c = PaneCanvas(width: width, height: height)
        c.origin = .zero
        let title = c.label("Type an administrator\u{2019}s name and password", [24, 20, 372, 17])
        title.font = NSFont.boldSystemFont(ofSize: 13)
        c.label("to make changes in System Preferences.", [24, 38, 372, 14], size: 11)
        c.label("Name:", [24, 66, 80, 16], alignment: .right)
        nameField = PanePieces.field(c, user, [112, 63, 284, 22], editable: true)
        c.label("Password:", [24, 96, 80, 16], alignment: .right)
        passwordField = PanePieces.field(c, "", [112, 93, 284, 22], editable: true, secure: true)
        status = c.label("", [24, 122, 372, 14], size: 11, alignment: .right)
        cancelButton = PanePieces.button(c, "Cancel", [216, 142, 90, 32], target: nil, action: "cancelled:")
        okButton = PanePieces.button(c, "OK", [308, 142, 90, 32], target: nil, action: "submitted:")
        cancelButton.keyEquivalent = "\u{1b}"
        okButton.keyEquivalent = "\r"
        window = NSPanel(contentRect: NSRect(x: 0, y: 0, width: width, height: height), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = c
        super.init()
        cancelButton.target = self
        okButton.target = self
        nameField.nextKeyView = passwordField
        passwordField.nextKeyView = nameField
    }

    /// While the password is checked only Cancel answers.
    var isChecking = false {
        didSet {
            for f in [nameField, passwordField] { f.isEnabled = !isChecking }
            okButton.isEnabled = !isChecking
            if isChecking { status.stringValue = "Checking the password\u{2026}" }
        }
    }

    func refuse(_ why: String) {
        status.stringValue = why
        passwordField.stringValue = ""
        window.makeFirstResponder(passwordField)
    }

    func forget() { passwordField.stringValue = "" }

    func end(_ response: NSApplication.ModalResponse) { window.sheetParent?.endSheet(window, returnCode: response) }

    @IBAction func submitted(_ sender: Any?) {
        guard !isChecking else { return }
        onSubmit(nameField.stringValue, passwordField.stringValue)
    }

    @IBAction func cancelled(_ sender: Any?) { end(.cancel) }
}
