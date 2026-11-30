// SPDX-License-Identifier: BSD-2-Clause
//
// Transfers against a far end that misbehaves. Time is given, not waited for.

import Testing
@testable import PasteboardCore
@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

private func ends() throws -> (read: Int32, write: Int32) { try Platform.closeOnExecPipe() }

private func send(_ bytes: [UInt8], _ fd: Int32) { _ = bytes.withUnsafeBytes { write(fd, $0.baseAddress, $0.count) } }

/// Whether `fd`, a pipe's end, has had its other end closed: its number may
/// already be another's, so the far side is what is asked.
private func ended(_ fd: Int32) -> Bool {
    var p = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
    return poll(&p, 1, 0) > 0 && p.revents & Int16(POLLHUP | POLLERR) != 0
}

/// Serve whatever is ready now.
private func turn(_ transfers: inout Transfers, now: ContinuousClock.Instant = .now) -> [Transfers.Collected] {
    var ready = transfers.descriptors
    if ready.isEmpty { return [] }
    guard poll(&ready, nfds_t(ready.count), 0) > 0 else { return [] }
    return ready.filter { $0.revents != 0 }.compactMap { transfers.ready($0.fd, now: now) }
}

struct TransfersTests {
    private func limits(_ change: (inout TransferLimits) -> Void = { _ in }) -> TransferLimits {
        var l = TransferLimits()
        l.idle = .seconds(5); l.total = .seconds(30)
        change(&l)
        return l
    }

    @Test func collectsToTheEnd() throws {
        var transfers = Transfers(limits: limits())
        let p = try ends()
        #expect(transfers.collect(p.read, key: 1) == nil)
        #expect(turn(&transfers) == [], "nothing said yet, and no waiting for it")
        send([1, 2], p.write)
        #expect(turn(&transfers) == [])
        send([3], p.write)
        close(p.write)
        var done: [Transfers.Collected] = []
        for _ in 0..<3 where done.isEmpty { done = turn(&transfers) }
        #expect(done == [.init(key: 1, bytes: [1, 2, 3])] && transfers.count == 0)
    }

    @Test func aSilentSenderRunsOutOfTime() throws {
        var transfers = Transfers(limits: limits())
        let p = try ends()
        defer { close(p.write) }
        let began = ContinuousClock.now
        _ = transfers.collect(p.read, key: 1, now: began)
        #expect(transfers.nextDeadline == began + .seconds(5))
        #expect(transfers.expire(now: began + .seconds(4)) == [])
        #expect(transfers.expire(now: began + .seconds(5)) == [.init(key: 1, bytes: nil)])
        #expect(ended(p.write) && transfers.nextDeadline == nil)
    }

    /// A byte now and then is never silent, and still has an end.
    @Test func aTricklingSenderRunsOutOfTimeInAll() throws {
        var transfers = Transfers(limits: limits())
        let p = try ends()
        defer { close(p.write) }
        let began = ContinuousClock.now
        _ = transfers.collect(p.read, key: 1, now: began)
        for second in stride(from: 4, to: 30, by: 4) {
            send([1], p.write)
            _ = turn(&transfers, now: began + .seconds(second))
            #expect(transfers.expire(now: began + .seconds(second)) == [])
        }
        #expect(transfers.expire(now: began + .seconds(30)) == [.init(key: 1, bytes: nil)])
    }

    @Test func aFloodIsCutOffAndTakenAPieceAtATime() throws {
        var transfers = Transfers(limits: limits { $0.bytes = 100 })
        let p = try ends()
        defer { close(p.write) }
        _ = transfers.collect(p.read, key: 1)
        send(Array(repeating: 0, count: 101), p.write)
        #expect(turn(&transfers) == [.init(key: 1, bytes: nil)])
        #expect(ended(p.write))
    }

    @Test func writesWhatItCanAndGivesUpOnAReaderThatTakesNothing() throws {
        var transfers = Transfers(limits: limits())
        let p = try ends()
        defer { close(p.read) }
        let began = ContinuousClock.now
        transfers.write(Array(repeating: 7, count: 1 << 20), to: p.write, now: began)
        for _ in 0..<4 { _ = turn(&transfers, now: began) }
        #expect(transfers.count == 1, "the pipe is full and nothing waits on it")
        #expect(transfers.expire(now: began + .seconds(5)) == [])
        #expect(transfers.count == 0)
    }

    @Test func aReaderThatHasGoneEndsOnlyTheWrite() throws {
        var transfers = Transfers(limits: limits())
        let p = try ends()
        close(p.read)
        transfers.write([1, 2, 3], to: p.write)
        _ = turn(&transfers)
        #expect(transfers.count == 0)
    }

    @Test func allIsWrittenAndClosed() throws {
        var transfers = Transfers(limits: limits())
        let p = try ends()
        defer { close(p.read) }
        let sent = (0..<200_000).map { UInt8(truncatingIfNeeded: $0) }
        transfers.write(sent, to: p.write)
        var got: [UInt8] = [], buffer = [UInt8](repeating: 0, count: 65536)
        while true {
            _ = turn(&transfers)
            let n = buffer.withUnsafeMutableBytes { read(p.read, $0.baseAddress, $0.count) }
            if n <= 0 { break }
            got += buffer[0..<n]
        }
        #expect(got == sent && transfers.count == 0)
    }

    @Test func oneTooManyFailsAtOnce() throws {
        var transfers = Transfers(limits: limits { $0.count = 1 })
        let a = try ends(), b = try ends()
        defer { close(a.write); close(b.write) }
        #expect(transfers.collect(a.read, key: 1) == nil)
        #expect(transfers.collect(b.read, key: 2) == .init(key: 2, bytes: nil))
        #expect(ended(b.write) && transfers.count == 1)
    }
}
