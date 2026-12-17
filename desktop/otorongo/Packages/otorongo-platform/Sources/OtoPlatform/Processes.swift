// SPDX-License-Identifier: BSD-2-Clause
//
// The processes there are (PHASE5 T7, Activity Monitor): one read of the
// system's table, as plain values. The C beneath reads /proc on Linux and
// kern.proc.proc on FreeBSD (oto_process.c).

internal import COtoPlatform
#if canImport(Glibc)
import Glibc
#endif

@_spi(Otorongo)
public struct ProcessRecord: Equatable, Sendable {
    public enum State: Character, Sendable { case running = "R", sleeping = "S", diskWait = "D", stopped = "T", zombie = "Z", idle = "I" }
    public var pid: Int32, parent: Int32, group: Int32
    public var user: UInt32, savedUser: UInt32
    public var state: State
    public var name: String
    /// Milliseconds of CPU time used so far.
    public var cpuMilliseconds: UInt64
    public var virtualBytes: UInt64, residentBytes: UInt64
    /// The system's own recent-use figure (1.0 is one whole CPU); a sampler
    /// that has two reads works it out from `cpuMilliseconds` instead.
    public var cpuFraction: Double

    public init(pid: Int32, parent: Int32 = 0, group: Int32 = 0, user: UInt32 = 0, savedUser: UInt32 = 0,
                state: State = .running, name: String, cpuMilliseconds: UInt64 = 0, virtualBytes: UInt64 = 0,
                residentBytes: UInt64 = 0, cpuFraction: Double = 0) {
        self.pid = pid; self.parent = parent; self.group = group; self.user = user; self.savedUser = savedUser
        self.state = state; self.name = name; self.cpuMilliseconds = cpuMilliseconds
        self.virtualBytes = virtualBytes; self.residentBytes = residentBytes; self.cpuFraction = cpuFraction
    }

    init(_ p: oto_process) {
        var p = p
        let name = unsafe withUnsafeBytes(of: &p.name) { raw in
            unsafe String(decoding: raw.prefix { $0 != 0 }, as: UTF8.self)
        }
        self.init(pid: p.pid, parent: p.ppid, group: p.pgid, user: p.uid, savedUser: p.saved_uid,
                  state: State(rawValue: Character(UnicodeScalar(UInt8(bitPattern: p.state)))) ?? .running,
                  name: name, cpuMilliseconds: p.cpu_ms, virtualBytes: p.virtual_bytes,
                  residentBytes: p.resident_bytes, cpuFraction: p.cpu_fraction)
    }
}

extension Platform {
    /// Every process the system lists, in no order; nil when it can't say.
    public static func processes() -> [ProcessRecord]? {
        var space = [oto_process](repeating: oto_process(), count: 4096)
        let n = unsafe space.withUnsafeMutableBufferPointer { unsafe oto_process_list($0.baseAddress, $0.count) }
        guard n >= 0 else { return nil }
        return space.prefix(Int(n)).map(ProcessRecord.init)
    }

    /// Physical memory in bytes; 0 when unknown.
    public static func physicalMemory() -> UInt64 { oto_physical_memory() }

    /// The name of the user with this number, or the number when it has no name.
    public static func userName(_ uid: UInt32) -> String {
        var buf = [CChar](repeating: 0, count: 64)
        unsafe oto_user_name(uid, &buf, buf.count)
        return String(decoding: buf.prefix { $0 != 0 }.map { UInt8(bitPattern: $0) }, as: UTF8.self)
    }

    /// The parser for Linux's `/proc/<pid>/stat` and `status` (here so that
    /// fixtures test it on every system).
    public static func parseProc(stat: [UInt8], status: [UInt8], uptimeMilliseconds: UInt64 = 0,
                                 ticksPerSecond: Int = 100, pageSize: Int = 4096) -> ProcessRecord? {
        var out = oto_process()
        let r = unsafe stat.withUnsafeBufferPointer { s in
            unsafe status.withUnsafeBufferPointer { t in
                unsafe s.withMemoryRebound(to: CChar.self) { s in
                    unsafe t.withMemoryRebound(to: CChar.self) { t in
                        unsafe oto_parse_proc(s.baseAddress, s.count, t.baseAddress, t.count,
                                              uptimeMilliseconds, ticksPerSecond, pageSize, &out)
                    }
                }
            }
        }
        return r == 0 ? ProcessRecord(out) : nil
    }
}
