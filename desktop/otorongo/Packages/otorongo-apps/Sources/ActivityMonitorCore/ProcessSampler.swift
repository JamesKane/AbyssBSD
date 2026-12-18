// SPDX-License-Identifier: BSD-2-Clause
//
// What Activity Monitor shows, from the system's process table (PHASE5 T7):
// each process as a row, with CPU use worked out between two samples and
// memory as a share of what the machine has. No AppKit here, and nothing
// that reads the system unless it is told where to: the source, the clock
// and the user names are arguments, so tests give their own.

@_spi(Otorongo) import OtoPlatform
#if canImport(Glibc)
import Glibc
#endif

public struct ProcessRow: Equatable, Sendable {
    public var pid: Int32, parent: Int32, group: Int32
    public var user: UInt32, savedUser: UInt32
    public var userName: String, savedUserName: String, parentName: String
    public var name: String
    /// "Running", "Stopped" or "Zombie": Jaguar's Process Viewer showed
    /// nothing finer (every sleeping process of its reference is "Running").
    public var status: String
    public var cpuPercent: Double, memoryPercent: Double
    public var cpuMilliseconds: UInt64
    public var virtualKilobytes: UInt64, residentKilobytes: UInt64

    public init(pid: Int32, parent: Int32 = 0, group: Int32 = 0, user: UInt32 = 0, savedUser: UInt32 = 0,
                userName: String = "", savedUserName: String = "", parentName: String = "", name: String,
                status: String = "Running", cpuPercent: Double = 0, memoryPercent: Double = 0,
                cpuMilliseconds: UInt64 = 0, virtualKilobytes: UInt64 = 0, residentKilobytes: UInt64 = 0) {
        self.pid = pid; self.parent = parent; self.group = group; self.user = user; self.savedUser = savedUser
        self.userName = userName; self.savedUserName = savedUserName; self.parentName = parentName
        self.name = name; self.status = status; self.cpuPercent = cpuPercent; self.memoryPercent = memoryPercent
        self.cpuMilliseconds = cpuMilliseconds; self.virtualKilobytes = virtualKilobytes
        self.residentKilobytes = residentKilobytes
    }
}

/// Which processes the "Show" pop-up lets through.
public enum ProcessFilter: Int, CaseIterable, Sendable {
    case all, mine, others, active, inactive

    /// The pop-up's titles. Jaguar's reference shows only "All Processes"; the
    /// others are this tool's (recorded as inferred in refcheck).
    public var title: String {
        switch self {
        case .all: "All Processes"
        case .mine: "My Processes"
        case .others: "Other Users\u{2019} Processes"
        case .active: "Active Processes"
        case .inactive: "Inactive Processes"
        }
    }

    public func admits(_ row: ProcessRow, me: UInt32) -> Bool {
        switch self {
        case .all: true
        case .mine: row.user == me
        case .others: row.user != me
        case .active: row.cpuPercent > 0
        case .inactive: row.cpuPercent == 0
        }
    }
}

public struct ProcessSampler {
    @_spi(Otorongo) public var source: () -> [ProcessRecord]?
    public var clock: () -> Double
    public var userName: (UInt32) -> String
    public var physicalBytes: UInt64
    private var before: [Int32: (cpu: UInt64, at: Double)] = [:]
    private var names: [UInt32: String] = [:]

    /// This machine's.
    public init() {
        self.init(source: { Platform.processes() }, clock: ProcessSampler.monotonic,
                  userName: { Platform.userName($0) }, physicalBytes: Platform.physicalMemory())
    }

    /// From anywhere: a test's or a scene's.
    @_spi(Otorongo)
    public init(source: @escaping () -> [ProcessRecord]?, clock: @escaping () -> Double = ProcessSampler.monotonic,
                userName: @escaping (UInt32) -> String, physicalBytes: UInt64) {
        self.source = source; self.clock = clock; self.userName = userName; self.physicalBytes = physicalBytes
    }

    public static func monotonic() -> Double {
        var t = timespec()
        unsafe clock_gettime(CLOCK_MONOTONIC, &t)
        return Double(t.tv_sec) + Double(t.tv_nsec) / 1e9
    }

    private mutating func name(_ uid: UInt32) -> String {
        if let n = names[uid] { return n }
        let n = userName(uid)
        names[uid] = n
        return n
    }

    /// Read the table. CPU use is the CPU time a process has used since the
    /// last sample over the time between them; a process not seen before has
    /// the system's own recent-use figure. Nil when the table can't be read.
    public mutating func sample() -> [ProcessRow]? {
        guard let records = source() else { return nil }
        let now = clock()
        var next: [Int32: (cpu: UInt64, at: Double)] = [:]
        let byPid = Dictionary(records.map { ($0.pid, $0.name) }, uniquingKeysWith: { a, _ in a })
        var rows: [ProcessRow] = []
        rows.reserveCapacity(records.count)
        for r in records {
            var cpu = r.cpuFraction * 100
            if let was = before[r.pid], now > was.at, r.cpuMilliseconds >= was.cpu {
                cpu = Double(r.cpuMilliseconds - was.cpu) / 1000 / (now - was.at) * 100
            }
            next[r.pid] = (r.cpuMilliseconds, now)
            let memory = physicalBytes > 0 ? Double(r.residentBytes) / Double(physicalBytes) * 100 : 0
            rows.append(ProcessRow(
                pid: r.pid, parent: r.parent, group: r.group, user: r.user, savedUser: r.savedUser,
                userName: name(r.user), savedUserName: name(r.savedUser),
                parentName: byPid[r.parent] ?? "", name: r.name,
                status: r.state == .zombie ? "Zombie" : r.state == .stopped ? "Stopped" : "Running",
                cpuPercent: min(max(cpu, 0), 9999), memoryPercent: memory, cpuMilliseconds: r.cpuMilliseconds,
                virtualKilobytes: r.virtualBytes / 1024, residentKilobytes: r.residentBytes / 1024))
        }
        before = next
        return rows
    }
}

/// "h:mm:ss.cc": how long a process has run, which Jaguar's own pane showed
/// as a date ("31Dec69", a duration read as a time since 1970).
public func formatCPUTime(milliseconds: UInt64) -> String {
    let cs = milliseconds / 10 % 100, s = milliseconds / 1000 % 60, m = milliseconds / 60_000 % 60, h = milliseconds / 3_600_000
    func two(_ n: UInt64) -> String { n < 10 ? "0\(n)" : "\(n)" }
    return h > 0 ? "\(h):\(two(m)):\(two(s)).\(two(cs))" : "\(m):\(two(s)).\(two(cs))"
}

/// "54,740": thousands set off, as the Statistics tab shows memory.
public func grouped(_ n: UInt64) -> String {
    let digits = Array(String(n))
    var out = ""
    for (i, d) in digits.enumerated() {
        if i > 0 && (digits.count - i) % 3 == 0 { out.append(",") }
        out.append(d)
    }
    return out
}

/// "14.20": two decimals, which is how the reference lists both columns.
public func formatPercent(_ value: Double) -> String {
    let hundredths = Int((max(value, 0) * 100).rounded())
    let f = hundredths % 100
    return "\(hundredths / 100).\(f < 10 ? "0" : "")\(f)"
}

/// What the Process menu may do to a process.
public enum ProcessSignal {
    case quit, forceQuit

    /// Send it; nil when it was sent, else why not, in words for a person.
    /// Never the system's own processes (pid 1 and below) or this one's.
    public func send(to pid: Int32, from me: Int32 = getpid()) -> String? {
        guard pid > 1, pid != me else { return "That process can\u{2019}t be quit from here." }
        guard kill(pid, self == .quit ? SIGTERM : SIGKILL) == 0 else {
            switch errno {
            case EPERM: return "You don\u{2019}t have permission to quit that process."
            case ESRCH: return "That process has already ended."
            default: return "The process couldn\u{2019}t be signalled (error \(errno))."
            }
        }
        return nil
    }
}
