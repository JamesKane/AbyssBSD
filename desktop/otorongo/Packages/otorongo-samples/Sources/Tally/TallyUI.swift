// SPDX-License-Identifier: BSD-2-Clause
//
// Tally's window, built in code (there is no nib): a table of items with a
// name field and Add, Remove, plus and minus buttons, and a count line. It is
// the table's data source and the target of the buttons.

import AppKit
#if canImport(OtorongoActions)
import OtorongoActions
#endif

@MainActor
@Responder
final class TallyUI: NSObject, NSTableViewDataSource {
    weak var document: TallyDocument?
    private var table: NSTableView?
    private var nameField: NSTextField?
    private var summary: NSTextField?

    func makeWindow() -> NSWindow {
        let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 380, height: 320),
                         styleMask: [.titled, .closable, .miniaturizable, .resizable],
                         backing: .buffered, defer: false)
        let content = w.contentView!

        let table = NSTableView(frame: NSRect(x: 0, y: 0, width: 348, height: 200))
        for (id, title, width) in [("name", "Item", 250.0), ("quantity", "Quantity", 90.0)] as [(String, String, CGFloat)] {
            let column = NSTableColumn(identifier: NSUserInterfaceItemIdentifier(id))
            column.title = title
            column.width = width
            column.isEditable = false
            table.addTableColumn(column)
        }
        table.allowsMultipleSelection = true
        table.dataSource = self
        let scroll = NSScrollView(frame: NSRect(x: 16, y: 96, width: 348, height: 208))
        scroll.hasVerticalScroller = true
        scroll.borderType = .bezelBorder
        scroll.documentView = table
        content.addSubview(scroll)
        self.table = table

        let field = NSTextField(frame: NSRect(x: 16, y: 62, width: 262, height: 22))
        content.addSubview(field)
        nameField = field
        content.addSubview(button("Add", x: 286, y: 58, width: 78, action: "addItem:", key: "\r"))

        content.addSubview(button("Remove", x: 16, y: 14, width: 84, action: "removeItems:"))
        content.addSubview(button("\u{2212}", x: 108, y: 14, width: 40, action: "decrement:"))
        content.addSubview(button("+", x: 150, y: 14, width: 40, action: "increment:"))

        let label = NSTextField(frame: NSRect(x: 200, y: 20, width: 164, height: 17))
        label.isEditable = false
        label.isSelectable = false
        label.isBezeled = false
        label.isBordered = false
        label.drawsBackground = false
        label.alignment = .right
        content.addSubview(label)
        summary = label

        w.initialFirstResponder = field
        w.center()
        return w
    }

    private func button(_ title: String, x: CGFloat, y: CGFloat, width: CGFloat, action: String, key: String = "") -> NSButton {
        let b = NSButton(frame: NSRect(x: x, y: y, width: width, height: 32))
        b.title = title
        b.bezelStyle = .rounded
        b.keyEquivalent = key
        b.target = self
        b.action = Selector(action)
        return b
    }

    /// The table and the count line follow the document's list.
    func reload() {
        table?.reloadData()
        guard let list = document?.list else { return }
        summary?.stringValue = Self.summaryText(for: list)
    }

    static func summaryText(for list: ItemList) -> String {
        "\(list.items.count) \(list.items.count == 1 ? "item" : "items"), \(list.totalQuantity) in all"
    }

    // MARK: Actions

    @IBAction func addItem(_ sender: Any?) {
        guard let field = nameField else { return }
        let name = field.stringValue.trimmingCharacters(in: .whitespaces)
        guard !name.isEmpty else { return }
        document?.addItem(Item(name: name, quantity: 1))
        field.stringValue = ""
        table?.scrollRowToVisible((document?.list.items.count ?? 1) - 1)
    }

    @IBAction func removeItems(_ sender: Any?) {
        guard let table else { return }
        document?.removeRows(table.selectedRowIndexes)
    }

    @IBAction func increment(_ sender: Any?) { adjust(by: 1) }
    @IBAction func decrement(_ sender: Any?) { adjust(by: -1) }

    private func adjust(by delta: Int) {
        guard let table else { return }
        for row in table.selectedRowIndexes { document?.adjustQuantity(row: row, by: delta) }
    }

    // MARK: NSTableViewDataSource

    func numberOfRows(in tableView: NSTableView) -> Int { document?.list.items.count ?? 0 }

    func tableView(_ tableView: NSTableView, objectValueFor tableColumn: NSTableColumn?, row: Int) -> Any? {
        guard let items = document?.list.items, items.indices.contains(row) else { return nil }
        return tableColumn?.identifier.rawValue == "quantity" ? String(items[row].quantity) : items[row].name
    }
}
