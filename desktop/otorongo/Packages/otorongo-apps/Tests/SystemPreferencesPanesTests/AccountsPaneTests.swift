// SPDX-License-Identifier: BSD-2-Clause

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit
import Testing
@testable import SystemPreferencesPanes

@MainActor
@Suite struct AccountsPaneTests {
    @Test func theModelListsTheCurrentUserOnly() {
        let m = AccountsModel(users: FixedDirectory().currentUser().map { [$0] } ?? [])
        #expect(m.users.count == 1 && m.current?.shortName == "jim")
        let d = m.details.map { "\($0.0)\($0.1)" }
        #expect(d == ["Name:Jim Midnite", "Short Name:jim", "User ID:501", "Home:/home/jim", "Shell:/bin/sh", "Kind:Administrator"])
        #expect(AccountsModel(users: []).details.isEmpty)
    }

    @Test func aStandardUserIsSaidToBeStandard() {
        var u = FixedDirectory().user!
        u.isAdministrator = false
        #expect(AccountsModel(users: [u]).details.last?.1 == "Standard")
    }

    @Test func thePaneShowsDetailsAndCannotCreateAccounts() {
        _ = NSApplication.shared
        let pane = AccountsPane(directory: FixedDirectory())
        pane.ensureMainView()
        #expect(pane.shownValues.first == "Jim Midnite")
        #expect(pane.shownValues.count == 6)
        #expect(pane.newUserButton?.isEnabled == false && pane.deleteButton?.isEnabled == false)
        #expect(pane.table?.numberOfRows == 1)
    }

    @Test func noUserLeavesTheDetailsEmpty() {
        _ = NSApplication.shared
        let pane = AccountsPane(directory: FixedDirectory(user: nil))
        pane.ensureMainView()
        #expect(pane.shownValues.allSatisfy { $0.isEmpty })
    }
}
