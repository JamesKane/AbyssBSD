// SPDX-License-Identifier: BSD-2-Clause
//
// Unmarshalling.
//
// No length a peer declares is believed until it has been compared with the
// bytes that are there, and nothing is reserved from one. Every type takes at
// least one byte (there are no empty structs), so a loop over an array always
// moves. Recursion is bounded by `Limits.specDepth`.

struct Reader {
    /// A whole message, or its first bytes: alignment is counted from index 0.
    let bytes: [UInt8]
    let bigEndian: Bool
    var position: Int
    /// Where the innermost block ends: the message, or an array's data.
    var end: Int
    private var valuesLeft: Int
    private var depth = 0
    /// One more than the largest `h` index read, or 0.
    private(set) var descriptorsUsed: UInt64 = 0

    init(bytes: [UInt8], bigEndian: Bool, position: Int, end: Int, maxValues: Int) {
        self.bytes = bytes
        self.bigEndian = bigEndian
        self.position = position
        self.end = end
        self.valuesLeft = maxValues
    }

    private mutating func spend(_ count: Int) throws(DBusError) {
        guard count <= valuesLeft else { throw .tooManyValues }
        valuesLeft -= count
    }

    private mutating func descend() throws(DBusError) {
        guard depth < Limits.specDepth else { throw .tooDeep }
        depth += 1
    }

    mutating func align(_ boundary: Int) throws(DBusError) {
        while position % boundary != 0 {
            guard position < end else { throw .truncated }
            guard bytes[position] == 0 else { throw .badPadding }
            position += 1
        }
    }

    private mutating func take(_ count: Int) throws(DBusError) -> ArraySlice<UInt8> {
        guard count <= end - position else { throw .truncated }
        defer { position += count }
        return bytes[position..<position + count]
    }

    mutating func fixed<T: FixedWidthInteger & UnsignedInteger>(_: T.Type) throws(DBusError) -> T {
        try align(MemoryLayout<T>.size)
        let raw = try take(MemoryLayout<T>.size)
        var value: T = 0
        if bigEndian {
            for byte in raw { value = value << 8 | T(truncatingIfNeeded: byte) }
        } else {
            for byte in raw.reversed() { value = value << 8 | T(truncatingIfNeeded: byte) }
        }
        return value
    }

    /// `length` bytes of text and the NUL after them, which isn't returned.
    private mutating func text(_ length: Int) throws(DBusError) -> [UInt8] {
        // Before copying: there must be room for the text and its NUL.
        guard length < end - position else { throw .truncated }
        let text = Array(try take(length))
        guard try take(1).first == 0 else { throw .badTerminator }
        return text
    }

    private mutating func string() throws(DBusError) -> [UInt8] {
        let text = try text(Int(try fixed(UInt32.self)))
        guard !text.contains(0) else { throw .badTerminator }
        guard DBusText.isValidString(text) else { throw .badUTF8 }
        return text
    }

    private mutating func signatureText() throws(DBusError) -> [UInt8] {
        try text(Int(try fixed(UInt8.self)))
    }

    /// One value of a type that a parsed signature named.
    mutating func value(_ type: DBusType) throws(DBusError) -> DBusValue {
        try spend(1)
        switch type {
        case .byte: return .byte(try fixed(UInt8.self))
        case .boolean:
            let raw = try fixed(UInt32.self)
            guard raw <= 1 else { throw .badBoolean(raw) }
            return .boolean(raw == 1)
        case .int16: return .int16(Int16(bitPattern: try fixed(UInt16.self)))
        case .uint16: return .uint16(try fixed(UInt16.self))
        case .int32: return .int32(Int32(bitPattern: try fixed(UInt32.self)))
        case .uint32: return .uint32(try fixed(UInt32.self))
        case .int64: return .int64(Int64(bitPattern: try fixed(UInt64.self)))
        case .uint64: return .uint64(try fixed(UInt64.self))
        case .double: return .double(Double(bitPattern: try fixed(UInt64.self)))
        case .string: return .string(try string())
        case .objectPath:
            let path = try string()
            guard DBusText.isValidObjectPath(path) else { throw .badObjectPath }
            return .objectPath(path)
        case .signature:
            let codes = try signatureText()
            _ = try DBusType.parse(codes)
            return .signature(codes)
        case .unixFD:
            let index = try fixed(UInt32.self)
            descriptorsUsed = max(descriptorsUsed, UInt64(index) + 1)
            return .unixFD(index)
        case .variant:
            try descend()
            defer { depth -= 1 }
            let (types, count) = try DBusType.parseCounting(try signatureText())
            guard types.count == 1 else { throw .badSignature }
            // The parsed type is kept by any array inside, so it costs too.
            try spend(count)
            return .variant(try value(types[0]))
        case .array(let element):
            try descend()
            defer { depth -= 1 }
            return try array(of: element)
        case .structure(let fields):
            try descend()
            defer { depth -= 1 }
            try align(8)
            var values: [DBusValue] = []
            for field in fields { values.append(try value(field)) }
            return .structure(values)
        case .dictEntry(let key, let entry):
            try descend()
            defer { depth -= 1 }
            try align(8)
            let first = try value(key)
            return .dictEntry(key: first, value: try value(entry))
        }
    }

    /// An array's length, and the padding before its first element, which is
    /// there even when there is no element. Returns where its data ends.
    mutating func arrayHeader(alignment: Int) throws(DBusError) -> Int {
        let length = Int(try fixed(UInt32.self))
        guard length <= Limits.specArrayLength else { throw .arrayTooLong(length) }
        try align(alignment)
        guard length <= end - position else { throw .truncated }
        return position + length
    }

    private mutating func array(of element: DBusType) throws(DBusError) -> DBusValue {
        let dataEnd = try arrayHeader(alignment: element.alignment)
        if element == .byte { return .bytes(Array(try take(dataEnd - position))) }
        // No element may read past the array's data.
        let outer = end
        end = dataEnd
        defer { end = outer }
        var values: [DBusValue] = []
        while position < dataEnd { values.append(try value(element)) }
        return .array(element, values)
    }

    /// One `(yv)` of the header, which is as deep as it would be anywhere:
    /// inside an array and a struct.
    mutating func headerField() throws(DBusError) -> (code: UInt8, value: DBusValue) {
        try descend()
        try descend()
        defer { depth -= 2 }
        try spend(1)
        try align(8)
        let code = try fixed(UInt8.self)
        guard case .variant(let inner) = try value(.variant) else { throw .typeMismatch }
        return (code, inner)
    }
}
