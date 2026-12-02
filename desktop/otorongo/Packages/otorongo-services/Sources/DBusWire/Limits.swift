// SPDX-License-Identifier: BSD-2-Clause
//
// The D-Bus wire format (PHASE4 S6.1), written from the D-Bus Specification
// for `dbus-bridge`. This is a codec only: there is no bus here (ADR-0005),
// no socket and no authentication.
//
// Everything is read and written as bytes. Whatever a peer sends is refused
// with a `DBusError` or becomes a value; it never traps.

/// Why bytes are not a D-Bus message, or why a message can't be written.
public enum DBusError: Error, Equatable, Sendable {
    /// Something runs past the end of the bytes that hold it.
    case truncated
    /// Bytes are left after the last value.
    case trailingBytes
    /// An alignment padding byte isn't zero.
    case badPadding
    /// A BOOLEAN other than 0 or 1.
    case badBoolean(UInt32)
    /// A string holds a NUL, or text isn't followed by one.
    case badTerminator
    case badUTF8
    case badObjectPath
    case badSignature
    /// More than 64 containers, one inside another.
    case tooDeep
    case arrayTooLong(Int)
    case messageTooLong(Int)
    /// More values than `Limits.maxValues`.
    case tooManyValues
    case tooManyDescriptors(Int)
    /// An `h` index at or past the message's `UNIX_FDS`.
    case descriptorIndex(UInt32)
    /// `UNIX_FDS` promises more descriptors than have arrived.
    case missingDescriptors(declared: Int, available: Int)
    /// A value isn't of the type its place requires (writing only).
    case typeMismatch
    case badEndianness(UInt8)
    case badProtocolVersion(UInt8)
    case invalidMessageType
    case zeroSerial
    /// Header field code 0.
    case invalidHeaderField
    case duplicateHeaderField(UInt8)
    /// A known header field whose variant holds another type.
    case headerFieldType(UInt8)
    case missingHeaderField(UInt8)
    /// A header field holds an ill-formed or reserved name, or a reply
    /// serial of zero.
    case badHeaderValue(UInt8)
}

/// What a reader accepts. The specification's limits are ceilings: the
/// message length can be lowered, never raised.
public struct Limits: Equatable, Sendable {
    /// A whole message: 2^27 bytes.
    public static let specMessageLength = 1 << 27
    /// An array's data: 2^26 bytes.
    public static let specArrayLength = 1 << 26
    public static let specSignatureLength = 255
    public static let specNameLength = 255
    /// Arrays, and separately structs, nested within one signature.
    public static let specSignatureNesting = 32
    /// Containers nested within one message, variants included.
    public static let specDepth = 64

    public let maxMessageLength: Int
    /// Ours, not the specification's. A decoded value costs many times its
    /// bytes on the wire, so their number is bounded too. Each value counts
    /// one (a byte array counts one altogether), and so does each type in a
    /// variant's signature.
    public let maxValues: Int
    /// Ours too: the most `UNIX_FDS` a message may declare.
    public let maxDescriptors: Int

    public init(maxMessageLength: Int = Limits.specMessageLength, maxValues: Int = 1 << 18,
                maxDescriptors: Int = 16) {
        self.maxMessageLength = min(maxMessageLength, Limits.specMessageLength)
        self.maxValues = maxValues
        self.maxDescriptors = maxDescriptors
    }
}
