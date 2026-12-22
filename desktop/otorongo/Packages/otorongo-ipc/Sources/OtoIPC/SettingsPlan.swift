// SPDX-License-Identifier: BSD-2-Clause
//
// `settings-helper`'s requests (PHASE6 P6.0b), in OtoIPC so that a pane and the
// helper share one wire. Anything system-wide that a
// System Preferences pane changes goes to the helper as one *plan*: a closed
// enumeration, never a command line. A plan is parsed from bytes with every
// field checked, so that what reaches the executor can be applied as it is.
//
// Wire (version 1): `version u8`, `tag u8`, then the tag's fields; a string is
// a `u16` big-endian length and that many UTF-8 bytes (at most 255).

import Foundation
@_spi(Otorongo) import OtoPlatform
#if canImport(Glibc)
import Glibc
#endif

public enum SharingService: UInt8, Sendable, Equatable, CaseIterable {
    case remoteLogin = 1
}

public enum SettingsPlan: Sendable, Equatable {
    /// Set the clock, in seconds since the epoch (UTC).
    case setTime(epochSeconds: Int64)
    /// Choose the time zone by its Olson name, such as `America/Chicago`.
    case setTimeZone(String)
    /// The host name, as DNS spells it.
    case setHostName(String)
    /// Turn a sharing service on or off.
    case setSharing(SharingService, enabled: Bool)
}

public enum PlanError: Error, Equatable, Sendable {
    case truncated
    case unknownVersion(UInt8)
    case unknownTag(UInt8)
    case badField(String)
    case trailingBytes
}

public enum PlanWire {
    public static let version: UInt8 = 1
    static let maxString = 255

    // MARK: Checks, shared by encoding and decoding

    /// An Olson zone name: letters, digits and `_+-` in `/`-separated parts, none empty or starting with a dot.
    public static func isValidTimeZone(_ s: String) -> Bool {
        let bytes = Array(s.utf8)
        guard !bytes.isEmpty, bytes.count <= 64 else { return false }
        for part in bytes.split(separator: UInt8(ascii: "/"), omittingEmptySubsequences: false) {
            guard !part.isEmpty, part.first != UInt8(ascii: ".") else { return false }
            for b in part {
                let ok = (b >= 0x30 && b <= 0x39) || (b >= 0x41 && b <= 0x5A) || (b >= 0x61 && b <= 0x7A)
                    || b == UInt8(ascii: "_") || b == UInt8(ascii: "+") || b == UInt8(ascii: "-")
                if !ok { return false }
            }
        }
        return true
    }

    /// A host name: labels of letters, digits and hyphens, none starting or ending with a hyphen, at most 63 each and 253 in all.
    public static func isValidHostName(_ s: String) -> Bool {
        let bytes = Array(s.utf8)
        guard !bytes.isEmpty, bytes.count <= 253 else { return false }
        for label in bytes.split(separator: UInt8(ascii: "."), omittingEmptySubsequences: false) {
            guard !label.isEmpty, label.count <= 63,
                  label.first != UInt8(ascii: "-"), label.last != UInt8(ascii: "-") else { return false }
            for b in label {
                let ok = (b >= 0x30 && b <= 0x39) || (b >= 0x41 && b <= 0x5A) || (b >= 0x61 && b <= 0x7A) || b == UInt8(ascii: "-")
                if !ok { return false }
            }
        }
        return true
    }

    // MARK: Encoding

    public static func encode(_ plan: SettingsPlan) throws -> [UInt8] {
        var out: [UInt8] = [version]
        switch plan {
        case .setTime(let t):
            out.append(1)
            let v = UInt64(bitPattern: t)
            for shift in stride(from: 56, through: 0, by: -8) { out.append(UInt8((v >> UInt64(shift)) & 0xFF)) }
        case .setTimeZone(let z):
            guard isValidTimeZone(z) else { throw PlanError.badField("time zone") }
            out.append(2); try appendString(z, to: &out)
        case .setHostName(let h):
            guard isValidHostName(h) else { throw PlanError.badField("host name") }
            out.append(3); try appendString(h, to: &out)
        case .setSharing(let s, let on):
            out.append(4); out.append(s.rawValue); out.append(on ? 1 : 0)
        }
        return out
    }

    static func appendString(_ s: String, to out: inout [UInt8]) throws {
        let b = Array(s.utf8)
        guard b.count <= maxString else { throw PlanError.badField("string too long") }
        out.append(UInt8(b.count >> 8)); out.append(UInt8(b.count & 0xFF))
        out.append(contentsOf: b)
    }

    // MARK: Decoding

    public static func decode(_ bytes: [UInt8]) throws -> SettingsPlan {
        var i = 0
        func u8() throws -> UInt8 {
            guard i < bytes.count else { throw PlanError.truncated }
            defer { i += 1 }
            return bytes[i]
        }
        func string() throws -> String {
            let n = Int(try u8()) << 8 | Int(try u8())
            guard n <= maxString else { throw PlanError.badField("string too long") }
            guard bytes.count - i >= n else { throw PlanError.truncated }
            let slice = bytes[i ..< i + n]
            i += n
            guard let s = String(validating: slice, as: UTF8.self) else {
                throw PlanError.badField("not UTF-8")
            }
            return s
        }
        let v = try u8()
        guard v == version else { throw PlanError.unknownVersion(v) }
        let plan: SettingsPlan
        switch try u8() {
        case 1:
            var t: UInt64 = 0
            for _ in 0 ..< 8 { t = t << 8 | UInt64(try u8()) }
            plan = .setTime(epochSeconds: Int64(bitPattern: t))
        case 2:
            let z = try string()
            guard isValidTimeZone(z) else { throw PlanError.badField("time zone") }
            plan = .setTimeZone(z)
        case 3:
            let h = try string()
            guard isValidHostName(h) else { throw PlanError.badField("host name") }
            plan = .setHostName(h)
        case 4:
            guard let s = SharingService(rawValue: try u8()) else { throw PlanError.badField("sharing service") }
            let on = try u8()
            guard on <= 1 else { throw PlanError.badField("flag") }
            plan = .setSharing(s, enabled: on == 1)
        case let t:
            throw PlanError.unknownTag(t)
        }
        guard i == bytes.count else { throw PlanError.trailingBytes }
        return plan
    }
}

/// The helper's answer.
public enum HelperStatus: UInt8, Sendable, Equatable {
    case done = 0
    /// The caller is not root and not in `wheel`.
    case notPermitted = 1
    /// The request did not decode as a plan.
    case invalid = 2
    /// The plan was valid and permitted, and applying it failed.
    case failed = 3
}

/// Response (bytes): `status u8`, then a message as a `u16` length and UTF-8.
public enum HelperReply {
    public static func encode(_ status: HelperStatus, _ message: String) -> [UInt8] {
        let m = Array(message.utf8.prefix(255))
        return [status.rawValue, UInt8(m.count >> 8), UInt8(m.count & 0xFF)] + m
    }

    public static func parse(_ bytes: [UInt8]) -> (HelperStatus, String)? {
        guard bytes.count >= 3, let s = HelperStatus(rawValue: bytes[0]) else { return nil }
        let n = Int(bytes[1]) << 8 | Int(bytes[2])
        guard bytes.count == 3 + n, let m = String(validating: bytes[3...], as: UTF8.self) else { return nil }
        return (s, m)
    }
}

/// What a pane uses to ask `settings-helper`: one connection per plan.
public enum SettingsClient {
    public static let defaultPath = "/var/run/otorongo/settings-helper.sock"

    public static var path: String {
        ProcessInfo.processInfo.environment["OTO_SETTINGS_SOCKET"] ?? defaultPath
    }

    /// Ask for `plan`. Throws when the helper cannot be reached or answers nonsense; otherwise its status and message.
    public static func request(_ plan: SettingsPlan, path: String? = nil) throws -> (HelperStatus, String) {
        let bytes = try PlanWire.encode(plan)
        // `release()` and an explicit close: an OwnedFD is closed after its last use, which for `.raw` as the last argument is before the call.
        let sock = try IPC.connect(path: path ?? Self.path).release()
        defer { close(sock) }
        // A service's first start may have keys to make, slowly on a small machine.
        var seconds = 5
        if case .setSharing = plan { seconds = 60 }
        var tv = timeval(tv_sec: seconds, tv_usec: 0)
        _ = unsafe setsockopt(sock, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))
        try UnixSocket.send(sock, bytes, endOfRecord: true)
        let got = try UnixSocket.receive(sock, capacity: 1024, maxDescriptors: 0)
        guard !got.truncated, let reply = HelperReply.parse(got.bytes) else { throw PlanError.badField("reply") }
        return reply
    }
}
