// SPDX-License-Identifier: BSD-2-Clause
//
// Switching to a VT with no getty on it: the device is opened first, the
// switch is asked through it, and the VT is waited for (ADE HANDOFF §2.116).

import Testing
#if canImport(Glibc)
import Glibc
#endif
@_spi(Otorongo) import LoginWindowCore

/// A kernel that numbers its VTs and switches the way `vt(4)` does: a window
/// that is not open (and not the console) is refused.
private final class FakeVT: TerminalControl, @unchecked Sendable {
    var active: Int32 = 1
    var opened: Set<String> = []
    var openCount: [String: Int] = [:]
    var calls: [String] = []
    /// A compositor holds the VT in front: the switch takes `slowFor` polls.
    var slowFor = 0
    var neverSwitches = false
    var denyOpen: Int32?
    var clock = 0

    func open(_ path: String) -> Result<Int32, TerminalError> {
        calls.append("open \(path)")
        if let e = denyOpen { return .failure(TerminalError(e)) }
        guard path.hasPrefix("/dev/ttyv") else { return .failure(TerminalError(ENOENT)) }
        opened.insert(path)
        openCount[path, default: 0] += 1
        return .success(Int32(100 + openCount.count))
    }
    func close(_ fd: Int32) { calls.append("close") }
    private var pending: Int32?
    func setInt(_ fd: Int32, _ request: UInt, _ value: Int32) -> Int32 {
        calls.append("ioctl \(request == VirtualTerminalRequest.activate ? "VT_ACTIVATE" : "?") \(value)")
        guard request == VirtualTerminalRequest.activate else { return ENOTTY }
        let path = "/dev/ttyv" + String(value - 1, radix: 16)
        guard value == 1 || opened.contains(path) else { return EINVAL }
        if neverSwitches { return 0 }
        if slowFor == 0 { active = value } else { pending = value }
        return 0
    }
    func getInt(_ fd: Int32, _ request: UInt) -> Result<Int32, TerminalError> {
        calls.append("get")
        guard request == VirtualTerminalRequest.getActive else { return .failure(TerminalError(ENOTTY)) }
        if let p = pending {
            if slowFor == 0 { active = p; pending = nil } else { slowFor -= 1 }
        }
        return .success(active)
    }
    func sleep(milliseconds: Int) { clock += milliseconds }
}

@Suite struct VirtualTerminalTests {
    @Test func theRequestsAreTheOnesFreeBSDsHeaderEncodes() {
        // sys/consio.h: VT_ACTIVATE _IOWINT('v', 5), VT_WAITACTIVE _IOWINT('v', 6), VT_GETACTIVE _IOR('v', 7, int).
        #expect(VirtualTerminalRequest.activate == 0x2004_7605)
        #expect(VirtualTerminalRequest.waitActive == 0x2004_7606)
        #expect(VirtualTerminalRequest.getActive == 0x4004_7607)
    }

    @Test func devicesAreNumberedFromZeroInHexadecimal() {
        #expect(VirtualTerminal(9)?.devicePath == "/dev/ttyv8")
        #expect(VirtualTerminal(1)?.devicePath == "/dev/ttyv0")
        #expect(VirtualTerminal(11)?.devicePath == "/dev/ttyva")
        #expect(VirtualTerminal(0) == nil && VirtualTerminal(17) == nil)
    }

    /// The failure this exists for: a VT with no getty is refused unless it is open.
    @Test func aVTNobodyHasOpenIsOpenedThenActivated() {
        let k = FakeVT()
        var log: [String] = []
        let r = VirtualTerminal(9)!.activate(using: k, log: { log.append($0) })
        #expect(r == .activated && k.active == 9)
        #expect(k.calls.first == "open /dev/ttyv8", "opened before it is asked for")
        #expect(k.calls.last == "close")
        #expect(log.contains { $0.contains("VT_ACTIVATE asked") } && log.last?.contains("active after") == true)
    }

    @Test func throughTheConsoleItWouldHaveFailed() {
        // What vidcontrol -s 9 </dev/console does: no window open.
        let k = FakeVT()
        #expect(k.setInt(0, VirtualTerminalRequest.activate, 9) == EINVAL)
    }

    @Test func theVTAlreadyInFrontNeedsNoSwitch() {
        let k = FakeVT()
        k.active = 9
        let r = VirtualTerminal(9)!.activate(using: k, log: { _ in })
        #expect(r == .alreadyActive)
        #expect(!k.calls.contains { $0.hasPrefix("ioctl") })
    }

    @Test func aSwitchThatTakesAWhileIsWaitedFor() {
        let k = FakeVT()
        k.slowFor = 5
        let r = VirtualTerminal(10)!.activate(using: k, log: { _ in })
        #expect(r == .activated)
        #expect(k.clock >= 100, "polled, not given up")
    }

    @Test func aSwitchThatNeverHappensTimesOutWithTheReason() {
        let k = FakeVT()
        k.neverSwitches = true
        var log: [String] = []
        let r = VirtualTerminal(9)!.activate(using: k, timeoutMilliseconds: 200, log: { log.append($0) })
        #expect(r == .failed(step: "wait for the VT", errno: ETIMEDOUT))
        #expect(k.clock == 200)
        #expect(log.last?.contains("not active") == true)
    }

    @Test func aDeviceThatCannotBeOpenedIsAFailureNotASwitchThroughTheConsole() {
        let k = FakeVT()
        k.denyOpen = EACCES
        let r = VirtualTerminal(9)!.activate(using: k, log: { _ in })
        #expect(r == .failed(step: "open /dev/ttyv8", errno: EACCES))
        #expect(!k.calls.contains { $0.hasPrefix("ioctl") })
    }
}
