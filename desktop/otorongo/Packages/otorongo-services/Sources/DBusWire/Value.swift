// SPDX-License-Identifier: BSD-2-Clause
//
// Values. Text is held as bytes: a reader has checked them, and a writer
// checks them again.

public indirect enum DBusValue: Equatable, Sendable {
    case byte(UInt8)
    case boolean(Bool)
    case int16(Int16)
    case uint16(UInt16)
    case int32(Int32)
    case uint32(UInt32)
    case int64(Int64)
    case uint64(UInt64)
    /// Compared as a `Double`, so a NaN isn't equal to itself.
    case double(Double)
    case string([UInt8])
    case objectPath([UInt8])
    case signature([UInt8])
    /// An **index** into the descriptors that travel beside the message, not
    /// a descriptor. A message never holds a descriptor, so writing a
    /// message that was read can't send one a second time.
    case unixFD(UInt32)
    /// `ay`, kept as bytes. A reader gives every `ay` this way; a writer
    /// also takes `.array(.byte, …)`, which isn't equal to it.
    case bytes([UInt8])
    /// The element type, which an empty array needs, and the elements.
    case array(DBusType, [DBusValue])
    case structure([DBusValue])
    case dictEntry(key: DBusValue, value: DBusValue)
    case variant(DBusValue)

    /// The type the value's shape says it has. Whether that is a valid type
    /// is found by parsing its signature.
    func type(depth: Int = 0) throws(DBusError) -> DBusType {
        guard depth <= Limits.specDepth else { throw .tooDeep }
        switch self {
        case .byte: return .byte
        case .boolean: return .boolean
        case .int16: return .int16
        case .uint16: return .uint16
        case .int32: return .int32
        case .uint32: return .uint32
        case .int64: return .int64
        case .uint64: return .uint64
        case .double: return .double
        case .string: return .string
        case .objectPath: return .objectPath
        case .signature: return .signature
        case .unixFD: return .unixFD
        case .bytes: return .array(.byte)
        case .array(let element, _): return .array(element)
        case .structure(let fields):
            var types: [DBusType] = []
            for field in fields { types.append(try field.type(depth: depth + 1)) }
            return .structure(types)
        case .dictEntry(let key, let value):
            return .dictEntry(key: try key.type(depth: depth + 1), value: try value.type(depth: depth + 1))
        case .variant: return .variant
        }
    }
}

extension DBusValue {
    /// The signature of the value's type, as a variant would carry it.
    public func signature() throws(DBusError) -> [UInt8] {
        var codes: [UInt8] = []
        try type().appendCodes(to: &codes)
        return codes
    }
}
