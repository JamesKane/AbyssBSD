// SPDX-License-Identifier: BSD-2-Clause
//
// The socket's requests and answers as bytes, and the server's decisions
// (docs/system/installer.md §4.6): the peer check, the machine as the window sees
// it, check and install with their events, one install at a time, and the
// password hash never in an answer.

import Foundation
import Synchronization
import Testing
@testable import InstallKit

private let hash = "$6$abyssinstallsalt$rvoMbdixgmHLacETGf6ZEJpgqLNCpqqVBt7elT4xxuXS2Z3ucM0ZOMxTNEciifDvExwNaES3hQK9Kat92hLmj/"

private let payload = Payload(espImage: "/m/esp.img", espBytes: 512 << 20, repositories: "/m/repos",
                              base: ["FreeBSD-set-base", "AbyssBSD-kernel"], desktops: [.otorongo: ["otorongo"]])

private func disk(_ name: String, serial: String, bytes: UInt64 = 16 << 30, busy: Bool = false,
                  table: PartitionTable? = nil) -> Disk {
    Disk(name: name, kind: .disk, serial: serial, model: "QEMU NVMe Ctrl", bytes: bytes, sectorBytes: 512,
         busy: busy, table: table, nested: [])
}

/// The installer case's machine: the medium da0, a blank nda0, a small vtbd0.
private let qemu = Machine(
    inventory: Inventory(disks: [disk("da0", serial: "abyssstick", busy: true), disk("nda0", serial: "abyssown"),
                                 disk("vtbd0", serial: "small", bytes: 2 << 30)], poolDisks: []),
    mediumDisks: ["da0"], keymaps: ["us", "uk"], timezones: ["UTC", "America/Chicago"], payload: payload)

private let plan = Plan(disk: DiskChoice(device: "nda0", serial: "abyssown", bytes: 16 << 30), erase: [],
                        swapMiB: 512, hostname: "abyss", keymap: "us", timezone: "America/Chicago",
                        account: Account(login: "kim", fullName: "Kim Doe", passwordHash: hash), desktop: .otorongo)

/// Records the steps it is given; fails the one whose purpose starts with `failing`.
private final class Recorder: StepRunner, Sendable {
    let ran = Mutex<[String]>([])
    let failing: String?
    let output: String
    init(failing: String? = nil, output: String = "") { self.failing = failing; self.output = output }
    func run(_ step: Step) -> StepOutcome {
        ran.withLock { $0.append(step.purpose) }
        if let failing, step.purpose.hasPrefix(failing) { return .failed(output) }
        return .ok
    }
}

/// Counts restarts.
private final class Counter: Sendable {
    let n = Mutex(0)
}

private func server(_ runner: Recorder = Recorder(), user: UInt32? = 1001,
                    restarts: Counter? = nil) -> InstallServer {
    InstallServer(policy: CallerPolicy(permittedUID: user), machine: { .success(qemu) }, runner: runner,
                  restart: { restarts?.n.withLock { $0 += 1 } })
}

private func ask(_ s: InstallServer, _ r: Request, uid: UInt32 = 1001) throws -> [Event] {
    var out: [Event] = []
    s.serve(request: try r.encoded(), callerUID: uid) { out.append($0) }
    // Every answer survives the wire.
    for e in out { #expect(try Event(decoding: e.encoded()) == e) }
    return out
}

@Suite struct WireTests {
    @Test func everyRequestSurvivesTheWire() throws {
        for r in [Request.machine, .check(plan), .install(plan), .restart] {
            #expect(try Request(decoding: r.encoded()) == r)
        }
    }

    @Test func aFrameIsItsLengthThenItsBody() throws {
        let f = frame([7, 8, 9])
        #expect(f == [0, 0, 0, 3, 7, 8, 9])
        #expect(try frameLength(Array(f.prefix(4))) == 3)
        #expect(throws: WireError.self) { try frameLength([0x7F, 0, 0, 0]) }
    }

    @Test func aDamagedMessageIsAnErrorNotACrash() throws {
        let good = Event.machine(MachineFacts(qemu)).encoded()
        // Every truncation, and every byte flipped, either decodes or throws.
        for n in 0..<good.count { _ = try? Event(decoding: Array(good.prefix(n))) }
        for i in good.indices {
            var bad = good
            bad[i] ^= 0xFF
            _ = try? Event(decoding: bad)
        }
        #expect(throws: WireError.self) { try Event(decoding: good + [0]) }
        #expect(throws: WireError.self) { try Request(decoding: []) }
        #expect(throws: WireError.self) { try Request(decoding: [2, 0, 0, 0, 3, 1, 2, 3]) }
        #expect(throws: WireError.self) { try Request(decoding: [0xEE]) }
    }
}

@Suite struct ServerTests {
    @Test func onlyRootAndTheSessionsUserMayAsk() throws {
        let s = server()
        #expect(try ask(s, .machine, uid: 1002) == [.notPermitted])
        #expect(try ask(s, .install(plan), uid: 1002) == [.notPermitted])
        #expect(try ask(s, .machine, uid: 0).count == 1)
        #expect(try ask(server(user: nil), .machine, uid: 1001) == [.notPermitted], "no user named: root only")
    }

    @Test func theWindowIsToldWhyADiskCannotBeChosen() throws {
        guard case .machine(let facts)? = try ask(server(), .machine).first else {
            Issue.record("no machine answer"); return
        }
        #expect(facts.disks.map(\.device) == ["da0", "nda0", "vtbd0"])
        #expect(facts.disks[0].unavailable == Refusal.diskHoldsMedium("da0").description)
        #expect(facts.disks[1].unavailable == nil && facts.disks[1].serial == "abyssown")
        #expect(facts.disks[2].unavailable?.contains("too small") == true)
        #expect(facts.desktops == [.otorongo, .none], "sway is not on this medium")
        #expect(facts.timezones == ["America/Chicago", "UTC"])
    }

    @Test func checkSaysWhatWouldHappenAndWritesNothing() throws {
        let r = Recorder()
        guard case .steps(let purposes)? = try ask(server(r), .check(plan)).first else {
            Issue.record("no steps"); return
        }
        #expect(purposes.first?.contains("partition") == true)
        #expect(r.ran.withLock { $0.isEmpty })
        var medium = plan
        medium.disk = DiskChoice(device: "da0", serial: "abyssstick", bytes: 16 << 30)
        #expect(try ask(server(r), .check(medium)) == [.refused(Refusal.diskHoldsMedium("da0").description)])
    }

    @Test func anInstallReportsEachStepThenDone() throws {
        let r = Recorder()
        let events = try ask(server(r), .install(plan))
        let count = r.ran.withLock { $0.count }
        #expect(events.count == count + 1)
        #expect(events.last == .done(device: "nda0"))
        #expect(events.dropLast().allSatisfy { !$0.isFinal })
        #expect(events.first == .step(index: 0, count: count, purpose: r.ran.withLock { $0[0] }))
    }

    @Test func aFailedStepStopsTheInstallAndNeverShowsTheHash() throws {
        let r = Recorder(failing: "add the account", output: "pw: cannot use \(hash)\n")
        let events = try ask(server(r), .install(plan))
        guard case .failed(let i, let purpose, let output)? = events.last else {
            Issue.record("no failure: \(events)"); return
        }
        #expect(purpose.hasPrefix("add the account") && r.ran.withLock { $0.count } == i + 1)
        #expect(!output.contains(hash) && output.contains("<secret>"))
        for e in events { #expect(!String(decoding: e.encoded(), as: UTF8.self).contains(hash)) }
    }

    @Test func aStepWhoseFailureIsIgnoredDoesNotStopTheInstall() {
        let steps = [Step(.run(["zpool", "labelclear", "-f", "/dev/nda0p3"]), "clear old ZFS labels from /dev/nda0p3",
                          failureIgnored: true),
                     Step(.run(["true"]), "go on")]
        let r = Recorder(failing: "clear old ZFS labels")
        #expect(execute(steps, device: "nda0", with: r) { _ in } == .done(device: "nda0"))
        #expect(r.ran.withLock { $0 } == ["clear old ZFS labels from /dev/nda0p3", "go on"])
        #expect(render(steps).contains("(its failure is ignored)"))
    }

    @Test func aFailedStepNeverShowsTheDiskPasswordEvenWithoutItsLineEnd() {
        let steps = [Step(.run(["geli", "init", "/dev/gpt/abyssroot"], input: Secret("hunter2\n", name: "disk password")),
                          "encrypt the system partition")]
        struct Echo: StepRunner {
            func run(_ step: Step) -> StepOutcome { .failed("geli: bad passphrase hunter2 (try again)\n") }
        }
        let end = execute(steps, device: "nda0", with: Echo()) { _ in }
        guard case .failed(_, _, let output) = end else { Issue.record("no failure"); return }
        #expect(!output.contains("hunter2") && output.contains("<secret>"))
        #expect(render(steps).contains("< (disk password)"))
    }

    @Test func oneInstallAtATime() throws {
        let s = server()
        // While one install runs (its first step's event), a second is turned away.
        var second: [Event] = []
        let request = try Request.install(plan).encoded()
        s.serve(request: request, callerUID: 1001) { e in
            if case .step(0, _, _) = e { s.serve(request: request, callerUID: 1001) { second.append($0) } }
        }
        #expect(second == [.busy])
        #expect(try ask(s, .install(plan)).last == .done(device: "nda0"), "and the next may start once it ends")
    }

    @Test func restartWaitsForAFinishedInstall() throws {
        let restarts = Counter()
        let s = server(restarts: restarts)
        #expect(try ask(s, .restart) == [.refused("Nothing has been installed yet.")])
        #expect(try ask(s, .restart, uid: 1002) == [.notPermitted])
        _ = try ask(s, .install(plan))
        #expect(try ask(s, .restart) == [.restarting])
        #expect(restarts.n.withLock { $0 } == 1)
    }

    @Test func anUnreadableRequestIsInvalid() {
        var out: [Event] = []
        server().serve(request: [9], callerUID: 1001) { out.append($0) }
        guard case .invalid? = out.first else { Issue.record("\(out)"); return }
    }
}
