// SPDX-License-Identifier: BSD-2-Clause

import Testing
import Foundation
import OtoRuntime

/// A plain NSObject subclass, as the two-SDK sample's controller is.
@Responder
final class Converter: NSObject {
    var calls: [String] = []
    @IBAction func convert(_ sender: Any?) { calls.append("convert:") }
    @IBAction func revert(sender: Any?) { calls.append("revertWithSender:") }
    func notAnAction(_ sender: Any?) { calls.append("no") }
}

/// A class with no superclass at all.
@Responder
final class Bare {
    var hits = 0
    @IBAction func ping(_ sender: Any?) { hits += 1 }
}

/// A root that is subclassed: actions are inherited and may be replaced.
@Responder
class Base: NSObject {
    var log: [String] = []
    @IBAction func shared(_ sender: Any?) { log.append("base.shared") }
    @IBAction func replaced(_ sender: Any?) { log.append("base.replaced") }
}

@Responder
class Derived: Base {
    @IBAction func own(_ sender: Any?) { log.append("derived.own") }
    @IBAction override func replaced(_ sender: Any?) { log.append("derived.replaced") }
}

/// A typed sender is cast.
@Responder
final class Typed: NSObject {
    var got: String?
    @IBAction func take(_ sender: NSString?) { got = sender.map { $0 as String } }
}

@MainActor @Suite struct ActionTests {
    @Test func selectorsAreSpelledAsSwiftSpellsThemForObjectiveC() {
        let c = Converter()
        #expect(Actions.responds(c, to: "convert:"))
        #expect(Actions.responds(c, to: Selector("revertWithSender:")))
        #expect(!Actions.responds(c, to: "convert"))
        #expect(!Actions.responds(c, to: "notAnAction:"))
    }

    @Test func aPlainNSObjectTargetIsReached() {
        let c = Converter()
        Actions.send("convert:", to: c, from: nil)
        Actions.send("revertWithSender:", to: c, from: "x")
        #expect(c.calls == ["convert:", "revertWithSender:"])
    }

    @Test func aClassWithoutASuperclassIsReached() {
        let b = Bare()
        Actions.send("ping:", to: b, from: nil)
        #expect(b.hits == 1)
    }

    @Test func subclassesInheritAndReplaceActions() {
        let d = Derived()
        Actions.send("shared:", to: d, from: nil)
        Actions.send("replaced:", to: d, from: nil)
        Actions.send("own:", to: d, from: nil)
        #expect(d.log == ["base.shared", "derived.replaced", "derived.own"])
        let b = Base()
        #expect(!Actions.responds(b, to: "own:"))
        Actions.send("replaced:", to: b, from: nil)
        #expect(b.log == ["base.replaced"])
    }

    /// An explicit target without the action is "unrecognized selector",
    /// which `send` turns into a trap as Cocoa raises; `deliver` reports it.
    @Test func anUnknownActionOnAnExplicitTargetIsUnrecognized() {
        let c = Converter()
        #expect(Actions.deliver("nothing:", to: c, from: nil) == .unrecognized)
        #expect(Actions.deliver("convert:", to: NSObject(), from: nil) == .unrecognized)
        #expect(c.calls.isEmpty)
        #expect(Actions.deliver("convert:", to: c, from: nil) == .performed)
    }

    @Test func aTypedSenderIsCast() {
        let t = Typed()
        Actions.send("take:", to: t, from: NSString(string: "hello"))
        #expect(t.got == "hello")
        Actions.send("take:", to: t, from: 42)
        #expect(t.got == nil)
    }
}
