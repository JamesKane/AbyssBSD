// SPDX-License-Identifier: BSD-2-Clause
//
// A client's messages (OtoIPC's PasteboardService), as the core's calls.

@_spi(Otorongo) import OtoIPC

#if canImport(Glibc)
import Glibc
#endif

extension PasteboardCore {
    /// One request from `client`: what to answer, if it is answered, and what
    /// to do. Nil when it makes no sense, and the client is to be dropped.
    /// Descriptors the request carried are the actions' or are closed.
    @_spi(Otorongo)
    public mutating func handle(_ request: inout Msg, from client: ClientID)
        -> (reply: Msg?, actions: [Action])? {
        defer { request.closeFDs() }
        func type() -> String? {
            guard let type = request.string("type"), PasteboardService.isType(Array(type.utf8)) else { return nil }
            return type
        }
        guard let op = request.string("op"), let name = request.string("name") else { return nil }
        switch op {
        case "open":
            var reply = Msg()
            if let (count, types) = open(client, name) {
                reply.set("count", UInt64(count))
                reply.set("types", bytes: PasteboardService.pack(types: types))
            }
            return (reply, [])
        case "clear":
            var reply = Msg()
            guard let (count, actions) = clear(client, name) else { return (reply, []) }
            reply.set("count", UInt64(count))
            return (reply, actions)
        case "declare":
            guard let bytes = request.bytes("types"), let types = PasteboardService.types(bytes) else { return nil }
            return (nil, declare(client, name, types: types))
        case "give":
            guard let type = type(), let size = request.uint64("size"), let fd = request.takeFD("data") else { return nil }
            return (nil, give(client, name, type: type, size: Int(clamping: size), fd: fd))
        case "read":
            guard let type = type(), let fd = request.takeFD("into") else { return nil }
            return (nil, read(client, name, type: type, fd: fd))
        default:
            return nil
        }
    }
}
