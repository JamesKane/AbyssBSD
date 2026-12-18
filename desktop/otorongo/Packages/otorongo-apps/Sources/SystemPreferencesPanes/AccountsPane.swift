// SPDX-License-Identifier: BSD-2-Clause
//
// Accounts (PHASE6 S2), composed (`refcheck/sysprefs-accounts-composed.md`):
// the list of users at the left, the chosen one's details at the right. It
// shows the current user only, and nothing in it changes an account: creating,
// editing and removing accounts are not built, and the buttons for them are
// dimmed.

@_spi(Otorongo) import AppKit
import Foundation
import PrefPaneKit

public struct AccountsModel: Equatable {
    public var users: [AccountInfo]
    public var selected = 0

    public init(users: [AccountInfo]) { self.users = users }

    public var current: AccountInfo? { users.indices.contains(selected) ? users[selected] : nil }

    /// The details as (label, value) rows.
    public var details: [(String, String)] {
        guard let u = current else { return [] }
        return [("Name:", u.fullName), ("Short Name:", u.shortName), ("User ID:", String(u.uid)),
                ("Home:", u.home), ("Shell:", u.shell), ("Kind:", u.isAdministrator ? "Administrator" : "Standard")]
    }

    public static func == (a: AccountsModel, b: AccountsModel) -> Bool { a.users == b.users && a.selected == b.selected }
}

@MainActor
@Responder
public final class AccountsPane: NSPreferencePane, NSTableViewDataSource, NSTableViewDelegate {
    public static let height: CGFloat = 340
    public private(set) var model: AccountsModel
    private(set) var table: NSTableView?
    private var values: [NSTextField] = []
    private(set) var newUserButton: NSButton?
    private(set) var deleteButton: NSButton?

    public init(directory: UserDirectory = SystemUserDirectory()) {
        model = AccountsModel(users: directory.currentUser().map { [$0] } ?? [])
        super.init()
    }

    public override func loadMainView() -> NSView {
        let c = PanePieces.canvas(height: Self.height)
        let t = PanePieces.table(c, columns: [("user", "Users", 160)], [26, 24, 180, 220], dataSource: self, delegate: self)
        table = t
        newUserButton = PanePieces.button(c, "New User\u{2026}", [26, 258, 110, 23], target: nil, action: "newUser:")
        deleteButton = PanePieces.button(c, "Delete User", [140, 258, 100, 23], target: nil, action: "deleteUser:")
        newUserButton?.isEnabled = false
        deleteButton?.isEnabled = false
        let rows = AccountsModel(users: model.users).details
        let labels = rows.isEmpty ? ["Name:", "Short Name:", "User ID:", "Home:", "Shell:", "Kind:"] : rows.map(\.0)
        for (i, l) in labels.enumerated() {
            let y = 30 + CGFloat(i) * 32
            c.label(l, [228, y + 3, 90, 16], alignment: .right)
            values.append(PanePieces.field(c, "", [326, y, 245, 22], editable: false))
        }
        PanePieces.note(c, ["Only the current user is shown. Creating, changing and",
                            "removing accounts is not built."], x: 26, y: 292, width: 543)
        t.reloadData()
        if !model.users.isEmpty { t.selectRowIndexes(IndexSet(integer: 0), byExtendingSelection: false) }
        showDetails()
        return c
    }

    func showDetails() {
        let rows = model.details
        for (i, f) in values.enumerated() { f.stringValue = i < rows.count ? rows[i].1 : "" }
    }

    public func numberOfRows(in tableView: NSTableView) -> Int { model.users.count }

    public func tableView(_ tableView: NSTableView, objectValueFor tableColumn: NSTableColumn?, row: Int) -> Any? {
        model.users.indices.contains(row) ? model.users[row].fullName : nil
    }

    public func tableViewSelectionDidChange(_ notification: Notification) {
        if let t = table, t.selectedRow >= 0 { model.selected = t.selectedRow }
        showDetails()
    }

    /// For tests: the shown values in order.
    public var shownValues: [String] { values.map(\.stringValue) }
}
