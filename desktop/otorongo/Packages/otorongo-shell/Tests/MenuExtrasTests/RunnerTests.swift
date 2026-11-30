// SPDX-License-Identifier: BSD-2-Clause
//
// What the bar says reaches an extra (PHASE4 S2.6, S3.0).

import Testing
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform
@testable import MenuExtras
#if canImport(Glibc)
import Glibc
#endif

private struct Counting: ExtraSource {
    var heard: [String] = []
    func item() -> MenuExtraItem { MenuExtraItem(order: 1, title: "\(heard.count)", menu: Menu("", [])) }
    mutating func choose(_ verb: String) { heard.append(verb) }
    mutating func click() { heard.append("click") }
    mutating func menuWillOpen() { heard.append("opening") }
    func secondsUntilChange() -> Double { 1 }
}

@Suite struct RunnerTests {
    @Test func choicesClicksAndOpeningsReachTheSource() throws {
        let (ours, theirs) = try IPC.socketPair()
        for message in [MenuExtraWire.notice(.click), MenuExtraWire.notice(.opening), MenuExtraWire.choose("v")] {
            try IPC.send(message, on: ours)
        }
        // No more to say: the runner reads these, then sees the end.
        #if os(FreeBSD)
        #expect(shutdown(ours, Int32(SHUT_WR.rawValue)) == 0)
        #else
        #expect(shutdown(ours, Int32(SHUT_WR)) == 0)
        #endif
        defer { close(ours); close(theirs) }
        var source = Counting()
        try runExtra(&source, on: theirs)
        #expect(source.heard == ["click", "opening", "v"])
    }
}
