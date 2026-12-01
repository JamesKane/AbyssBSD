// SPDX-License-Identifier: BSD-2-Clause
//
// `DistributedNotificationCenter` (PHASE4 S4.3), against a stand-in for
// `notifyd` that keeps what it is sent and sends back every post it is
// watched for. Observers and calls are as Mac code writes them, but for
// `#selector`.

import Foundation
import Testing
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) @testable import AppKit

#if canImport(Glibc)
import Glibc
#endif

private final class Relay: @unchecked Sendable {
    private let lock = NSLock()
    private var heard: [String] = []
    private var ends: [Int32] = []
    private var watching: Set<String> = []
    /// Not there until said.
    var there = true

    func connect() -> Int32? {
        lock.lock()
        defer { lock.unlock() }
        guard there, let pair = try? IPC.socketPair() else { return nil }
        ends.append(pair.1)
        let fd = pair.1
        Thread.detachNewThread { [self] in
            while var m = try? IPC.receive(on: fd) {
                defer { m.closeFDs() }
                serve(&m, fd)
            }
        }
        return pair.0
    }

    private func serve(_ m: inout Msg, _ fd: Int32) {
        let op = m.string("op") ?? "?"
        let name = NotifyWire.text(m, "name", most: 255) ?? "*"
        lock.lock()
        heard.append("\(op) \(name)")
        if op == "watch" { watching.insert(name) }
        if op == "unwatch" { watching.remove(name) }
        let echo = op == "post" && (watching.contains(name) || watching.contains("*"))
        lock.unlock()
        if echo, let note = NotifyWire.note(m), let out = NotifyWire.message("note", note) {
            try? IPC.send(out, on: fd)
        }
    }

    var log: [String] {
        lock.lock()
        defer { lock.unlock() }
        return heard
    }

    func send(_ note: NotifyWire.Note) {
        lock.lock()
        let fd = ends.last!
        lock.unlock()
        try? IPC.send(NotifyWire.message("note", note)!, on: fd)
    }

    /// As `notifyd` ending.
    func go() {
        lock.lock()
        defer { lock.unlock() }
        #if os(FreeBSD)
        let both = Int32(SHUT_RDWR.rawValue)
        #else
        let both = Int32(SHUT_RDWR)
        #endif
        for fd in ends { shutdown(fd, both) }
        watching = []
    }
}

@Responder
private final class Watcher: NSObject {
    var got: [Notification] = []
    var thread: Thread?
    @IBAction func changed(_ notification: Notification) {
        got.append(notification)
        thread = Thread.current
    }
}

private final class Heard: @unchecked Sendable {
    var objects: [String?] = []
}

@MainActor private func turn(until done: () -> Bool) {
    let end = Date().addingTimeInterval(0.5)
    while !done(), Date() < end { NSApplication.shared._turnLoop(before: Date().addingTimeInterval(0.005)) }
}

/// A few turns, for what shouldn't come.
@MainActor private func settle() {
    let end = Date().addingTimeInterval(0.03)
    while Date() < end { NSApplication.shared._turnLoop(before: end) }
}

private let changed = Notification.Name("org.otorongo.test.changed")

@MainActor @Suite(.serialized) struct DistributedNotificationTests {
    private func center(_ relay: Relay) -> DistributedNotificationCenter {
        // Delivery is where the app's loop is turned: this test's thread.
        NSApplication.shared._turnLoop(before: Date())
        return DistributedNotificationCenter(connector: { relay.connect() })
    }

    @Test func aSelectorObserverHearsWhatComesAtItsTurn() {
        let relay = Relay(), center = center(relay), watcher = Watcher()
        center.addObserver(watcher, selector: Selector("changed:"), name: changed, object: nil)
        center.postNotificationName(changed, object: "thing", userInfo: ["n": 3, "list": ["a"]],
                                    deliverImmediately: false)
        #expect(watcher.got.isEmpty, "not within the post")
        turn { watcher.got.count == 1 }
        #expect(watcher.got.first?.object as? String == "thing")
        #expect(watcher.got.first?.userInfo?["n"] as? Int == 3)
        #expect(watcher.got.first?.userInfo?["list"] as? [String] == ["a"])
        #expect(watcher.thread === Thread.current)
        #expect(relay.log == ["watch org.otorongo.test.changed", "post org.otorongo.test.changed"])
        // What another sends, with a property list that isn't one.
        relay.send(.init(name: changed.rawValue, info: [1, 2, 3]))
        turn { watcher.got.count == 2 }
        #expect(watcher.got.count == 2 && watcher.got[1].userInfo == nil && watcher.got[1].object == nil)
        center.removeObserver(watcher)
        relay.send(.init(name: changed.rawValue))
        settle()
        #expect(watcher.got.count == 2)
    }

    @Test func theObjectIsComparedAsAStringAndWatchesAreCounted() {
        let relay = Relay(), center = center(relay), heard = Heard()
        let one = center.addObserver(forName: changed, object: String("this"), queue: nil) {
            heard.objects.append($0.object as? String)
        }
        let two = center.addObserver(forName: changed, object: nil, queue: nil) { _ in }
        center.post(name: changed, object: "that")
        center.post(name: changed, object: ["th", "is"].joined())
        turn { heard.objects.count == 1 }
        settle()
        #expect(heard.objects == ["this"])
        center.removeObserver(one)
        #expect(!relay.log.contains("unwatch org.otorongo.test.changed"), "another still wants it")
        center.removeObserver(two)
        turn { relay.log.contains("unwatch org.otorongo.test.changed") }
        #expect(relay.log.filter { $0.hasPrefix("watch") }.count == 1)
        #expect(relay.log.last == "unwatch org.otorongo.test.changed")
    }

    @Test func withoutNotifydAProgramHearsItselfAndFindsOneThatComes() {
        let relay = Relay()
        relay.there = false
        let center = center(relay), watcher = Watcher()
        center.addObserver(watcher, selector: Selector("changed:"), name: changed, object: nil)
        center.post(name: changed, object: "alone")
        #expect(watcher.got.isEmpty)
        turn { watcher.got.count == 1 }
        #expect(watcher.got.count == 1 && relay.log.isEmpty)
        relay.there = true
        center.post(name: changed, object: "found")
        turn { watcher.got.count == 2 }
        #expect(watcher.got.count == 2)
        #expect(relay.log == ["watch org.otorongo.test.changed", "post org.otorongo.test.changed"])
        // It goes, and another comes: what is watched is asked for again.
        relay.go()
        settle()
        center.post(name: changed, object: "again")
        turn { watcher.got.count == 3 }
        #expect(watcher.got.count == 3)
        #expect(relay.log.filter { $0.hasPrefix("watch") }.count == 2)
    }

    @Test func whatWaitsWhileSuspendedFollowsItsBehaviour() {
        let relay = Relay(), center = center(relay)
        let drop = Watcher(), coalesce = Watcher(), hold = Watcher(), now = Watcher()
        for (watcher, behaviour) in [(drop, DistributedNotificationCenter.SuspensionBehavior.drop),
                                     (coalesce, .coalesce), (hold, .hold), (now, .deliverImmediately)] {
            center.addObserver(watcher, selector: Selector("changed:"), name: changed, object: nil,
                               suspensionBehavior: behaviour)
        }
        center.suspended = true
        center.post(name: changed, object: "1", userInfo: ["n": 1])
        center.post(name: changed, object: "2")
        center.post(name: changed, object: "1", userInfo: ["n": 2])
        turn { now.got.count == 3 }
        settle()
        #expect(drop.got.isEmpty && coalesce.got.isEmpty && hold.got.isEmpty && now.got.count == 3)
        center.postNotificationName(changed, object: "3", options: .deliverImmediately)
        turn { drop.got.count == 1 && hold.got.count == 1 }
        #expect(drop.got.count == 1, "one that is to come through does")
        center.suspended = false
        let objects = { (w: Watcher) in w.got.compactMap { $0.object as? String } }
        // Coalescing keeps the last of each object.
        #expect(objects(coalesce) == ["3", "2", "1"], "\(objects(coalesce))")
        #expect(coalesce.got.last?.userInfo?["n"] as? Int == 2)
        #expect(objects(hold) == ["3", "1", "2", "1"] && objects(drop) == ["3"])
    }

    /// Mac code often holds an observer as `Any`.
    @Test func anObserverHeldAsAnyIsRemoved() {
        let relay = Relay(), center = center(relay), watcher = Watcher()
        center.addObserver(watcher, selector: Selector("changed:"), name: changed, object: nil)
        let held: Any = watcher
        center.removeObserver(held, name: nil, object: nil)
        center.post(name: changed, object: nil)
        settle()
        #expect(watcher.got.isEmpty && relay.log.contains("unwatch org.otorongo.test.changed"))
    }

    /// A name no message can carry doesn't cut a program off.
    @Test func anUnsendableNameStopsNothingElse() {
        let relay = Relay()
        relay.there = false
        let center = center(relay), watcher = Watcher()
        _ = center.addObserver(forName: .init(""), object: nil, queue: nil) { _ in }
        _ = center.addObserver(forName: .init(String(repeating: "n", count: 300)), object: nil, queue: nil) { _ in }
        center.addObserver(watcher, selector: Selector("changed:"), name: changed, object: nil)
        relay.there = true
        center.post(name: changed, object: "through")
        turn { watcher.got.count == 1 }
        #expect(watcher.got.count == 1 && relay.log.contains("post org.otorongo.test.changed"))
    }

    /// A binary property list from another program is not read: a small one
    /// can cost any amount.
    @Test func aBinaryPropertyListFromElsewhereIsNotRead() {
        let relay = Relay(), center = center(relay), watcher = Watcher()
        center.addObserver(watcher, selector: Selector("changed:"), name: changed, object: nil)
        // An empty dictionary, as a binary property list.
        var binary = Array("bplist00".utf8) + [0xD0, 8, 0, 0, 0, 0, 0, 0, 1, 1]
        for value in [1, 0, 9] { binary += [0, 0, 0, 0, 0, 0, 0, UInt8(value)] }
        relay.send(.init(name: changed.rawValue, info: binary))
        turn { watcher.got.count == 1 }
        #expect(watcher.got.count == 1 && watcher.got[0].userInfo == nil)
        let pasteboard = NSPasteboard(name: .init("test binary from elsewhere"))
        pasteboard.clearContents()
        pasteboard.setData(Data(binary), forType: .init("a.list"))
        #expect(pasteboard.propertyList(forType: .init("a.list")) as? [String: Any] != nil, "our own is read")
    }

    /// One that only listens finds a `notifyd` that starts again.
    @Test func aListenerFindsNotifydAgain() {
        let relay = Relay()
        _ = NSApplication.shared
        NSApplication.shared._turnLoop(before: Date())
        let center = DistributedNotificationCenter(retries: [0.01, 0.05]) { relay.connect() }
        let watcher = Watcher()
        center.addObserver(watcher, selector: Selector("changed:"), name: changed, object: nil)
        turn { relay.log.count == 1 }
        relay.go()
        turn { relay.log.count == 2 }
        #expect(relay.log == ["watch org.otorongo.test.changed", "watch org.otorongo.test.changed"])
        relay.send(.init(name: changed.rawValue, object: "back"))
        turn { watcher.got.count == 1 }
        #expect(watcher.got.count == 1)
    }

    @Test func whatCannotBeSentIsNotPostedAndTheDeadAreForgotten() {
        let relay = Relay(), center = center(relay), heard = Heard()
        _ = center.addObserver(forName: changed, object: nil, queue: nil) { heard.objects.append($0.object as? String) }
        center.post(name: changed, object: "no", userInfo: ["when": NSObject()])
        center.post(name: changed, object: "no", userInfo: [1: "a"])
        center.post(name: changed, object: String(repeating: "o", count: 2000))
        center.post(name: changed, object: "yes", userInfo: nil)
        turn { !heard.objects.isEmpty }
        settle()
        #expect(heard.objects == ["yes"])
        let other = Notification.Name("org.otorongo.test.other")
        do {
            let gone = Watcher()
            center.addObserver(gone, selector: Selector("changed:"), name: other, object: nil)
        }
        center.post(name: other, object: nil)
        turn { relay.log.contains("unwatch org.otorongo.test.other") }
        #expect(relay.log.contains("unwatch org.otorongo.test.other"))
    }
}
