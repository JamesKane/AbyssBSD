// SPDX-License-Identifier: BSD-2-Clause
//
// The general pasteboard through `pbs` (PHASE4 S4.2; the messages are
// OtoIPC's `PasteboardService`). `pbs` keeps the change count, offers what we
// have to other programs, and asks for it when one reads: so what we promise
// is made only if somebody wants it, or when we quit.
//
// One connection asks, and a thread of ours reads what `pbs` tells on the
// other. What it tells changes the pasteboard at once, there; the program's
// own code (a provider asked for data, an owner told it has lost) runs on the
// thread that runs main-actor code, at its next turn.
//
// If `pbs` goes, or answers nothing for a second, it is given up on, and the
// pasteboard goes back to what it had without it.

import Foundation
@_spi(Otorongo) internal import OtoIPC
@_spi(Otorongo) internal import OtoPlatform
import WaylandClient

#if canImport(Glibc)
import Glibc
#endif

final class PbsPasteboard: PasteboardSystem, @unchecked Sendable {
    private let pasteboard: NSPasteboard
    private let home: ServingThread
    private let name: String
    /// What takes this one's place if `pbs` goes.
    private let fallback: @Sendable () -> Void

    // Under `lock`, which also keeps the connection to one call at a time.
    private let lock = NSLock()
    private var calls: Int32
    /// We have cleared the pasteboard in `pbs`, and nobody has since.
    private var owner = false
    /// The count of our latest clearing: what is older than that is not news.
    private var claimed = 0
    private var provider: (@Sendable (String) -> Data?)?
    private var types: [String] = []

    /// How long a quitting program may spend giving over what it promised.
    static let handOverLimit = 2.0

    /// Take over `connection`, a connection to `pbs`, for `pasteboard`. Nil
    /// when `pbs` doesn't answer.
    @MainActor init?(connection: Int32, for pasteboard: NSPasteboard, patience: Double = 1,
                     fallback: @escaping @Sendable () -> Void) {
        calls = connection
        self.pasteboard = pasteboard
        self.fallback = fallback
        home = ServingThread()
        name = pasteboard.name.rawValue
        Bootstrap.applyTimeouts(connection, seconds: patience)
        guard let pair = try? IPC.socketPair() else { close(connection); return nil }
        defer { close(pair.1) }
        var hello = PasteboardService.message("hello")
        hello.set("name", name)
        hello.set("events", fd: pair.1)
        var open = PasteboardService.message("open")
        open.set("name", name)
        guard (try? IPC.send(hello, on: connection)) != nil, (try? IPC.send(open, on: connection)) != nil,
              var reply = try? IPC.receive(on: connection) else {
            close(connection)
            close(pair.0)
            return nil
        }
        reply.closeFDs()
        guard let count = reply.uint64("count"), let list = reply.bytes("types"),
              let present = PasteboardService.types(list) else {
            close(connection)
            close(pair.0)
            return nil
        }
        // What is there already is somebody else's.
        if count > 0 { pasteboard._systemReplaced(types: present, count: Int(clamping: count)) { $0() } }
        let events = pair.0
        Thread.detachNewThread { [weak self] in
            while var message = try? IPC.receive(on: events) {
                guard let self else { message.closeFDs(); break }
                self.hear(&message)
                message.closeFDs()
            }
            close(events)
            self?.give(up: ())
        }
    }

    deinit {
        if calls >= 0 { close(calls) }
    }

    private func locked<T>(_ body: () throws -> T) rethrows -> T {
        lock.lock()
        defer { lock.unlock() }
        return try body()
    }

    /// Something `pbs` tells.
    private func hear(_ message: inout Msg) {
        guard message.string("name") == name else { return }
        switch message.string("op") {
        case "changed":
            guard let count = message.uint64("count"), let list = message.bytes("types"),
                  let types = PasteboardService.types(list) else { return }
            let news: Bool = locked {
                guard Int(clamping: count) >= claimed else { return false }
                owner = false
                provider = nil
                self.types = []
                return true
            }
            guard news else { return }
            pasteboard._systemReplaced(types: types, count: Int(clamping: count)) { [home] tell in
                nonisolated(unsafe) let tell = tell
                home.perform { unsafe tell() }
            }
        case "send":
            guard let type = message.string("type"), let fd = message.takeFD("into") else { return }
            home.perform { [self] in
                guard let bytes = locked({ provider })?(type) else { close(fd); return }
                Clipboard.serve(Array(bytes), to: fd)
            }
        default:
            return
        }
    }

    // MARK: PasteboardSystem

    func claim() -> Int? {
        let count: Int? = locked { claimLocked() }
        if count == nil { give(up: ()) }
        return count
    }

    private func claimLocked() -> Int? {
        guard calls >= 0 else { return nil }
        var clear = PasteboardService.message("clear")
        clear.set("name", name)
        guard (try? IPC.send(clear, on: calls)) != nil, var reply = try? IPC.receive(on: calls) else { return nil }
        reply.closeFDs()
        guard let count = reply.uint64("count") else { return nil }
        owner = true
        claimed = Int(clamping: count)
        provider = nil
        types = []
        return claimed
    }

    func publish(types published: [String], data: @escaping @Sendable (String) -> Data?) {
        // Nothing to say of an empty one: clearing said it.
        guard !published.isEmpty else { return }
        let sent: Bool = locked {
            if !owner, claimLocked() == nil { return false }
            provider = data
            types = published
            var declare = PasteboardService.message("declare")
            declare.set("name", name)
            declare.set("types", bytes: PasteboardService.pack(types: published))
            return (try? IPC.send(declare, on: calls)) != nil
        }
        if !sent { give(up: ()) }
    }

    func read(type: String) -> Data? {
        guard let ends = try? Platform.closeOnExecPipe() else { return nil }
        let asked: Bool = locked {
            guard calls >= 0 else { return false }
            var read = PasteboardService.message("read")
            read.set("name", name)
            read.set("type", type)
            read.set("into", fd: ends.write)
            return (try? IPC.send(read, on: calls)) != nil
        }
        close(ends.write)
        defer { close(ends.read) }
        guard asked else { return nil }
        return Clipboard.readToEnd(ends.read).map { Data($0) }
    }

    /// Give `pbs` what we have promised, so that it outlasts us: for a
    /// program about to quit. A type that gives nothing, or what isn't taken
    /// in time, is lost.
    func handOver() {
        let (provider, types): ((@Sendable (String) -> Data?)?, [String]) = locked {
            owner ? (self.provider, self.types) : (nil, [])
        }
        guard let provider else { return }
        let end = DispatchTime.now() + Self.handOverLimit
        for type in types {
            guard DispatchTime.now() < end, let data = provider(type), data.count <= 16 << 20,
                  let ends = try? Platform.closeOnExecPipe() else { continue }
            let sent: Bool = locked {
                guard calls >= 0, owner else { return false }
                var give = PasteboardService.message("give")
                give.set("name", name)
                give.set("type", type)
                give.set("size", UInt64(data.count))
                give.set("data", fd: ends.read)
                return (try? IPC.send(give, on: calls)) != nil
            }
            close(ends.read)
            guard sent else { close(ends.write); continue }
            let written = DispatchSemaphore(value: 0)
            Clipboard.serve(Array(data), to: ends.write) { written.signal() }
            _ = written.wait(timeout: end)
        }
    }

    private func give(up: Void) {
        let first: Bool = locked {
            guard calls >= 0 else { return false }
            close(calls)
            calls = -1
            owner = false
            return true
        }
        guard first else { return }
        pasteboard._attach(nil)
        pasteboard._systemChanged(types: [])
        fallback()
    }
}
