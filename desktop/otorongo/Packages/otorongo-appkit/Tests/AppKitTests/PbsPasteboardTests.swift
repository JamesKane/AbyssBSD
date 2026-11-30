// SPDX-License-Identifier: BSD-2-Clause
//
// `NSPasteboard` through `pbs` (PHASE4 S4.2), against a stand-in that speaks
// the messages: what the app sends, and what it does with what it is told.

import Foundation
import Testing
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) @testable import AppKit

#if canImport(Glibc)
import Glibc
#endif

/// The far end of the app's connection: it answers `open` and `clear` and
/// keeps what it is sent.
private final class StandIn: @unchecked Sendable {
    let app: Int32
    private let calls: Int32
    private let lock = NSLock()
    private var heardOps: [String] = []
    private var events: Int32 = -1
    private var given: [String: String] = [:]
    var count: UInt64 = 0
    var types: [String] = []
    /// What a `read` is answered with.
    var contents: [String: String] = [:]
    var mute = false
    private let heard = DispatchSemaphore(value: 0)

    init(configure: (StandIn) -> Void = { _ in }) throws {
        (app, calls) = try IPC.socketPair()
        configure(self)
        Thread.detachNewThread { [self] in serve() }
    }

    private func serve() {
        while var m = try? IPC.receive(on: calls) {
            defer { m.closeFDs() }
            let op = m.string("op") ?? "?"
            lock.lock()
            var reply: Msg?
            switch op {
            case "hello": events = m.takeFD("events") ?? -1
            case "open":
                reply = Msg()
                reply!.set("count", count)
                reply!.set("types", bytes: PasteboardService.pack(types: types))
            case "clear":
                count += 1
                reply = Msg()
                reply!.set("count", count)
            case "declare":
                types = PasteboardService.types(m.bytes("types") ?? []) ?? []
            case "read":
                if let fd = m.takeFD("into") {
                    let bytes = Array((contents[m.string("type") ?? ""] ?? "").utf8)
                    _ = bytes.withUnsafeBytes { write(fd, $0.baseAddress, $0.count) }
                    close(fd)
                }
            case "give":
                if let fd = m.takeFD("data") {
                    given[m.string("type") ?? ""] = String(decoding: Self.drain(fd), as: UTF8.self)
                }
            default: break
            }
            heardOps.append(op)
            lock.unlock()
            if let reply, !mute { try? IPC.send(reply, on: calls) }
            heard.signal()
        }
    }

    private static func drain(_ fd: Int32) -> [UInt8] {
        defer { close(fd) }
        var out: [UInt8] = [], buffer = [UInt8](repeating: 0, count: 65536)
        var wait = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
        while poll(&wait, 1, 200) > 0 {
            let n = buffer.withUnsafeMutableBytes { read(fd, $0.baseAddress, $0.count) }
            if n <= 0 { break }
            out += buffer[0..<n]
        }
        return out
    }

    /// What has been heard, once there are `n` messages.
    func ops(_ n: Int) -> [String] {
        let end = DispatchTime.now() + 0.5
        while locked({ heardOps.count }) < n, heard.wait(timeout: end) == .success {}
        return locked { heardOps }
    }
    func gave(_ type: String) -> String? { locked { given[type] } }

    private func locked<T>(_ body: () -> T) -> T {
        lock.lock()
        defer { lock.unlock() }
        return body()
    }

    func tell(changed count: Int, _ types: [String], name: String) {
        var m = PasteboardService.message("changed")
        m.set("name", name)
        m.set("count", UInt64(count))
        m.set("types", bytes: PasteboardService.pack(types: types))
        try? IPC.send(m, on: locked { events })
    }

    /// Ask the app for `type`: what it writes.
    func ask(_ type: String, name: String) -> (Int32) {
        var ends: [Int32] = [0, 0]
        _ = pipe(&ends)
        var m = PasteboardService.message("send")
        m.set("name", name)
        m.set("type", type)
        m.set("into", fd: ends[1])
        try? IPC.send(m, on: locked { events })
        close(ends[1])
        return ends[0]
    }

    func go() {
        #if os(FreeBSD)
        let both = Int32(SHUT_RDWR.rawValue)
        #else
        let both = Int32(SHUT_RDWR)
        #endif
        shutdown(calls, both)
        shutdown(locked { events }, both)
    }
}

private final class Owner: NSObject, NSPasteboardTypeOwner, @unchecked Sendable {
    var asked = 0, lost = 0
    var lostOn: Thread?
    func pasteboard(_ sender: NSPasteboard, provideDataForType type: NSPasteboard.PasteboardType) {
        asked += 1
        sender.setString("promised", forType: type)
    }
    func pasteboardChangedOwner(_ sender: NSPasteboard) { lost += 1; lostOn = Thread.current }
}

/// Turn the loop until `done`, for half a second at most.
@MainActor private func turn(until done: () -> Bool) {
    let end = Date().addingTimeInterval(0.5)
    while !done(), Date() < end { NSApplication.shared._turnLoop(before: Date().addingTimeInterval(0.005)) }
}

@MainActor @Suite(.serialized) struct PbsPasteboardTests {
    private func attached(_ standIn: StandIn, _ name: String = #function,
                          fallback: @escaping @Sendable () -> Void = {}) throws -> NSPasteboard {
        let pasteboard = NSPasteboard(name: .init("pbs " + name))
        let system = try #require(PbsPasteboard(connection: standIn.app, for: pasteboard, patience: 0.2,
                                                fallback: fallback))
        pasteboard._attach(system)
        return pasteboard
    }

    @Test func takesItsCountAndWhatIsThereFromPbs() throws {
        let standIn = try StandIn { $0.count = 7; $0.types = ["public.utf8-plain-text"]
                                    $0.contents = ["public.utf8-plain-text": "there already"] }
        let pasteboard = try attached(standIn)
        #expect(pasteboard.changeCount == 7 && pasteboard.types == [.string])
        #expect(pasteboard.string(forType: .string) == "there already")
        #expect(!pasteboard.setString("no", forType: .string), "not ours until cleared")
        #expect(pasteboard.clearContents() == 8 && pasteboard.changeCount == 8)
    }

    @Test func whatIsPromisedIsMadeWhenPbsAsks() throws {
        let standIn = try StandIn(), owner = Owner()
        let pasteboard = try attached(standIn)
        #expect(pasteboard.declareTypes([.string], owner: owner) == 1)
        #expect(standIn.ops(4) == ["hello", "open", "clear", "declare"])
        #expect(owner.asked == 0)
        let fd = standIn.ask("public.utf8-plain-text", name: pasteboard.name.rawValue)
        defer { close(fd) }
        turn { owner.asked == 1 }
        #expect(everything(fd) == "promised")
    }

    @Test func hearsThatItHasLostOnTheServingThread() throws {
        let standIn = try StandIn(), owner = Owner()
        let pasteboard = try attached(standIn)
        pasteboard.declareTypes([.string], owner: owner)
        _ = standIn.ops(4)
        // News older than our clearing is none.
        standIn.tell(changed: 0, ["public.png"], name: pasteboard.name.rawValue)
        standIn.tell(changed: 2, ["public.png"], name: pasteboard.name.rawValue)
        let end = Date().addingTimeInterval(0.5)
        while pasteboard.changeCount != 2, Date() < end { usleep(1000) }
        #expect(pasteboard.changeCount == 2 && pasteboard.types == [.png], "known before the loop turns")
        turn { owner.lost == 1 }
        #expect(owner.lost == 1 && owner.lostOn === Thread.current)
    }

    @Test func aQuittingProgramGivesWhatItPromised() throws {
        let standIn = try StandIn(), owner = Owner()
        let pasteboard = try attached(standIn)
        pasteboard.declareTypes([.string], owner: owner)
        pasteboard.setData(Data([7]), forType: .png)
        pasteboard._handOver()
        #expect(standIn.ops(7).suffix(2) == ["give", "give"])
        #expect(owner.asked == 1 && standIn.gave("public.utf8-plain-text") == "promised")
        #expect(standIn.gave("public.png") == "\u{7}")
    }

    @Test func withoutPbsItGoesOnAlone() throws {
        let standIn = try StandIn()
        final class Fallen: @unchecked Sendable { var times = 0 }
        let fallen = Fallen()
        let pasteboard = try attached(standIn) { fallen.times += 1 }
        standIn.go()
        turn { fallen.times == 1 }
        #expect(fallen.times == 1)
        pasteboard.clearContents()
        #expect(pasteboard.setString("alone", forType: .string) && pasteboard.string(forType: .string) == "alone")
    }

    @Test func aPbsThatSaysNothingIsNotWaitedFor() throws {
        let standIn = try StandIn { $0.mute = true }
        let began = Date()
        #expect(PbsPasteboard(connection: standIn.app, for: NSPasteboard(name: .init("pbs mute")),
                              patience: 0.05, fallback: {}) == nil)
        #expect(Date().timeIntervalSince(began) < 0.5)
    }
}

/// What comes from a pipe, as text.
private func everything(_ fd: Int32) -> String {
    var out: [UInt8] = [], buffer = [UInt8](repeating: 0, count: 4096)
    var wait = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
    while poll(&wait, 1, 300) > 0 {
        let n = buffer.withUnsafeMutableBytes { read(fd, $0.baseAddress, $0.count) }
        if n <= 0 { break }
        out += buffer[0..<n]
    }
    return String(decoding: out, as: UTF8.self)
}
