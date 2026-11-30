// SPDX-License-Identifier: BSD-2-Clause
import Testing
@testable import PasteboardCore

private let general = PasteboardCore.general
private let text = "public.utf8-plain-text", utf8 = "text/plain;charset=utf-8"

/// The keys of the fetches among `actions`, by MIME name.
private func fetches(_ actions: [Action]) -> [String: Int] {
    Dictionary(uniqueKeysWithValues: actions.compactMap {
        if case .fetch(_, let mime, let key) = $0 { return (mime, key) }
        return nil
    })
}

struct PasteboardCoreTests {
    /// Two applications: one's copy is read from it through the other's pipe,
    /// and through another program's.
    @Test func aReadGoesToTheOwner() throws {
        var core = PasteboardCore()
        #expect(core.open(1, general)?.count == 0 && core.open(2, general)?.count == 0)
        let made = core.clear(1, general)
        let cleared = try #require(made)
        #expect(cleared.count == 1)
        #expect(cleared.actions == [.changed(2, name: general, count: 1, types: [])])
        #expect(core.declare(1, general, types: [text]) == [.changed(2, name: general, count: 1, types: [text])])
        #expect(core.declare(1, general, types: [text]) == [], "nothing new")
        #expect(core.declare(2, general, types: ["public.png"]) == [], "not the owner")
        #expect(core.selectionToSet() == [utf8, "UTF8_STRING", "text/plain"])
        #expect(core.selectionToSet() == nil, "once for each change")
        #expect(core.read(2, general, type: text, fd: 7) == [.askOwner(1, name: general, type: text, fd: 7)])
        #expect(core.selectionWanted(mime: "UTF8_STRING", fd: 8) == [.askOwner(1, name: general, type: text, fd: 8)])
        #expect(core.selectionWanted(mime: "image/png", fd: 9) == [.close(9)])
        #expect(core.read(2, general, type: "public.png", fd: 9) == [.close(9)])
        // Our own selection, or none, means nothing while an application owns it.
        #expect(core.selectionEmptied() == [])
    }

    /// What an application had given is there after it goes; a promise it
    /// hadn't kept is not.
    @Test func whatWasGivenOutlivesItsOwner() throws {
        var core = PasteboardCore()
        _ = core.open(2, general)
        _ = core.clear(1, general)
        _ = core.declare(1, general, types: [text, "public.html"])
        let given = core.give(1, general, type: text, size: 2, fd: 5)
        guard case .collect(5, let key)? = given.first else { Issue.record("\(given)"); return }
        _ = core.selectionToSet()
        #expect(core.closed(1) == [.changed(2, name: general, count: 1, types: [text])], "still coming counts")
        #expect(core.collected(key, [104, 105]) == [])
        #expect(core.read(2, general, type: text, fd: 7) == [.serve([104, 105], fd: 7)])
        #expect(core.selectionToSet() == [utf8, "UTF8_STRING", "text/plain"])
        #expect(core.read(2, general, type: "public.html", fd: 8) == [.close(8)])
        #expect(core.give(1, general, type: text, size: 2, fd: 9) == [.close(9)], "the owner has gone")
    }

    @Test func whatNeverCameIsNotKept() throws {
        var core = PasteboardCore()
        _ = core.open(2, general)
        _ = core.clear(1, general)
        _ = core.declare(1, general, types: [text])
        guard case .collect(_, let key)? = core.give(1, general, type: text, size: 1, fd: 5).first else { return }
        _ = core.closed(1)
        _ = core.selectionToSet()
        #expect(core.collected(key, nil) == [.changed(2, name: general, count: 1, types: [])])
        #expect(core.selectionToSet() == [], "an empty selection")
        #expect(core.open(3, general)?.types == [])
    }

    /// Another program's copy is read at once, passed on while it lives, and
    /// put back as ours when it goes, with the same count.
    @Test func anotherProgramsCopyIsKept() throws {
        var core = PasteboardCore()
        _ = core.open(1, general)
        let offered = core.selectionOffered(40, mimes: ["UTF8_STRING", "TARGETS", "image/png"])
        let keys = fetches(offered)
        #expect(Set(keys.keys) == ["UTF8_STRING", "image/png"])
        #expect(offered.last == .changed(1, name: general, count: 1, types: [text, "public.png"]))
        #expect(core.selectionToSet() == nil, "theirs to offer")
        #expect(core.read(1, general, type: text, fd: 7) == [.receive(40, mime: "UTF8_STRING", fd: 7)])
        #expect(core.collected(keys["UTF8_STRING"]!, [1]) == [])
        #expect(core.read(1, general, type: text, fd: 8) == [.serve([1], fd: 8)])
        // It quits before its picture came: that comes to nothing.
        #expect(core.selectionEmptied() == [.changed(1, name: general, count: 1, types: [text, "public.png"])])
        #expect(core.selectionToSet()?.contains("image/png") == true)
        #expect(core.collected(keys["image/png"]!, nil) == [.changed(1, name: general, count: 1, types: [text])])
        #expect(core.selectionWanted(mime: utf8, fd: 9) == [.serve([1], fd: 9)])
        #expect(core.selectionEmptied() == [], "ours now")
    }

    /// Clearing is not quitting: what an application empties stays empty.
    @Test func anApplicationsClearingIsNotUndone() throws {
        var core = PasteboardCore()
        let keys = fetches(core.selectionOffered(1, mimes: [utf8]))
        _ = core.collected(keys[utf8]!, [1])
        _ = core.clear(1, general)
        #expect(core.selectionToSet() == [])
        #expect(core.selectionEmptied() == [], "the server's word of our own clearing")
        #expect(core.open(1, general)?.types == [])
    }

    @Test func aNewSelectionForgetsTheLastsData() {
        var core = PasteboardCore()
        let first = fetches(core.selectionOffered(1, mimes: [utf8]))
        _ = core.selectionOffered(2, mimes: [utf8])
        #expect(core.collected(first[utf8]!, [1]) == [])
        #expect(core.read(1, general, type: text, fd: 7) == [.receive(2, mime: utf8, fd: 7)])
    }

    @Test func aSecretIsPassedOnAndNotKept() {
        var core = PasteboardCore()
        _ = core.open(1, general)
        let actions = core.selectionOffered(1, mimes: [utf8, PasteboardCore.secretMime])
        #expect(fetches(actions).isEmpty)
        #expect(core.read(1, general, type: text, fd: 7) == [.receive(1, mime: utf8, fd: 7)])
        _ = core.selectionEmptied()
        #expect(core.open(1, general)?.types == [])
    }

    @Test func itKeepsOnlySoMuch() throws {
        var limits = PasteboardLimits()
        limits.typeBytes = 10; limits.totalBytes = 15; limits.types = 3; limits.pasteboards = 2; limits.nameBytes = 40
        var core = PasteboardCore(limits: limits)
        let keys = fetches(core.selectionOffered(1, mimes: ["a/1", "a/2", "a/3", "a/4"]))
        #expect(keys.count == 3, "no more types than that")
        #expect(core.collected(keys["a/1"]!, Array(repeating: 0, count: 11)) == [], "one too big")
        _ = core.collected(keys["a/2"]!, Array(repeating: 0, count: 10))
        _ = core.collected(keys["a/3"]!, Array(repeating: 0, count: 6))
        _ = core.selectionEmptied()
        #expect(core.open(1, general)?.types == ["a/2"], "and no more than that in all")
        #expect(core.open(1, "mine")?.count == 0 && core.open(1, "other") != nil)
        #expect(core.open(1, "a third") == nil)
        #expect(core.open(1, String(repeating: "n", count: 41)) == nil && core.open(1, "") == nil)
        #expect(core.clear(1, "a third") == nil)
    }

    /// A paste made while a copy is still on its way, its owner perhaps gone,
    /// gets it when it has come.
    @Test func aReadWaitsForWhatIsOnItsWay() {
        var core = PasteboardCore()
        _ = core.clear(1, general)
        _ = core.declare(1, general, types: [text])
        guard case .collect(_, let key)? = core.give(1, general, type: text, size: 1, fd: 5).first else { return }
        #expect(core.read(2, general, type: text, fd: 6) == [])
        _ = core.closed(1)
        #expect(core.selectionWanted(mime: utf8, fd: 7) == [])
        #expect(core.collected(key, [9]) == [.serve([9], fd: 6), .serve([9], fd: 7)])
        // And nothing, if it doesn't come or is replaced first.
        var other = PasteboardCore()
        let keys = fetches(other.selectionOffered(1, mimes: [utf8]))
        _ = other.selectionEmptied()
        #expect(other.read(2, general, type: text, fd: 8) == [])
        #expect(other.clear(2, general)?.actions.first == .close(8))
        #expect(other.collected(keys[utf8]!, [1]) == [])
    }

    /// A hand-over cut short isn't taken for the whole.
    @Test func lessThanWasPromisedIsNothing() {
        var core = PasteboardCore()
        _ = core.clear(1, general)
        _ = core.declare(1, general, types: [text])
        guard case .collect(_, let key)? = core.give(1, general, type: text, size: 3, fd: 5).first else { return }
        _ = core.collected(key, [1, 2])
        _ = core.closed(1)
        #expect(core.open(2, general)?.types == [])
    }

    /// Names cost nothing to take, and the general pasteboard is there
    /// whoever has taken all the others.
    @Test func takingAllTheNamesDoesNotTakeTheGeneralOne() {
        var limits = PasteboardLimits()
        limits.pasteboards = 2
        var core = PasteboardCore(limits: limits)
        #expect(core.open(1, "a") != nil && core.open(1, "b") != nil && core.open(1, "c") == nil)
        #expect(fetches(core.selectionOffered(1, mimes: [utf8])).count == 1)
        #expect(core.open(2, general)?.types == [text])
    }

    /// Named pasteboards go between applications and never to the selection.
    @Test func aNamedPasteboardIsNotTheSelection() {
        var core = PasteboardCore()
        _ = core.open(2, "find")
        _ = core.clear(1, "find")
        #expect(core.declare(1, "find", types: [text]) == [.changed(2, name: "find", count: 1, types: [text])])
        #expect(core.selectionToSet() == nil)
        #expect(core.read(2, "find", type: text, fd: 3) == [.askOwner(1, name: "find", type: text, fd: 3)])
    }
}
