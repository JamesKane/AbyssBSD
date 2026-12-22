// SPDX-License-Identifier: BSD-2-Clause

import Foundation
import Testing
import OtoIPC
import SettingsHelperCore

final class Recorder: PlanExecutor, @unchecked Sendable {
    nonisolated(unsafe) var plans: [SettingsPlan] = []
    nonisolated(unsafe) var fail = false
    struct Boom: Error {}
    func apply(_ plan: SettingsPlan) throws {
        if fail { throw Boom() }
        plans.append(plan)
    }
}

@Suite struct PlanWireTests {
    @Test func everyPlanRoundTrips() throws {
        let plans: [SettingsPlan] = [
            .setTime(epochSeconds: 1_798_000_000), .setTime(epochSeconds: -5),
            .setTimeZone("America/Chicago"), .setTimeZone("Etc/GMT+5"),
            .setHostName("james-kanes-computer.local"), .setSharing(.remoteLogin, enabled: true),
            .setSharing(.remoteLogin, enabled: false),
        ]
        for p in plans { #expect(try PlanWire.decode(PlanWire.encode(p)) == p) }
    }

    @Test func zoneNamesCannotEscapeTheZoneDirectory() {
        for bad in ["", "../etc/passwd", "/etc/passwd", "a//b", ".hidden", "a/.b", "a b", "A\u{0}B", "é"] {
            #expect(!PlanWire.isValidTimeZone(bad), "\(bad)")
            #expect(throws: PlanError.self) { try PlanWire.encode(.setTimeZone(bad)) }
        }
    }

    @Test func hostNamesFollowDNS() {
        for good in ["a", "mac-pro", "x.local", "A1.b2.c3"] { #expect(PlanWire.isValidHostName(good)) }
        for bad in ["", "-a", "a-", "a..b", ".a", "a b", "a;b", String(repeating: "a", count: 64)] {
            #expect(!PlanWire.isValidHostName(bad), "\(bad)")
        }
    }

    @Test func badBytesAreRefusedNotGuessed() throws {
        #expect(throws: PlanError.truncated) { try PlanWire.decode([]) }
        #expect(throws: PlanError.unknownVersion(9)) { try PlanWire.decode([9, 1]) }
        #expect(throws: PlanError.unknownTag(77)) { try PlanWire.decode([1, 77]) }
        #expect(throws: PlanError.truncated) { try PlanWire.decode([1, 1, 0, 0]) }
        var long = try PlanWire.encode(.setSharing(.remoteLogin, enabled: true))
        long.append(0)
        #expect(throws: PlanError.trailingBytes) { try PlanWire.decode(long) }
        #expect(throws: PlanError.badField("flag")) { try PlanWire.decode([1, 4, 1, 2]) }
        #expect(throws: PlanError.badField("sharing service")) { try PlanWire.decode([1, 4, 9, 1]) }
        // A string whose length promises more than there is
        #expect(throws: PlanError.truncated) { try PlanWire.decode([1, 2, 0, 9, 65]) }
        // Invalid UTF-8 in a host name
        #expect(throws: PlanError.self) { try PlanWire.decode([1, 3, 0, 1, 0xFF]) }
    }
}

@Suite struct RCSettingsTests {
    /// A system of which only sshd is known.
    final class Fake: @unchecked Sendable {
        nonisolated(unsafe) var enabled = "NO", running = false, broken = false, ran: [String] = []
        var settings: RCSettings { RCSettings { self.run($0) } }
        func run(_ argv: [String]) -> (code: Int32, output: String) {
            ran.append(argv.dropFirst().joined(separator: " "))
            switch argv.dropFirst().joined(separator: " ") {
            case "-n sshd_enable": return (0, enabled + "\n")
            case "sshd_enable=YES": enabled = "YES"
            case "sshd_enable=NO": enabled = "NO"
            case "sshd onestatus": return (running ? 0 : 1, "")
            case "sshd onestart": if broken { return (1, "Starting sshd.\nno keys\n") }; running = true
            case "sshd onestop": running = false
            default: break
            }
            return (0, "")
        }
    }

    @Test func remoteLoginHoldsNowAndAfterARestart() throws {
        let f = Fake()
        try f.settings.setRemoteLogin(true)
        #expect(f.enabled == "YES" && f.running)
        try f.settings.setRemoteLogin(false)
        #expect(f.enabled == "NO" && !f.running)
    }

    @Test func aRunningServiceIsNotStartedAgain() throws {
        let f = Fake()
        f.running = true
        try f.settings.setRemoteLogin(true)
        #expect(f.enabled == "YES" && !f.ran.contains("sshd onestart"))
    }

    @Test func aServiceThatDoesNotStartIsNotLeftEnabled() {
        let f = Fake()
        f.broken = true
        let e = #expect(throws: RCSettings.Failed.self) { try f.settings.setRemoteLogin(true) }
        #expect(f.enabled == "NO" && e?.description == "service: no keys")
    }

    @Test func theHostNameIsKept() throws {
        let f = Fake()
        try f.settings.keepHostName("box")
        #expect(f.ran == ["hostname=box"])
    }
}

@Suite struct RequestWireTests {
    let key = (0 ..< 32).map { UInt8($0 * 8 + 1) }

    @Test func everyRequestRoundTrips() throws {
        let all: [HelperRequest] = [
            .unlock(user: "kim", password: Array("p\u{e9} w".utf8)), .unlock(user: "kim", password: []),
            .apply(key: key, .setHostName("box")), .apply(key: [], .setTime(epochSeconds: 5)), .lock(key: key),
        ]
        for r in all { #expect(try RequestWire.decode(RequestWire.encode(r)) == r) }
        #expect(RequestWire.key(hex: RequestWire.hex(key)) == key)
        for bad in ["", "00", String(repeating: "g", count: 64), String(repeating: "A", count: 64)] { #expect(RequestWire.key(hex: bad) == nil) }
    }

    @Test func badBytesAreRefused() throws {
        #expect(throws: PlanError.truncated) { try RequestWire.decode([]) }
        #expect(throws: PlanError.unknownTag(9)) { try RequestWire.decode([2, 9]) }
        // A plan with nothing round it, which is what the helper took before there was a key.
        #expect(throws: PlanError.unknownVersion(1)) { try RequestWire.decode(PlanWire.encode(.setHostName("box"))) }
        #expect(throws: PlanError.badField("key")) { try RequestWire.decode([2, 2, 5, 0, 0, 0, 0, 0]) }
        #expect(throws: PlanError.badField("user")) { try RequestWire.decode([2, 1, 1, 0x2F, 0, 0]) }
        #expect(throws: PlanError.badField("password")) { try RequestWire.decode([2, 1, 1, 0x61, 0, 1, 0]) }
        #expect(throws: PlanError.badField("password")) { try RequestWire.decode([2, 1, 1, 0x61, 0xFF, 0xFF]) }
        #expect(throws: PlanError.truncated) { try RequestWire.decode([2, 1, 1, 0x61, 0, 4, 1]) }
        #expect(throws: PlanError.trailingBytes) { try RequestWire.decode([2, 1, 1, 0x61, 0, 1, 1, 1]) }
        #expect(throws: PlanError.trailingBytes) { try RequestWire.decode(RequestWire.encode(.lock(key: key)) + [0]) }
    }
}

@Suite struct SettingsHelperTests {
    /// Accounts: root 0, kim 1000 and lee 1002 in `wheel`, sam 1001 not; everybody's password is "right".
    final class System: @unchecked Sendable {
        nonisolated(unsafe) var wheel: Set<UInt32> = [1000, 1002]
        nonisolated(unsafe) var asked: [String] = []
        nonisolated(unsafe) var unavailable = false
        let recorder = Recorder()
        lazy var helper = SettingsHelper(
            policy: CallerPolicy { self.wheel.contains($0) },
            passwords: PasswordPolicy(userID: { ["root": 0, "kim": 1000, "sam": 1001, "lee": 1002][$0] }) { user, password in
                self.asked.append(user)
                if self.unavailable { return .unavailable("no PAM") }
                return password == Array("right".utf8) ? .accepted : .refused
            },
            executor: recorder)

        func ask(_ r: HelperRequest, uid: UInt32 = 1000, pid: Int32? = 50) throws -> (HelperStatus, String) {
            try #require(HelperReply.parse(helper.handle(request: RequestWire.encode(r), callerUID: uid, callerPID: pid)))
        }
        func unlock(_ user: String = "kim", _ password: String = "right", uid: UInt32 = 1000, pid: Int32? = 50) throws -> [UInt8] {
            let (s, m) = try ask(.unlock(user: user, password: Array(password.utf8)), uid: uid, pid: pid)
            #expect(s == .done)
            return try #require(RequestWire.key(hex: m))
        }
    }
    let plan = SettingsPlan.setHostName("box")

    @Test func anAdministratorNeedsTheKeyAPasswordGives() throws {
        let s = System()
        // Being in `wheel` is not enough: without a key, or with one made up, nothing is done.
        #expect(try s.ask(.apply(key: [], plan)).0 == .locked)
        #expect(try s.ask(.apply(key: Array(repeating: 0, count: 32), plan)).0 == .locked)
        #expect(s.recorder.plans.isEmpty)
        let key = try s.unlock()
        #expect(try s.ask(.apply(key: key, plan)).0 == .done && s.recorder.plans == [plan])
        // The bare plan of the first version is not a request any more.
        let old = try PlanWire.encode(plan)
        #expect(HelperReply.parse(s.helper.handle(request: old, callerUID: 1000, callerPID: 50))?.0 == .invalid)
        #expect(s.recorder.plans.count == 1)
    }

    @Test func aWrongPasswordOrAnotherPersonsNameOpensNothing() throws {
        let s = System()
        #expect(try s.ask(.unlock(user: "kim", password: Array("wrong".utf8))).0 == .denied)
        // Not an administrator, or nobody: the password is not even tried.
        #expect(try s.ask(.unlock(user: "sam", password: Array("right".utf8))).0 == .denied)
        #expect(try s.ask(.unlock(user: "nobody-here", password: Array("right".utf8))).0 == .denied)
        #expect(s.asked == ["kim"])
        s.unavailable = true
        #expect(try s.ask(.unlock(user: "kim", password: Array("right".utf8))) == (.failed, "no PAM"))
        // Another administrator's will do.
        s.unavailable = false
        let key = try s.unlock("lee")
        #expect(try s.ask(.apply(key: key, plan)).0 == .done)
    }

    @Test func theKeyIsForTheProcessThatOpenedTheLock() throws {
        let s = System()
        let key = try s.unlock()
        #expect(try s.ask(.apply(key: key, plan), pid: 51).0 == .locked)
        #expect(try s.ask(.apply(key: key, plan), uid: 1002).0 == .locked)
        // Nor can another shut it.
        #expect(try s.ask(.lock(key: key), pid: 51).0 == .done)
        #expect(try s.ask(.apply(key: key, plan)).0 == .done)
        #expect(try s.ask(.lock(key: key)).0 == .done)
        #expect(try s.ask(.apply(key: key, plan)).0 == .locked && s.recorder.plans.count == 1)
    }

    @Test func everyKeyIsNewAndTheOldestGoWhenThereAreTooMany() throws {
        let s = System()
        let keys = try (0 ..< 33).map { _ in try s.unlock() }
        #expect(Set(keys).count == 33)
        #expect(try s.ask(.apply(key: keys[0], plan)).0 == .locked)
        #expect(try s.ask(.apply(key: keys[1], plan)).0 == .done)
    }

    @Test func rootNeedsNoKey() throws {
        let s = System()
        #expect(try s.ask(.apply(key: [], plan), uid: 0).0 == .done && s.recorder.plans == [plan])
    }

    @Test func anyoneElseIsRefusedBeforeTheRequestIsRead() throws {
        let s = System()
        // Even a request that would not decode is answered "not permitted", not "invalid".
        #expect(HelperReply.parse(s.helper.handle(request: [0xFF], callerUID: 1001))?.0 == .notPermitted)
        #expect(try s.ask(.unlock(user: "kim", password: Array("right".utf8)), uid: 1001).0 == .notPermitted)
        #expect(s.asked.isEmpty && s.recorder.plans.isEmpty)
    }

    @Test func invalidAndFailedPlansAreAnsweredAsSuch() throws {
        let s = System()
        #expect(HelperReply.parse(s.helper.handle(request: [2, 2, 0, 1, 99], callerUID: 0))?.0 == .invalid)
        s.recorder.fail = true
        #expect(try s.ask(.apply(key: [], .setTime(epochSeconds: 1)), uid: 0).0 == .failed)
    }

    @Test func membershipIsAskedForEveryRequest() throws {
        let s = System()
        let key = try s.unlock("lee")
        #expect(try s.ask(.apply(key: key, plan)).0 == .done)
        // The administrator whose password it was no longer is one.
        s.wheel = [1000]
        #expect(try s.ask(.apply(key: key, plan)).0 == .locked)
        s.wheel = []
        #expect(try s.ask(.apply(key: key, plan)).0 == .notPermitted)
    }
}
