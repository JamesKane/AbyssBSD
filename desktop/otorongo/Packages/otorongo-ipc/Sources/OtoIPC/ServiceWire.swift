// SPDX-License-Identifier: BSD-2-Clause
//
// Services, the provider's half of the wire (PHASE5 T6). An application that
// provides services already serves `menus.<bundle id>.<pid>` (MenuService),
// where it takes quit, reopen and open; a service request is one more
// method there. "service" carries what the sender put on its private
// pasteboard, as (type, bytes) items, and the message and user data the
// provider's `NSServices` entry names; the reply carries what the provider
// left on the pasteboard for the sender to read back.
//
// The pasteboard travels in the request, not by name: a named pasteboard is
// the process's own here (only the general one is shared), and the whole of a
// request is one record (`IPC.maxRecord`). So the items together may take
// `maxItemBytes`; a bigger selection is refused, as a sender's error, rather
// than cut. (Sealed shared memory would lift it; a larger Services payload
// is not asked for yet.)

@_spi(Otorongo) import OtoPlatform
#if canImport(Glibc)
import Glibc
#endif

@_spi(Otorongo)
public enum ServiceWire {
    /// What the items of one request or reply may take together.
    public static let maxItemBytes = 40 * 1024
    public static let maxItems = 16

    public struct Item: Equatable, Sendable {
        public var type: String
        public var data: [UInt8]
        public init(type: String, data: [UInt8]) { self.type = type; self.data = data }
    }

    public struct Request: Equatable, Sendable {
        public var message: String
        public var userData: String
        public var items: [Item]
        public init(message: String, userData: String = "", items: [Item] = []) {
            self.message = message; self.userData = userData; self.items = items
        }
    }

    @frozen public enum Result: Equatable, Sendable {
        /// Done, and these are the items now on the pasteboard.
        case done([Item])
        /// The provider's error, in its words.
        case refused(String)
    }

    // MARK: Requests

    public static func encode(_ request: Request) throws(IPCError) -> Msg {
        guard !request.message.isEmpty, request.message.utf8.count <= 256, !request.message.utf8.contains(0),
              request.userData.utf8.count <= 1024 else { throw .malformed("not a service request") }
        var m = Msg()
        m.set("method", "service")
        m.set("message", request.message)
        m.set("userdata", request.userData)
        m.set("items", bytes: try pack(request.items))
        return m
    }

    public static func decodeRequest(_ m: Msg) throws(IPCError) -> Request {
        guard let message = m.string("message"), !message.isEmpty, message.utf8.count <= 256 else {
            throw .malformed("a service request names no message")
        }
        return Request(message: message, userData: m.string("userdata") ?? "", items: try unpack(m.bytes("items")))
    }

    // MARK: Replies

    public static func reply(_ result: Result) throws(IPCError) -> Msg {
        var m = Msg()
        switch result {
        case .done(let items):
            m.set("ok", true)
            m.set("result", "ok")
            m.set("items", bytes: try pack(items))
        case .refused(let why):
            m.set("ok", false)
            m.set("result", "refused")
            m.set("error", String(why.prefix(512)))
        }
        return m
    }

    public static func decodeReply(_ m: Msg) throws(IPCError) -> Result {
        switch m.string("result") {
        case "ok": return .done(try unpack(m.bytes("items")))
        case "refused": return .refused(m.string("error") ?? "")
        default: throw .malformed(m.string("error") ?? "not a service reply")
        }
    }

    // MARK: Items

    private static func pack(_ items: [Item]) throws(IPCError) -> [UInt8] {
        guard items.count <= maxItems else { throw .tooLarge(items.count) }
        var total = 0
        var list = Msg()
        for (n, item) in items.enumerated() {
            total += item.data.count + item.type.utf8.count
            guard total <= maxItemBytes else { throw .tooLarge(total) }
            guard !item.type.isEmpty, item.type.utf8.count <= 256, !item.type.utf8.contains(0) else {
                throw .malformed("not a pasteboard type")
            }
            list.set("t\(n)", item.type)
            list.set("d\(n)", bytes: item.data)
        }
        return try list.pack()
    }

    private static func unpack(_ bytes: [UInt8]?) throws(IPCError) -> [Item] {
        guard let bytes else { return [] }
        let list = try Msg.unpack(bytes)
        var items: [Item] = []
        while let type = list.string("t\(items.count)") {
            guard items.count < maxItems, let data = list.bytes("d\(items.count)") else {
                throw .malformed("a service's items")
            }
            items.append(Item(type: type, data: data))
        }
        return items
    }
}

extension MenuClient {
    /// Ask the application that serves `service` (`menus.<id>.<pid>`) to run
    /// a service. Waits up to `timeout` seconds for the provider: the sender
    /// is held for as long as the provider works, as in Cocoa.
    public static func perform(_ service: String, _ request: ServiceWire.Request,
                               timeout: Double = 5.0) throws(MenuWireError) -> ServiceWire.Result {
        do {
            // `release()` and an explicit close: an OwnedFD is closed after its last use, which for `.raw` as the last argument is before the call.
            let s = try Bootstrap.lookUp(service).release()
            defer { close(s) }
            Bootstrap.applyTimeouts(s, seconds: timeout)
            try IPC.send(try ServiceWire.encode(request), on: s)
            return try ServiceWire.decodeReply(try receiveReply(on: s))
        } catch {
            throw .ipc(error)
        }
    }
}
