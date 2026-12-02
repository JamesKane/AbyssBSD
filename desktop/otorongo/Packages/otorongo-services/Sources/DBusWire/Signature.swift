// SPDX-License-Identifier: BSD-2-Clause
//
// Type signatures (the specification's "Type System").

/// One complete type.
public indirect enum DBusType: Equatable, Sendable {
    case byte, boolean, int16, uint16, int32, uint32, int64, uint64, double
    case string, objectPath, signature, unixFD
    case variant
    case array(DBusType)
    /// At least one field.
    case structure([DBusType])
    /// Only ever an array's element; the key is a basic type.
    case dictEntry(key: DBusType, value: DBusType)

    /// The boundary a value of this type starts on.
    var alignment: Int {
        switch self {
        case .byte, .signature, .variant: 1
        case .int16, .uint16: 2
        case .boolean, .int32, .uint32, .string, .objectPath, .unixFD, .array: 4
        case .int64, .uint64, .double, .structure, .dictEntry: 8
        }
    }

    var isBasic: Bool {
        switch self {
        case .variant, .array, .structure, .dictEntry: false
        default: true
        }
    }

    private static let basicCodes: [(code: UInt8, type: DBusType)] = [
        (UInt8(ascii: "y"), .byte), (UInt8(ascii: "b"), .boolean),
        (UInt8(ascii: "n"), .int16), (UInt8(ascii: "q"), .uint16),
        (UInt8(ascii: "i"), .int32), (UInt8(ascii: "u"), .uint32),
        (UInt8(ascii: "x"), .int64), (UInt8(ascii: "t"), .uint64),
        (UInt8(ascii: "d"), .double), (UInt8(ascii: "s"), .string),
        (UInt8(ascii: "o"), .objectPath), (UInt8(ascii: "g"), .signature),
        (UInt8(ascii: "h"), .unixFD),
    ]

    /// Appends the type's signature. Whether the type is a valid one is only
    /// found by parsing that again.
    func appendCodes(to out: inout [UInt8], depth: Int = 0) throws(DBusError) {
        // A type built in code could nest without end: stop where no
        // signature could be valid.
        guard depth <= Limits.specDepth, out.count <= Limits.specSignatureLength else { throw .badSignature }
        switch self {
        case .variant:
            out.append(UInt8(ascii: "v"))
        case .array(let element):
            out.append(UInt8(ascii: "a"))
            try element.appendCodes(to: &out, depth: depth + 1)
        case .structure(let fields):
            out.append(UInt8(ascii: "("))
            for field in fields { try field.appendCodes(to: &out, depth: depth + 1) }
            out.append(UInt8(ascii: ")"))
        case .dictEntry(let key, let value):
            out.append(UInt8(ascii: "{"))
            try key.appendCodes(to: &out, depth: depth + 1)
            try value.appendCodes(to: &out, depth: depth + 1)
            out.append(UInt8(ascii: "}"))
        default:
            out.append(DBusType.basicCodes.first { $0.type == self }!.code)
        }
    }

    /// Zero or more complete types, or `badSignature`: at most 255 bytes,
    /// with arrays and structs each at most 32 deep.
    public static func parse(_ bytes: some Collection<UInt8>) throws(DBusError) -> [DBusType] {
        try parseCounting(bytes).types
    }

    /// `parse`, and how many types it built, nested ones included.
    static func parseCounting(_ bytes: some Collection<UInt8>) throws(DBusError)
        -> (types: [DBusType], count: Int) {
        guard bytes.count <= Limits.specSignatureLength else { throw .badSignature }
        var parser = Parser(bytes: Array(bytes))
        var types: [DBusType] = []
        while parser.position < parser.bytes.count {
            types.append(try parser.completeType(arrays: 0, structs: 0))
        }
        return (types, parser.count)
    }

    private struct Parser {
        let bytes: [UInt8]
        var position = 0
        var count = 0

        func peek() throws(DBusError) -> UInt8 {
            guard position < bytes.count else { throw .badSignature }
            return bytes[position]
        }

        mutating func completeType(arrays: Int, structs: Int) throws(DBusError) -> DBusType {
            let code = try peek()
            position += 1
            count += 1
            switch code {
            case UInt8(ascii: "v"):
                return .variant
            case UInt8(ascii: "a"):
                guard arrays < Limits.specSignatureNesting else { throw .badSignature }
                // A dict entry is read here and nowhere else.
                guard try peek() == UInt8(ascii: "{") else {
                    return .array(try completeType(arrays: arrays + 1, structs: structs))
                }
                position += 1
                count += 1
                let key = try completeType(arrays: arrays + 1, structs: structs)
                guard key.isBasic else { throw .badSignature }
                let value = try completeType(arrays: arrays + 1, structs: structs)
                guard try peek() == UInt8(ascii: "}") else { throw .badSignature }
                position += 1
                return .array(.dictEntry(key: key, value: value))
            case UInt8(ascii: "("):
                guard structs < Limits.specSignatureNesting else { throw .badSignature }
                var fields: [DBusType] = []
                while try peek() != UInt8(ascii: ")") {
                    fields.append(try completeType(arrays: arrays, structs: structs + 1))
                }
                position += 1
                guard !fields.isEmpty else { throw .badSignature }
                return .structure(fields)
            default:
                guard let basic = DBusType.basicCodes.first(where: { $0.code == code }) else {
                    throw .badSignature
                }
                return basic.type
            }
        }
    }
}
