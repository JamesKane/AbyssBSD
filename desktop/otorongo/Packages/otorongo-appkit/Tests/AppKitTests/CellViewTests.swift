// SPDX-License-Identifier: BSD-2-Clause
//
// What a view-based table gives its cell views, and what they do with the
// row behind them (Fable's review of what the Finder needed of AppKit, rows
// 7 and 13): Apple's pages for `objectValue`, `viewFor`, `backgroundStyle`.

import Foundation
import Testing
@_spi(Otorongo) @testable import AppKit

@MainActor private var held: [AnyObject] = []

/// A view that takes the row's value, as one that responds to
/// `setObjectValue:` does.
@MainActor
private final class Gauge: NSView, NSTableCellValueReceiving {
    var objectValue: Any?
}

@MainActor
private final class Source: NSTableViewDataSource {
    var values: [Any?]
    init(_ values: [Any?]) { self.values = values }
    func numberOfRows(in tableView: NSTableView) -> Int { values.count }
    func tableView(_ tableView: NSTableView, objectValueFor tableColumn: NSTableColumn?, row: Int) -> Any? {
        values[row]
    }
}

/// A source that implements no value at all.
@MainActor
private final class Counting: NSTableViewDataSource {
    var count: Int
    init(_ count: Int) { self.count = count }
    func numberOfRows(in tableView: NSTableView) -> Int { count }
}

@MainActor
private final class Maker: NSTableViewDelegate {
    var make: (Int) -> NSView?
    init(_ make: @escaping (Int) -> NSView?) { self.make = make }
    func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? { make(row) }
}

@MainActor
private func shown(_ source: any NSTableViewDataSource, _ delegate: Maker) -> NSTableView {
    let table = NSTableView(frame: .zero)
    let column = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("name"))
    column.width = 117
    table.addTableColumn(column)
    table.delegate = delegate
    table.dataSource = source
    _ = freshApp()
    let w = window()
    let scroll = NSScrollView(frame: NSRect(x: 10, y: 10, width: 200, height: 117))
    scroll.documentView = table
    w.contentView?.addSubview(scroll)
    held += [w, table, source, delegate]
    table.reloadData()
    return table
}

@MainActor @Suite(.serialized) struct CellViewValueTests {
    /// Any view that takes a value is given the data source's, and one the
    /// delegate filled keeps its own when the data source has none.
    @Test func anyViewThatTakesTheValueGetsIt() {
        let source = Source(["a", "b", nil, "d"])
        let kinds: [(Int) -> NSView?] = [
            { _ in NSTableCellView(frame: .zero) },
            { _ in NSTextField(labelWithString: "x") },
            { _ in Gauge(frame: .zero) },
            { _ in NSView(frame: .zero) },
        ]
        let table = shown(source, Maker { kinds[$0 % 4]($0) })
        #expect((table.view(atColumn: 0, row: 0, makeIfNecessary: false) as? NSTableCellView)?.objectValue as? String == "a")
        let field = table.view(atColumn: 0, row: 1, makeIfNecessary: false) as? NSTextField
        #expect(field?.objectValue as? String == "b" && field?.stringValue == "b")
        // No value for the row: the view is as it came.
        #expect((table.view(atColumn: 0, row: 2, makeIfNecessary: false) as? Gauge)?.objectValue == nil)
        // A view that takes none is left alone (and nothing breaks).
        #expect(table.view(atColumn: 0, row: 3, makeIfNecessary: false) is NSView)
    }

    @Test func aValueTheDelegateSetIsNotReplacedByNothing() {
        let table = shown(Counting(2), Maker { row in
            let cell = NSTableCellView(frame: .zero)
            cell.objectValue = "mine \(row)"
            return cell
        })
        for row in 0..<2 {
            #expect((table.view(atColumn: 0, row: row, makeIfNecessary: false) as? NSTableCellView)?.objectValue as? String
                    == "mine \(row)")
        }
        // With one given, the data source's is what the view then has.
        let source = Source(["theirs", "theirs"])
        let filled = shown(source, Maker { _ in
            let cell = NSTableCellView(frame: .zero)
            cell.objectValue = "mine"
            return cell
        })
        #expect((filled.view(atColumn: 0, row: 1, makeIfNecessary: false) as? NSTableCellView)?.objectValue as? String
                == "theirs")
    }

    /// A view given back for reuse doesn't carry the last row's value to a
    /// row that has none.
    @Test func aViewGivenBackForReuseHoldsNoValue() {
        let source = Source(["a", "b"])
        let id = NSUserInterfaceItemIdentifier("cell")
        let table = shown(source, Maker { _ in
            let cell = NSTableCellView(frame: .zero)
            cell.identifier = id
            return cell
        })
        let first = table.view(atColumn: 0, row: 0, makeIfNecessary: false) as? NSTableCellView
        #expect(first?.objectValue as? String == "a")
        table.reloadData()
        let reused = table.makeView(withIdentifier: id, owner: nil) as? NSTableCellView
        #expect(reused != nil && reused?.objectValue == nil)
    }

    /// What the delegate set itself in a view it gets back is its own: only
    /// what the table gave is taken back.
    @Test func aViewTheDelegateFilledKeepsItsValueWhenGivenBack() {
        let id = NSUserInterfaceItemIdentifier("cell")
        let table = shown(Counting(2), Maker { row in
            let cell = NSTableCellView(frame: .zero)
            cell.identifier = id
            cell.objectValue = "mine"
            return cell
        })
        table.reloadData()
        let reused = table.makeView(withIdentifier: id, owner: nil) as? NSTableCellView
        #expect(reused?.objectValue as? String == "mine")
    }
}

@MainActor @Suite(.serialized) struct BackgroundStyleTests {
    @Test func lightAndDarkAreTheOldNamesOfNormalAndEmphasized() {
        #expect(NSView.BackgroundStyle.light == .normal && NSView.BackgroundStyle.dark == .emphasized)
    }

    /// Apple's page: a text cell on a dark ground may render white text; the
    /// text of one the program coloured stays its own.
    @Test func aTextCellWhitensOnADarkGroundUnlessItWasGivenAColour() {
        let cell = NSTextFieldCell(textCell: "a")
        #expect(cell.backgroundStyle == .normal && cell.interiorBackgroundStyle == .normal)
        #expect(cell._shownTextColor == NSColor.controlTextColor)
        cell.backgroundStyle = .dark
        #expect(cell._shownTextColor == NSColor.white && cell.interiorBackgroundStyle == .emphasized)
        cell.backgroundStyle = .raised
        #expect(cell._shownTextColor == NSColor.controlTextColor)
        cell.backgroundStyle = .lowered
        #expect(cell._shownTextColor == NSColor.controlTextColor)
        cell.backgroundStyle = .light
        #expect(cell._shownTextColor == NSColor.controlTextColor)
        let red = NSColor(calibratedRed: 1, green: 0, blue: 0, alpha: 1)
        cell.textColor = red
        cell.backgroundStyle = .dark
        #expect(cell._shownTextColor == red)
        cell.textColor = nil
        #expect(cell._shownTextColor == NSColor.white)
        cell.isEnabled = false
        #expect(cell._shownTextColor == NSColor.disabledControlTextColor)
    }

    /// A cell with a bezel of its own, or one that fills its own ground, is
    /// on that, not on a selected row's (Apple's page for
    /// `interiorBackgroundStyle`): its text isn't white on white.
    @Test func aCellWithItsOwnGroundIsNotOnTheRowsGround() {
        let cell = NSTextFieldCell(textCell: "a")
        cell.backgroundStyle = .dark
        #expect(cell.interiorBackgroundStyle == .emphasized && cell._shownTextColor == NSColor.white)
        cell.isBezeled = true
        #expect(cell.interiorBackgroundStyle == .normal && cell._shownTextColor == NSColor.controlTextColor)
        cell.isBezeled = false
        cell.drawsBackground = true
        #expect(cell.interiorBackgroundStyle == .normal && cell._shownTextColor == NSColor.controlTextColor)
        #expect(cell.backgroundStyle == .dark, "what is behind the cell is still told")
    }

    /// A picture the data source gives is the image view's.
    @Test func anImageViewAsACellViewShowsTheImageTheDataSourceGives() {
        let picture = NSImage(size: NSSize(width: 8, height: 8))
        let table = shown(Source([picture, "not a picture"]), Maker { _ in NSImageView(frame: .zero) })
        let first = table.view(atColumn: 0, row: 0, makeIfNecessary: false) as? NSImageView
        #expect(first?.image === picture && first?.objectValue as? NSImage === picture)
        #expect((table.view(atColumn: 0, row: 1, makeIfNecessary: false) as? NSImageView)?.image == nil)
    }

    /// The cell view passes its style to every control's cell in it, however
    /// deep, and to a cell view in it, which passes it on.
    @Test func aCellViewPassesItsStyleToTheCellsOfTheControlsInIt() {
        let outer = NSTableCellView(frame: NSRect(x: 0, y: 0, width: 100, height: 18))
        let plain = NSView(frame: .zero)
        let deep = NSTextField(labelWithString: "deep")
        plain.addSubview(deep)
        let text = NSTextField(labelWithString: "a")
        let coloured = NSTextField(labelWithString: "b")
        coloured.textColor = NSColor(calibratedRed: 0, green: 0, blue: 1, alpha: 1)
        let button = NSButton(title: "x", target: nil, action: nil)
        let inner = NSTableCellView(frame: .zero)
        let innerText = NSTextField(labelWithString: "i")
        inner.addSubview(innerText)
        for view in [plain, text, coloured, button, inner] { outer.addSubview(view) }
        outer.textField = text
        #expect(outer.backgroundStyle == .normal)
        outer.backgroundStyle = .emphasized
        #expect(text.textCell?._shownTextColor == NSColor.white && deep.textCell?._shownTextColor == NSColor.white)
        #expect(innerText.textCell?._shownTextColor == NSColor.white && inner.backgroundStyle == .emphasized)
        #expect(coloured.textCell?._shownTextColor == coloured.textColor, "a colour of its own is kept")
        #expect(button.cell?.backgroundStyle == .emphasized, "any control's cell is told")
        outer.backgroundStyle = .normal
        #expect(text.textCell?._shownTextColor == NSColor.controlTextColor && inner.backgroundStyle == .normal
                && button.cell?.backgroundStyle == .normal)
    }

    /// Telling the views of each row their ground at every draw must not
    /// mark them to be drawn again, or the window redraws for ever.
    @Test func drawingCellViewsDoesNotAskForAnotherDraw() {
        let makers: [(Int) -> NSView?] = [
            { _ in NSTextField(labelWithString: "x") },
            { _ in
                let plain = NSView(frame: .zero)
                plain.addSubview(NSTextField(labelWithString: "y"))
                return plain
            },
        ]
        for make in makers {
            let table = shown(Source(["a", "b"]), Maker { make($0) })
            let w = table.window!
            w.makeKeyAndOrderFront(nil)
            _ = w.makeFirstResponder(table)
            w.display()
            #expect(!w.viewsNeedDisplay)
            table.selectRowIndexes(IndexSet(integer: 1), byExtendingSelection: false)
            w.display()
            w.display()
            #expect(!w.viewsNeedDisplay, "the style is told once, then no more")
        }
    }

    /// A cell drawn by the table is told the row's ground while it draws,
    /// and set back.
    @Test func aDrawnCellIsToldTheSelectionAndSetBack() {
        let table = shown(Source(["a", "b"]), Maker { _ in nil })
        let spy = Spy(textCell: "")
        table.tableColumns[0].dataCell = spy
        let w = table.window!
        w.makeKeyAndOrderFront(nil)
        _ = w.makeFirstResponder(table)
        table.selectRowIndexes(IndexSet(integer: 1), byExtendingSelection: false)
        w.display()
        #expect(Set(spy.styles.map(\.rawValue)) == [NSView.BackgroundStyle.normal.rawValue,
                                                    NSView.BackgroundStyle.emphasized.rawValue])
        #expect(spy.backgroundStyle == .normal)
    }
}

@MainActor
private final class Spy: NSTextFieldCell {
    var styles: [NSView.BackgroundStyle] = []
    override func draw(withFrame cellFrame: NSRect, in controlView: NSView) {
        styles.append(backgroundStyle)
        super.draw(withFrame: cellFrame, in: controlView)
    }
}
