// SPDX-License-Identifier: BSD-2-Clause
//
// The helper's decisions with a fake PAM and a fake user list: no root, no accounts, no waiting.

import Foundation
import Testing
@_spi(Otorongo) import OtoPlatform
@_spi(Otorongo) import AuthHelperCore

final class Recorder: @unchecked Sendable {
    nonisolated(unsafe) var checks: [(String, String, String)] = []
    nonisolated(unsafe) var delays = 0
}

struct FakePAM: PasswordChecker {
    let recorder: Recorder
    var answer: PAM.Result
    func check(service: String, user: String, password: String) -> PAM.Result {
        recorder.checks.append((service, user, password))
        return answer
    }
}

struct Users: UserDirectory {
    var names: Set<String>
    func exists(_ name: String) -> Bool { names.contains(name) }
}

private func helper(_ r: Recorder, _ answer: PAM.Result) -> AuthHelper {
    AuthHelper(checker: FakePAM(recorder: r, answer: answer), users: Users(names: ["oto", "root"]),
               failureDelay: { r.delays += 1 })
}

private func record(_ user: String, _ password: String, service: String = "otorongo") throws -> [UInt8] {
    try AuthWire.encode(.init(service: Array(service.utf8), user: Array(user.utf8), password: Array(password.utf8)))
}

@Suite struct AuthHelperDecisionTests {
    @Test func theRightPasswordIsAcceptedWithoutADelay() throws {
        let r = Recorder()
        let (reply, outcome) = helper(r, .accepted).handle(record: try record("oto", "pw"))
        #expect(try AuthWire.decodeReply(reply).0 == .accepted)
        #expect(outcome == .accepted(user: "oto"))
        #expect(r.checks.count == 1 && r.checks[0].0 == "otorongo" && r.checks[0].1 == "oto" && r.checks[0].2 == "pw")
        #expect(r.delays == 0)
    }

    @Test func aRefusalIsDelayedThenDenied() throws {
        let r = Recorder()
        let (reply, outcome) = helper(r, .rejected).handle(record: try record("oto", "bad"))
        #expect(try AuthWire.decodeReply(reply).0 == .denied)
        #expect(outcome == .denied(user: "oto", why: "refused by PAM"))
        #expect(r.delays == 1)
    }

    @Test func anUnknownUserIsDeniedLikeAWrongPasswordAndPAMIsNotAsked() throws {
        let r = Recorder()
        let (reply, outcome) = helper(r, .accepted).handle(record: try record("nobody-here", "pw"))
        #expect(try AuthWire.decodeReply(reply) == (.denied, ""))
        #expect(outcome == .denied(user: "nobody-here", why: "no such user"))
        #expect(r.checks.isEmpty && r.delays == 1)
        let (_, o2) = helper(r, .accepted).handle(record: try record("-rf", "pw"))
        #expect(o2 == .denied(user: "?", why: "not a user name") && r.checks.isEmpty)
    }

    @Test func onlyTheServiceOtorongoIsAnswered() throws {
        let r = Recorder()
        for service in ["login", "sshd", "", "Otorongo", "otorongo "] {
            let (reply, outcome) = helper(r, .accepted).handle(record: try record("oto", "pw", service: service))
            #expect(try AuthWire.decodeReply(reply).0 == .error, "\(service)")
            #expect(outcome == .refused(why: "service not allowed"))
        }
        #expect(r.checks.isEmpty)
    }

    @Test func pamBeingUnavailableIsAnErrorNotADenial() throws {
        let r = Recorder()
        let (reply, outcome) = helper(r, .unavailable("secret detail from PAM")).handle(record: try record("oto", "pw"))
        let (status, message) = try AuthWire.decodeReply(reply)
        #expect(status == .error && !message.contains("secret"))
        #expect(outcome == .refused(why: "PAM unavailable"))
    }

    @Test func garbageAndOversizeRequestsAreErrors() {
        let r = Recorder()
        for bytes in [[UInt8](), [1, 2, 3], [UInt8](repeating: 0x41, count: 2000), Array("OAQ".utf8) + [9]] {
            let (reply, outcome) = helper(r, .accepted).handle(record: bytes)
            #expect((try? AuthWire.decodeReply(reply).0) == .error)
            #expect(outcome == .refused(why: "malformed request"))
        }
        #expect(r.checks.isEmpty)
    }

    @Test func noReplyOrLogCarriesThePassword() throws {
        let secret = "SECRET-pass-123"
        for answer in [PAM.Result.accepted, .rejected, .unavailable("x")] {
            for user in ["oto", "ghost", "-x"] {
                let r = Recorder()
                let (reply, outcome) = helper(r, answer).handle(record: try record(user, secret))
                #expect(!String(decoding: reply, as: UTF8.self).contains(secret))
                #expect(!"\(outcome)".contains(secret))
            }
        }
    }
}
