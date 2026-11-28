// SPDX-License-Identifier: BSD-2-Clause
//
// MenuClient: asking an application what it can do (PHASE3 P3.7). Imported
// from ADE's MenuWire (AbyssBSD desktop/de/menuwire/Client.swift, 381a0bc4),
// relicensed BSD-2-Clause by the owner. Changes: services are found through
// `bootstrapd` (or its fallback); the D-Bus `target` is gone.
//
// The first consumer is `otomenu`, which cannot draw a menu at all; the menu
// bar (Phase 4) is the second. Both go through this.

@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

@_spi(Otorongo)
public enum MenuClient {
    /// How long an application gets to answer. **A menu bar must never wait
    /// for ever on somebody else's program**, so every call is bounded, and a
    /// slow answer is an error the bar survives.
    public static let timeoutSeconds = 2.0

    static func connect(_ service: String) throws(MenuWireError) -> OwnedFD {
        let s: OwnedFD
        do { s = try Bootstrap.lookUp(service) } catch { throw .ipc(error) }
        Bootstrap.applyTimeouts(s.raw, seconds: timeoutSeconds)
        return s
    }

    static func call(_ service: String, _ request: Msg) throws(MenuWireError) -> Msg {
        let s = try connect(service)
        do {
            try IPC.send(request, on: s.raw)
            var reply = try IPC.receive(on: s.raw)
            reply.closeFDs()
            return reply
        } catch {
            throw .ipc(error)
        }
    }

    static func request(_ method: String) -> Msg {
        var m = Msg(); m.set("method", method)
        return m
    }

    public static func describe(_ service: String) throws(MenuWireError)
        -> (model: MenuBarModel, enablement: [String: Enablement]) {
        try MenuWire.decodeDescribe(call(service, request("describe")))
    }

    public static func validate(_ service: String) throws(MenuWireError) -> [String: Enablement] {
        try MenuWire.decodeValidate(call(service, request("validate")))
    }

    public static func activate(_ service: String, verb: String,
                                arguments: [String: String] = [:]) throws(MenuWireError) -> CommandResult {
        let m: Msg
        do { m = try MenuWire.activateRequest(verb: verb, arguments: arguments) } catch { throw .ipc(error) }
        return try MenuWire.decodeResult(call(service, m))
    }

    /// Ask to be told when `service`'s vocabulary changes. Returns the held
    /// connection: it becomes readable with a `changed` message each time,
    /// and with EOF when the application goes. The caller owns it.
    public static func subscribe(_ service: String) throws(MenuWireError) -> OwnedFD {
        let s = try connect(service)
        do {
            try IPC.send(request("subscribe"), on: s.raw)
            var reply = try IPC.receive(on: s.raw)
            reply.closeFDs()
            guard reply.bool("ok") == true else {
                throw MenuWireError.service(reply.string("error") ?? "subscribe refused")
            }
        } catch let e as MenuWireError {
            throw e
        } catch let e as IPCError {
            throw .ipc(e)
        } catch {
            throw .service("\(error)")
        }
        return s
    }

    /// Every menu service that answers.
    public static func services() -> [String] {
        Bootstrap.list(prefix: MenuWire.servicePrefix)
    }

    /// A service from what a person types: its full name, or an application
    /// (`converter`, or a bundle identifier) that exactly one live service
    /// carries. Compared as bytes: the application part is everything
    /// between `menus.` and the final `.<pid>`, and `converter` matches
    /// `com.example.converter` by its last part.
    public static func resolve(_ name: String) throws(MenuWireError) -> String {
        let live = services()
        if live.contains(name) { return name }
        let want = Array(MenuWire.slug(name).utf8)
        let prefix = Array(MenuWire.servicePrefix.utf8)
        let matches = live.filter { s in
            let b = Array(s.utf8)
            guard b.starts(with: prefix), let dot = b.lastIndex(of: 0x2E), dot > prefix.count else { return false }
            let app = Array(b[prefix.count..<dot])
            if app == want { return true }
            return app.count > want.count && app.suffix(want.count + 1).elementsEqual([0x2E] + want)
        }
        switch matches.count {
        case 1:  return matches[0]
        case 0:  throw .noSuchApplication(name)
        default: throw .ambiguous(name, matches)
        }
    }
}
