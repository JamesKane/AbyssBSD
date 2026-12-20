// SPDX-License-Identifier: BSD-2-Clause
//
// The authentication helper's protocol and client (docs/AUTH-HELPER.md), with no PAM and no root: the codec, its limits,
// the client against a socket pair (the reply is queued before the client asks, so no second thread is needed) and
// against a socket file under ~/.cache/pam-helper.

import Foundation
import Testing
@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

private func request(_ user: String = "oto", _ password: String = "open-sesame", service: String = "otorongo") -> AuthWire.Request {
    .init(service: Array(service.utf8), user: Array(user.utf8), password: Array(password.utf8))
}

private func pair() -> (Int32, Int32) {
    var fds: [Int32] = [0, 0]
    let rc = unsafe socketpair(AF_UNIX, Int32(SOCK_SEQPACKET.rawValue) | Int32(SOCK_NONBLOCK.rawValue), 0, &fds)
    precondition(rc == 0)
    return (fds[0], fds[1])
}

@Suite struct AuthWireTests {
    @Test func aRequestRoundTrips() throws {
        let r = request("alice", "p\u{e4}ss word")
        #expect(try AuthWire.decode(AuthWire.encode(r)) == r)
        let empty = request("a", "")
        #expect(try AuthWire.decode(AuthWire.encode(empty)) == empty)
    }

    @Test func theLimitsAreEnforcedBothWays() throws {
        let big = request(String(repeating: "u", count: 65))
        #expect(throws: AuthWire.Failure.tooLong("user")) { try AuthWire.encode(big) }
        let pw = request("oto", String(repeating: "x", count: 513))
        #expect(throws: AuthWire.Failure.tooLong("password")) { try AuthWire.encode(pw) }
        let ok = try AuthWire.encode(request("oto", String(repeating: "x", count: 512)))
        #expect(ok.count <= AuthWire.maxRecord)
        #expect(throws: AuthWire.Failure.tooLong("request")) { try AuthWire.decode(ok + [UInt8](repeating: 0, count: 1024)) }
        // A password length that promises more than there is
        var lie = try AuthWire.encode(request("oto", "abc"))
        lie[lie.count - 4] = 0x01
        #expect(throws: AuthWire.Failure.self) { try AuthWire.decode(lie) }
    }

    @Test func badBytesAreRefusedNotGuessed() throws {
        #expect(throws: AuthWire.Failure.truncated) { try AuthWire.decode([]) }
        #expect(throws: AuthWire.Failure.badMagic) { try AuthWire.decode([1, 2, 3, 1]) }
        #expect(throws: AuthWire.Failure.unknownVersion(7)) { try AuthWire.decode([0x4F, 0x41, 0x51, 7]) }
        #expect(throws: AuthWire.Failure.trailingBytes) { try AuthWire.decode(AuthWire.encode(request()) + [0]) }
        #expect(throws: AuthWire.Failure.truncated) { try AuthWire.decode(Array(AuthWire.encode(request()).dropLast())) }
        #expect(throws: AuthWire.Failure.badField("NUL")) { try AuthWire.encode(request("oto", "a\u{0}b")) }
        #expect(throws: AuthWire.Failure.badField("user")) { try AuthWire.encode(request("", "x")) }
    }

    @Test func repliesRoundTripAndCarryOnlyPrintableAscii() throws {
        for s in [AuthWire.Status.accepted, .denied, .error] {
            let (got, msg) = try AuthWire.decodeReply(AuthWire.encodeReply(s, "no \u{1B}[31mway\n"))
            #expect(got == s && msg == "no [31mway")
        }
        #expect(AuthWire.encodeReply(.error, String(repeating: "m", count: 500)).count == 6 + AuthWire.maxMessage)
        #expect(throws: AuthWire.Failure.badField("status")) { try AuthWire.decodeReply([0x4F, 0x41, 0x52, 1, 9, 0]) }
    }

    @Test func plausibleUserNames() {
        for good in ["oto", "j.kane", "a_b-c", "user1", "x@y"] { #expect(AuthWire.isPlausibleUserName(Array(good.utf8)), "\(good)") }
        for bad in ["", "-r", "a b", "a/b", "a:b", "a\u{0}", "é", String(repeating: "a", count: 65)] {
            #expect(!AuthWire.isPlausibleUserName(Array(bad.utf8)), "\(bad)")
        }
    }

    @Test func wipeZeroesAndEmpties() {
        var secret = Array("hunter2".utf8)
        AuthWire.wipe(&secret)
        #expect(secret.isEmpty)
    }
}

@Suite struct AuthHelperClientTests {
    @Test func theRequestOnTheWireHasThePasswordOnlyInItsField() throws {
        let (client, server) = pair()
        defer { close(client); close(server) }
        try UnixSocket.send(server, AuthWire.encodeReply(.accepted), endOfRecord: true)
        let out = AuthHelperClient.converse(on: client, user: "oto", password: "open-sesame", timeoutMilliseconds: 500)
        #expect(out == .answered(.accepted, ""))
        let got = try UnixSocket.receive(server, capacity: 1024, maxDescriptors: 0)
        let decoded = try AuthWire.decode(got.bytes)
        #expect(decoded == request())
    }

    @Test func deniedAndErrorAreTheHelpersAnswers() throws {
        for (status, text) in [(AuthWire.Status.denied, ""), (.error, "no such user")] {
            let (client, server) = pair()
            defer { close(client); close(server) }
            try UnixSocket.send(server, AuthWire.encodeReply(status, text), endOfRecord: true)
            #expect(AuthHelperClient.converse(on: client, user: "x", password: "y", timeoutMilliseconds: 500) == .answered(status, text))
        }
    }

    @Test func silenceTimesOut() {
        let (client, server) = pair()
        defer { close(client); close(server) }
        let out = AuthHelperClient.converse(on: client, user: "x", password: "y", timeoutMilliseconds: 60)
        #expect(out == .failed("the helper did not answer in time"))
    }

    @Test func aHelperThatHangsUpOrBabblesIsAFailureThatNeverEchoesThePassword() throws {
        let (c1, s1) = pair()
        close(s1)
        let hung = AuthHelperClient.converse(on: c1, user: "x", password: "SECRET-PW", timeoutMilliseconds: 200)
        close(c1)
        let (c2, s2) = pair()
        try UnixSocket.send(s2, [1, 2, 3, 4, 5, 6, 7], endOfRecord: true)
        let babble = AuthHelperClient.converse(on: c2, user: "x", password: "SECRET-PW", timeoutMilliseconds: 200)
        close(c2); close(s2)
        for out in [hung, babble] {
            guard case .failed(let why) = out else { Issue.record("not a failure: \(out)"); continue }
            #expect(!why.contains("SECRET-PW"))
        }
    }

    @Test func noSocketIsNoHelperAndAStaleOneToo() throws {
        let dir = NSHomeDirectory() + "/.cache/pam-helper/t\(getpid())"
        try FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(atPath: dir) }
        let path = dir + "/a.sock"
        #expect(!AuthHelperClient.isPresent(at: path))
        #expect(AuthHelperClient.authenticate(path: path, user: "x", password: "y") == .noHelper)
        // A listener that is gone leaves its file behind.
        let s = socket(AF_UNIX, Int32(SOCK_SEQPACKET.rawValue), 0)
        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let bytes = Array(path.utf8)
        unsafe withUnsafeMutableBytes(of: &addr.sun_path) { raw in unsafe raw.copyBytes(from: bytes); unsafe raw[bytes.count] = 0 }
        let rc = unsafe withUnsafePointer(to: &addr) { p in
            unsafe p.withMemoryRebound(to: sockaddr.self, capacity: 1) { unsafe bind(s, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
        }
        #expect(rc == 0)
        #expect(listen(s, 1) == 0)
        close(s)
        #expect(AuthHelperClient.isPresent(at: path))
        #expect(AuthHelperClient.authenticate(path: path, user: "x", password: "y") == .noHelper)
        // PAM.authenticate with that environment falls back to PAM in this process (here: no such library).
        let r = PAM.authenticate(service: "otorongo", user: "x", password: "y", library: nil, environment: ["OTO_AUTH_SOCKET": path])
        #expect(r == PAM.authenticateHere(service: "otorongo", user: "x", password: "y"))
    }

    @Test func theSocketPathComesFromTheEnvironment() {
        #expect(AuthHelperClient.socketPath(environment: [:]) == "/var/run/otorongo/auth.sock")
        #expect(AuthHelperClient.socketPath(environment: ["OTO_AUTH_SOCKET": "/x/y"]) == "/x/y")
    }
}
