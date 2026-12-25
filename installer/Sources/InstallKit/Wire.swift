// SPDX-License-Identifier: BSD-2-Clause
//
// What the window and `abyss-install --serve` say to each other
// (docs/system/installer.md §4.6), as bytes. A stream socket carries frames: a
// four-byte big-endian length, then the body. A request is one frame; its
// answers are frames until a final one (`isFinal`).
//
// The plan travels as the property list of §4.2. Everything else is fields:
// integers big-endian, a string as a four-byte length and UTF-8, an optional
// as a byte (0 absent, 1 present) before its value, a list as a four-byte
// count before its items. Decoding never trusts a length: each is checked
// against what is left, so a hostile frame is an error, never a crash.

import Foundation

/// The largest frame either side sends or accepts: the time zones and disks
/// are a few tens of kilobytes; a failed step's output is cut to 4 KiB.
public let maxFrameBytes = 1 << 20

public struct WireError: Error, Sendable, Equatable, CustomStringConvertible {
    public var description: String
    public init(_ description: String) { self.description = description }
}

// MARK: The machine, as the window is shown it

/// A disk the window may offer.
public struct DiskFacts: Sendable, Equatable {
    public var device: String
    public var serial: String
    public var model: String
    public var bytes: UInt64
    /// What is on it, as a plan's `erase` must name it.
    public var contents: [ErasedPartition]
    /// Why it cannot be chosen (the refusal's sentence), or nil.
    public var unavailable: String?

    public init(device: String, serial: String, model: String, bytes: UInt64, contents: [ErasedPartition],
                unavailable: String?) {
        self.device = device; self.serial = serial; self.model = model; self.bytes = bytes
        self.contents = contents; self.unavailable = unavailable
    }
}

/// The `machine` answer: what the window offers.
public struct MachineFacts: Sendable, Equatable {
    public var disks: [DiskFacts]
    public var keymaps: [String]
    public var timezones: [String]
    public var desktops: [Desktop]
    public var layouts: [Layout]

    public init(disks: [DiskFacts], keymaps: [String], timezones: [String], desktops: [Desktop], layouts: [Layout]) {
        self.disks = disks; self.keymaps = keymaps; self.timezones = timezones
        self.desktops = desktops; self.layouts = layouts
    }

    /// The facts of `machine`: its whole disks (not memory disks) by name, each
    /// with why it cannot be used; the sorted names; the desktops it carries
    /// (`none` always).
    public init(_ machine: Machine) {
        let minimum = minimumDiskBytes(machine.payload)
        disks = machine.inventory.disks.filter { $0.kind == .disk }.map { d in
            let why = unavailability(of: d, on: machine).map(\.description)
                ?? (d.bytes < minimum ? Refusal.diskTooSmall(d.name, has: d.bytes, needs: minimum).description : nil)
            return DiskFacts(device: d.name, serial: d.serial, model: d.model, bytes: d.bytes,
                             contents: d.allPartitions.map(ErasedPartition.init), unavailable: why)
        }
        keymaps = machine.keymaps.sorted()
        timezones = machine.timezones.sorted()
        desktops = Desktop.allCases.filter { $0 == .none || !(machine.payload.desktops[$0] ?? []).isEmpty }
        layouts = Layout.allCases.filter { machine.payload.layouts.contains($0) }
    }
}

// MARK: Requests and events

public enum Request: Sendable, Equatable {
    /// The facts the window offers.
    case machine
    /// Compile the plan as `install` would, and say what would happen.
    case check(Plan)
    /// Compile and run it, with an event as each step starts.
    case install(Plan)
    /// Restart the computer, once an install has finished (Finish Up's Restart).
    case restart
}

public enum Event: Sendable, Equatable {
    case machine(MachineFacts)
    /// `check`'s answer: each step's purpose, in order.
    case steps([String])
    /// A step starts: its index from 0, how many there are, and what it does.
    case step(index: Int, count: Int, purpose: String)
    /// The install is finished; the device holds the new system.
    case done(device: String)
    /// The plan cannot be carried out, and nothing was written.
    case refused(String)
    /// A step failed: which, its purpose, and the end of what it printed.
    case failed(index: Int, purpose: String, output: String)
    /// The caller may not ask (checked from the kernel's account of the peer).
    case notPermitted
    /// The request could not be read.
    case invalid(String)
    /// Another install is running.
    case busy
    /// The computer is restarting.
    case restarting

    /// Whether this answer ends the request: everything but `step`.
    public var isFinal: Bool {
        if case .step = self { return false }
        return true
    }
}

// MARK: Encoding

struct Writer {
    var bytes: [UInt8] = []
    mutating func u8(_ v: UInt8) { bytes.append(v) }
    mutating func u32(_ v: UInt32) { for s in stride(from: 24, through: 0, by: -8) { bytes.append(UInt8(truncatingIfNeeded: v >> UInt32(s))) } }
    mutating func u64(_ v: UInt64) { for s in stride(from: 56, through: 0, by: -8) { bytes.append(UInt8(truncatingIfNeeded: v >> UInt64(s))) } }
    mutating func count(_ n: Int) { u32(UInt32(clamping: n)) }
    mutating func raw(_ b: [UInt8]) { count(b.count); bytes += b }
    mutating func string(_ s: String) { raw(Array(s.utf8)) }
    mutating func strings(_ list: [String]) { count(list.count); for s in list { string(s) } }
    mutating func optional(_ s: String?) {
        if let s { u8(1); string(s) } else { u8(0) }
    }
}

struct Reader {
    let bytes: [UInt8]
    var at = 0
    init(_ bytes: [UInt8]) { self.bytes = bytes }

    var atEnd: Bool { at == bytes.count }
    mutating func take(_ n: Int) throws(WireError) -> ArraySlice<UInt8> {
        guard n >= 0, bytes.count - at >= n else { throw WireError("a field runs past the end of the message") }
        defer { at += n }
        return bytes[at..<at + n]
    }
    mutating func u8() throws(WireError) -> UInt8 {
        guard let b = try take(1).first else { throw WireError("a byte is missing") }
        return b
    }
    mutating func u32() throws(WireError) -> UInt32 { try take(4).reduce(0) { $0 << 8 | UInt32($1) } }
    mutating func u64() throws(WireError) -> UInt64 { try take(8).reduce(0) { $0 << 8 | UInt64($1) } }
    mutating func count() throws(WireError) -> Int {
        let n = Int(try u32())
        // Every item takes a byte at least: a count beyond what is left is a lie.
        guard n <= bytes.count - at else { throw WireError("a list says it has \(n) items in \(bytes.count - at) bytes") }
        return n
    }
    mutating func raw() throws(WireError) -> [UInt8] { Array(try take(try count())) }
    mutating func string() throws(WireError) -> String {
        let b = try raw()
        guard let s = String(validating: b, as: UTF8.self) else { throw WireError("a string is not UTF-8") }
        return s
    }
    mutating func strings() throws(WireError) -> [String] {
        var out: [String] = []
        for _ in 0..<(try count()) { out.append(try string()) }
        return out
    }
    mutating func optional() throws(WireError) -> String? {
        switch try u8() {
        case 0: return nil
        case 1: return try string()
        case let b: throw WireError("an optional is marked \(b)")
        }
    }
    func finished() throws(WireError) {
        guard atEnd else { throw WireError("\(bytes.count - at) bytes after the message") }
    }
}

private enum RequestTag: UInt8 { case machine = 1, check, install, restart }
private enum EventTag: UInt8 {
    case machine = 1, steps, step, done, refused, failed, notPermitted, invalid, busy, restarting
}

extension Plan {
    /// The plan as the property list `abyss-install PLAN` reads.
    public func propertyList() throws -> [UInt8] {
        let e = PropertyListEncoder()
        e.outputFormat = .xml
        return Array(try e.encode(self))
    }

    public init(propertyList bytes: [UInt8]) throws {
        self = try PropertyListDecoder().decode(Plan.self, from: Data(bytes))
    }
}

extension Request {
    public func encoded() throws -> [UInt8] {
        var w = Writer()
        switch self {
        case .machine: w.u8(RequestTag.machine.rawValue)
        case .check(let p): w.u8(RequestTag.check.rawValue); w.raw(try p.propertyList())
        case .install(let p): w.u8(RequestTag.install.rawValue); w.raw(try p.propertyList())
        case .restart: w.u8(RequestTag.restart.rawValue)
        }
        return w.bytes
    }

    public init(decoding bytes: [UInt8]) throws(WireError) {
        var r = Reader(bytes)
        let tag = try r.u8()
        switch RequestTag(rawValue: tag) {
        case .machine?:
            self = .machine
        case .restart?:
            self = .restart
        case .check?, .install?:
            let list = try r.raw()
            let plan: Plan
            do { plan = try Plan(propertyList: list) } catch { throw WireError("the plan cannot be read: \(error)") }
            self = tag == RequestTag.check.rawValue ? .check(plan) : .install(plan)
        case nil:
            throw WireError("no request is numbered \(tag)")
        }
        try r.finished()
    }
}

extension Event {
    public func encoded() -> [UInt8] {
        var w = Writer()
        switch self {
        case .machine(let f):
            w.u8(EventTag.machine.rawValue)
            w.count(f.disks.count)
            for d in f.disks {
                w.string(d.device); w.string(d.serial); w.string(d.model); w.u64(d.bytes)
                w.count(d.contents.count)
                for p in d.contents {
                    w.u32(UInt32(clamping: p.index)); w.string(p.type); w.optional(p.label); w.optional(p.pool)
                }
                w.optional(d.unavailable)
            }
            w.strings(f.keymaps); w.strings(f.timezones)
            w.strings(f.desktops.map(\.rawValue)); w.strings(f.layouts.map(\.rawValue))
        case .steps(let list): w.u8(EventTag.steps.rawValue); w.strings(list)
        case .step(let i, let n, let purpose):
            w.u8(EventTag.step.rawValue); w.u32(UInt32(clamping: i)); w.u32(UInt32(clamping: n)); w.string(purpose)
        case .done(let device): w.u8(EventTag.done.rawValue); w.string(device)
        case .refused(let why): w.u8(EventTag.refused.rawValue); w.string(why)
        case .failed(let i, let purpose, let output):
            w.u8(EventTag.failed.rawValue); w.u32(UInt32(clamping: i)); w.string(purpose); w.string(output)
        case .notPermitted: w.u8(EventTag.notPermitted.rawValue)
        case .invalid(let why): w.u8(EventTag.invalid.rawValue); w.string(why)
        case .busy: w.u8(EventTag.busy.rawValue)
        case .restarting: w.u8(EventTag.restarting.rawValue)
        }
        return w.bytes
    }

    public init(decoding bytes: [UInt8]) throws(WireError) {
        var r = Reader(bytes)
        let tag = try r.u8()
        switch EventTag(rawValue: tag) {
        case .machine?:
            var disks: [DiskFacts] = []
            for _ in 0..<(try r.count()) {
                let device = try r.string(), serial = try r.string(), model = try r.string(), size = try r.u64()
                var contents: [ErasedPartition] = []
                for _ in 0..<(try r.count()) {
                    contents.append(ErasedPartition(index: Int(try r.u32()), type: try r.string(), label: try r.optional(),
                                                    pool: try r.optional()))
                }
                disks.append(DiskFacts(device: device, serial: serial, model: model, bytes: size, contents: contents,
                                       unavailable: try r.optional()))
            }
            let keymaps = try r.strings(), timezones = try r.strings()
            let desktops = try r.strings().map { (s: String) throws(WireError) -> Desktop in
                guard let d = Desktop(rawValue: s) else { throw WireError("no desktop is called \(s)") }
                return d
            }
            let layouts = try r.strings().map { (s: String) throws(WireError) -> Layout in
                guard let l = Layout(rawValue: s) else { throw WireError("no layout is called \(s)") }
                return l
            }
            self = .machine(MachineFacts(disks: disks, keymaps: keymaps, timezones: timezones, desktops: desktops,
                                         layouts: layouts))
        case .steps?: self = .steps(try r.strings())
        case .step?: self = .step(index: Int(try r.u32()), count: Int(try r.u32()), purpose: try r.string())
        case .done?: self = .done(device: try r.string())
        case .refused?: self = .refused(try r.string())
        case .failed?: self = .failed(index: Int(try r.u32()), purpose: try r.string(), output: try r.string())
        case .notPermitted?: self = .notPermitted
        case .invalid?: self = .invalid(try r.string())
        case .busy?: self = .busy
        case .restarting?: self = .restarting
        case nil: throw WireError("no answer is numbered \(tag)")
        }
        try r.finished()
    }
}

// MARK: Frames

/// A body as a frame: its length, then itself.
public func frame(_ body: [UInt8]) -> [UInt8] {
    var w = Writer()
    w.u32(UInt32(clamping: body.count))
    return w.bytes + body
}

/// The body length a frame's four-byte header gives, or an error past
/// `maxFrameBytes`.
public func frameLength(_ header: [UInt8]) throws(WireError) -> Int {
    var r = Reader(header)
    let n = Int(try r.u32())
    guard n <= maxFrameBytes else { throw WireError("a frame of \(n) bytes is larger than \(maxFrameBytes)") }
    return n
}
