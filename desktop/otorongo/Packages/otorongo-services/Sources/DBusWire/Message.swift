// SPDX-License-Identifier: BSD-2-Clause
//
// Messages: a header of signature `yyyyuua(yv)`, padding to 8, and a body.

/// A message's second byte. Types this version doesn't name are read, not
/// refused: the specification says to ignore them, and their bytes and
/// descriptors must still be consumed.
public struct MessageType: RawRepresentable, Hashable, Sendable {
    public let rawValue: UInt8
    public init(rawValue: UInt8) { self.rawValue = rawValue }

    public static let methodCall = MessageType(rawValue: 1)
    public static let methodReturn = MessageType(rawValue: 2)
    public static let error = MessageType(rawValue: 3)
    public static let signal = MessageType(rawValue: 4)
}

/// The third byte. Unknown bits are kept and mean nothing.
public struct MessageFlags: OptionSet, Hashable, Sendable {
    public let rawValue: UInt8
    public init(rawValue: UInt8) { self.rawValue = rawValue }

    public static let noReplyExpected = MessageFlags(rawValue: 0x1)
    public static let noAutoStart = MessageFlags(rawValue: 0x2)
    public static let allowInteractiveAuthorization = MessageFlags(rawValue: 0x4)
}

/// One message. Header text is bytes, as on the wire. The header's signature
/// is that of `body`.
///
/// It holds no descriptors, only how many travel with it (`unixFDs`). A
/// connection queues those that arrive, tells
/// `init(bytes:availableDescriptors:limits:)` how many it has, and then takes
/// exactly the first `unixFDs` of them for this message.
public struct Message: Equatable, Sendable {
    public var type: MessageType
    public var flags: MessageFlags
    public var serial: UInt32
    public var path: [UInt8]?
    public var interface: [UInt8]?
    public var member: [UInt8]?
    public var errorName: [UInt8]?
    public var replySerial: UInt32?
    public var destination: [UInt8]?
    public var sender: [UInt8]?
    public var unixFDs: UInt32
    public var body: [DBusValue]

    public init(type: MessageType, serial: UInt32, flags: MessageFlags = [],
                path: String? = nil, interface: String? = nil, member: String? = nil,
                errorName: String? = nil, replySerial: UInt32? = nil,
                destination: String? = nil, sender: String? = nil,
                unixFDs: UInt32 = 0, body: [DBusValue] = []) {
        self.type = type
        self.serial = serial
        self.flags = flags
        self.path = path.map { Array($0.utf8) }
        self.interface = interface.map { Array($0.utf8) }
        self.member = member.map { Array($0.utf8) }
        self.errorName = errorName.map { Array($0.utf8) }
        self.replySerial = replySerial
        self.destination = destination.map { Array($0.utf8) }
        self.sender = sender.map { Array($0.utf8) }
        self.unixFDs = unixFDs
        self.body = body
    }

    /// The header field codes.
    public enum Field {
        public static let path: UInt8 = 1
        public static let interface: UInt8 = 2
        public static let member: UInt8 = 3
        public static let errorName: UInt8 = 4
        public static let replySerial: UInt8 = 5
        public static let destination: UInt8 = 6
        public static let sender: UInt8 = 7
        public static let signature: UInt8 = 8
        public static let unixFDs: UInt8 = 9
    }

    /// The 12 fixed bytes and the length of the field array.
    public static let prefixLength = 16

    private static let littleEndianFlag = UInt8(ascii: "l")
    private static let bigEndianFlag = UInt8(ascii: "B")
    private static let protocolVersion: UInt8 = 1
    private static let fieldType = DBusType.structure([.byte, .variant])

    // MARK: framing

    /// How long the message is that starts `bytes`, or nil until
    /// `prefixLength` of them are there. It throws as soon as those show the
    /// message can't be accepted, so a connection never waits or makes room
    /// for one. After a throw the stream can't be trusted again: close it.
    public static func frameLength(_ bytes: some Collection<UInt8>,
                                   limits: Limits = Limits()) throws(DBusError) -> Int? {
        let prefix = Array(bytes.prefix(prefixLength))
        guard prefix.count == prefixLength else { return nil }
        guard prefix[0] == littleEndianFlag || prefix[0] == bigEndianFlag else {
            throw .badEndianness(prefix[0])
        }
        guard prefix[1] != 0 else { throw .invalidMessageType }
        guard prefix[3] == protocolVersion else { throw .badProtocolVersion(prefix[3]) }
        var reader = Reader(bytes: prefix, bigEndian: prefix[0] == bigEndianFlag,
                            position: 4, end: prefixLength, maxValues: 0)
        let bodyLength = Int(try reader.fixed(UInt32.self))
        guard try reader.fixed(UInt32.self) != 0 else { throw .zeroSerial }
        let fieldsLength = Int(try reader.fixed(UInt32.self))
        guard fieldsLength <= Limits.specArrayLength else { throw .arrayTooLong(fieldsLength) }
        // Two 32-bit lengths can't overflow a 64-bit Int.
        let total = (prefixLength + fieldsLength + 7) / 8 * 8 + bodyLength
        guard total <= limits.maxMessageLength else { throw .messageTooLong(total) }
        return total
    }

    // MARK: reading

    /// Reads exactly one message, as long as `frameLength` said.
    /// `availableDescriptors` is how many have arrived and aren't yet taken.
    /// A message that is refused has no trustworthy `unixFDs`, so the
    /// connection it came on must be closed.
    public init(bytes: [UInt8], availableDescriptors: Int = 0,
                limits: Limits = Limits()) throws(DBusError) {
        guard let length = try Message.frameLength(bytes, limits: limits),
              bytes.count >= length else { throw .truncated }
        guard bytes.count == length else { throw .trailingBytes }

        self.init(type: MessageType(rawValue: bytes[1]), serial: 0,
                  flags: MessageFlags(rawValue: bytes[2]))
        var reader = Reader(bytes: bytes, bigEndian: bytes[0] == Message.bigEndianFlag,
                            position: 4, end: length, maxValues: limits.maxValues)
        let bodyLength = Int(try reader.fixed(UInt32.self))
        serial = try reader.fixed(UInt32.self)

        let fieldsEnd = try reader.arrayHeader(alignment: 8)
        reader.end = fieldsEnd
        var seen: Set<UInt8> = []
        var signature: [UInt8] = []
        while reader.position < fieldsEnd {
            let (code, value) = try reader.headerField()
            try take(code, value, seen: &seen, signature: &signature)
        }
        reader.end = length
        try reader.align(8)
        // `frameLength` put the end `bodyLength` past the padded header.
        let bodyStart = length - bodyLength
        guard reader.position == bodyStart else { throw .truncated }

        guard Int(unixFDs) <= limits.maxDescriptors else { throw .tooManyDescriptors(Int(unixFDs)) }
        guard Int(unixFDs) <= availableDescriptors else {
            throw .missingDescriptors(declared: Int(unixFDs), available: availableDescriptors)
        }
        try checkRequiredFields()

        // The values must use up the body exactly. With no signature, that
        // means there is no body.
        for type in try DBusType.parse(signature) {
            body.append(try reader.value(type))
        }
        guard reader.position == length else { throw .trailingBytes }
        // `UNIX_FDS` may follow a field that holds an index, so this is last.
        if reader.descriptorsUsed > unixFDs {
            throw .descriptorIndex(UInt32(reader.descriptorsUsed - 1))
        }
    }

    private mutating func take(_ code: UInt8, _ value: DBusValue, seen: inout Set<UInt8>,
                               signature: inout [UInt8]) throws(DBusError) {
        guard code != 0 else { throw .invalidHeaderField }
        // A field from a later version of the protocol: read and dropped.
        guard code <= Field.unixFDs else { return }
        guard seen.insert(code).inserted else { throw .duplicateHeaderField(code) }
        switch (code, value) {
        case (Field.path, .objectPath(let v)): path = v
        case (Field.interface, .string(let v)): interface = v
        case (Field.member, .string(let v)): member = v
        case (Field.errorName, .string(let v)): errorName = v
        case (Field.replySerial, .uint32(let v)): replySerial = v
        case (Field.destination, .string(let v)): destination = v
        case (Field.sender, .string(let v)): sender = v
        case (Field.signature, .signature(let v)): signature = v
        case (Field.unixFDs, .uint32(let v)): unixFDs = v
        default: throw .headerFieldType(code)
        }
        try checkValue(of: code)
    }

    /// The names a header field holds must be well formed. The
    /// specification reserves one path and one interface for a library's own
    /// use, and its bus disconnects whoever sends them.
    private func checkValue(of code: UInt8) throws(DBusError) {
        let ok: Bool = switch code {
        case Field.path:
            path.map {
                DBusText.isValidObjectPath($0) && !$0.elementsEqual("/org/freedesktop/DBus/Local".utf8)
            } ?? true
        case Field.interface:
            interface.map {
                DBusText.isValidInterfaceName($0) && !$0.elementsEqual("org.freedesktop.DBus.Local".utf8)
            } ?? true
        case Field.member: member.map { DBusText.isValidMemberName($0) } ?? true
        case Field.errorName: errorName.map { DBusText.isValidInterfaceName($0) } ?? true
        case Field.replySerial: replySerial != 0
        case Field.destination: destination.map { DBusText.isValidBusName($0) } ?? true
        case Field.sender: sender.map { DBusText.isValidBusName($0) } ?? true
        default: true
        }
        guard ok else { throw .badHeaderValue(code) }
    }

    private func checkRequiredFields() throws(DBusError) {
        let required: [(UInt8, Bool)] = switch type {
        case .methodCall:
            [(Field.path, path != nil), (Field.member, member != nil)]
        case .methodReturn:
            [(Field.replySerial, replySerial != nil)]
        case .error:
            [(Field.errorName, errorName != nil), (Field.replySerial, replySerial != nil)]
        case .signal:
            [(Field.path, path != nil), (Field.interface, interface != nil),
             (Field.member, member != nil)]
        default:
            []
        }
        if let missing = required.first(where: { !$0.1 }) { throw .missingHeaderField(missing.0) }
    }

    // MARK: writing

    /// The message, little-endian. Sending the `unixFDs` descriptors with it
    /// is the connection's work.
    public func encoded() throws(DBusError) -> [UInt8] {
        guard type.rawValue != 0 else { throw .invalidMessageType }
        guard serial != 0 else { throw .zeroSerial }
        try checkRequiredFields()
        for code in Field.path...Field.sender { try checkValue(of: code) }

        var types: [DBusType] = []
        var signature: [UInt8] = []
        for value in body {
            let type = try value.type()
            try type.appendCodes(to: &signature)
            types.append(type)
        }
        guard try DBusType.parse(signature) == types else { throw .badSignature }

        var payload = Writer(descriptors: unixFDs)
        for (value, type) in zip(body, types) { try payload.value(value, as: type) }

        var fields: [(UInt8, DBusValue)] = []
        if let path { fields.append((Field.path, .objectPath(path))) }
        if let interface { fields.append((Field.interface, .string(interface))) }
        if let member { fields.append((Field.member, .string(member))) }
        if let errorName { fields.append((Field.errorName, .string(errorName))) }
        if let replySerial { fields.append((Field.replySerial, .uint32(replySerial))) }
        if let destination { fields.append((Field.destination, .string(destination))) }
        if let sender { fields.append((Field.sender, .string(sender))) }
        if !signature.isEmpty { fields.append((Field.signature, .signature(signature))) }
        if unixFDs > 0 { fields.append((Field.unixFDs, .uint32(unixFDs))) }

        var out = Writer(descriptors: unixFDs)
        for byte in [Message.littleEndianFlag, type.rawValue, flags.rawValue, Message.protocolVersion] {
            out.fixed(byte)
        }
        out.fixed(UInt32(payload.bytes.count))
        out.fixed(serial)
        try out.array(alignment: 8) { writer throws(DBusError) in
            for (code, value) in fields {
                try writer.value(.structure([.byte(code), .variant(value)]), as: Message.fieldType)
            }
        }
        out.align(8)
        let total = out.bytes.count + payload.bytes.count
        guard total <= Limits.specMessageLength else { throw .messageTooLong(total) }
        return out.bytes + payload.bytes
    }
}
