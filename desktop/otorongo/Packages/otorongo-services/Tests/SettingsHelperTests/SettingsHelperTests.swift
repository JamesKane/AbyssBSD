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

@Suite struct SettingsHelperTests {
    static let wheel: Set<UInt32> = [1000]
    func helper(_ r: Recorder) -> SettingsHelper {
        SettingsHelper(policy: CallerPolicy { SettingsHelperTests.wheel.contains($0) }, executor: r)
    }

    @Test func aWheelMemberAndRootMayAsk() throws {
        let r = Recorder()
        let req = try PlanWire.encode(.setHostName("box"))
        for uid: UInt32 in [0, 1000] {
            let (s, _) = try #require(HelperReply.parse(helper(r).handle(request: req, callerUID: uid)))
            #expect(s == .done)
        }
        #expect(r.plans == [.setHostName("box"), .setHostName("box")])
    }

    @Test func anyoneElseIsRefusedBeforeTheRequestIsRead() throws {
        let r = Recorder()
        // Even a request that would not decode is answered "not permitted", not "invalid".
        let (s, _) = try #require(HelperReply.parse(helper(r).handle(request: [0xFF], callerUID: 1001)))
        #expect(s == .notPermitted)
        let ok = try PlanWire.encode(.setSharing(.remoteLogin, enabled: true))
        let (s2, _) = try #require(HelperReply.parse(helper(r).handle(request: ok, callerUID: 1001)))
        #expect(s2 == .notPermitted && r.plans.isEmpty)
    }

    @Test func invalidAndFailedPlansAreAnsweredAsSuch() throws {
        let r = Recorder()
        let (a, _) = try #require(HelperReply.parse(helper(r).handle(request: [1, 99], callerUID: 0)))
        #expect(a == .invalid && r.plans.isEmpty)
        r.fail = true
        let req = try PlanWire.encode(.setTime(epochSeconds: 1))
        let (b, _) = try #require(HelperReply.parse(helper(r).handle(request: req, callerUID: 0)))
        #expect(b == .failed)
    }

    @Test func membershipIsAskedForEveryRequest() throws {
        final class Flip: @unchecked Sendable { nonisolated(unsafe) var member = true }
        let flip = Flip()
        let r = Recorder()
        let h = SettingsHelper(policy: CallerPolicy { _ in flip.member }, executor: r)
        let req = try PlanWire.encode(.setHostName("box"))
        #expect(HelperReply.parse(h.handle(request: req, callerUID: 5))?.0 == .done)
        flip.member = false
        #expect(HelperReply.parse(h.handle(request: req, callerUID: 5))?.0 == .notPermitted)
    }
}
