// SPDX-License-Identifier: BSD-2-Clause

@_spi(Otorongo) import AppKit
import Foundation
import OtoIPC
import PrefPaneKit
import Testing
@testable import SystemPreferencesPanes

final class RecordingSender: SettingsSending, @unchecked Sendable {
    var sent: [SettingsPlan] = []
    var reply: (HelperStatus, String) = (.done, "")
    func send(_ plan: SettingsPlan) -> (HelperStatus, String) { sent.append(plan); return reply }
}

struct FixedReader: SharingReading {
    var state = SharingState()
    func read() -> SharingState { state }
}

@MainActor
@Suite struct SharingPaneTests {
    @Test func renamingSendsAHostNamePlan() {
        let s = RecordingSender()
        var m = SharingModel(computerName: "old", sender: s, reader: FixedReader())
        let ok = m.rename("  new-name ")
        #expect(ok)
        #expect(s.sent == [.setHostName("new-name")] && m.computerName == "new-name")
    }

    @Test func anInvalidNameIsNotSent() {
        let s = RecordingSender()
        var m = SharingModel(computerName: "old", sender: s, reader: FixedReader())
        let a = m.rename("bad name!"), b = m.rename(""), c = m.rename("-x")
        #expect(!a && !b && !c)
        #expect(s.sent.isEmpty && m.computerName == "old" && !m.status.isEmpty)
    }

    @Test func remoteLoginSendsASharingPlanAndARefusalKeepsTheState() {
        let s = RecordingSender()
        var m = SharingModel(computerName: "h", sender: s, reader: FixedReader())
        let on = m.setRemoteLogin(true)
        #expect(on && m.remoteLogin)
        s.reply = (.notPermitted, "")
        let off = m.setRemoteLogin(false)
        #expect(!off)
        #expect(m.remoteLogin && m.status.contains("Not permitted"))
        #expect(s.sent == [.setSharing(.remoteLogin, enabled: true), .setSharing(.remoteLogin, enabled: false)])
        s.reply = (.failed, "sharing is not applied by this build")
        let failed = m.setRemoteLogin(false)
        #expect(!failed && m.status.contains("not applied"))
    }

    @Test func theLockedPaneSendsNothing() throws {
        _ = NSApplication.shared
        let s = RecordingSender()
        let pane = SharingPane(sender: s, reader: FixedReader(), computerName: "mac")
        pane.ensureMainView()
        #expect(pane.needsPadlock && pane.remoteLoginBox?.isEnabled == false && pane.nameField?.isEnabled == false)
        let box = try #require(pane.remoteLoginBox)
        box.state = .on
        NSApp.sendAction(Selector("remoteLoginChanged:"), to: pane, from: box)
        #expect(s.sent.isEmpty && box.state == .off)
        pane.nameField?.stringValue = "other"
        NSApp.sendAction(Selector("nameEntered:"), to: pane, from: nil)
        #expect(s.sent.isEmpty && pane.statusText == SharingPane.lockedText)
    }

    @Test func theUnlockedPaneSendsAndRevertsOnRefusal() throws {
        _ = NSApplication.shared
        let s = RecordingSender()
        let pane = SharingPane(sender: s, reader: FixedReader(), computerName: "mac")
        pane.ensureMainView()
        pane.isUnlocked = true
        #expect(pane.remoteLoginBox?.isEnabled == true)
        let box = try #require(pane.remoteLoginBox)
        box.state = .on
        NSApp.sendAction(Selector("remoteLoginChanged:"), to: pane, from: box)
        #expect(s.sent == [.setSharing(.remoteLogin, enabled: true)] && box.state == .on)
        s.reply = (.notPermitted, "")
        box.state = .off
        NSApp.sendAction(Selector("remoteLoginChanged:"), to: pane, from: box)
        #expect(box.state == .on && pane.statusText.contains("Not permitted"))
        s.reply = (.done, "")
        pane.nameField?.stringValue = "newname"
        NSApp.sendAction(Selector("nameEntered:"), to: pane, from: nil)
        #expect(s.sent.last == .setHostName("newname") && pane.statusText == "Computer name changed.")
        pane.isUnlocked = false
        #expect(pane.remoteLoginBox?.isEnabled == false)
    }

    @Test func anOpenedPaneShowsTheSystemsStateAndWhatToType() throws {
        _ = NSApplication.shared
        let on = SharingState(remoteLogin: true, address: "192.168.0.34", fingerprint: "SHA256:abc")
        let pane = SharingPane(sender: RecordingSender(), reader: FixedReader(state: on), computerName: "mac")
        pane.ensureMainView()
        #expect(pane.remoteLoginBox?.state == .on)
        #expect(pane.instructionLabels.map(\.stringValue)
            == ["To log in from another computer, type: ssh \(NSUserName())@192.168.0.34", "Its key: SHA256:abc"])
        pane.isUnlocked = true
        let box = try #require(pane.remoteLoginBox)
        box.state = .off
        NSApp.sendAction(Selector("remoteLoginChanged:"), to: pane, from: box)
        #expect(pane.instructionLabels[0].stringValue.hasPrefix("Allow others") && pane.instructionLabels[1].stringValue.isEmpty)
    }

    /// By its own lock: a pane that only a test can unlock is of no use.
    @Test func theLockInThePaneOpensAndShutsIt() throws {
        _ = NSApplication.shared
        let pane = SharingPane(sender: RecordingSender(), reader: FixedReader(), computerName: "mac")
        let view = pane.ensureMainView()
        let strip = try #require(pane.strip)
        #expect(strip.isDescendant(of: view) && view.bounds.contains(strip.convert(strip.bounds, to: view)))
        #expect(strip.text == PaneLockStrip.shutText)
        strip.onToggle()
        #expect(pane.isUnlocked && pane.remoteLoginBox?.isEnabled == true && strip.text == PaneLockStrip.openText)
        strip.onToggle()
        #expect(!pane.isUnlocked && pane.remoteLoginBox?.isEnabled == false)
    }

    @Test func theToolsOutputIsRead() {
        let ifconfig = "rge0: flags=1008843<UP> metric 0 mtu 1500\n\tinet 192.168.0.34 netmask 0xffffff00\nlo0: flags=1\n\tinet 127.0.0.1 netmask 0xff000000\n"
        #expect(SharingState.address(ifconfig: ifconfig) == "192.168.0.34")
        #expect(SharingState.address(ifconfig: "lo0: flags=1\n\tinet 127.0.0.1 netmask 0xff000000\n") == nil)
        #expect(SharingState.fingerprint(sshKeygen: "256 SHA256:317H root@abyss (ED25519)\n") == "SHA256:317H")
        #expect(SharingState.fingerprint(sshKeygen: "no such file\n") == nil && SharingState.fingerprint(sshKeygen: "") == nil)
    }
}
