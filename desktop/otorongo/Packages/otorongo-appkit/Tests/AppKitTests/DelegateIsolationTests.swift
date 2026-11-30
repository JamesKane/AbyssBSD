// SPDX-License-Identifier: BSD-2-Clause

import Testing
@testable import AppKit

/// As on a Mac, the delegate protocols isolate their methods, not the classes
/// that conform to them.
final class PlainDelegate: NSWindowDelegate, NSTextFieldDelegate, NSMenuItemValidation {
    var calls = 0
    func count() { calls += 1 }
    func validateMenuItem(_ menuItem: NSMenuItem) -> Bool { count(); return true }
}

struct DelegateIsolationTests {
    /// The check is that this compiles: a nonisolated test makes the object
    /// and calls a method of its own, off the main actor.
    @Test func conformingDoesNotIsolateTheWholeClass() {
        let d = PlainDelegate()
        d.count()
        #expect(d.calls == 1)
    }
}
