// SPDX-License-Identifier: BSD-2-Clause
//
// `DISPLAY` for a session (PHASE6 P6.0d, opt-in XWayland): none unless the
// WindowServer published one, and what it published is read as data.

import Foundation
import Testing
@_spi(Otorongo) import LoginWindowCore

@Suite struct XDisplayTests {
    private let layout = SessionLayout(runtimeDir: "/run/user/1000")

    @Test func withoutXWaylandNothingIsToldADisplay() {
        #expect(layout.display == nil)
        #expect(layout.sessionEnvironment["DISPLAY"] == nil)
        #expect(layout.environment(for: ComponentSpec(name: "app", argv: ["true"]))["DISPLAY"] == nil)
        #expect(layout.xDisplayFile == "/run/user/1000/otorongo/x-display")
    }

    @Test func withItEveryProcessIsTold() {
        var l = layout
        l.display = ":3"
        #expect(l.sessionEnvironment["DISPLAY"] == ":3")
        #expect(l.environment(for: ComponentSpec(name: "Dock", argv: ["true"], privileged: true))["DISPLAY"] == ":3")
        // The privileged connection still never leaks its path.
        #expect(!l.sessionEnvironment.values.contains(l.privilegedSocket))
    }

    @Test func aDisplayNameIsDigitsAfterAColonAndNothingElse() {
        func parse(_ s: String) -> String? { SessionLayout.parseDisplay(Array(s.utf8)) }
        #expect(parse(":1\n") == ":1")
        #expect(parse(":12") == ":12")
        #expect(parse(":1.0\n") == ":1.0")
        for bad in ["", ":", "1", "::1", ":1.", ":.1", ":1.2.3", ":1 ", " :1", ":1\n\n", ":1;rm", ":１", "host:1",
                    ":" + String(repeating: "1", count: 40), ":1\u{0}"] {
            #expect(parse(bad) == nil, "\(bad.debugDescription)")
        }
    }

    @Test func theFileIsReadOnlyIfItIsOneAndNotALink() throws {
        let dir = NSTemporaryDirectory() + "oto-xd-\(getpid())"
        try FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(atPath: dir) }
        #expect(SessionLayout.readDisplay(atPath: dir + "/none") == nil)
        try ":4\n".write(toFile: dir + "/x", atomically: false, encoding: .utf8)
        #expect(SessionLayout.readDisplay(atPath: dir + "/x") == ":4")
        try FileManager.default.createSymbolicLink(atPath: dir + "/link", withDestinationPath: dir + "/x")
        #expect(SessionLayout.readDisplay(atPath: dir + "/link") == nil)
        try "".write(toFile: dir + "/empty", atomically: false, encoding: .utf8)
        #expect(SessionLayout.readDisplay(atPath: dir + "/empty") == nil)
        try "garbage".write(toFile: dir + "/g", atomically: false, encoding: .utf8)
        #expect(SessionLayout.readDisplay(atPath: dir + "/g") == nil)
    }
}
