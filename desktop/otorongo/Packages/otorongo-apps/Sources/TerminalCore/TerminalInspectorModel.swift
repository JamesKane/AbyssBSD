// SPDX-License-Identifier: BSD-2-Clause
//
// What Terminal's inspector shows, as values (PHASE5 carry-over, PHASE6 S5).
// Jaguar's Terminal Inspector (Show Info, ⌘I) had a pop-up choosing among
// Shell, Processes, Emulation, Buffer, Display, Color and Window. Each pane
// here lists what the engine really knows or can set; what it cannot do is
// listed too, marked `.unavailable`, and the view dims it: nothing is
// pretended. No views here, so the facts are tested without a window.

import Foundation
import TerminalEngine

public enum InspectorPane: Int, CaseIterable, Sendable {
    case shell, processes, emulation, buffer, display, color, window

    public var title: String {
        switch self {
        case .shell: "Shell"
        case .processes: "Processes"
        case .emulation: "Emulation"
        case .buffer: "Buffer"
        case .display: "Display"
        case .color: "Color"
        case .window: "Window"
        }
    }
}

/// One line of a pane: a label and what it says.
public struct InspectorRow: Equatable, Sendable {
    public enum Kind: Sendable { case fact, unavailable }
    public var label: String
    public var value: String
    public var kind: Kind
    public init(_ label: String, _ value: String, _ kind: Kind = .fact) {
        self.label = label; self.value = value; self.kind = kind
    }
}

/// A snapshot of a window's terminal.
public struct InspectorFacts: Equatable, Sendable {
    public var command: [String] = []
    public var directory: String?
    public var tty = ""
    public var processID: Int32?
    public var isRunning = false
    public var exitStatus: Int32?
    public var columns = 80, rows = 24
    public var scrollbackCount = 0, scrollbackLimit = 10_000
    public var usingAlternateScreen = false
    public var title = ""
    public var bells = 0
    public var autowrap = true, originMode = false, bracketedPaste = false
    public var applicationCursorKeys = false, cursorVisible = true
    public var fontName = "", fontSize = 10.0
    public var cellWidth = 6.0, cellHeight = 14.0
    public var term = "xterm-256color"

    public init() {}

    /// A decoded exit: "exited with status 1", "killed by signal 9".
    public var exitDescription: String? {
        guard let s = exitStatus else { return nil }
        if s & 0x7f == 0 { return "exited with status \((s >> 8) & 0xff)" }
        return "killed by signal \(s & 0x7f)"
    }

    public func rows(for pane: InspectorPane) -> [InspectorRow] {
        func yn(_ b: Bool) -> String { b ? "On" : "Off" }
        switch pane {
        case .shell:
            return [
                InspectorRow("Shell", command.first ?? "none"),
                InspectorRow("Arguments", command.dropFirst().joined(separator: " ").isEmpty ? "none" : command.dropFirst().joined(separator: " ")),
                InspectorRow("Directory", directory ?? "none"),
                InspectorRow("Terminal device", tty.isEmpty ? "none" : tty),
                InspectorRow("State", isRunning ? "Running" : (exitDescription.map { "Ended: \($0)" } ?? "Not started")),
            ]
        case .processes:
            return [
                InspectorRow("Shell process", processID.map { "\($0)" } ?? (isRunning ? "unknown" : "none")),
                InspectorRow("Foreground programs", "not built", .unavailable),
                InspectorRow("Ask before closing", "not built", .unavailable),
            ]
        case .emulation:
            return [
                InspectorRow("Terminal type", term),
                InspectorRow("Window title", title.isEmpty ? "none set by the program" : title),
                InspectorRow("Bell", bells == 0 ? "not rung" : "rung \(bells) time\(bells == 1 ? "" : "s")"),
                InspectorRow("Alternate screen", yn(usingAlternateScreen)),
                InspectorRow("Wrap around", yn(autowrap)),
                InspectorRow("Origin mode", yn(originMode)),
                InspectorRow("Application cursor keys", yn(applicationCursorKeys)),
                InspectorRow("Bracketed paste", yn(bracketedPaste)),
                InspectorRow("Double-width characters", "not built", .unavailable),
                InspectorRow("Mouse reporting", "not built", .unavailable),
            ]
        case .buffer:
            return [
                InspectorRow("Lines kept", "\(scrollbackLimit)"),
                InspectorRow("Lines in the buffer", usingAlternateScreen ? "0 (alternate screen)" : "\(scrollbackCount)"),
            ]
        case .display:
            return [
                InspectorRow("Font", fontName.isEmpty ? "none" : fontName),
                InspectorRow("Size", "\(Int(fontSize)) point"),
                InspectorRow("Cell", "\(Int(cellWidth)) \u{00d7} \(Int(cellHeight)) points"),
                InspectorRow("Cursor", cursorVisible ? "Block, shown" : "Block, hidden by the program"),
                InspectorRow("Choose font, cursor shape, blink", "not built", .unavailable),
            ]
        case .color:
            return [
                InspectorRow("Text", "Black"),
                InspectorRow("Background", "White"),
                InspectorRow("Palette", "ANSI 16, a 6\u{00d7}6\u{00d7}6 cube and 24 greys; direct colour"),
                InspectorRow("Changing colours, transparency", "not built", .unavailable),
            ]
        case .window:
            return [
                InspectorRow("Columns", "\(columns)"),
                InspectorRow("Rows", "\(rows)"),
            ]
        }
    }
}

extension TerminalSession {
    /// What the inspector shows for this session; the view fills in the font.
    @MainActor
    public func inspectorFacts() -> InspectorFacts {
        var f = InspectorFacts()
        f.command = command
        f.directory = directory
        f.tty = ttyName
        f.processID = processID
        f.isRunning = isRunning
        f.exitStatus = exitStatus
        f.columns = screen.cols
        f.rows = screen.rows
        f.scrollbackCount = screen.scrollback.count
        f.scrollbackLimit = screen.scrollbackLimit
        f.usingAlternateScreen = screen.usingAlternate
        f.title = screen.title
        f.bells = screen.bells
        f.autowrap = screen.autowrap
        f.originMode = screen.originMode
        f.bracketedPaste = screen.bracketedPaste
        f.applicationCursorKeys = screen.applicationCursorKeys
        f.cursorVisible = screen.cursorVisible
        return f
    }
}
