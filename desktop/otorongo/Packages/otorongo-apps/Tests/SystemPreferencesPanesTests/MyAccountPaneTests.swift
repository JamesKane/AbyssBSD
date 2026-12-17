// SPDX-License-Identifier: BSD-2-Clause

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit
import Testing
@testable import SystemPreferencesPanes

struct FixedDirectory: UserDirectory {
    var user: AccountInfo? = AccountInfo(shortName: "jim", fullName: "Jim Midnite", uid: 501, home: "/home/jim",
                                         shell: "/bin/sh", isAdministrator: true)
    func currentUser() -> AccountInfo? { user }
}

@MainActor
@Suite struct MyAccountPaneTests {
    @Test func fullNameIsTheFirstGecosField() {
        #expect(AccountInfo.fullName(gecos: Array("Jim Midnite,Room 1,555".utf8), shortName: "jim") == "Jim Midnite")
        #expect(AccountInfo.fullName(gecos: [], shortName: "jim") == "jim")
        #expect(AccountInfo.fullName(gecos: Array(",x".utf8), shortName: "jim") == "jim")
    }

    @Test func theSystemDirectoryKnowsTheCaller() {
        let u = SystemUserDirectory().currentUser()
        #expect(u?.uid == UInt32(getuid()))
        #expect(u?.home.isEmpty == false)
    }

    @Test func theModelSaysThePasswordIsNotBuilt() {
        var m = MyAccountModel(user: FixedDirectory().user)
        #expect(m.passwordMessage.isEmpty && m.displayName == "Jim Midnite" && m.shortNameText == "jim")
        m.changePasswordPressed()
        #expect(m.passwordMessage == MyAccountModel.passwordNotBuilt)
        #expect(MyAccountModel(user: nil).displayName == "Unknown user")
    }

    @Test func thePaneShowsTheNameAndTheButtonSaysNotBuilt() throws {
        _ = NSApplication.shared
        let pane = MyAccountPane(directory: FixedDirectory())
        pane.ensureMainView()
        #expect(pane.nameField?.stringValue == "Jim Midnite")
        #expect(pane.passwordMessageText.isEmpty)
        NSApp.sendAction(Selector("changePassword:"), to: pane, from: pane.passwordButton)
        #expect(pane.passwordMessageText == MyAccountModel.passwordNotBuilt)
    }
}
