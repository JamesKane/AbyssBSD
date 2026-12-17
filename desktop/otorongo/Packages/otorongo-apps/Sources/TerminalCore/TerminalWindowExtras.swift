// SPDX-License-Identifier: BSD-2-Clause
//
// What the inspector and the preferences ask of a Terminal window (PHASE6 S5):
// its size in cells, and the facts about it.

@_spi(Otorongo) import AppKit
import Foundation

extension TerminalWindowController {
    /// Size the window so that the shell sees `columns` by `rows` cells.
    public func setSize(columns: Int, rows: Int) {
        guard let window else { return }
        let scrollerWidth = NSScroller.scrollerWidth(for: .regular, scrollerStyle: .legacy)
        let content = terminalView.contentSize(columns: columns, rows: rows)
        window.setContentSize(NSSize(width: content.width + scrollerWidth, height: content.height))
        terminalView.fit()
    }

    /// The session's facts and the view's font.
    public func inspectorFacts() -> InspectorFacts {
        var f = session.inspectorFacts()
        f.fontName = terminalView.font.fontName
        f.fontSize = Double(terminalView.font.pointSize)
        f.cellWidth = Double(terminalView.cellWidth)
        f.cellHeight = Double(terminalView.cellHeight)
        return f
    }
}
