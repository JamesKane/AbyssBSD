// SPDX-License-Identifier: BSD-2-Clause
//
// What a peer may send, and what must not be sent. Each refusal is checked
// for its reason, so that none passes by being refused for another.

import Testing
@testable import DBusWire

/// A value in a little-endian header or body, assembled by hand.
private func le(_ value: UInt32) -> [UInt8] {
    (0..<4).map { UInt8(truncatingIfNeeded: value >> ($0 * 8)) }
}

private func pad(_ bytes: inout [UInt8], to boundary: Int) {
    while bytes.count % boundary != 0 { bytes.append(0) }
}

/// A header field: its code, its signature and its value's bytes. The value
/// starts 4 bytes into the field when the signature is one letter.
private struct RawField {
    var code: UInt8
    var signature: String
    var value: [UInt8]

    static func uint32(_ code: UInt8, _ value: UInt32) -> RawField {
        RawField(code: code, signature: "u", value: le(value))
    }
    static func string(_ code: UInt8, _ text: String, as signature: String = "s") -> RawField {
        RawField(code: code, signature: signature, value: le(UInt32(text.utf8.count)) + ascii(text) + [0])
    }
    static func signature(_ text: String) -> RawField {
        RawField(code: 8, signature: "g", value: [UInt8(text.utf8.count)] + ascii(text) + [0])
    }
}

/// A little-endian message of whatever fields and body are given, right or
/// wrong.
private func raw(type: UInt8 = 2, serial: UInt32 = 2, flags: UInt8 = 0,
                 fields: [RawField], body: [UInt8] = []) -> [UInt8] {
    var array: [UInt8] = []
    for field in fields {
        // The array's data starts at 16, so its own offsets align the same.
        pad(&array, to: 8)
        array += [field.code, UInt8(field.signature.utf8.count)] + ascii(field.signature) + [0]
        array += field.value
    }
    var message = ascii("l") + [type, flags, 1] + le(UInt32(body.count)) + le(serial)
    message += le(UInt32(array.count)) + array
    pad(&message, to: 8)
    return message + body
}

/// A method return whose body claims `signature`.
private func reply(_ signature: String, _ body: [UInt8], fds: UInt32? = nil) -> [UInt8] {
    var fields: [RawField] = [.uint32(5, 1)]
    if !signature.isEmpty { fields.append(.signature(signature)) }
    if let fds { fields.append(.uint32(9, fds)) }
    return raw(fields: fields, body: body)
}

private func refusal(_ bytes: [UInt8], descriptors: Int = 0, limits: Limits = Limits()) -> DBusError? {
    do {
        _ = try Message(bytes: bytes, availableDescriptors: descriptors, limits: limits)
        return nil
    } catch {
        return error
    }
}

/// `count` variants, one in another, around a byte.
private func variants(_ count: Int) -> [UInt8] {
    var body: [UInt8] = []
    for _ in 1..<count { body += [1, UInt8(ascii: "v"), 0] }
    return body + [1, UInt8(ascii: "y"), 0, 7]
}

@Suite struct HostileSignatureTests {
    @Test func whatIsNotASignatureIsRefused() {
        let bad = [
            "a", "aa", "(ii", "ii)", ")", "}", "()", "a()", "{sv}", "({sv})", "a{vs}", "a{(i)s}",
            "a{ays}", "a{s}", "a{}", "a{sss}", "a{sv", "a{s", "a{", "(", "r", "e", "m", "*", "?",
            "@", "&", "^", "z", "i\0", " ", "\u{e9}",
        ]
        for text in bad {
            #expect(throws: DBusError.badSignature, "\(text)") { try DBusType.parse(ascii(text)) }
        }
    }

    @Test func lengthAndNestingAreBounded() throws {
        func repeated(_ s: String, _ n: Int) -> String { String(repeating: s, count: n) }
        #expect(try DBusType.parse(ascii(repeated("y", 255))).count == 255)
        let deepest = repeated("a", 32) + repeated("(", 32) + "y" + repeated(")", 32)
        #expect(try DBusType.parse(ascii(deepest)).count == 1)
        for text in [repeated("y", 256), repeated("a", 33) + "y",
                     repeated("(", 33) + "y" + repeated(")", 33),
                     // Structs between arrays don't reset the arrays' count.
                     repeated("a(", 33) + "y" + repeated(")", 33),
                     repeated("a{y", 33) + "y" + repeated("}", 33)] {
            #expect(throws: DBusError.badSignature) { try DBusType.parse(ascii(text)) }
        }
    }

    @Test func aSignatureInABodyIsChecked() {
        // As a value, as a variant's type, and as the header's.
        #expect(refusal(reply("g", [1, UInt8(ascii: "a"), 0])) == .badSignature)
        #expect(refusal(reply("v", [2] + ascii("ii") + [0, 0, 0, 0, 0, 0, 0, 0, 0])) == .badSignature)
        #expect(refusal(reply("v", [0, 0])) == .badSignature)
        // The array of `()` that reads nothing, for ever.
        #expect(refusal(reply("v", [3] + ascii("a()") + [0, 4, 0, 0, 0, 0, 0, 0, 0])) == .badSignature)
        #expect(refusal(reply("a()", le(4) + [0, 0, 0, 0])) == .badSignature)
        // A variant's signature longer than what is there.
        #expect(refusal(reply("v", [255, UInt8(ascii: "y"), 0])) == .truncated)
    }
}

@Suite struct HostileTextTests {
    @Test func onlyStrictUTF8IsAString() {
        let good: [[UInt8]] = [
            [], [0x7F], [0xC2, 0x80], [0xDF, 0xBF], [0xE0, 0xA0, 0x80], [0xED, 0x9F, 0xBF],
            [0xEE, 0x80, 0x80], [0xF0, 0x90, 0x80, 0x80], [0xF4, 0x8F, 0xBF, 0xBF],
            [0xEF, 0xBF, 0xBF], [0xEF, 0xB7, 0x90],  // noncharacters are allowed
        ]
        for bytes in good { #expect(DBusText.isValidString(bytes), "\(bytes)") }
        let bad: [[UInt8]] = [
            [0], [0x80], [0xBF], [0xC0, 0x80], [0xC1, 0xBF], [0xC2], [0xC2, 0x41], [0xE0, 0x9F, 0xBF],
            [0xE2, 0x82], [0xED, 0xA0, 0x80], [0xED, 0xBF, 0xBF], [0xF0, 0x8F, 0xBF, 0xBF],
            [0xF4, 0x90, 0x80, 0x80], [0xF5, 0x80, 0x80, 0x80], [0xF8, 0x88, 0x80, 0x80, 0x80],
            [0xFE], [0xFF],
        ]
        for bytes in bad { #expect(!DBusText.isValidString(bytes), "\(bytes)") }
    }

    @Test func stringsOnTheWireAreChecked() {
        #expect(refusal(reply("s", le(2) + [0xC0, 0x80, 0])) == .badUTF8)
        #expect(refusal(reply("s", le(3) + [0x61, 0, 0x62, 0])) == .badTerminator)
        #expect(refusal(reply("s", le(1) + [0x61, 0x62])) == .badTerminator)
        #expect(refusal(reply("g", [1, UInt8(ascii: "y"), 1])) == .badTerminator)
        // No room for the NUL, and lengths far past the message.
        #expect(refusal(reply("s", le(1) + [0x61])) == .truncated)
        #expect(refusal(reply("s", le(.max) + [0x61, 0])) == .truncated)
        #expect(refusal(reply("o", le(0x8000_0000) + [0])) == .truncated)
    }

    @Test func objectPaths() {
        for path in ["/", "/a", "/org/gtk/Menus", "/_/0/A9_"] {
            #expect(DBusText.isValidObjectPath(ascii(path)), "\(path)")
        }
        for path in ["", "a", "a/b", "//", "/a/", "/a//b", "/a-b", "/a.b", "/a b", "/\u{e9}", "/a\0"] {
            #expect(!DBusText.isValidObjectPath(ascii(path)), "\(path)")
        }
        #expect(refusal(reply("o", le(3) + ascii("/a/") + [0])) == .badObjectPath)
    }

    @Test func names() {
        let long = "a." + String(repeating: "b", count: 253)
        for name in ["a.b", "org.gtk.Menus", "_7.zip", long] {
            #expect(DBusText.isValidInterfaceName(ascii(name)), "\(name)")
            #expect(DBusText.isValidBusName(ascii(name)), "\(name)")
        }
        for name in ["", "a", ".a.b", "a..b", "a.b.", "a.1b", "7zip.a", "a.b c", "a./b", long + "b"] {
            #expect(!DBusText.isValidInterfaceName(ascii(name)), "\(name)")
            #expect(!DBusText.isValidBusName(ascii(name)), "\(name)")
        }
        #expect(DBusText.isValidBusName(ascii("a-b.c")) && !DBusText.isValidInterfaceName(ascii("a-b.c")))
        #expect(DBusText.isValidBusName(ascii(":1.42")) && !DBusText.isValidInterfaceName(ascii(":1.42")))
        for name in [":", ":1", ":.1", ":1.", "1.2", "a.:b"] {
            #expect(!DBusText.isValidBusName(ascii(name)), "\(name)")
        }
        for name in ["A", "_x9", String(repeating: "m", count: 255)] {
            #expect(DBusText.isValidMemberName(ascii(name)), "\(name)")
        }
        for name in ["", "9a", "a.b", "a-b", String(repeating: "m", count: 256)] {
            #expect(!DBusText.isValidMemberName(ascii(name)), "\(name)")
        }
    }
}

@Suite struct HostileBodyTests {
    @Test func aBooleanIsZeroOrOne() {
        #expect(refusal(reply("b", le(1))) == nil)
        #expect(refusal(reply("b", le(2))) == .badBoolean(2))
        #expect(refusal(reply("b", le(0x100))) == .badBoolean(0x100))
    }

    @Test func paddingIsZero() {
        #expect(refusal(reply("yu", [1, 0, 0, 0] + le(2))) == nil)
        #expect(refusal(reply("yu", [1, 0, 9, 0] + le(2))) == .badPadding)
        // Before an empty array's first element, and before a struct.
        #expect(refusal(reply("at", le(0) + [0, 0, 0, 1])) == .badPadding)
        #expect(refusal(reply("y(y)", [1, 1, 0, 0, 0, 0, 0, 0, 2])) == .badPadding)
        // After the header's fields.
        var bytes = helloBytes
        bytes[127] = 1
        #expect(refusal(bytes) == .badPadding)
    }

    @Test func anArraysLengthIsNotBelieved() {
        #expect(refusal(reply("ay", le((1 << 26) + 1))) == .arrayTooLong((1 << 26) + 1))
        #expect(refusal(reply("au", le(.max))) == .arrayTooLong(Int(UInt32.max)))
        #expect(refusal(reply("ay", le(1 << 26))) == .truncated)
        #expect(refusal(reply("au", le(8) + le(1))) == .truncated)
        // An element that runs past the array's end, though not the body's.
        #expect(refusal(reply("au", le(5) + le(1) + le(2))) == .truncated)
        #expect(refusal(reply("as", le(6) + le(3) + ascii("abc") + [0])) == .truncated)
        // Padding after the last element isn't part of an array.
        #expect(refusal(reply("a(y)", le(8) + le(0) + [1, 0, 0, 0, 0, 0, 0, 0])) == .truncated)
    }

    @Test func theBodyIsExactlyItsSignature() {
        #expect(refusal(reply("", [0])) == .trailingBytes)
        #expect(refusal(reply("y", [1, 0])) == .trailingBytes)
        #expect(refusal(reply("y", [])) == .truncated)
        #expect(refusal(reply("uu", le(1))) == .truncated)
        #expect(refusal(helloBytes + [0]) == .trailingBytes)
        #expect(refusal(Array(helloBytes.dropLast())) == .truncated)
    }

    @Test func nestingStopsAtSixtyFour() {
        #expect(refusal(reply("v", variants(64))) == nil)
        #expect(refusal(reply("v", variants(65))) == .tooDeep)
        // Far past any stack, if it were followed.
        #expect(refusal(reply("v", variants(100_000))) == .tooDeep)
        // Other containers count too: an array in 64 variants.
        var body: [UInt8] = []
        for _ in 1..<64 { body += [1, UInt8(ascii: "v"), 0] }
        body += [2] + ascii("ay") + [0]
        pad(&body, to: 4)
        #expect(refusal(reply("v", body + le(0))) == .tooDeep)
    }

    @Test func theNumberOfValuesIsBounded() {
        let ten = reply("au", le(40) + (0..<10).flatMap { le($0) })
        // The reply's two header fields cost 4 each, the body 11.
        #expect(refusal(ten, limits: Limits(maxValues: 64)) == nil)
        #expect(refusal(ten, limits: Limits(maxValues: 12)) == .tooManyValues)
        // A byte array is one value, however long.
        let bytes = reply("ay", le(1000) + [UInt8](repeating: 7, count: 1000))
        #expect(refusal(bytes, limits: Limits(maxValues: 12)) == nil)
        // A variant's types cost, even when its array is empty.
        let fields = String(repeating: "y", count: 200)
        let wide = [UInt8(fields.count + 3)] + ascii("a(\(fields))") + [0]
        var body = wide
        pad(&body, to: 4)
        body += le(0)
        pad(&body, to: 8)
        #expect(refusal(reply("v", body)) == nil)
        #expect(refusal(reply("v", body), limits: Limits(maxValues: 100)) == .tooManyValues)
    }

    @Test func descriptorIndicesStayInsideUnixFDs() {
        #expect(refusal(reply("h", le(0), fds: 1), descriptors: 1) == nil)
        #expect(refusal(reply("h", le(0))) == .descriptorIndex(0))
        // Descriptors that arrived aren't this message's unless it says so.
        #expect(refusal(reply("h", le(0)), descriptors: 5) == .descriptorIndex(0))
        #expect(refusal(reply("h", le(1), fds: 1), descriptors: 5) == .descriptorIndex(1))
        #expect(refusal(reply("h", le(.max), fds: 1), descriptors: 1) == .descriptorIndex(.max))
        #expect(refusal(reply("ah", le(8) + le(0) + le(7), fds: 1), descriptors: 1) == .descriptorIndex(7))
        #expect(refusal(reply("", [], fds: 2), descriptors: 1)
            == .missingDescriptors(declared: 2, available: 1))
        #expect(refusal(reply("", [], fds: 17), descriptors: 100) == .tooManyDescriptors(17))
        #expect(refusal(reply("", [], fds: .max)) == .tooManyDescriptors(Int(UInt32.max)))
        // In a field this version doesn't know, before `UNIX_FDS` is seen.
        let unknown = RawField(code: 200, signature: "h", value: le(3))
        #expect(refusal(raw(fields: [unknown, .uint32(5, 1)])) == .descriptorIndex(3))
        #expect(refusal(raw(fields: [unknown, .uint32(5, 1), .uint32(9, 4)]), descriptors: 4) == nil)
    }

    @Test func aMessageReadHoldsNoDescriptorToSendAgain() throws {
        let message = try Message(bytes: reply("h", le(0), fds: 1), availableDescriptors: 3)
        #expect(message.unixFDs == 1 && message.body == [.unixFD(0)])
        #expect(try Message(bytes: message.encoded(), availableDescriptors: 1) == message)
    }
}

@Suite struct HostileHeaderTests {
    @Test func theFixedBytes() {
        func changed(_ index: Int, _ value: UInt8) -> DBusError? {
            var bytes = helloBytes
            bytes[index] = value
            return refusal(bytes)
        }
        #expect(changed(0, UInt8(ascii: "x")) == .badEndianness(UInt8(ascii: "x")))
        #expect(changed(1, 0) == .invalidMessageType)
        #expect(changed(3, 2) == .badProtocolVersion(2))
        #expect(changed(8, 0) == .zeroSerial)
    }

    @Test func framingRefusesWhatItCouldNeverAccept() throws {
        func prefix(body: UInt32, fields: UInt32) -> [UInt8] {
            ascii("l") + [1, 0, 1] + le(body) + le(1) + le(fields)
        }
        func refused(_ bytes: [UInt8], limits: Limits = Limits()) -> DBusError? {
            do { _ = try Message.frameLength(bytes, limits: limits); return nil } catch { return error }
        }
        let most: UInt32 = 1 << 27
        #expect(try Message.frameLength(prefix(body: most - 16, fields: 0)) == 1 << 27)
        #expect(refused(prefix(body: most - 15, fields: 0)) == .messageTooLong((1 << 27) + 1))
        // The header's padding counts.
        #expect(refused(prefix(body: most - 20, fields: 1)) == .messageTooLong((1 << 27) + 4))
        #expect(refused(prefix(body: .max, fields: 1 << 26))
            == .messageTooLong((1 << 26) + 16 + Int(UInt32.max)))
        #expect(refused(prefix(body: 0, fields: (1 << 26) + 1)) == .arrayTooLong((1 << 26) + 1))
        #expect(refused(prefix(body: 0, fields: .max)) == .arrayTooLong(Int(UInt32.max)))
        #expect(refused(helloBytes, limits: Limits(maxMessageLength: 127)) == .messageTooLong(128))
        // A limit can be lowered, never raised.
        #expect(Limits(maxMessageLength: .max).maxMessageLength == 1 << 27)
    }

    @Test func headerFields() {
        let reply = RawField.uint32(5, 1)
        #expect(refusal(raw(fields: [reply])) == nil)
        #expect(refusal(raw(fields: [reply, .uint32(0, 1)])) == .invalidHeaderField)
        #expect(refusal(raw(fields: [reply, reply])) == .duplicateHeaderField(5))
        // Each known field, holding the wrong type.
        for code in UInt8(1)...9 {
            let wrong = RawField(code: code, signature: "y", value: [1])
            #expect(refusal(raw(fields: [wrong])) == .headerFieldType(code), "\(code)")
        }
        #expect(refusal(raw(fields: [reply, .string(1, "/a")])) == .headerFieldType(1))
        // A field array that ends inside a field.
        var bytes = raw(fields: [reply])
        bytes[12] = 6
        #expect(refusal(bytes) == .truncated)
    }

    @Test func unknownFieldsTypesAndFlagsAreIgnored() throws {
        // A later field of any valid type: here `a{sv}`, empty. Its length
        // is 8 bytes into the field, and 4 of padding follow it.
        let later = RawField(code: 42, signature: "a{sv}", value: le(0) + [0, 0, 0, 0])
        #expect(try Message(bytes: raw(fields: [later, .uint32(5, 1)])).replySerial == 1)
        // Its value must still be well formed.
        let broken = RawField(code: 42, signature: "b", value: le(2))
        #expect(refusal(raw(fields: [broken, .uint32(5, 1)])) == .badBoolean(2))
        let odd = try Message(bytes: raw(type: 9, flags: 0xF8, fields: []))
        #expect(odd.type == MessageType(rawValue: 9) && odd.flags.rawValue == 0xF8)
    }

    @Test func eachTypeHasItsRequiredFields() {
        let path = RawField.string(1, "/a", as: "o"), interface = RawField.string(2, "a.b")
        let member = RawField.string(3, "C"), error = RawField.string(4, "a.Error")
        let serial = RawField.uint32(5, 1)
        func check(_ type: UInt8, _ all: [RawField]) {
            #expect(refusal(raw(type: type, fields: all)) == nil)
            for field in all {
                let rest = all.filter { $0.code != field.code }
                #expect(refusal(raw(type: type, fields: rest)) == .missingHeaderField(field.code))
            }
        }
        check(1, [path, member])
        check(2, [serial])
        check(3, [error, serial])
        check(4, [path, interface, member])
    }

    @Test func headerNamesAreChecked() {
        let bad: [(RawField, DBusError)] = [
            (.string(1, "a", as: "o"), .badObjectPath),
            (.string(1, "/org/freedesktop/DBus/Local", as: "o"), .badHeaderValue(1)),
            (.string(2, "nodot"), .badHeaderValue(2)),
            (.string(2, "org.freedesktop.DBus.Local"), .badHeaderValue(2)),
            (.string(3, "a.b"), .badHeaderValue(3)),
            (.string(4, "nodot"), .badHeaderValue(4)),
            (.uint32(5, 0), .badHeaderValue(5)),
            (.string(6, "nodot"), .badHeaderValue(6)),
            (.string(7, ""), .badHeaderValue(7)),
            (.signature("a"), .badSignature),
        ]
        for (field, error) in bad {
            #expect(refusal(raw(type: 9, fields: [field])) == error, "field \(field.code)")
        }
    }
}

@Suite struct DamagedMessageTests {
    private static let sample = Message(
        type: .signal, serial: 9, path: "/org/a", interface: "org.a.B", member: "Changed",
        destination: ":1.2", sender: "org.a", unixFDs: 1,
        body: [
            .string(ascii("h\u{e9}llo")), .boolean(true), .unixFD(0), .bytes([1, 2, 3]),
            .array(.dictEntry(key: .string, value: .variant), [
                .dictEntry(key: .string(ascii("k")),
                           value: .variant(.structure([.uint32(1), .signature(ascii("ai"))]))),
            ]),
            .variant(.variant(.array(.objectPath, [.objectPath(ascii("/x"))]))),
        ])

    @Test func everyShorterPrefixIsRefused() throws {
        let bytes = try Self.sample.encoded()
        for length in 0..<bytes.count {
            #expect(refusal(Array(bytes.prefix(length)), descriptors: 1) == .truncated, "\(length)")
        }
    }

    /// Every byte changed several ways. Nothing may trap; what is still
    /// accepted must be something this codec would itself send.
    @Test func everyByteDamaged() throws {
        let bytes = try Self.sample.encoded()
        var accepted = 0
        for index in bytes.indices {
            for value in [bytes[index] ^ 0x01, bytes[index] ^ 0x80, 0x00, 0x7F, 0xFF,
                          UInt8(ascii: "a"), UInt8(ascii: "v"), UInt8(ascii: "(")]
            where value != bytes[index] {
                var damaged = bytes
                damaged[index] = value
                guard let message = try? Message(bytes: damaged, availableDescriptors: 1) else { continue }
                accepted += 1
                let again = try message.encoded()
                #expect(try Message(bytes: again, availableDescriptors: 1).encoded() == again)
            }
        }
        // Changed letters of a string, for one, are still a message.
        #expect(accepted > 0)
    }
}

@Suite struct RefusedWritingTests {
    private func refused(_ body: [DBusValue], fds: UInt32 = 0) -> DBusError? {
        refused(Message(type: .methodReturn, serial: 1, replySerial: 1, unixFDs: fds, body: body))
    }

    private func refused(_ message: Message) -> DBusError? {
        do { _ = try message.encoded(); return nil } catch { return error }
    }

    @Test func badValuesAreNotSent() {
        #expect(refused([.string([0xC0, 0x80])]) == .badUTF8)
        #expect(refused([.string([0x61, 0])]) == .badTerminator)
        #expect(refused([.objectPath(ascii("a"))]) == .badObjectPath)
        #expect(refused([.signature(ascii("a"))]) == .badSignature)
        #expect(refused([.unixFD(0)]) == .descriptorIndex(0))
        #expect(refused([.unixFD(1)], fds: 1) == .descriptorIndex(1))
        #expect(refused([.array(.uint32, [.string(ascii("x"))])]) == .typeMismatch)
        #expect(refused([.array(.structure([.byte]), [.structure([.byte(1), .byte(2)])])]) == .typeMismatch)
        #expect(refused([.array(.array(.byte), [.array(.uint32, [])])]) == .typeMismatch)
    }

    @Test func badTypesAreNotSent() {
        let entry = DBusValue.dictEntry(key: .byte(1), value: .byte(2))
        #expect(refused([entry]) == .badSignature)
        #expect(refused([.variant(entry)]) == .badSignature)
        #expect(refused([.structure([])]) == .badSignature)
        #expect(refused([.variant(.structure([]))]) == .badSignature)
        #expect(refused([.array(.dictEntry(key: .variant, value: .byte), [])]) == .badSignature)
        #expect(refused([DBusValue](repeating: .byte(0), count: 256)) == .badSignature)
        #expect(refused([.variant(.structure([DBusValue](repeating: .byte(0), count: 254)))]) == .badSignature)
    }

    @Test func nestingStopsWhenWritingToo() {
        var value = DBusValue.byte(1)
        for _ in 0..<64 { value = .variant(value) }
        #expect(refused([value]) == nil)
        #expect(refused([.variant(value)]) == .tooDeep)
        var structs = DBusValue.byte(1)
        for _ in 0..<500 { structs = .structure([structs]) }
        #expect(refused([structs]) == .tooDeep)
        var type = DBusType.byte
        for _ in 0..<500 { type = .array(type) }
        #expect(refused([.array(type, [])]) == .badSignature)
    }

    @Test func badHeadersAreNotSent() {
        #expect(refused(Message(type: .methodReturn, serial: 0, replySerial: 1)) == .zeroSerial)
        #expect(refused(Message(type: MessageType(rawValue: 0), serial: 1)) == .invalidMessageType)
        #expect(refused(Message(type: .methodCall, serial: 1, path: "/a")) == .missingHeaderField(3))
        #expect(refused(Message(type: .methodCall, serial: 1, path: "a", member: "M")) == .badHeaderValue(1))
        #expect(refused(Message(type: .methodReturn, serial: 1, replySerial: 0)) == .badHeaderValue(5))
        #expect(refused(Message(type: .methodReturn, serial: 1, replySerial: 1, sender: "x"))
            == .badHeaderValue(7))
    }
}
