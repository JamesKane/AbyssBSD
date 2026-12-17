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

@MainActor
@Suite struct SharingPaneTests {
    @Test func renamingSendsAHostNamePlan() {
        let s = RecordingSender()
        var m = SharingModel(computerName: "old", sender: s)
        let ok = m.rename("  new-name ")
        #expect(ok)
        #expect(s.sent == [.setHostName("new-name")] && m.computerName == "new-name")
    }

    @Test func anInvalidNameIsNotSent() {
        let s = RecordingSender()
        var m = SharingModel(computerName: "old", sender: s)
        let a = m.rename("bad name!"), b = m.rename(""), c = m.rename("-x")
        #expect(!a && !b && !c)
        #expect(s.sent.isEmpty && m.computerName == "old" && !m.status.isEmpty)
    }

    @Test func remoteLoginSendsASharingPlanAndARefusalKeepsTheState() {
        let s = RecordingSender()
        var m = SharingModel(computerName: "h", sender: s)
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
        let pane = SharingPane(sender: s, computerName: "mac")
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
        let pane = SharingPane(sender: s, computerName: "mac")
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
}
