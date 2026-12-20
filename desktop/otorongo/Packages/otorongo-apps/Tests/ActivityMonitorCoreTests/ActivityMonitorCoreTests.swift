// SPDX-License-Identifier: BSD-2-Clause
//
// Activity Monitor without a screen or a clock: the sampler's arithmetic, the
// number formats, the filters, the window's list, count and info panes, and
// the signal path's refusals. No test sends a signal to another process.

import Foundation
import Testing
@_spi(Otorongo) import AppKit
@_spi(Otorongo) import OtoPlatform
@_spi(Otorongo) @testable import ActivityMonitorCore

private func record(_ pid: Int32, _ name: String, user: UInt32 = 0, ms: UInt64 = 0, rss: UInt64 = 0,
                    state: ProcessRecord.State = .sleeping, fraction: Double = 0) -> ProcessRecord {
    ProcessRecord(pid: pid, parent: 1, user: user, savedUser: user, state: state, name: name,
                  cpuMilliseconds: ms, virtualBytes: rss * 4, residentBytes: rss, cpuFraction: fraction)
}

private func sampler(_ reads: [[ProcessRecord]], times: [Double]) -> ProcessSampler {
    var r = reads, t = times
    return ProcessSampler(source: { r.isEmpty ? nil : r.removeFirst() }, clock: { t.removeFirst() },
                          userName: { $0 == 0 ? "root" : "user\($0)" }, physicalBytes: 1000 * 1024)
}

@Suite struct SamplerTests {
    @Test func firstReadUsesTheSystemsFigureThenTheDelta() {
        var s = sampler([[record(5, "a", ms: 1000, fraction: 0.25)], [record(5, "a", ms: 1500, fraction: 0.9)]],
                        times: [10, 12])
        #expect(s.sample()?.first?.cpuPercent == 25)
        // 500 ms of CPU in 2 s.
        #expect(s.sample()?.first?.cpuPercent == 25)
    }

    @Test func memoryIsResidentOverPhysical() throws {
        var s = sampler([[record(5, "a", rss: 100 * 1024)]], times: [1])
        let row = try #require(s.sample()?.first)
        #expect(row.memoryPercent == 10)
        #expect(row.residentKilobytes == 100)
        #expect(row.virtualKilobytes == 400)
        #expect(row.userName == "root" && row.parentName == "")
    }

    @Test func statesAndAnUnreadableTable() throws {
        var s = sampler([[record(2, "z", state: .zombie), record(3, "t", state: .stopped), record(4, "r", state: .running)]],
                        times: [1])
        #expect(s.sample()?.map(\.status) == ["Zombie", "Stopped", "Running"])
        #expect(s.sample() == nil)
    }

    @Test func aCounterThatWentBackwardsFallsBackNotNegative() {
        var s = sampler([[record(5, "a", ms: 900)], [record(5, "a", ms: 100, fraction: 0.5)]], times: [1, 2])
        _ = s.sample()
        #expect(s.sample()?.first?.cpuPercent == 50)
    }
}

@Suite struct FormatTests {
    @Test func cpuTimeIsADuration() {
        #expect(formatCPUTime(milliseconds: 0) == "0:00.00")
        #expect(formatCPUTime(milliseconds: 3_723_450) == "1:02:03.45")
    }
    @Test func thousandsAndPercent() {
        #expect(grouped(0) == "0")
        #expect(grouped(11_196) == "11,196")
        #expect(grouped(1_234_567) == "1,234,567")
        #expect(formatPercent(8.5) == "8.50")
        #expect(formatPercent(0) == "0.00")
        #expect(formatPercent(-3) == "0.00")
    }
}

@Suite struct FilterTests {
    @Test func eachFilterAdmitsItsKind() {
        let mine = ProcessRow(pid: 9, user: 501, name: "m", cpuPercent: 1)
        let other = ProcessRow(pid: 8, user: 0, name: "o")
        #expect(ProcessFilter.all.admits(mine, me: 501) && ProcessFilter.all.admits(other, me: 501))
        #expect(ProcessFilter.mine.admits(mine, me: 501) && !ProcessFilter.mine.admits(other, me: 501))
        #expect(!ProcessFilter.others.admits(mine, me: 501) && ProcessFilter.others.admits(other, me: 501))
        #expect(ProcessFilter.active.admits(mine, me: 501) && !ProcessFilter.active.admits(other, me: 501))
        #expect(ProcessFilter.inactive.admits(other, me: 501) && !ProcessFilter.inactive.admits(mine, me: 501))
        #expect(ProcessFilter.all.title == "All Processes")
    }
}

@Suite struct SignalTests {
    @Test func theSystemsAndOurOwnAreRefused() {
        #expect(ProcessSignal.quit.send(to: 1) != nil)
        #expect(ProcessSignal.forceQuit.send(to: 0) != nil)
        #expect(ProcessSignal.quit.send(to: 4242, from: 4242) != nil)
    }
}

@MainActor private func controller(_ records: [ProcessRecord]) -> ActivityMonitorWindowController {
    let app = NSApplication.shared
    app._backend = OffscreenBackendProvider()
    let s = ProcessSampler(source: { records }, clock: { 1 }, userName: { $0 == 0 ? "root" : "me" },
                           physicalBytes: 1000 * 1024)
    return ActivityMonitorWindowController(sampler: s, startsTimer: false)
}

@MainActor @Suite struct WindowTests {
    private let table = [record(30, "Zed", user: 0), record(10, "alpha", user: 0), record(20, "beta", user: 501, fraction: 0.5)]

    @Test func listsInProcessNumberOrderAndCounts() {
        let c = controller(table)
        #expect(c.rows.map(\.pid) == [10, 20, 30])
        #expect(c.countLabel.stringValue == "3 processes")
    }

    @Test func findMatchesNameOrUserWithoutCase() {
        let c = controller(table)
        c.findText = "ALP"
        #expect(c.rows.map(\.name) == ["alpha"])
        #expect(c.countLabel.stringValue == "1 process")
        c.findText = "root"
        #expect(c.rows.map(\.pid) == [10, 30])
    }

    @Test func showFilterNarrowsTheList() {
        let c = controller(table)
        c.filter = .active
        #expect(c.rows.map(\.name) == ["beta"])
    }

    @Test func moreInfoResizesTheWindow() {
        let c = controller(table)
        let before = c.window!.frame.height
        c.setMoreInfo(true)
        #expect(c.window!.frame.height > before)
        #expect(c.showsMoreInfo)
        c.setMoreInfo(false)
        #expect(c.window!.frame.height == before)
    }

    /// The controls reach the controller by selector, as a click sends them:
    /// a controller without an action table trapped with "unrecognized
    /// selector toggleMoreInfo:".
    @Test func theControlsActionsReachTheController() {
        let c = controller(table)
        for action in ["toggleMoreInfo:", "quitProcess:", "forceQuitProcess:", "showChanged:", "stepperChanged:"] {
            #expect(c.responds(to: Selector(action)), "\(action)")
        }
        let before = c.showsMoreInfo
        #expect(c.disclosure.sendAction(c.disclosure.action, to: c.disclosure.target))
        #expect(c.showsMoreInfo != before)
    }

    @Test func intervalIsClamped() {
        let c = controller(table)
        c.setInterval(0)
        #expect(c.interval == 1)
        c.setInterval(99_999)
        #expect(c.interval == 3600)
    }

    @Test func quitAsksFirstAndReportsRefusals() {
        let c = controller([record(1, "init"), record(2, "other")])
        var asked = 0, told: [String] = []
        c.confirm = { _, _ in asked += 1; return false }
        c.report = { told.append($0) }
        c.selectProcess(at: 0)
        c.quitSelected(force: false)
        #expect(asked == 1 && told.isEmpty)
        c.confirm = { _, _ in asked += 1; return true }
        c.quitSelected(force: true)   // pid 1 is refused before any signal is sent
        #expect(asked == 2 && told.count == 1)
    }
}
