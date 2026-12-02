// SPDX-License-Identifier: BSD-2-Clause
//
// The bytes `pbs` moves itself: reading its copy in from a pipe, and writing
// it out to one. All of it without blocking, on `pbs`'s one thread: whoever
// is at the other end may say nothing, say it a byte at a time, say too much,
// never read, or go. No threads, timers or dispatch sources: the caller polls
// the descriptors until the next deadline and says what became of them.

#if canImport(Glibc)
import Glibc
#endif

public struct TransferLimits: Sendable {
    /// At most this many at once; one more fails at once.
    public var count = 64
    /// The most a collection takes.
    public var bytes = 16 << 20
    /// How long one may move nothing, and take in all (**Proposed**).
    public var idle = Duration.seconds(5)
    public var total = Duration.seconds(30)
    public init() {}
}

public struct Transfers {
    /// A collection that has ended: nil bytes when it didn't all come.
    public struct Collected: Equatable {
        public let key: Int
        public let bytes: [UInt8]?
    }

    private struct Transfer {
        /// Nil for a write.
        let key: Int?
        var bytes: [UInt8]
        var offset = 0
        var idleBy: ContinuousClock.Instant
        let endBy: ContinuousClock.Instant
    }

    private var active: [Int32: Transfer] = [:]
    private let limits: TransferLimits

    /// Writing to a reader that has gone must be an error, not the end of the
    /// process.
    public init(limits: TransferLimits = .init()) {
        self.limits = limits
        signal(SIGPIPE, SIG_IGN)
    }

    public var count: Int { active.count }

    /// Read `fd` to its end. It is closed here. What is returned has ended
    /// already.
    public mutating func collect(_ fd: Int32, key: Int, now: ContinuousClock.Instant = .now) -> Collected? {
        guard start(fd, Transfer(key: key, bytes: [], idleBy: now + limits.idle, endBy: now + limits.total)) else {
            return Collected(key: key, bytes: nil)
        }
        return nil
    }

    /// Write `bytes` to `fd` and close it.
    public mutating func write(_ bytes: [UInt8], to fd: Int32, now: ContinuousClock.Instant = .now) {
        _ = start(fd, Transfer(key: nil, bytes: bytes, idleBy: now + limits.idle, endBy: now + limits.total))
    }

    private mutating func start(_ fd: Int32, _ transfer: Transfer) -> Bool {
        let flags = fcntl(fd, F_GETFL, 0)
        guard active.count < limits.count, flags >= 0, fcntl(fd, F_SETFL, flags | O_NONBLOCK) >= 0 else {
            close(fd)
            return false
        }
        active[fd] = transfer
        return true
    }

    /// What to wait on.
    public var descriptors: [pollfd] {
        active.map { pollfd(fd: $0.key, events: Int16($0.value.key == nil ? POLLOUT : POLLIN), revents: 0) }
    }

    /// When one next runs out of time, if there is any.
    public var nextDeadline: ContinuousClock.Instant? {
        active.values.map { min($0.idleBy, $0.endBy) }.min()
    }

    /// `fd` is ready (or its far end has gone): move what can be moved.
    public mutating func ready(_ fd: Int32, now: ContinuousClock.Instant = .now) -> Collected? {
        guard var transfer = active[fd] else { return nil }
        if let key = transfer.key {
            var buffer = [UInt8](repeating: 0, count: 65536)
            // A flood is taken a piece at a time: the others wait no longer
            // than that.
            let n = unsafe buffer.withUnsafeMutableBytes { unsafe read(fd, $0.baseAddress, $0.count) }
            if n < 0, errno == EAGAIN || errno == EINTR { return nil }
            if n < 0 || transfer.bytes.count + max(n, 0) > limits.bytes {
                return end(fd, Collected(key: key, bytes: nil))
            }
            if n == 0 { return end(fd, Collected(key: key, bytes: transfer.bytes)) }
            transfer.bytes += buffer[0..<n]
        } else {
            let left = transfer.bytes.count - transfer.offset
            if left > 0 {
                let n = unsafe transfer.bytes.withUnsafeBytes {
                    unsafe Glibc.write(fd, $0.baseAddress! + transfer.offset, left)
                }
                if n < 0, errno == EAGAIN || errno == EINTR { return nil }
                if n <= 0 { return end(fd, nil) }
                transfer.offset += n
            }
            if transfer.offset == transfer.bytes.count { return end(fd, nil) }
        }
        transfer.idleBy = now + limits.idle
        active[fd] = transfer
        return nil
    }

    /// End those that are out of time.
    public mutating func expire(now: ContinuousClock.Instant = .now) -> [Collected] {
        let late = active.filter { min($0.value.idleBy, $0.value.endBy) <= now }
        return late.keys.sorted().compactMap { fd in
            end(fd, active[fd]?.key.map { Collected(key: $0, bytes: nil) })
        }
    }

    private mutating func end(_ fd: Int32, _ result: Collected?) -> Collected? {
        active[fd] = nil
        close(fd)
        return result
    }
}
