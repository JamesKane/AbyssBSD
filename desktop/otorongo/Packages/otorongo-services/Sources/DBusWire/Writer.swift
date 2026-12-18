// SPDX-License-Identifier: BSD-2-Clause
//
// Marshalling, little-endian. The specification forbids sending what is
// invalid, so a writer checks as much as a reader does.

struct Writer {
    /// Starts on an 8-byte boundary of the message, so alignment is counted
    /// from index 0.
    private(set) var bytes: [UInt8] = []
    /// What every `h` index must be below.
    let descriptors: UInt32
    private var depth = 0

    init(descriptors: UInt32) {
        self.descriptors = descriptors
    }

    mutating func align(_ boundary: Int) {
        while bytes.count % boundary != 0 { bytes.append(0) }
    }

    mutating func fixed<T: FixedWidthInteger & UnsignedInteger>(_ value: T) {
        align(MemoryLayout<T>.size)
        // Least significant byte first, by arithmetic: no raw memory.
        for i in 0..<MemoryLayout<T>.size { bytes.append(UInt8(truncatingIfNeeded: value >> (i * 8))) }
    }

    private func checkRoom(for count: Int) throws(DBusError) {
        guard count <= Limits.specMessageLength - bytes.count else {
            throw .messageTooLong(bytes.count + count)
        }
    }

    private mutating func string(_ text: [UInt8]) throws(DBusError) {
        try checkRoom(for: text.count)
        guard !text.contains(0) else { throw .badTerminator }
        guard DBusText.isValidString(text) else { throw .badUTF8 }
        fixed(UInt32(text.count))
        bytes.append(contentsOf: text)
        bytes.append(0)
    }

    /// `codes` must already be a valid signature.
    private mutating func signatureText(_ codes: [UInt8]) {
        bytes.append(UInt8(codes.count))
        bytes.append(contentsOf: codes)
        bytes.append(0)
    }

    private mutating func descend() throws(DBusError) {
        guard depth < Limits.specDepth else { throw .tooDeep }
        depth += 1
    }

    /// `value` as one of `type`, which a valid signature named.
    mutating func value(_ value: DBusValue, as type: DBusType) throws(DBusError) {
        try checkRoom(for: 16)
        switch (type, value) {
        case (.byte, .byte(let v)): bytes.append(v)
        case (.boolean, .boolean(let v)): fixed(UInt32(v ? 1 : 0))
        case (.int16, .int16(let v)): fixed(UInt16(bitPattern: v))
        case (.uint16, .uint16(let v)): fixed(v)
        case (.int32, .int32(let v)): fixed(UInt32(bitPattern: v))
        case (.uint32, .uint32(let v)): fixed(v)
        case (.int64, .int64(let v)): fixed(UInt64(bitPattern: v))
        case (.uint64, .uint64(let v)): fixed(v)
        case (.double, .double(let v)): fixed(v.bitPattern)
        case (.string, .string(let v)): try string(v)
        case (.objectPath, .objectPath(let v)):
            guard DBusText.isValidObjectPath(v) else { throw .badObjectPath }
            try string(v)
        case (.signature, .signature(let v)):
            _ = try DBusType.parse(v)
            signatureText(v)
        case (.unixFD, .unixFD(let index)):
            guard index < descriptors else { throw .descriptorIndex(index) }
            fixed(index)
        case (.variant, .variant(let inner)):
            try descend()
            defer { depth -= 1 }
            let innerType = try inner.type()
            var codes: [UInt8] = []
            try innerType.appendCodes(to: &codes)
            // One complete type, and a valid one.
            guard try DBusType.parse(codes) == [innerType] else { throw .badSignature }
            signatureText(codes)
            try self.value(inner, as: innerType)
        case (.array(.byte), .bytes(let data)):
            try descend()
            defer { depth -= 1 }
            guard data.count <= Limits.specArrayLength else { throw .arrayTooLong(data.count) }
            try checkRoom(for: data.count + 8)
            fixed(UInt32(data.count))
            bytes.append(contentsOf: data)
        case (.array(let element), .array(let declared, let items)):
            guard element == declared else { throw .typeMismatch }
            try descend()
            defer { depth -= 1 }
            try array(alignment: element.alignment) { writer throws(DBusError) in
                for item in items { try writer.value(item, as: element) }
            }
        case (.structure(let types), .structure(let fields)):
            guard types.count == fields.count else { throw .typeMismatch }
            try descend()
            defer { depth -= 1 }
            align(8)
            for (field, type) in zip(fields, types) { try self.value(field, as: type) }
        case (.dictEntry(let keyType, let entryType), .dictEntry(let key, let entry)):
            try descend()
            defer { depth -= 1 }
            align(8)
            try self.value(key, as: keyType)
            try self.value(entry, as: entryType)
        default:
            throw .typeMismatch
        }
    }

    /// An array whose elements `body` writes. Its length counts neither the
    /// padding before the first element nor any after the last.
    mutating func array(alignment: Int,
                        _ body: (inout Writer) throws(DBusError) -> Void) throws(DBusError) {
        fixed(UInt32(0))
        let lengthAt = bytes.count - 4
        align(alignment)
        let start = bytes.count
        try body(&self)
        let length = bytes.count - start
        guard length <= Limits.specArrayLength else { throw .arrayTooLong(length) }
        for i in 0..<4 { bytes[lengthAt + i] = UInt8(truncatingIfNeeded: UInt32(length) >> (i * 8)) }
    }
}
