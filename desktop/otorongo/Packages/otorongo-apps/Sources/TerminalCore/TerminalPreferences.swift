// SPDX-License-Identifier: BSD-2-Clause
//
// Terminal's preferences as a value (PHASE5 carry-over, PHASE6 S5): what a
// new window and a new shell are like. Pure: read from and written to a
// `UserDefaults` (the way the System Preferences panes keep theirs, but
// without PrefPaneKit, so that TerminalCore stays a kit client and no more),
// clamped on the way in, and tested with no view.
//
// Jaguar's Preferences had On Startup (open a shell or run a command), a
// window group choice and, per window, what to do when the shell exits. The
// ones that mean something here are kept; the rest are omitted, not dimmed
// (`refcheck/terminal-preferences-composed.md`).

import Foundation

public enum TerminalPrefKeys {
    public static let startup = "OtoTerminalStartup"                 // "shell" | "command"
    public static let startupCommand = "OtoTerminalStartupCommand"
    public static let exitBehavior = "OtoTerminalExitBehavior"       // ExitBehavior.rawValue
    public static let columns = "OtoTerminalColumns"
    public static let rows = "OtoTerminalRows"
    public static let scrollback = "OtoTerminalScrollbackLines"
}

/// What a window does when its shell ends.
public enum ExitBehavior: String, CaseIterable, Sendable {
    /// Stay, saying "[Process completed]" (Jaguar's default).
    case keepOpen
    /// Close the window.
    case close
    /// Close the window if the shell exited with status 0.
    case closeIfClean

    public var title: String {
        switch self {
        case .keepOpen: "Don\u{2019}t close the window"
        case .close: "Close the window"
        case .closeIfClean: "Close the window if the shell exited cleanly"
        }
    }

    /// Whether a window whose shell left with the `waitpid` status `status` closes.
    public func closes(status: Int32) -> Bool {
        switch self {
        case .keepOpen: false
        case .close: true
        case .closeIfClean: status == 0
        }
    }
}

public struct TerminalPreferences: Equatable, Sendable {
    public static let columnRange = 20...300, rowRange = 4...120, scrollbackRange = 0...1_000_000

    /// A new window runs the user's shell, or this command.
    public var runsCommandOnStartup = false
    public var startupCommand = ""
    public var exitBehavior = ExitBehavior.keepOpen
    public var columns = 80
    public var rows = 24
    public var scrollbackLines = 10_000

    public init() {}

    public init(_ defaults: UserDefaults) {
        runsCommandOnStartup = defaults.string(forKey: TerminalPrefKeys.startup) == "command"
        startupCommand = defaults.string(forKey: TerminalPrefKeys.startupCommand) ?? ""
        exitBehavior = defaults.string(forKey: TerminalPrefKeys.exitBehavior).flatMap(ExitBehavior.init) ?? .keepOpen
        columns = Self.clamp(defaults.object(forKey: TerminalPrefKeys.columns) as? Int, Self.columnRange, 80)
        rows = Self.clamp(defaults.object(forKey: TerminalPrefKeys.rows) as? Int, Self.rowRange, 24)
        scrollbackLines = Self.clamp(defaults.object(forKey: TerminalPrefKeys.scrollback) as? Int, Self.scrollbackRange, 10_000)
    }

    public func write(to defaults: UserDefaults) {
        defaults.set(runsCommandOnStartup ? "command" : "shell", forKey: TerminalPrefKeys.startup)
        defaults.set(startupCommand, forKey: TerminalPrefKeys.startupCommand)
        defaults.set(exitBehavior.rawValue, forKey: TerminalPrefKeys.exitBehavior)
        defaults.set(columns, forKey: TerminalPrefKeys.columns)
        defaults.set(rows, forKey: TerminalPrefKeys.rows)
        defaults.set(scrollbackLines, forKey: TerminalPrefKeys.scrollback)
    }

    public static func clamp(_ v: Int?, _ range: ClosedRange<Int>, _ fallback: Int) -> Int {
        guard let v else { return fallback }
        return min(max(v, range.lowerBound), range.upperBound)
    }

    /// The program a new window runs: the startup command split at blanks
    /// (no quoting: a command that needs it is a script), else the user's shell.
    public func startupArguments(shell: [String]) -> [String] {
        guard runsCommandOnStartup else { return shell }
        let words = startupCommand.split(whereSeparator: { $0 == " " || $0 == "\t" }).map(String.init)
        return words.isEmpty ? shell : words
    }
}
