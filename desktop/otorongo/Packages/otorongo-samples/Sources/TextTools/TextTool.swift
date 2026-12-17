// SPDX-License-Identifier: BSD-2-Clause
//
// TextTools' model, with no window: what each service does to a piece of
// text, and the log of what was asked. Written for Otorongo's samples
// (PHASE7 S6); not derived from any Apple sample code.

import Foundation

/// The services the app provides. `rawValue` is the `NSMessage` in the
/// Info.plist (Support/TextTools/Info.plist); change one, change both.
enum TextTool: String, CaseIterable {
    case makeUppercase, makeLowercase, sortLines, countWords

    var title: String {
        switch self {
        case .makeUppercase: "Make Uppercase"
        case .makeLowercase: "Make Lowercase"
        case .sortLines: "Sort Lines"
        case .countWords: "Count Words"
        }
    }

    /// What the service gives back to the requestor, and the line for the log.
    struct Outcome: Equatable {
        /// Nil: nothing goes back (the service only reports).
        var replacement: String?
        var summary: String
    }

    func apply(to text: String) -> Outcome {
        switch self {
        case .makeUppercase:
            return Outcome(replacement: text.uppercased(), summary: "\(title): \(Self.characters(text))")
        case .makeLowercase:
            return Outcome(replacement: text.lowercased(), summary: "\(title): \(Self.characters(text))")
        case .sortLines:
            // Lines are split on "\n" only and put back the same way, so a final newline stays final.
            let lines = text.split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
            let sorted = lines.sorted { $0.lowercased() < $1.lowercased() }
            return Outcome(replacement: sorted.joined(separator: "\n"), summary: "\(title): \(lines.count) lines")
        case .countWords:
            let words = text.split(whereSeparator: { $0.isWhitespace }).count
            let lines = text.isEmpty ? 0 : text.split(separator: "\n", omittingEmptySubsequences: false).count
            return Outcome(replacement: nil,
                           summary: "\(title): \(words) \(words == 1 ? "word" : "words"), \(lines) \(lines == 1 ? "line" : "lines"), \(Self.characters(text))")
        }
    }

    private static func characters(_ text: String) -> String {
        "\(text.count) \(text.count == 1 ? "character" : "characters")"
    }
}

/// Why a request could not be answered.
enum ServiceFailure: Error, Equatable, CustomStringConvertible {
    case noText
    case unknownService(String)

    var description: String {
        switch self {
        case .noText: "There is no text to work on."
        case .unknownService(let m): "TextTools does not provide \(m)."
        }
    }
}

/// What was asked, newest last, kept to a fixed length.
struct RequestLog: Equatable {
    static let limit = 200
    private(set) var lines: [String] = []
    private(set) var lastResult: String?

    mutating func record(_ outcome: TextTool.Outcome) {
        lines.append(outcome.summary)
        if lines.count > Self.limit { lines.removeFirst(lines.count - Self.limit) }
        if let r = outcome.replacement { lastResult = r }
    }

    mutating func clear() { lines = []; lastResult = nil }

    var text: String { lines.joined(separator: "\n") }
}

/// Answer one request: the tool named by `message`, run on `text`.
func serve(message: String, text: String?, log: inout RequestLog) throws(ServiceFailure) -> TextTool.Outcome {
    guard let tool = TextTool(rawValue: message) else { throw .unknownService(message) }
    guard let text, !text.isEmpty else { throw .noText }
    let outcome = tool.apply(to: text)
    log.record(outcome)
    return outcome
}

/// A line in the file `OTO_TEXTTOOLS_TRACE` names, when it names one: how a
/// smoke script sees what the app did.
func trace(_ line: String) {
    guard let path = ProcessInfo.processInfo.environment["OTO_TEXTTOOLS_TRACE"] else { return }
    if !FileManager.default.fileExists(atPath: path) { _ = FileManager.default.createFile(atPath: path, contents: nil) }
    guard let handle = FileHandle(forWritingAtPath: path) else { return }
    handle.seekToEndOfFile()
    handle.write(Data((line + "\n").utf8))
    try? handle.close()
}
