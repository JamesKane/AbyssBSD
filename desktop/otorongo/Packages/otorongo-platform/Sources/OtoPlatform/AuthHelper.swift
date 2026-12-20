// SPDX-License-Identifier: BSD-2-Clause
//
// The privileged authentication helper's protocol and its client (docs/AUTH-HELPER.md).
//
// The login window and the lock screen run as the session user, and on FreeBSD that user cannot read master.passwd,
// so PAM's `pam_unix` refuses everybody there. `otorongo-auth-helper` (a root daemon started by rc) answers the PAM
// conversation instead. This file is both ends' shared part: the bytes of one request and one reply (parsed as bytes,
// never as text), and the client that PAM.authenticate uses when the helper's socket exists.
//
//   request  'O' 'A' 'Q' version(1)  serviceLen u8, service  userLen u8, user  passwordLen u16 big endian, password
//   reply    'O' 'A' 'R' version(1)  status u8 (0 accepted, 1 denied, 2 error)  messageLen u8, message
//
// One request and one reply, each one record on a SOCK_SEQPACKET connection, at most `maxRecord` bytes. The
// password exists only in the request; no reply, log or message ever carries it.

internal import COtoPlatform
#if canImport(Glibc)
import Glibc
#endif

@_spi(Otorongo)
public enum AuthWire {
    /// The largest record either side sends or accepts.
    public static let maxRecord = 1024
    public static let maxService = 32
    public static let maxUser = 64
    public static let maxPassword = 512
    public static let maxMessage = 80
    /// The only PAM service the helper answers for.
    public static let service = "otorongo"
    public static let version: UInt8 = 1

    /// What the helper decided.
    public enum Status: UInt8, Equatable, Sendable {
        case accepted = 0
        case denied = 1
        case error = 2
    }

    public enum Failure: Error, Equatable, Sendable {
        case truncated
        case badMagic
        case unknownVersion(UInt8)
        case tooLong(String)
        case badField(String)
        case trailingBytes
    }

    /// One request, as bytes. `service` and `user` are plain names (no NUL, no control characters); the password is
    /// any bytes without a NUL (PAM's conversation passes it as a C string). The caller wipes the arrays it gave.
    public struct Request: Equatable, Sendable {
        public var service: [UInt8]
        public var user: [UInt8]
        public var password: [UInt8]
        public init(service: [UInt8], user: [UInt8], password: [UInt8]) {
            self.service = service; self.user = user; self.password = password
        }

        /// Overwrite the secret. Called when the request has been used.
        public mutating func wipe() {
            AuthWire.wipe(&password)
        }
    }

    /// Overwrite `bytes` with zeros in a way the optimiser keeps.
    public static func wipe(_ bytes: inout [UInt8]) {
        let n = bytes.count
        unsafe bytes.withUnsafeMutableBytes { raw in
            guard let base = raw.baseAddress else { return }
            unsafe oto_wipe(base, n)
        }
        bytes.removeAll(keepingCapacity: false)
    }

    public static func encode(_ r: Request) throws(Failure) -> [UInt8] {
        guard r.service.count <= maxService else { throw .tooLong("service") }
        guard r.user.count <= maxUser else { throw .tooLong("user") }
        guard r.password.count <= maxPassword else { throw .tooLong("password") }
        guard !r.user.isEmpty else { throw .badField("user") }
        guard !r.service.contains(0), !r.user.contains(0), !r.password.contains(0) else { throw .badField("NUL") }
        var out: [UInt8] = [0x4F, 0x41, 0x51, version]
        out.reserveCapacity(8 + r.service.count + r.user.count + r.password.count)
        out.append(UInt8(r.service.count)); out += r.service
        out.append(UInt8(r.user.count)); out += r.user
        out.append(UInt8(r.password.count >> 8)); out.append(UInt8(r.password.count & 0xFF)); out += r.password
        return out
    }

    public static func decode(_ bytes: [UInt8]) throws(Failure) -> Request {
        guard bytes.count <= maxRecord else { throw .tooLong("request") }
        guard bytes.count >= 4 else { throw .truncated }
        guard bytes[0] == 0x4F, bytes[1] == 0x41, bytes[2] == 0x51 else { throw .badMagic }
        guard bytes[3] == version else { throw .unknownVersion(bytes[3]) }
        var i = 4
        func take(_ n: Int) throws(Failure) -> [UInt8] {
            guard n >= 0, bytes.count - i >= n else { throw .truncated }
            defer { i += n }
            return Array(bytes[i..<(i + n)])
        }
        let sl = Int(try take(1)[0])
        guard sl <= maxService else { throw .tooLong("service") }
        let service = try take(sl)
        let ul = Int(try take(1)[0])
        guard ul <= maxUser else { throw .tooLong("user") }
        let user = try take(ul)
        let pb = try take(2)
        let pl = Int(pb[0]) << 8 | Int(pb[1])
        guard pl <= maxPassword else { throw .tooLong("password") }
        let password = try take(pl)
        guard i == bytes.count else { throw .trailingBytes }
        return Request(service: service, user: user, password: password)
    }

    /// A reply. The message is for people and logs: ASCII, cut to `maxMessage`, and never anything the client sent.
    public static func encodeReply(_ status: Status, _ message: String = "") -> [UInt8] {
        let text = Array(message.utf8.filter { $0 >= 0x20 && $0 < 0x7F }.prefix(maxMessage))
        return [0x4F, 0x41, 0x52, version, status.rawValue, UInt8(text.count)] + text
    }

    public static func decodeReply(_ bytes: [UInt8]) throws(Failure) -> (Status, String) {
        guard bytes.count >= 6 else { throw .truncated }
        guard bytes[0] == 0x4F, bytes[1] == 0x41, bytes[2] == 0x52 else { throw .badMagic }
        guard bytes[3] == version else { throw .unknownVersion(bytes[3]) }
        guard let status = Status(rawValue: bytes[4]) else { throw .badField("status") }
        let n = Int(bytes[5])
        guard n <= maxMessage else { throw .tooLong("message") }
        guard bytes.count == 6 + n else { throw bytes.count < 6 + n ? .truncated : .trailingBytes }
        return (status, String(decoding: bytes[6...], as: UTF8.self))
    }

    /// A user name the helper will look up at all: a letter, digit or one of `._-` (and `@` for domains), not starting
    /// with `-`. Anything else cannot be an account, and is not passed to PAM.
    public static func isPlausibleUserName(_ name: [UInt8]) -> Bool {
        guard !name.isEmpty, name.count <= maxUser, name[0] != 0x2D else { return false }
        return name.allSatisfy { b in
            (b >= 0x30 && b <= 0x39) || (b >= 0x41 && b <= 0x5A) || (b >= 0x61 && b <= 0x7A)
                || b == 0x2E || b == 0x5F || b == 0x2D || b == 0x40
        }
    }
}

/// The client of `otorongo-auth-helper`.
@_spi(Otorongo)
public enum AuthHelperClient {
    public static let defaultPath = "/var/run/otorongo/auth.sock"

    /// The socket's path: `OTO_AUTH_SOCKET`, else the default.
    public static func socketPath(environment: [String: String]) -> String {
        if let p = environment["OTO_AUTH_SOCKET"], !p.isEmpty { return p }
        return defaultPath
    }

    /// Whether something is at `path` that is a socket (the helper may still be gone: a crash leaves the file).
    public static func isPresent(at path: String) -> Bool {
        var st = stat()
        return unsafe stat(path, &st) == 0 && (st.st_mode & S_IFMT) == S_IFSOCK
    }

    public enum Outcome: Equatable, Sendable {
        case answered(AuthWire.Status, String)
        /// Nobody answers at the path (no socket, or nothing listening): the caller may use PAM itself.
        case noHelper
        /// Something answered wrongly or too slowly.
        case failed(String)
    }

    /// Connect to the helper at `path`, ask, and wait up to `timeoutMilliseconds` for the answer.
    public static func authenticate(path: String, user: String, password: String,
                                    service: String = AuthWire.service,
                                    timeoutMilliseconds: Int32 = 20_000) -> Outcome {
        let s = socket(AF_UNIX, Int32(SOCK_SEQPACKET.rawValue) | Int32(SOCK_CLOEXEC.rawValue) | Int32(SOCK_NONBLOCK.rawValue), 0)
        guard s >= 0 else { return .failed("socket: \(SystemError.text(errno))") }
        defer { close(s) }
        return authenticate(connectedTo: s, path: path, user: user, password: password, service: service,
                            timeoutMilliseconds: timeoutMilliseconds)
    }

    private static func authenticate(connectedTo s: Int32, path: String, user: String, password: String, service: String,
                                     timeoutMilliseconds: Int32) -> Outcome {
        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let name = Array(path.utf8)
        let capacity = MemoryLayout.size(ofValue: addr.sun_path)
        guard name.count < capacity else { return .failed("socket path too long") }
        unsafe withUnsafeMutableBytes(of: &addr.sun_path) { raw in
            unsafe raw.copyBytes(from: name)
            unsafe raw[name.count] = 0
        }
        let rc = unsafe withUnsafePointer(to: &addr) { p in
            unsafe p.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                unsafe connect(s, $0, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        if rc != 0 {
            let e = errno
            // Absent, refused (a stale file) or not a socket: there is no helper. A full queue (EAGAIN) is a helper
            // that is busy, not one that is missing.
            if e == ENOENT || e == ECONNREFUSED || e == ENOTSOCK || e == EACCES { return .noHelper }
            return .failed("connect: \(SystemError.text(e))")
        }
        return converse(on: s, user: user, password: password, service: service, timeoutMilliseconds: timeoutMilliseconds)
    }

    /// The conversation on a connected, non-blocking record socket (also what the tests drive over a socket pair).
    public static func converse(on s: Int32, user: String, password: String, service: String = AuthWire.service,
                                timeoutMilliseconds: Int32) -> Outcome {
        var request = AuthWire.Request(service: Array(service.utf8), user: Array(user.utf8), password: Array(password.utf8))
        defer { request.wipe() }
        var record: [UInt8]
        do { record = try AuthWire.encode(request) } catch { return .failed("request: \(error)") }
        defer { AuthWire.wipe(&record) }
        do { try UnixSocket.send(s, record, endOfRecord: true) } catch { return .failed("\(error)") }
        // Overwrite the record now: it is not needed after it is sent.
        AuthWire.wipe(&record)
        var pfd = pollfd(fd: s, events: Int16(POLLIN), revents: 0)
        let deadline = monotonicMilliseconds() + Int64(timeoutMilliseconds)
        while true {
            let left = deadline - monotonicMilliseconds()
            if left <= 0 { return .failed("the helper did not answer in time") }
            let n = unsafe poll(&pfd, 1, Int32(min(left, Int64(Int32.max))))
            if n < 0 { if errno == EINTR { continue }; return .failed("poll: \(SystemError.text(errno))") }
            if n == 0 { continue }
            do {
                let got = try UnixSocket.receive(s, capacity: AuthWire.maxRecord, maxDescriptors: 0)
                for fd in got.descriptors { close(fd) }
                if got.peerClosed { return .failed("the helper hung up") }
                if got.truncated { return .failed("the helper's answer was too large") }
                let (status, message) = try AuthWire.decodeReply(got.bytes)
                return .answered(status, message)
            } catch let e as SystemError {
                if e.errno == EAGAIN || e.errno == EINTR { continue }
                return .failed("\(e)")
            } catch {
                return .failed("the helper's answer was malformed")
            }
        }
    }

    private static func monotonicMilliseconds() -> Int64 {
        var ts = timespec()
        unsafe clock_gettime(CLOCK_MONOTONIC, &ts)
        return Int64(ts.tv_sec) * 1000 + Int64(ts.tv_nsec) / 1_000_000
    }
}
