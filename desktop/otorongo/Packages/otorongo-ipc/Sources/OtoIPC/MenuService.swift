// SPDX-License-Identifier: BSD-2-Clause
//
// MenuService: an application publishing its vocabulary (PHASE3 P3.7).
// Imported from ADE's MenuWire (AbyssBSD desktop/de/menuwire/Service.swift,
// 381a0bc4), relicensed BSD-2-Clause by the owner. Changes: the name is
// checked in through `bootstrapd` (or its fallback socket), and a subscriber
// that stops reading can no longer block the application: subscriber
// connections are non-blocking, and one whose buffer is full is skipped,
// since a `changed` it has not read is already waiting there.
//
// The application supplies a `MenuProvider` and folds `fd` into its run loop,
// calling `serviceReadable()` when it fires: no thread, no second loop, and a
// request is answered between frames like any other input.
//
// What the service checks so that no application has to: that the verb
// exists, that the arguments are the ones the verb declares and parse as their
// types, and that the command is enabled, so a script calling a disabled
// command is told why, and the application's own `perform` is never reached
// with something it did not ask for.

@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

@_spi(Otorongo)
public protocol MenuProvider: AnyObject {
    /// The vocabulary. May change; call `MenuService.changed()` when it does.
    var menuModel: MenuBarModel { get }
    /// Whether `command` can run now, and why not.
    func menuValidate(_ command: Command) -> Enablement
    /// Run it. Only ever called for an enabled command whose arguments passed
    /// `MenuService.check`.
    func menuPerform(_ command: Command, arguments: [String: String]) -> CommandResult
}

@_spi(Otorongo)
public final class MenuService {
    public let name: String
    private let registration: Bootstrap.Registration
    private weak var provider: MenuProvider?
    /// Connections that asked to be told when the vocabulary changes.
    private var subscribers: [Int32] = []

    /// The descriptor for the application's run loop.
    public var fd: Int32 { registration.fd }

    /// Publish under `name` (`MenuWire.serviceName`).
    public init(name: String, provider: MenuProvider) throws(IPCError) {
        self.name = name
        self.provider = provider
        registration = try Bootstrap.checkIn(name)
    }

    deinit {
        for s in subscribers { close(s) }
        registration.invalidate()
    }

    /// `fd` is readable: answer the connections waiting.
    public func serviceReadable() {
        while let accepted = try? registration.accept() {
            serve(accepted.fd)
        }
    }

    private func serve(_ c: Int32) {
        guard var request = try? IPC.receive(on: c) else { close(c); return }
        request.closeFDs()   // a menu request carries no descriptors
        if request.string("method") == "subscribe" {
            var ok = Msg(); ok.set("ok", true)
            if (try? IPC.send(ok, on: c)) != nil {
                let flags = fcntl(c, F_GETFL, 0)
                if flags >= 0 { _ = fcntl(c, F_SETFL, flags | O_NONBLOCK) }
                subscribers.append(c)
            } else {
                close(c)
            }
            return
        }
        let reply = handle(request)
        try? IPC.send(reply, on: c)
        close(c)
    }

    /// The vocabulary changed: a title, an item, a menu. Pushed to every
    /// subscriber. One that has gone is dropped here, which is the first
    /// moment anybody could know; one that is not reading is skipped, never
    /// waited for.
    public func changed() {
        var m = Msg(); m.set("method", "changed")
        subscribers.removeAll { s in
            do throws(IPCError) {
                try IPC.send(m, on: s)
                return false
            } catch {
                if case .system(let e) = error, e.errno == EAGAIN || e.errno == EWOULDBLOCK || e.errno == ENOBUFS {
                    return false
                }
                close(s)
                return true
            }
        }
    }

    public var subscriberCount: Int { subscribers.count }

    /// One request → one reply. Internal so a test can drive it with no socket.
    func handle(_ request: Msg) -> Msg {
        guard let p = provider else { return MenuWire.errorReply("the application has gone") }
        let model = p.menuModel
        do throws(IPCError) {
            switch request.string("method") {
            case "describe":
                return try MenuWire.describeReply(model, enablement: p.menuValidate)
            case "validate":
                return try MenuWire.validateReply(model, enablement: p.menuValidate)
            case "activate":
                guard let verb = request.string("verb") else {
                    return MenuWire.errorReply("activate needs a verb")
                }
                guard let command = model.command(verb) else {
                    return MenuWire.resultReply(.refused("\(model.appName) has no verb \(verb)"))
                }
                let args: [String: String]
                do { args = try MenuWire.arguments(of: request) } catch {
                    return MenuWire.resultReply(.refused("\(error)"))
                }
                if let why = MenuService.check(command, args) {
                    return MenuWire.resultReply(.refused(why))
                }
                if case .disabled(let why) = p.menuValidate(command) {
                    return MenuWire.resultReply(.refused(why))
                }
                return MenuWire.resultReply(p.menuPerform(command, arguments: args))
            default:
                return MenuWire.errorReply("unknown method \(request.string("method") ?? "(none)")")
            }
        } catch {
            return MenuWire.errorReply("\(error)")
        }
    }

    /// Why `args` are not what `command` declares, or nil if they are. Every
    /// declared argument is required, and nothing undeclared is accepted: a
    /// misspelt name must fail, not be ignored.
    public static func check(_ command: Command, _ args: [String: String]) -> String? {
        let declared = Set(command.arguments.map(\.name))
        if let extra = args.keys.sorted().first(where: { !declared.contains($0) }) {
            return "\(command.verb) takes no argument \(extra)"
        }
        for a in command.arguments {
            guard let v = args[a.name] else {
                return "\(command.verb) needs \(a.name) (\(a.type.rawValue)): \(a.summary)"
            }
            switch a.type {
            case .string:
                break
            case .path:
                if v.utf8.first != 0x2F { return "\(a.name) must be an absolute path, not \(v)" }
            case .integer:
                if Int(v) == nil { return "\(a.name) must be an integer, not \(v)" }
            case .bool:
                if v != "true" && v != "false" { return "\(a.name) must be true or false, not \(v)" }
            }
        }
        return nil
    }
}
