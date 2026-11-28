// SPDX-License-Identifier: BSD-2-Clause
//
// A typed IPC message, and its wire format.
//
// Imported from ADE's CurrentIPC (AbyssBSD desktop/de/currentipc/Msg.swift,
// e329b0c2^), relicensed BSD-2-Clause by the owner. Changes: the magic is
// "OTOM"; `pack` throws instead of silently truncating an oversized name or
// count; `unpack` owns the descriptors it is given (it closes the ones no field
// references, and all of them on error).
//
// A message is a small set of named, typed fields, one kind of which is a
// **file descriptor**: handing over an shm or dma-buf handle with no copies is
// the reason the control plane exists. Descriptors are not in the byte stream.
// They travel as SCM_RIGHTS ancillary data, and the field records their index
// in that array.
//
//   msg    := magic "OTOM" | version u8 | count u16 | field*
//   field  := nameLen u16 | name UTF-8 | kind u8 | payload
//   payload: .string  len u32 | UTF-8
//            .uint64  u64
//            .bool    u8 (0/1)
//            .bytes   len u32 | raw
//            .fd      index u8            (the fd itself rides in SCM_RIGHTS)
//
// Integers are big-endian: a documented format, not a memory dump.

#if canImport(Glibc)
import Glibc
#elseif canImport(Darwin)
import Darwin
#endif

/// What went wrong. Deliberately small: a caller retries, reports or gives up.
@_spi(Otorongo)
public enum IPCError: Error, Equatable, Sendable {
    case malformed(String)          // the bytes are not a message we can read
    case tooLarge(Int)              // a frame or record bigger than allowed
    case closed                     // the peer hung up, or mid-message
    case system(Int32, String)      // a syscall failed (errno, what we tried)
}

/// A typed IPC message: named fields, insertion-ordered so packing is
/// deterministic.
///
/// **Descriptor ownership is explicit.** `set(_:fd:)` *borrows*: keep the fd
/// open until `send` returns. A received message *owns* its descriptors: take
/// them with `takeFD(_:)` (then you close them), or drop them with
/// `closeFDs()`.
@_spi(Otorongo)
public struct Msg: Sendable {
    /// A field's value. `.fd` holds a raw descriptor; the index exists only on
    /// the wire.
    public enum Value: Equatable, Sendable {
        case string(String)
        case uint64(UInt64)
        case bool(Bool)
        case bytes([UInt8])
        case fd(Int32)
    }

    /// Refuse to allocate for a stream frame larger than this. A control message
    /// is a method name and a few scalars.
    public static let maxFrame = 1 << 20

    /// At most this many descriptors per message.
    public static let maxFDs = 16

    static let magic: [UInt8] = Array("OTOM".utf8)
    static let version: UInt8 = 1

    /// Insertion-ordered fields. A handful per message, so a linear scan beats
    /// a dictionary and keeps the order deterministic.
    public private(set) var fields: [(name: String, value: Value)] = []

    public init() {}

    // MARK: - Building

    /// Set a field, replacing any of the same name in place (so packing stays
    /// stable).
    public mutating func set(_ name: String, _ value: Value) {
        if let i = fields.firstIndex(where: { $0.name == name }) {
            fields[i] = (name, value)
        } else {
            fields.append((name, value))
        }
    }

    public mutating func set(_ name: String, _ value: String) { set(name, .string(value)) }
    public mutating func set(_ name: String, _ value: UInt64) { set(name, .uint64(value)) }
    public mutating func set(_ name: String, _ value: Bool)   { set(name, .bool(value)) }
    public mutating func set(_ name: String, bytes: [UInt8])  { set(name, .bytes(bytes)) }

    /// Attach a descriptor. Borrowed, not duplicated.
    public mutating func set(_ name: String, fd: Int32) { set(name, .fd(fd)) }

    // MARK: - Reading
    //
    // A getter returns nil when the field is absent *or* holds another type.

    public func has(_ name: String) -> Bool { value(name) != nil }

    public func value(_ name: String) -> Value? {
        fields.first(where: { $0.name == name })?.value
    }

    public func string(_ name: String) -> String? {
        if case .string(let s) = value(name) { return s }
        return nil
    }

    public func uint64(_ name: String) -> UInt64? {
        if case .uint64(let n) = value(name) { return n }
        return nil
    }

    public func bool(_ name: String) -> Bool? {
        if case .bool(let b) = value(name) { return b }
        return nil
    }

    public func bytes(_ name: String) -> [UInt8]? {
        if case .bytes(let b) = value(name) { return b }
        return nil
    }

    /// Borrow an attached descriptor. Still owned by the message.
    public func fd(_ name: String) -> Int32? {
        if case .fd(let f) = value(name) { return f }
        return nil
    }

    /// Take a descriptor out: the field is removed and the caller closes it.
    public mutating func takeFD(_ name: String) -> Int32? {
        guard let i = fields.firstIndex(where: { $0.name == name }),
              case .fd(let f) = fields[i].value else { return nil }
        fields.remove(at: i)
        return f
    }

    /// Close every descriptor still attached, and drop those fields.
    public mutating func closeFDs() {
        for f in fields {
            if case .fd(let raw) = f.value { close(raw) }
        }
        fields.removeAll(where: { if case .fd = $0.value { return true } else { return false } })
    }

    /// The descriptors attached, in field order: the order they go into
    /// SCM_RIGHTS, and so what the indices on the wire mean.
    public var attachedFDs: [Int32] {
        fields.compactMap { if case .fd(let f) = $0.value { return f } else { return nil } }
    }

    // MARK: - Wire format

    /// Serialize. Descriptors become indices; send `attachedFDs` alongside.
    /// Throws when a name, a value or the field count does not fit its length
    /// field, or there are more than `maxFDs` descriptors: ADE truncated
    /// silently, which corrupts the frame.
    public func pack() throws(IPCError) -> [UInt8] {
        guard fields.count <= Int(UInt16.max) else { throw .tooLarge(fields.count) }
        guard attachedFDs.count <= Msg.maxFDs else {
            throw .malformed("\(attachedFDs.count) descriptors exceeds the \(Msg.maxFDs) cap")
        }
        var out: [UInt8] = []
        out.reserveCapacity(64)
        out += Msg.magic
        out.append(Msg.version)
        out += be16(UInt16(fields.count))
        var fdIndex: UInt8 = 0
        for f in fields {
            let name = Array(f.name.utf8)
            guard name.count <= Int(UInt16.max) else { throw .tooLarge(name.count) }
            out += be16(UInt16(name.count))
            out += name
            switch f.value {
            case .string(let s):
                let b = Array(s.utf8)
                guard b.count <= Int(UInt32.max) else { throw .tooLarge(b.count) }
                out.append(Kind.string.rawValue)
                out += be32(UInt32(b.count))
                out += b
            case .uint64(let n):
                out.append(Kind.uint64.rawValue)
                out += be64(n)
            case .bool(let b):
                out.append(Kind.bool.rawValue)
                out.append(b ? 1 : 0)
            case .bytes(let b):
                guard b.count <= Int(UInt32.max) else { throw .tooLarge(b.count) }
                out.append(Kind.bytes.rawValue)
                out += be32(UInt32(b.count))
                out += b
            case .fd:
                out.append(Kind.fd.rawValue)
                out.append(fdIndex)
                fdIndex += 1
            }
        }
        return out
    }

    /// Parse bytes produced by `pack`. **Takes ownership of `fds`**, the
    /// descriptors that arrived over SCM_RIGHTS: on success the message owns
    /// the ones its fields name and any others are closed; on error all are
    /// closed. An index with no matching fd is malformed.
    public static func unpack(_ buf: [UInt8], fds: [Int32] = []) throws(IPCError) -> Msg {
        do {
            let m = try parse(buf, fds: fds)
            let kept = Set(m.attachedFDs)
            for f in fds where !kept.contains(f) { close(f) }   // unreferenced, or orphaned by a duplicate name
            return m
        } catch {
            for f in fds { close(f) }
            throw error
        }
    }

    private static func parse(_ buf: [UInt8], fds: [Int32]) throws(IPCError) -> Msg {
        var r = Reader(buf)
        guard try r.take(4) == magic else { throw .malformed("bad magic") }
        let v = try r.u8()
        guard v == version else { throw .malformed("unsupported version \(v)") }
        let count = try r.u16()
        var m = Msg()
        for _ in 0..<count {
            let nameLen = Int(try r.u16())
            // Lenient: invalid UTF-8 becomes replacement characters. A
            // mojibake key just won't match what a reader asks for.
            let name = String(decoding: try r.take(nameLen), as: UTF8.self)
            guard let kind = Kind(rawValue: try r.u8()) else {
                throw .malformed("unknown field kind for '\(name)'")
            }
            switch kind {
            case .string:
                let n = Int(try r.u32())
                m.set(name, .string(String(decoding: try r.take(n), as: UTF8.self)))
            case .uint64:
                m.set(name, .uint64(try r.u64()))
            case .bool:
                m.set(name, .bool(try r.u8() != 0))
            case .bytes:
                let n = Int(try r.u32())
                m.set(name, .bytes(try r.take(n)))
            case .fd:
                let idx = Int(try r.u8())
                guard idx < fds.count else {
                    throw .malformed("field '\(name)' names fd #\(idx), only \(fds.count) arrived")
                }
                m.set(name, .fd(fds[idx]))
            }
        }
        return m
    }

    private enum Kind: UInt8 {
        case string = 1, uint64 = 2, bool = 3, bytes = 4, fd = 5
    }

    private func be16(_ v: UInt16) -> [UInt8] { [UInt8(v >> 8), UInt8(v & 0xff)] }
    private func be32(_ v: UInt32) -> [UInt8] {
        [UInt8(truncatingIfNeeded: v >> 24), UInt8(truncatingIfNeeded: v >> 16),
         UInt8(truncatingIfNeeded: v >> 8), UInt8(truncatingIfNeeded: v)]
    }
    private func be64(_ v: UInt64) -> [UInt8] {
        (0..<8).reversed().map { UInt8(truncatingIfNeeded: v >> UInt64($0 * 8)) }
    }

    /// A bounds-checked cursor: every read succeeds or throws, so a truncated
    /// or hostile frame can't walk off the end of the buffer.
    private struct Reader {
        let b: [UInt8]
        var i = 0
        init(_ b: [UInt8]) { self.b = b }

        mutating func take(_ n: Int) throws(IPCError) -> [UInt8] {
            guard n >= 0, n <= b.count - i else {
                throw .malformed("truncated: wanted \(n) bytes at \(i) of \(b.count)")
            }
            defer { i += n }
            return Array(b[i..<(i + n)])
        }
        mutating func u8() throws(IPCError) -> UInt8 { try take(1)[0] }
        mutating func u16() throws(IPCError) -> UInt16 {
            let x = try take(2); return UInt16(x[0]) << 8 | UInt16(x[1])
        }
        mutating func u32() throws(IPCError) -> UInt32 {
            let x = try take(4)
            return x.reduce(UInt32(0)) { $0 << 8 | UInt32($1) }
        }
        mutating func u64() throws(IPCError) -> UInt64 {
            let x = try take(8)
            return x.reduce(UInt64(0)) { $0 << 8 | UInt64($1) }
        }
    }
}
