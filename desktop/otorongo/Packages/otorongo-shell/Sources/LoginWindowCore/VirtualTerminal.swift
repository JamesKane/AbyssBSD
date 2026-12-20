// SPDX-License-Identifier: BSD-2-Clause
//
// Switching to a virtual terminal, for a daemon that has no terminal: what
// the rc script needs before it starts a session whose seat is the VT in
// front (seatd binds a client to the VT that is active when it opens the
// seat).
//
// **`vt(4)` switches only to a window somebody has open** (ADE HANDOFF
// §2.116; `vt_proc_window_switch` refuses a window that is neither the
// console nor opened, and AbyssBSD's `sys/vt` does the same). VT 9 and up
// have no getty, so `VT_ACTIVATE` through `/dev/console` fails with `EINVAL`.
// The target's own device is opened first (`ttyv8` for VT 9; the names are
// numbered from 0 in hexadecimal) and the switch is asked through it, then
// `VT_GETACTIVE` is read until the VT is the active one: `VT_ACTIVATE` only
// *asks* when the VT in front is under a process's control (a compositor that
// has not released it yet), so returning from the call proves nothing.
//
// Root only (the device is root's). The system calls sit behind
// `TerminalControl` so the order of steps, the names and the failures are
// tested with a stand-in.

#if canImport(Glibc)
import Glibc
#elseif canImport(Darwin)
import Darwin
#endif

/// The `vt(4)` requests, as `sys/ioccom.h` encodes them: direction in the top
/// three bits, the argument's size, the group letter and the number.
@_spi(Otorongo)
public enum VirtualTerminalRequest {
    static let ioVoid: UInt = 0x2000_0000, ioOut: UInt = 0x4000_0000

    /// `_IOC(direction, group, number, length)`.
    public static func code(direction: UInt, group: Character, number: UInt, length: UInt) -> UInt {
        direction | ((length & 0x1fff) << 16) | (UInt(group.asciiValue ?? 0) << 8) | number
    }

    /// `_IOWINT('v', 5)`: switch to the VT numbered by the argument (from 1).
    public static let activate = code(direction: ioVoid, group: "v", number: 5, length: 4)
    /// `_IOWINT('v', 6)`: block until it is active (not used: it cannot time out).
    public static let waitActive = code(direction: ioVoid, group: "v", number: 6, length: 4)
    /// `_IOR('v', 7, int)`: the active VT's number (from 1).
    public static let getActive = code(direction: ioOut, group: "v", number: 7, length: 4)
}

/// An `errno`, as a Swift error.
@_spi(Otorongo)
public struct TerminalError: Error, Equatable, Sendable {
    public let errno: Int32
    public init(_ errno: Int32) { self.errno = errno }
}

/// The system calls a switch makes.
@_spi(Otorongo)
public protocol TerminalControl {
    /// Open a device; the descriptor, or the `errno`.
    func open(_ path: String) -> Result<Int32, TerminalError>
    func close(_ fd: Int32)
    /// `ioctl(fd, request, value)` with an `int` argument; 0 or the `errno`.
    func setInt(_ fd: Int32, _ request: UInt, _ value: Int32) -> Int32
    /// `ioctl(fd, request, &value)`: the `int` out, or the `errno`.
    func getInt(_ fd: Int32, _ request: UInt) -> Result<Int32, TerminalError>
    func sleep(milliseconds: Int)
}

@_spi(Otorongo)
public struct VirtualTerminal: Equatable, Sendable {
    /// From 1, as `vidcontrol -s` and `chvt` number them.
    public let number: Int

    public init?(_ number: Int) {
        guard (1...16).contains(number) else { return nil }
        self.number = number
    }

    /// `/dev/ttyv8` for VT 9: the node is numbered from 0, in hexadecimal.
    public var devicePath: String { "/dev/ttyv" + String(number - 1, radix: 16) }

    /// The VT in front, read through the first terminal's device (which
    /// always exists), or the `errno`.
    public static func active(using control: some TerminalControl) -> Result<Int32, TerminalError> {
        switch control.open("/dev/ttyv0") {
        case .failure(let e): return .failure(e)
        case .success(let fd):
            defer { control.close(fd) }
            return control.getInt(fd, VirtualTerminalRequest.getActive)
        }
    }

    public enum Outcome: Equatable, Sendable {
        case alreadyActive
        case activated
        /// Which step failed, and its `errno`.
        case failed(step: String, errno: Int32)
    }

    /// Open the VT's device, ask for the switch through it and wait up to
    /// `timeoutMilliseconds` for it to be the active one. Each step is said
    /// to `log`. The device is closed before returning: `vt(4)` needs it open
    /// to *switch to* the window, and the seat daemon that takes the VT opens
    /// it itself.
    public func activate(using control: some TerminalControl, timeoutMilliseconds: Int = 5000,
                         log: (String) -> Void) -> Outcome {
        let path = devicePath
        let fd: Int32
        switch control.open(path) {
        case .success(let d): fd = d
        case .failure(let e):
            log("vt \(number): cannot open \(path): errno \(e.errno)")
            return .failed(step: "open \(path)", errno: e.errno)
        }
        defer { control.close(fd) }
        log("vt \(number): opened \(path)")
        let before = control.getInt(fd, VirtualTerminalRequest.getActive)
        switch before {
        case .success(let a): log("vt \(number): VT \(a) is active")
            if a == Int32(number) { return .alreadyActive }
        case .failure(let e):
            log("vt \(number): VT_GETACTIVE failed: errno \(e.errno)")
            return .failed(step: "VT_GETACTIVE", errno: e.errno)
        }
        let e = control.setInt(fd, VirtualTerminalRequest.activate, Int32(number))
        guard e == 0 else {
            log("vt \(number): VT_ACTIVATE failed: errno \(e)")
            return .failed(step: "VT_ACTIVATE", errno: e)
        }
        log("vt \(number): VT_ACTIVATE asked")
        var waited = 0
        let step = 20
        while true {
            if case .success(let a) = control.getInt(fd, VirtualTerminalRequest.getActive), a == Int32(number) {
                log("vt \(number): active after \(waited) ms")
                return .activated
            }
            guard waited < timeoutMilliseconds else { break }
            control.sleep(milliseconds: step)
            waited += step
        }
        log("vt \(number): still not active after \(timeoutMilliseconds) ms (the VT in front is held by a process that has not released it?)")
        return .failed(step: "wait for the VT", errno: ETIMEDOUT)
    }
}

/// The real thing.
@_spi(Otorongo)
public struct SystemTerminalControl: TerminalControl {
    public init() {}

    public func open(_ path: String) -> Result<Int32, TerminalError> {
        // No controlling terminal: this process must not become attached to a
        // VT it only opens.
        let fd = unsafe Glibc.open(path, O_RDWR | O_NOCTTY | O_CLOEXEC)
        return fd >= 0 ? .success(fd) : .failure(TerminalError(errno))
    }

    public func close(_ fd: Int32) { _ = Glibc.close(fd) }

    public func setInt(_ fd: Int32, _ request: UInt, _ value: Int32) -> Int32 {
        Glibc.ioctl(fd, request, value) == 0 ? 0 : errno
    }

    public func getInt(_ fd: Int32, _ request: UInt) -> Result<Int32, TerminalError> {
        var value: Int32 = 0
        let r = unsafe withUnsafeMutablePointer(to: &value) { unsafe Glibc.ioctl(fd, request, $0) }
        return r == 0 ? .success(value) : .failure(TerminalError(errno))
    }

    public func sleep(milliseconds: Int) { usleep(UInt32(milliseconds) * 1000) }
}
