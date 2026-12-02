// SPDX-License-Identifier: BSD-2-Clause
//
// The server's side of D-Bus authentication (the specification's
// "Authentication Protocol"), on bytes. Adapted from ADE's BridgeEndpoint
// (AbyssBSD desktop/de/dbusbridge, e329b0c2^), with what its Rust port
// corrected and more: the buffer is bounded before a line ends as well as
// after, the number of exchanges is bounded, and nothing is read as text.
//
// One mechanism, EXTERNAL, for the uid the kernel already gave for the
// socket (SO_PEERCRED or LOCAL_PEERCRED): a claim of any other uid is
// rejected. NEGOTIATE_UNIX_FD is agreed where the transport carries
// descriptors. Everything else is rejected or answered ERROR, and a peer that
// keeps trying is refused.

struct SASLServer {
    enum Outcome: Equatable {
        /// Waiting for more lines.
        case more
        /// `BEGIN`: the bytes after it are the first of the message stream.
        case begun(rest: [UInt8])
        /// Give up on the connection.
        case refused(String)
    }

    /// The most bytes before `BEGIN`, a whole conversation: real clients
    /// send well under 200.
    static let maxBytes = 2048
    /// The most commands before `BEGIN`.
    static let maxCommands = 16

    private enum State { case awaitingNul, awaitingAuth, awaitingData, awaitingBegin }

    let uid: UInt32
    /// 32 hex digits: the server's GUID, as `OK` says it.
    let guid: [UInt8]
    let descriptorsAllowed: Bool
    private(set) var agreedUnixFDs = false
    private var state = State.awaitingNul
    private var buffer: [UInt8] = []
    private var seen = 0
    private var commands = 0

    init(uid: UInt32, guid: [UInt8], descriptorsAllowed: Bool = true) {
        self.uid = uid
        self.guid = guid
        self.descriptorsAllowed = descriptorsAllowed
    }

    /// Take `bytes`; returns what to send back, and what happens next.
    mutating func feed(_ bytes: [UInt8]) -> (reply: [UInt8], outcome: Outcome) {
        buffer += bytes
        var reply: [UInt8] = []
        if state == .awaitingNul {
            guard let first = buffer.first else { return ([], .more) }
            guard first == 0 else { return ([], .refused("no credentials byte")) }
            buffer.removeFirst()
            state = .awaitingAuth
        }
        // Only the conversation counts: what follows BEGIN is the stream's.
        while let newline = buffer.firstIndex(of: 0x0A), seen + newline < Self.maxBytes {
            var line = Array(buffer[..<newline])
            buffer.removeFirst(newline + 1)
            seen += newline + 1
            if line.last == 0x0D { line.removeLast() }
            commands += 1
            guard commands <= Self.maxCommands else { return (reply, .refused("too many commands")) }
            switch command(line) {
            case .say(let text): reply += Array(text.utf8)
            case .begin: return (reply, .begun(rest: buffer))
            case .refuse(let why): return (reply, .refused(why))
            }
        }
        // No BEGIN yet: what is waiting is talk, and bounded, line or not.
        guard seen + buffer.count <= Self.maxBytes else { return (reply, .refused("too much before BEGIN")) }
        return (reply, .more)
    }

    private enum Step { case say(String), begin, refuse(String) }

    private static let rejected = "REJECTED EXTERNAL\r\n"

    private mutating func command(_ line: [UInt8]) -> Step {
        let words = line.split(separator: 0x20, omittingEmptySubsequences: true).map(Array.init)
        guard let verb = words.first else { return .say("ERROR \"empty command\"\r\n") }
        switch (verb, state) {
        case (Array("AUTH".utf8), _):
            guard words.count >= 2, words[1] == Array("EXTERNAL".utf8), words.count <= 3 else {
                state = .awaitingAuth
                return .say(Self.rejected)
            }
            if words.count == 2 {
                state = .awaitingData
                return .say("DATA\r\n")
            }
            return external(words[2])
        case (Array("DATA".utf8), .awaitingData):
            guard words.count <= 2 else { state = .awaitingAuth; return .say(Self.rejected) }
            return external(words.count == 2 ? words[1] : [])
        case (Array("CANCEL".utf8), _), (Array("ERROR".utf8), _):
            state = .awaitingAuth
            return .say(Self.rejected)
        case (Array("NEGOTIATE_UNIX_FD".utf8), .awaitingBegin):
            guard descriptorsAllowed else { return .say("ERROR \"no descriptors here\"\r\n") }
            agreedUnixFDs = true
            return .say("AGREE_UNIX_FD\r\n")
        case (Array("BEGIN".utf8), .awaitingBegin):
            return .begin
        case (Array("BEGIN".utf8), _):
            // Not authenticated: the connection can't go on.
            return .refuse("BEGIN before OK")
        default:
            return .say("ERROR \"not expected now\"\r\n")
        }
    }

    /// The hex of a decimal uid, or nothing for "the uid the socket proved".
    private mutating func external(_ hex: [UInt8]) -> Step {
        if hex.isEmpty || Self.decodeHex(hex) == Array(String(uid).utf8) {
            state = .awaitingBegin
            return .say("OK " + String(decoding: guid, as: UTF8.self) + "\r\n")
        }
        state = .awaitingAuth
        return .say(Self.rejected)
    }

    static func decodeHex(_ hex: [UInt8]) -> [UInt8]? {
        guard hex.count % 2 == 0 else { return nil }
        func nibble(_ c: UInt8) -> UInt8? {
            switch c {
            case 0x30...0x39: c - 0x30
            case 0x61...0x66: c - 0x61 + 10
            case 0x41...0x46: c - 0x41 + 10
            default: nil
            }
        }
        var out: [UInt8] = []
        var i = 0
        while i < hex.count {
            guard let high = nibble(hex[i]), let low = nibble(hex[i + 1]) else { return nil }
            out.append(high << 4 | low)
            i += 2
        }
        return out
    }
}
