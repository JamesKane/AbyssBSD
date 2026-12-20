// SPDX-License-Identifier: BSD-2-Clause

internal import COtoPlatform
#if canImport(Glibc)
import Glibc
#endif

/// Facts about this process, and the few things only C can ask for.
@_spi(Otorongo)
public enum Platform {
    /// The absolute path of this process's executable.
    public static func selfExecutable() throws(SystemError) -> String {
        var buf = [CChar](repeating: 0, count: Int(PATH_MAX) + 1)
        let n = unsafe oto_self_executable(&buf, buf.count)
        guard n > 0 else { throw SystemError.last("self executable") }
        return String(decoding: buf[0..<Int(n)].map { UInt8(bitPattern: $0) }, as: UTF8.self)
    }

    /// The absolute path of process `pid`'s executable; nil when it has
    /// gone, or may not be read.
    public static func executable(of pid: Int32) -> String? {
        var buf = [CChar](repeating: 0, count: 4096)
        let n = unsafe oto_executable_of(pid, &buf, buf.count)
        guard n > 0 else { return nil }
        return String(decoding: buf[0..<Int(n)].map { UInt8(bitPattern: $0) }, as: UTF8.self)
    }

    /// Where the volumes are mounted, as the system's bytes; empty when it
    /// can't say.
    public static func mountPoints() -> [[UInt8]] {
        var buf = [CChar](repeating: 0, count: 64 * 1024)
        let used = unsafe oto_mount_points(&buf, buf.count)
        guard used > 0 else { return [] }
        return buf[0..<Int(used)].split(separator: 0).map { $0.map { UInt8(bitPattern: $0) } }
    }

    /// The extended attribute `name`, in the user's namespace, of the file at
    /// `path` itself (a link isn't followed); nil when it has none, its file
    /// system keeps none, or it is longer than `limit`.
    public static func extendedAttribute(_ name: String, at path: [UInt8], limit: Int) -> [UInt8]? {
        guard !path.contains(0), limit > 0 else { return nil }
        var value = [UInt8](repeating: 0, count: limit)
        let got = unsafe (path + [0]).withUnsafeBufferPointer { bytes in
            unsafe bytes.withMemoryRebound(to: CChar.self) {
                unsafe oto_xattr_get($0.baseAddress!, name, &value, value.count)
            }
        }
        return got >= 0 ? Array(value[0..<got]) : nil
    }

    /// Set it. 0, or the system's error number.
    public static func setExtendedAttribute(_ name: String, _ value: [UInt8], at path: [UInt8]) -> Int32 {
        guard !path.contains(0) else { return 22 }
        return unsafe (path + [0]).withUnsafeBufferPointer { bytes in
            unsafe bytes.withMemoryRebound(to: CChar.self) {
                unsafe oto_xattr_set($0.baseAddress!, name, value, value.count)
            }
        }
    }

    /// Give `to` the user's attributes of `from`: 0 when all were carried,
    /// else the system's error number.
    public static func copyExtendedAttributes(from: [UInt8], to: [UInt8]) -> Int32 {
        unsafe withPaths(from, to) { unsafe oto_copy_xattrs($0, $1) }
    }

    /// Give `to` the access list of `from`, where it says more than the mode:
    /// 0, or the system's error number. After the mode is set; not for a link.
    public static func copyAccessList(from: [UInt8], to: [UInt8], isDirectory: Bool) -> Int32 {
        unsafe withPaths(from, to) { unsafe oto_copy_acl($0, $1, isDirectory ? 1 : 0) }
    }

    private static func withPaths(_ a: [UInt8], _ b: [UInt8],
                                  _ body: (UnsafePointer<CChar>, UnsafePointer<CChar>) -> Int32) -> Int32 {
        guard !a.contains(0), !b.contains(0) else { return 22 }
        let first = a.map { CChar(bitPattern: $0) } + [0], second = b.map { CChar(bitPattern: $0) } + [0]
        return unsafe first.withUnsafeBufferPointer { x in
            unsafe second.withUnsafeBufferPointer { y in unsafe body(x.baseAddress!, y.baseAddress!) }
        }
    }

    /// The sound mixer's master volume, 0 to 100; nil without a mixer
    /// (and on Linux, where none is read).
    public static func mixerVolume() -> Int? {
        let v = oto_mixer_volume()
        return v >= 0 ? Int(v) : nil
    }

    public static func setMixerVolume(_ volume: Int) throws(SystemError) {
        guard oto_mixer_set_volume(Int32(clamping: volume)) == 0 else { throw SystemError.last("mixer") }
    }

    /// The processor's model name, where the system answers by a call
    /// (FreeBSD); nil on Linux, which says it in /proc/cpuinfo.
    public static func hardwareModel() -> String? {
        var buf = [CChar](repeating: 0, count: 256)
        let n = unsafe oto_hardware_model(&buf, buf.count)
        guard n > 0 else { return nil }
        return String(decoding: buf[0..<Int(n)].map { UInt8(bitPattern: $0) }, as: UTF8.self)
    }

    /// Open a virtual terminal's device (`/dev/ttyv8`) without taking it as the
    /// controlling terminal: the descriptor, or the negated `errno`.
    public static func openTerminal(_ path: String) -> Int32 {
        let fd = unsafe path.withCString { unsafe oto_vt_open($0) }
        return fd >= 0 ? fd : -errno
    }

    /// `VT_ACTIVATE` through an open terminal: 0, or the `errno`.
    public static func activateTerminal(_ fd: Int32, number: Int32) -> Int32 {
        oto_vt_activate(fd, number) == 0 ? 0 : errno
    }

    /// `VT_GETACTIVE`: the number of the VT in front (from 1), or the negated `errno`.
    public static func activeTerminal(_ fd: Int32) -> Int32 {
        let n = oto_vt_active(fd)
        return n >= 0 ? n : -errno
    }

    /// Real-time scheduling for this process, 0 (highest) to 31.
    /// Throws `EPERM` when not permitted (FreeBSD: root, or group `realtime`
    /// with mac_priority(4); Linux: CAP_SYS_NICE).
    public static func requestRealtime(priority: Int32) throws(SystemError) {
        guard oto_request_realtime(priority) == 0 else { throw SystemError.last("realtime") }
    }

    /// A pipe whose ends nothing this process starts inherits: the read
    /// end, then the write end.
    public static func pipe() throws(SystemError) -> (read: Int32, write: Int32) {
        var fds: [Int32] = [-1, -1]
        guard unsafe oto_pipe_cloexec(&fds) == 0 else { throw SystemError.last("pipe") }
        return (fds[0], fds[1])
    }

    /// A pipe whose ends nothing this process starts inherits: the read
    /// end, then the write end.
    public static func closeOnExecPipe() throws(SystemError) -> (read: Int32, write: Int32) {
        var fds: [Int32] = [-1, -1]
        guard unsafe oto_pipe_cloexec(&fds) == 0 else { throw SystemError.last("pipe") }
        return (fds[0], fds[1])
    }

    /// A pipe that receives one byte, the signal number, each time one of
    /// `signals` arrives, so a run loop can watch for signals as for any
    /// other descriptor. Returns the read end, which belongs to the process:
    /// never close it. There is one pipe per process: a later call adds its
    /// signals to it and returns the same descriptor. On failure nothing is
    /// changed.
    public static func signalPipe(_ signals: [Int32]) throws(SystemError) -> Int32 {
        let fd = unsafe signals.withUnsafeBufferPointer { unsafe oto_signal_pipe($0.baseAddress, Int32($0.count)) }
        guard fd >= 0 else { throw SystemError.last("signal pipe") }
        return fd
    }
}
