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
