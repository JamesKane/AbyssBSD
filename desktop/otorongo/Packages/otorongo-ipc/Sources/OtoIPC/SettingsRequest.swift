// SPDX-License-Identifier: BSD-2-Clause
//
// What a pane says to `settings-helper`: open the padlock with an
// administrator's name and password, change something with the key that gave,
// or shut the padlock. A plan alone is not a request: whatever runs as an
// administrator can reach the socket, so each change must carry the key.
//
// Wire (version 2): `version u8`, `tag u8`, then
//   1 unlock: name length u8, name, password length u16 big endian, password
//   2 apply:  key length u8 (0, or 32), key, then the plan as `PlanWire` has it
//   3 lock:   key length u8 (32), key
// The reply to an unlock that worked has the key as its message, in hexadecimal.

import Foundation
@_spi(Otorongo) import OtoPlatform
#if canImport(Glibc)
import Glibc
#endif

public enum HelperRequest: Sendable, Equatable {
    /// An administrator's account name and password.
    case unlock(user: String, password: [UInt8])
    /// A change, with the key an unlock gave; empty for root, who needs none.
    case apply(key: [UInt8], SettingsPlan)
    /// Forget the key.
    case lock(key: [UInt8])
}

public enum RequestWire {
    public static let version: UInt8 = 2
    public static let keyLength = 32
    /// The largest request the helper reads.
    public static let maxRequest = 1024

    public static func encode(_ r: HelperRequest) throws -> [UInt8] {
        switch r {
        case .unlock(let user, let password):
            let name = Array(user.utf8)
            guard AuthWire.isPlausibleUserName(name) else { throw PlanError.badField("user") }
            guard password.count <= AuthWire.maxPassword, !password.contains(0) else { throw PlanError.badField("password") }
            var out: [UInt8] = []
            // Room for all of it at once: an array that grew would leave a copy of the password behind.
            out.reserveCapacity(5 + name.count + password.count)
            out += [version, 1, UInt8(name.count)]
            out += name
            out += [UInt8(password.count >> 8), UInt8(password.count & 0xFF)]
            out += password
            return out
        case .apply(let key, let plan):
            guard key.isEmpty || key.count == keyLength else { throw PlanError.badField("key") }
            return try [version, 2, UInt8(key.count)] + key + PlanWire.encode(plan)
        case .lock(let key):
            guard key.count == keyLength else { throw PlanError.badField("key") }
            return [version, 3, UInt8(key.count)] + key
        }
    }

    public static func decode(_ bytes: [UInt8]) throws -> HelperRequest {
        guard bytes.count <= maxRequest else { throw PlanError.badField("request too large") }
        var i = 0
        func take(_ n: Int) throws -> ArraySlice<UInt8> {
            guard bytes.count - i >= n else { throw PlanError.truncated }
            defer { i += n }
            return bytes[i ..< i + n]
        }
        func u8() throws -> UInt8 { try take(1).first! }
        let v = try u8()
        guard v == version else { throw PlanError.unknownVersion(v) }
        let tag = try u8()
        switch tag {
        case 1:
            let name = Array(try take(Int(try u8())))
            guard AuthWire.isPlausibleUserName(name) else { throw PlanError.badField("user") }
            let n = Int(try u8()) << 8 | Int(try u8())
            guard n <= AuthWire.maxPassword else { throw PlanError.badField("password") }
            let password = try take(n)
            guard !password.contains(0) else { throw PlanError.badField("password") }
            guard i == bytes.count else { throw PlanError.trailingBytes }
            return .unlock(user: String(decoding: name, as: UTF8.self), password: Array(password))
        case 2:
            let n = Int(try u8())
            guard n == 0 || n == keyLength else { throw PlanError.badField("key") }
            let key = Array(try take(n))
            return .apply(key: key, try PlanWire.decode(Array(bytes[i...])))
        case 3:
            guard Int(try u8()) == keyLength else { throw PlanError.badField("key") }
            let key = Array(try take(keyLength))
            guard i == bytes.count else { throw PlanError.trailingBytes }
            return .lock(key: key)
        default:
            throw PlanError.unknownTag(tag)
        }
    }

    /// A key as the reply's message has it.
    public static func hex(_ key: [UInt8]) -> String {
        let digits = Array("0123456789abcdef".utf8)
        return String(decoding: key.flatMap { [digits[Int($0 >> 4)], digits[Int($0 & 15)]] }, as: UTF8.self)
    }

    /// The key in a reply's message; nil if it is not one.
    public static func key(hex: String) -> [UInt8]? {
        let digits = Array(hex.utf8)
        guard digits.count == 2 * keyLength else { return nil }
        func value(_ b: UInt8) -> UInt8? {
            switch b {
            case 0x30...0x39: b - 0x30
            case 0x61...0x66: b - 0x57
            default: nil
            }
        }
        var out: [UInt8] = []
        for k in 0 ..< keyLength {
            guard let h = value(digits[2 * k]), let l = value(digits[2 * k + 1]) else { return nil }
            out.append(h << 4 | l)
        }
        return out
    }
}

/// What a pane uses to ask `settings-helper`: one connection per request. Every call waits for the answer, an unlock
/// as long as a password check takes (a refusal, a second or more): that one never on the interface's thread.
public enum SettingsClient {
    public static let defaultPath = "/var/run/otorongo/settings-helper.sock"

    public static var path: String {
        ProcessInfo.processInfo.environment["OTO_SETTINGS_SOCKET"] ?? defaultPath
    }

    /// Open the padlock. When it worked, the key that later requests carry.
    public static func unlock(user: String, password: String, path: String? = nil) throws -> (HelperStatus, String, key: [UInt8]) {
        var secret = Array(password.utf8)
        defer { AuthWire.wipe(&secret) }
        let (s, m) = try exchange(.unlock(user: user, password: secret), seconds: 25, path: path)
        guard s == .done else { return (s, m, []) }
        guard let key = RequestWire.key(hex: m) else { throw PlanError.badField("reply") }
        return (s, "", key)
    }

    /// Ask for `plan`. Throws when the helper cannot be reached or answers nonsense; otherwise its status and message.
    public static func request(_ plan: SettingsPlan, key: [UInt8], path: String? = nil) throws -> (HelperStatus, String) {
        // A service's first start may have keys to make, slowly on a small machine.
        var seconds = 5
        if case .setSharing = plan { seconds = 60 }
        return try exchange(.apply(key: key, plan), seconds: seconds, path: path)
    }

    /// Shut the padlock: the helper forgets the key.
    public static func lock(key: [UInt8], path: String? = nil) throws {
        _ = try exchange(.lock(key: key), seconds: 5, path: path)
    }

    private static func exchange(_ r: HelperRequest, seconds: Int, path: String?) throws -> (HelperStatus, String) {
        var bytes = try RequestWire.encode(r)
        defer { AuthWire.wipe(&bytes) }
        // `release()` and an explicit close: an OwnedFD is closed after its last use, which for `.raw` as the last argument is before the call.
        let sock = try IPC.connect(path: path ?? Self.path).release()
        defer { close(sock) }
        var tv = timeval(tv_sec: seconds, tv_usec: 0)
        _ = unsafe setsockopt(sock, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))
        try UnixSocket.send(sock, bytes, endOfRecord: true)
        let got = try UnixSocket.receive(sock, capacity: 1024, maxDescriptors: 0)
        guard !got.truncated, let reply = HelperReply.parse(got.bytes) else { throw PlanError.badField("reply") }
        return reply
    }
}
