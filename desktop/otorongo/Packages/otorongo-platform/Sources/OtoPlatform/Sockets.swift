// SPDX-License-Identifier: BSD-2-Clause

internal import COtoPlatform
#if canImport(Glibc)
import Glibc
#endif

/// Descriptor passing over unix sockets (SCM_RIGHTS), and who is on the other
/// end. Sends never raise SIGPIPE: a vanished peer is an `EPIPE` error the
/// caller reports.
@_spi(Otorongo)
public enum UnixSocket {
    /// The most descriptors one message may carry.
    public static let maxDescriptors = Int(OTO_MAX_FDS)

    /// Send `bytes` (non-empty) and `descriptors` in one message. Set
    /// `endOfRecord` on `SOCK_SEQPACKET` sockets. Returns the bytes sent.
    @discardableResult
    public static func send(_ socket: Int32, _ bytes: [UInt8], descriptors: [Int32] = [],
                            endOfRecord: Bool = false) throws(SystemError) -> Int {
        guard !bytes.isEmpty, descriptors.count <= maxDescriptors else {
            throw SystemError("sendmsg", errno: EINVAL)
        }
        let n = unsafe bytes.withUnsafeBytes { b in
            unsafe descriptors.withUnsafeBufferPointer { f in
                unsafe oto_sendmsg_fds(socket, b.baseAddress, b.count, f.baseAddress, Int32(f.count),
                                endOfRecord ? Int32(OTO_MSG_EOR) : 0)
            }
        }
        guard n >= 0 else { throw SystemError.last("sendmsg") }
        return Int(n)
    }

    /// What one `recvmsg` delivered.
    public struct Received: Sendable {
        /// Empty when the peer closed the connection.
        public var bytes: [UInt8]
        /// Close-on-exec, and now the caller's to close.
        public var descriptors: [Int32]
        /// The record, or its control data, did not fit and was cut short.
        /// A framing layer must treat this as a protocol error.
        public var truncated: Bool
        public var peerClosed: Bool { bytes.isEmpty && descriptors.isEmpty }
    }

    /// Receive up to `capacity` bytes and up to `maxDescriptors` descriptors.
    ///
    /// For records (`SOCK_SEQPACKET`, the default `detectOversize`), reads one
    /// byte more than `capacity`, so a record larger than `capacity` is
    /// reported `truncated` on every system. FreeBSD 15.1 does not set
    /// MSG_TRUNC on `SOCK_SEQPACKET` and hands the rest of an oversized record
    /// to the next call, so the flag alone cannot be trusted. After a
    /// truncated receive, the connection's framing is gone: close it.
    ///
    /// On a stream, pass `detectOversize: false`: the extra byte would be
    /// taken from whatever follows. `truncated` then means only that control
    /// data (descriptors) was cut short.
    public static func receive(_ socket: Int32, capacity: Int,
                               maxDescriptors max: Int = UnixSocket.maxDescriptors,
                               detectOversize: Bool = true) throws(SystemError) -> Received {
        guard capacity > 0, (0...maxDescriptors).contains(max) else {
            throw SystemError("recvmsg", errno: EINVAL)
        }
        let room = detectOversize ? capacity + 1 : capacity
        var fds = [Int32](repeating: -1, count: maxDescriptors)
        var nfds: Int32 = 0, truncated: Int32 = 0, n = 0
        // Received straight into the array's storage: no zero fill, no copy.
        let bytes = unsafe [UInt8](unsafeUninitializedCapacity: room) { b, count in
            n = unsafe fds.withUnsafeMutableBufferPointer { f in
                unsafe oto_recvmsg_fds(socket, b.baseAddress, room, f.baseAddress, Int32(max), &nfds, &truncated)
            }
            count = Swift.min(Swift.max(n, 0), capacity)
        }
        guard n >= 0 else { throw SystemError.last("recvmsg") }
        return Received(bytes: bytes, descriptors: Array(fds[0..<Int(nfds)]),
                        truncated: truncated != 0 || n > capacity)
    }

    /// Read exactly `count` bytes from a stream, resuming short reads.
    /// Throws `EPIPE` when the peer hangs up first.
    public static func readExactly(_ fd: Int32, _ count: Int) throws(SystemError) -> [UInt8] {
        var failure: SystemError?
        let bytes = unsafe [UInt8](unsafeUninitializedCapacity: count) { b, initialized in
            var off = 0
            while off < count {
                let n = unsafe read(fd, b.baseAddress! + off, count - off)
                if n < 0 {
                    if errno == EINTR { continue }
                    failure = .last("read")
                    break
                }
                if n == 0 { failure = SystemError("read", errno: EPIPE); break }
                off += n
            }
            initialized = off
        }
        if let failure { throw failure }
        return bytes
    }

    /// Accept a connection on a listening socket, close-on-exec from birth
    /// (accept4), resuming EINTR.
    public static func accept(_ listener: Int32) throws(SystemError) -> OwnedFD {
        let c = oto_accept_cloexec(listener)
        guard c >= 0 else { throw SystemError.last("accept") }
        return OwnedFD(c)
    }

    /// Write every byte, resuming short writes.
    public static func sendAll(_ socket: Int32, _ bytes: [UInt8]) throws(SystemError) {
        let rc = unsafe bytes.withUnsafeBytes { unsafe oto_send_all(socket, $0.baseAddress, $0.count) }
        guard rc == 0 else { throw SystemError.last("send") }
    }

    /// Never raise SIGPIPE for this socket, where the system can say so per socket.
    public static func disableSIGPIPE(_ socket: Int32) throws(SystemError) {
        guard oto_socket_nosigpipe(socket) == 0 else { throw SystemError.last("setsockopt") }
    }

    /// The credentials of the process on the other end of a connected socket.
    public struct PeerCredentials: Equatable, Sendable {
        public var uid: UInt32
        public var gid: UInt32
        /// nil where the system does not report it.
        public var pid: Int32?

        public init(uid: UInt32, gid: UInt32, pid: Int32?) {
            self.uid = uid; self.gid = gid; self.pid = pid
        }
    }

    public static func peerCredentials(_ socket: Int32) throws(SystemError) -> PeerCredentials {
        var uid: UInt32 = 0, gid: UInt32 = 0, pid: Int32 = -1
        guard unsafe oto_peer_cred(socket, &uid, &gid, &pid) == 0 else { throw SystemError.last("peer credentials") }
        return PeerCredentials(uid: uid, gid: gid, pid: pid > 0 ? pid : nil)
    }
}
