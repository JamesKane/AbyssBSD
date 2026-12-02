// SPDX-License-Identifier: BSD-2-Clause
//
// Bytes worked out by hand from the D-Bus Specification. None of them is
// this codec's output, or another implementation's.

import Testing
@testable import DBusWire

/// The bytes of ASCII text.
func ascii(_ text: String) -> [UInt8] { Array(text.utf8) }

/// Reads `types` from a block that starts on an 8-byte boundary, and
/// requires that they use all of it.
private func read(_ signature: String, _ bytes: [UInt8], bigEndian: Bool) throws -> [DBusValue] {
    var reader = Reader(bytes: bytes, bigEndian: bigEndian, position: 0, end: bytes.count, maxValues: 1000)
    var values: [DBusValue] = []
    for type in try DBusType.parse(ascii(signature)) { values.append(try reader.value(type)) }
    #expect(reader.position == bytes.count)
    return values
}

private func written(_ signature: String, _ values: [DBusValue]) throws -> [UInt8] {
    var writer = Writer(descriptors: 4)
    for (value, type) in zip(values, try DBusType.parse(ascii(signature))) {
        try writer.value(value, as: type)
    }
    return writer.bytes
}

@Suite struct SpecificationExampleTests {
    /// "Marshalling basic types": 'foo', '+' and 'bar', little-endian.
    @Test func threeStrings() throws {
        var bytes: [UInt8] = [3, 0, 0, 0]
        bytes += ascii("foo") + [0]
        bytes += [1, 0, 0, 0]
        bytes += ascii("+") + [0]
        bytes += [0, 0]
        bytes += [3, 0, 0, 0]
        bytes += ascii("bar") + [0]
        let values: [DBusValue] = [.string(ascii("foo")), .string(ascii("+")), .string(ascii("bar"))]
        #expect(try read("sss", bytes, bigEndian: false) == values)
        #expect(try written("sss", values) == bytes)
    }

    /// "Marshalling containers": an array holding the INT64 5, big-endian.
    @Test func anArrayOfOneInt64() throws {
        let bytes: [UInt8] = [0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 5]
        #expect(try read("ax", bytes, bigEndian: true) == [.array(.int64, [.int64(5)])])
        let little: [UInt8] = [8, 0, 0, 0, 0, 0, 0, 0, 5, 0, 0, 0, 0, 0, 0, 0]
        #expect(try read("ax", little, bigEndian: false) == [.array(.int64, [.int64(5)])])
        #expect(try written("ax", [.array(.int64, [.int64(5)])]) == little)
    }

    /// "Marshalling containers": a variant holding the UINT64 5, big-endian.
    @Test func aVariantOfAUInt64() throws {
        var bytes: [UInt8] = [1, UInt8(ascii: "t"), 0]
        bytes += [0, 0, 0, 0, 0]
        bytes += [0, 0, 0, 0, 0, 0, 0, 5]
        #expect(try read("v", bytes, bigEndian: true) == [.variant(.uint64(5))])
    }

    /// An empty array still pads to its element's boundary.
    @Test func anEmptyArrayIsPadded() throws {
        let bytes: [UInt8] = [0, 0, 0, 0, 0, 0, 0, 0]
        for signature in ["at", "a(y)", "a{yy}", "ad"] {
            let values = try read(signature, bytes, bigEndian: false)
            #expect(try written(signature, values) == bytes, "\(signature)")
        }
        #expect(try written("au", [.array(.uint32, [])]) == [0, 0, 0, 0])
        // Without its padding it is short.
        #expect(throws: DBusError.truncated) { try read("at", [0, 0, 0, 0], bigEndian: false) }
    }

    /// Every fixed type, both ways round, with the padding each needs after a
    /// single byte.
    @Test func everyFixedType() throws {
        let values: [DBusValue] = [
            .byte(0xAB), .int16(-2), .byte(1), .uint16(0x1234), .byte(1), .boolean(true),
            .byte(1), .int32(-3), .byte(1), .uint32(0x01020304), .byte(1), .int64(-4),
            .byte(1), .uint64(0x0102030405060708), .byte(1), .double(1.5), .byte(1), .unixFD(2),
        ]
        let signature = "ynyqybyiyuyxytydyh"
        var big: [UInt8] = []
        big += [0xAB, 0, 0xFF, 0xFE]                                  // 0: y, n at 2
        big += [1, 0, 0x12, 0x34]                                     // 4: y, q at 6
        big += [1, 0, 0, 0, 0, 0, 0, 1]                               // 8: y, b at 12
        big += [1, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFD]                   // 16: y, i at 20
        big += [1, 0, 0, 0, 1, 2, 3, 4]                               // 24: y, u at 28
        big += [1, 0, 0, 0, 0, 0, 0, 0]                               // 32: y
        big += [0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFC]       // 40: x
        big += [1, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8]       // 48: y, t at 56
        big += [1, 0, 0, 0, 0, 0, 0, 0, 0x3F, 0xF8, 0, 0, 0, 0, 0, 0] // 64: y, d at 72
        big += [1, 0, 0, 0, 0, 0, 0, 2]                               // 80: y, h at 84
        var little: [UInt8] = []
        little += [0xAB, 0, 0xFE, 0xFF]
        little += [1, 0, 0x34, 0x12]
        little += [1, 0, 0, 0, 1, 0, 0, 0]
        little += [1, 0, 0, 0, 0xFD, 0xFF, 0xFF, 0xFF]
        little += [1, 0, 0, 0, 4, 3, 2, 1]
        little += [1, 0, 0, 0, 0, 0, 0, 0]
        little += [0xFC, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]
        little += [1, 0, 0, 0, 0, 0, 0, 0, 8, 7, 6, 5, 4, 3, 2, 1]
        little += [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xF8, 0x3F]
        little += [1, 0, 0, 0, 2, 0, 0, 0]
        #expect(try read(signature, big, bigEndian: true) == values)
        #expect(try read(signature, little, bigEndian: false) == values)
        #expect(try written(signature, values) == little)
    }

    /// A signature value, a path, byte arrays, and a struct and a dict entry
    /// that start on 8.
    @Test func textBytesAndStructs() throws {
        var bytes: [UInt8] = []
        bytes += [2] + ascii("ai") + [0]                         // 0: g
        bytes += [2, 0, 0, 0] + ascii("/a") + [0]                // 4..11: o
        bytes += [0]                                             // 11
        bytes += [3, 0, 0, 0, 9, 8, 7]                           // 12..19: ay
        bytes += [0, 0, 0, 0, 0]                                 // pad to 24
        bytes += [6]                                             // 24: (y)
        bytes += [0, 0, 0]                                       // 25..28
        bytes += [10, 0, 0, 0]                                   // 28: a{yy}'s length
        // Data starts at 32: two entries, each on 8; the last isn't padded.
        bytes += [1, 2, 0, 0, 0, 0, 0, 0, 3, 4]
        let values: [DBusValue] = [
            .signature(ascii("ai")), .objectPath(ascii("/a")), .bytes([9, 8, 7]),
            .structure([.byte(6)]),
            .array(.dictEntry(key: .byte, value: .byte), [
                .dictEntry(key: .byte(1), value: .byte(2)), .dictEntry(key: .byte(3), value: .byte(4)),
            ]),
        ]
        #expect(try read("goay(y)a{yy}", bytes, bigEndian: false) == values)
        #expect(try written("goay(y)a{yy}", values) == bytes)
        // `.array(.byte, …)` is written as `.bytes` is.
        #expect(try written("ay", [.array(.byte, [.byte(9)])]) == [1, 0, 0, 0, 9])
    }
}

/// `Hello` as a client sends it, with the fields in `encoded()`'s order.
let helloBytes: [UInt8] = {
    var b: [UInt8] = []
    b += ascii("l") + [1, 0, 1]                  // little-endian, METHOD_CALL, version 1
    b += [0, 0, 0, 0]                            // 4: no body
    b += [1, 0, 0, 0]                            // 8: serial
    b += [109, 0, 0, 0]                          // 12: fields, 16..<125
    b += [1, 1] + ascii("o") + [0]               // 16: PATH
    b += [21, 0, 0, 0] + ascii("/org/freedesktop/DBus") + [0, 0, 0]              // to 48
    b += [2, 1] + ascii("s") + [0]               // 48: INTERFACE
    b += [20, 0, 0, 0] + ascii("org.freedesktop.DBus") + [0, 0, 0, 0]            // to 80
    b += [3, 1] + ascii("s") + [0]               // 80: MEMBER
    b += [5, 0, 0, 0] + ascii("Hello") + [0, 0, 0]                               // to 96
    b += [6, 1] + ascii("s") + [0]               // 96: DESTINATION
    b += [20, 0, 0, 0] + ascii("org.freedesktop.DBus") + [0]                     // to 125
    b += [0, 0, 0]                               // header padding, to 128
    return b
}()

/// A big-endian signal carrying the three strings above.
let bigSignalBytes: [UInt8] = {
    var b: [UInt8] = []
    b += ascii("B") + [4, 1, 1]                  // SIGNAL, NO_REPLY_EXPECTED
    b += [0, 0, 0, 24]                           // 4: body length
    b += [1, 2, 3, 4]                            // 8: serial
    b += [0, 0, 0, 57]                           // 12: fields, 16..<73
    b += [1, 1] + ascii("o") + [0, 0, 0, 0, 2] + ascii("/a") + [0] + [0, 0, 0, 0, 0]     // to 32
    b += [2, 1] + ascii("s") + [0, 0, 0, 0, 3] + ascii("a.b") + [0] + [0, 0, 0, 0]       // to 48
    b += [3, 1] + ascii("s") + [0, 0, 0, 0, 1] + ascii("C") + [0] + [0, 0, 0, 0, 0, 0]   // to 64
    b += [8, 1] + ascii("g") + [0, 3] + ascii("sss") + [0]                               // to 73
    b += [0, 0, 0, 0, 0, 0, 0]                   // to 80
    b += [0, 0, 0, 3] + ascii("foo") + [0]
    b += [0, 0, 0, 1] + ascii("+") + [0, 0, 0]
    b += [0, 0, 0, 3] + ascii("bar") + [0]
    return b
}()

@Suite struct MessageVectorTests {
    let hello = Message(type: .methodCall, serial: 1, path: "/org/freedesktop/DBus",
                        interface: "org.freedesktop.DBus", member: "Hello",
                        destination: "org.freedesktop.DBus")

    @Test func aMethodCallBothWays() throws {
        #expect(helloBytes.count == 128)
        #expect(try Message.frameLength(helloBytes) == 128)
        #expect(try Message(bytes: helloBytes) == hello)
        #expect(try hello.encoded() == helloBytes)
    }

    @Test func aBigEndianSignal() throws {
        #expect(bigSignalBytes.count == 104)
        let message = try Message(bytes: bigSignalBytes)
        #expect(message == Message(
            type: .signal, serial: 0x01020304, flags: .noReplyExpected, path: "/a", interface: "a.b",
            member: "C", body: [.string(ascii("foo")), .string(ascii("+")), .string(ascii("bar"))]))
        #expect(try Message(bytes: message.encoded()) == message)
    }

    @Test func aFrameIsKnownFromItsFirstSixteenBytes() throws {
        for bytes in [helloBytes, bigSignalBytes] {
            for short in 0..<16 { #expect(try Message.frameLength(bytes.prefix(short)) == nil) }
            #expect(try Message.frameLength(bytes.prefix(16)) == bytes.count)
            // What follows in a stream doesn't matter.
            #expect(try Message.frameLength((bytes + [1, 2, 3])[...]) == bytes.count)
        }
    }

    /// Every type in one message, through the header and back.
    @Test func everyTypeRoundTrips() throws {
        let entry = DBusType.dictEntry(key: .string, value: .variant)
        let body: [DBusValue] = [
            .byte(1), .boolean(false), .int16(.min), .uint16(.max), .int32(.min), .uint32(.max),
            .int64(.min), .uint64(.max), .double(-0.25), .string(ascii("h\u{e9}")), .objectPath(ascii("/")),
            .signature(ascii("a{sv}ii")), .unixFD(1), .bytes([]), .bytes([1, 2, 3]),
            .array(.array(.uint16), [.array(.uint16, [.uint16(1)]), .array(.uint16, [])]),
            .structure([.byte(1), .structure([.uint64(2)])]),
            .array(entry, [.dictEntry(key: .string(ascii("k")), value: .variant(.variant(.int32(5))))]),
            .variant(.array(entry, [])),
        ]
        let message = Message(type: .methodReturn, serial: 7, replySerial: 6, destination: ":1.0",
                              sender: "org.example.a-b", unixFDs: 2, body: body)
        let bytes = try message.encoded()
        #expect(try Message(bytes: bytes, availableDescriptors: 2) == message)
    }

    @Test func aDoubleKeepsItsBits() throws {
        let bits: UInt64 = 0x7FF8_0000_0000_1234
        let message = Message(type: .methodReturn, serial: 1, replySerial: 1,
                              body: [.double(Double(bitPattern: bits))])
        let read = try Message(bytes: message.encoded())
        guard case .double(let value) = read.body.first else { Issue.record("not a double"); return }
        #expect(value.bitPattern == bits)
    }

    /// The shape of `org.gtk.Menus.Start`'s reply, `a(uuaa{sv})`.
    @Test func aMenuListingRoundTrips() throws {
        let attribute = DBusType.dictEntry(key: .string, value: .variant)
        let item = DBusValue.array(attribute, [
            .dictEntry(key: .string(ascii("label")), value: .variant(.string(ascii("_File")))),
            .dictEntry(key: .string(ascii(":submenu")),
                       value: .variant(.structure([.uint32(1), .uint32(0)]))),
        ])
        let group = DBusType.structure([.uint32, .uint32, .array(.array(attribute))])
        let body: [DBusValue] = [.array(group, [
            .structure([.uint32(0), .uint32(0), .array(.array(attribute), [item])]),
        ])]
        let message = Message(type: .methodReturn, serial: 2, replySerial: 1, body: body)
        #expect(try Message(bytes: message.encoded()) == message)
    }
}
