// SPDX-License-Identifier: BSD-2-Clause
//
// How an application talks to `pbs` (PHASE4 S4.2), service
// `com.otorongo.pbs`. One connection carries what the application asks, and a
// second, whose far end it sends with its first message, what `pbs` tells it:
// so neither waits behind the other.
//
// The application asks, on the connection:
//
//   hello   {events: descriptor}            no reply
//   open    {name}                          reply {count, types}
//   clear   {name}                          reply {count}
//   declare {name, types}                   no reply
//   give    {name, type, size, data: descriptor}
//                                           no reply: `pbs` reads it to its end,
//                                           and keeps it if `size` bytes came
//   read    {name, type, into: descriptor}  no reply: someone writes to it
//
// and `pbs` tells, on the other:
//
//   changed {name, count, types}
//   send    {name, type, into: descriptor}  write the data there and close it
//
// Every message is one record with an `op`. Data goes through pipes, never in
// a message. A refused name gets a reply with no `count`.

#if canImport(Glibc)
import Glibc
#endif

@_spi(Otorongo)
public enum PasteboardService {
    public static let name = "com.otorongo.pbs"

    /// The longest type's name, in bytes, and the most in one list.
    public static let typeBytes = 255
    public static let typeCount = 64

    /// Type names, each ending in a zero byte.
    public static func pack(types: [String]) -> [UInt8] {
        var out: [UInt8] = []
        for type in types.prefix(typeCount) where isType(Array(type.utf8)) {
            out += type.utf8
            out.append(0)
        }
        return out
    }

    /// Nil when it isn't such a list.
    public static func types(_ bytes: [UInt8]) -> [String]? {
        guard bytes.isEmpty || bytes.last == 0 else { return nil }
        let parts = bytes.dropLast().split(separator: 0, omittingEmptySubsequences: false)
        if bytes.isEmpty { return [] }
        guard parts.count <= typeCount, parts.allSatisfy({ isType(Array($0)) }) else { return nil }
        return parts.map { String(decoding: $0, as: UTF8.self) }
    }

    /// Printable ASCII, which every uniform type identifier and MIME name is.
    public static func isType(_ bytes: [UInt8]) -> Bool {
        !bytes.isEmpty && bytes.count <= typeBytes && bytes.allSatisfy { $0 >= 0x20 && $0 < 0x7F }
    }

    public static func message(_ op: String) -> Msg {
        var m = Msg()
        m.set("op", op)
        return m
    }
}
