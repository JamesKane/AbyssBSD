// SPDX-License-Identifier: BSD-2-Clause
//
// TextTools' services and log, and the Dock menu's shape, with no window and
// no run loop.

import Testing
import AppKit
@testable import TextTools

@MainActor @Suite struct TextToolsTests {
    @Test func theToolsTransformText() {
        #expect(TextTool.makeUppercase.apply(to: "Grüße, abc").replacement == "GRÜSSE, ABC")
        #expect(TextTool.makeLowercase.apply(to: "ABC Def").replacement == "abc def")
        #expect(TextTool.sortLines.apply(to: "pear\nApple\nfig\n").replacement == "\nApple\nfig\npear")
        let count = TextTool.countWords.apply(to: "one two\nthree")
        #expect(count.replacement == nil)
        #expect(count.summary == "Count Words: 3 words, 2 lines, 13 characters")
        #expect(TextTool.countWords.apply(to: "x").summary == "Count Words: 1 word, 1 line, 1 character")
    }

    @Test func aRequestIsServedOrRefusedWithAReason() throws {
        var log = RequestLog()
        let out = try serve(message: "makeUppercase", text: "hi", log: &log)
        #expect(out.replacement == "HI")
        #expect(log.lines == ["Make Uppercase: 2 characters"])
        #expect(log.lastResult == "HI")
        #expect(throws: ServiceFailure.noText) { try serve(message: "sortLines", text: "", log: &log) }
        #expect(throws: ServiceFailure.noText) { try serve(message: "sortLines", text: nil, log: &log) }
        #expect(throws: ServiceFailure.unknownService("nope")) { try serve(message: "nope", text: "x", log: &log) }
        #expect(log.lines.count == 1, "a refused request is not logged")
        _ = try serve(message: "countWords", text: "a b", log: &log)
        #expect(log.lastResult == "HI", "a report leaves the last result alone")
    }

    @Test func theLogIsBounded() {
        var log = RequestLog()
        for i in 0..<(RequestLog.limit + 5) { log.record(.init(replacement: "r\(i)", summary: "s\(i)")) }
        #expect(log.lines.count == RequestLog.limit)
        #expect(log.lines.first == "s5")
        log.clear()
        #expect(log.lines.isEmpty && log.lastResult == nil)
    }

    @Test func theInfoPlistNamesEveryTool() throws {
        // The template sits beside the package; the test reads it where it is.
        let url = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent().appendingPathComponent("Support/TextTools/Info.plist")
        let plist = try #require(PropertyListSerialization.propertyList(from: Data(contentsOf: url), format: nil) as? [String: Any])
        let services = try #require(plist["NSServices"] as? [[String: Any]])
        #expect(services.compactMap { $0["NSMessage"] as? String } == TextTool.allCases.map(\.rawValue))
        let titles = services.compactMap { ($0["NSMenuItem"] as? [String: String])?["default"] }
        #expect(titles == TextTool.allCases.map { "TextTools/\($0.title)" })
    }

    @Test func theDockMenuFollowsTheState() throws {
        let app = AppDelegate()
        var menu = try #require(app.applicationDockMenu(NSApplication.shared))
        #expect(menu.items.map(\.title) == ["Show Log", "Copy Last Result", "Clear Log", "", "Run on Clipboard"])
        #expect(menu.items[1].isEnabled == false && menu.items[2].isEnabled == false)
        #expect(menu.items[4].submenu?.items.map(\.title) == TextTool.allCases.map(\.title))
        _ = try app.handle(message: "makeLowercase", text: "ABC")
        menu = try #require(app.applicationDockMenu(NSApplication.shared))
        #expect(menu.items[1].isEnabled && menu.items[2].isEnabled)
    }
}
