// SPDX-License-Identifier: BSD-2-Clause
//
// The WindowServer's messages to `dbus-bridge` (ForeignMenuWire, PHASE4
// S6.2), sent without ever making the compositor wait.
//
// Looking a service up asks bootstrapd and waits for its answer, and a
// bridge that is slow to read could hold a send: neither may happen on the
// compositor's thread, which must make its frames. So the compositor only
// records what it wants the bridge to know, the latest message per window,
// and wakes one worker thread through a pipe; the worker looks the bridge
// up, sends each message on a connection of its own (the bridge answers
// none, so a connection carries one message and is closed), and forgets it
// once sent. A message it couldn't deliver (no bridge, or it went) stays
// wanted and is tried again at the next change: nothing is retried on a
// timer.
//
// Only the latest message per window is kept, so a window's `set`s and its
// `clear` never arrive out of order, and a `clear` for a window the bridge
// was never told of is dropped. The worker starts with the first message,
// so a WindowServer no GTK window speaks to has none.
//
// Fork safety: the WindowServer starts no processes, so a second thread
// never meets a fork(2). The worker allocates freely; it shares only the
// Mutex-guarded table and the pipe with the compositor.

import Foundation
import Synchronization
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

final class BridgeSender: Sendable {
    private struct State: Sendable {
        /// What the bridge should be told, per window, in the order wanted.
        var wanted: [UInt64: Wanted] = [:]
        var sequence: UInt64 = 0
        var started = false
        var stopping = false
    }
    struct Wanted: Sendable {
        var sequence: UInt64
        var message: Msg
    }

    private let state = Mutex(State())
    /// The worker sleeps reading `wakeRead`; a byte on `wakeWrite` wakes it,
    /// and its closing ends it.
    private let wakeRead: Int32
    private let wakeWrite: Int32

    init() {
        var fds: [Int32] = [-1, -1]
        let ok = unsafe fds.withUnsafeMutableBufferPointer { unsafe pipe($0.baseAddress!) } == 0
        wakeRead = ok ? fds[0] : -1
        wakeWrite = ok ? fds[1] : -1
        guard ok else { return }
        for fd in fds { _ = fcntl(fd, F_SETFD, FD_CLOEXEC) }
        // A full pipe means the worker is already woken: never wait on it.
        _ = fcntl(wakeWrite, F_SETFL, fcntl(wakeWrite, F_GETFL) | O_NONBLOCK)
    }

    /// Want `message` (a ForeignMenuWire `set` or `clear`) told to the
    /// bridge. Never blocks.
    func post(_ message: Msg) {
        guard wakeWrite >= 0, let window = message.uint64("window") else { return }
        // nil once stopped: the pipe may be closed.
        let start = state.withLock { s -> Bool? in
            guard !s.stopping else { return nil }
            s.sequence += 1
            s.wanted[window] = Wanted(sequence: s.sequence, message: message)
            guard !s.started else { return false }
            s.started = true
            return true
        }
        guard let start else { return }
        if start { Thread.detachNewThread { [self] in run() } }
        var byte: UInt8 = 1
        _ = unsafe write(wakeWrite, &byte, 1)
    }

    /// End the worker. Messages not yet sent are dropped.
    func stop() {
        let started = state.withLock { s -> Bool in
            s.stopping = true
            return s.started
        }
        guard wakeWrite >= 0 else { return }
        close(wakeWrite)
        if !started { close(wakeRead) }
    }

    private func run() {
        var told = Set<UInt64>()        // windows the bridge holds a `set` for
        var buffer = [UInt8](repeating: 0, count: 64)
        while true {
            let n = unsafe buffer.withUnsafeMutableBytes { unsafe read(wakeRead, $0.baseAddress, $0.count) }
            if n < 0 && errno == EINTR { continue }
            if n <= 0 || state.withLock({ $0.stopping }) { break }
            let done = Self.pass(state.withLock { $0.wanted }, told: &told, deliver: Self.deliver)
            state.withLock { s in
                for (window, sequence) in done where s.wanted[window]?.sequence == sequence { s.wanted[window] = nil }
            }
        }
        close(wakeRead)
    }

    /// One pass over what is wanted, oldest first: deliver what the bridge
    /// must hear, until a delivery fails (the bridge isn't there: what is
    /// left to send waits for the next change). A `clear` for a window the
    /// bridge holds nothing for is done without sending, failure or not.
    /// Returns what is done, each with the sequence it was wanted at, so a
    /// newer want stays.
    static func pass(_ wanted: [UInt64: Wanted], told: inout Set<UInt64>,
                     deliver: (Msg) -> Bool) -> [(window: UInt64, sequence: UInt64)] {
        var done: [(window: UInt64, sequence: UInt64)] = []
        var failed = false
        for (window, want) in wanted.sorted(by: { $0.value.sequence < $1.value.sequence }) {
            // An `x11` message is held by the bridge as a `set` is: a `clear` follows it.
            let isSet = want.message.string("op") == "set" || want.message.string("op") == "x11"
            if isSet || told.contains(window) {
                if failed { continue }
                guard deliver(want.message) else { failed = true; continue }
            }
            if isSet { told.insert(window) } else { told.remove(window) }
            done.append((window, want.sequence))
        }
        return done
    }

    /// One message on a connection of its own; whether it went.
    private static func deliver(_ message: Msg) -> Bool {
        do {
            // `release()` and an explicit close, not `connection.raw`: an OwnedFD is closed after its last use, which for
            // `IPC.send(on: connection.raw)` is before the call (EBADF in an optimised build, and the message was lost).
            let fd = try Bootstrap.lookUp(ForeignMenuWire.serviceName).release()
            defer { close(fd) }
            Bootstrap.applyTimeouts(fd, seconds: 2)
            try? UnixSocket.disableSIGPIPE(fd)
            try IPC.send(message, on: fd)
            return true
        } catch {
            ServerLog.say("the bridge did not take a message: \(error)")
            return false
        }
    }
}
