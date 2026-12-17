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
// Nothing here waits for a client. A connection whose request has not arrived
// is set aside (`waitingConnections`), for the application to watch too; the
// rest of the traffic goes on. A reply is one record whatever its size
// (MenuWire.swift), so sending it never waits for the reader.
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
    /// Asked of the application, not of its menus: to quit, as its Quit
    /// does (it may ask the person, or refuse), and to reopen, as a click on
    /// its Dock tile does. `.ok` says the request was taken, not that it is
    /// done.
    func applicationQuit() -> CommandResult
    func applicationReopen() -> CommandResult
    /// And to open files (absolute paths). Unlike the two above, the answer
    /// is given once the application has handled them: `.ok` says it took
    /// them, `.refused` why it didn't, and a sender that waits learns which.
    /// The application's handler runs inside the request, so one that takes
    /// long (a modal loop, say) keeps its sender waiting until the sender's
    /// own timeout.
    func applicationOpen(_ files: [String]) -> CommandResult
    /// Run a service the application provides (`NSServices`): what the sender
    /// put on its pasteboard is `request.items`, and what the result carries
    /// goes back to it. Runs inside the request, like `applicationOpen`.
    func applicationService(_ request: ServiceWire.Request) -> ServiceWire.Result
    /// The items the application adds to its Dock tile's menu, above the
    /// Dock's own (`applicationDockMenu(_:)`), nil for none. Built afresh
    /// for each request; the verbs belong to it until the next.
    func applicationDockMenu() -> Menu?
    /// Whether a command of that menu can be chosen now.
    func applicationDockValidate(_ command: Command) -> Enablement
    /// Choose an item of the menu last returned, by its verb: the action
    /// runs in the application, as a click in a menu would run it.
    func applicationDockPerform(verb: String) -> CommandResult
    /// The menu at `index` of the vocabulary's menus is about to be shown,
    /// or has been put away. An application that fills a menu as it opens
    /// does it now, and says `changed`.
    func menu(_ index: Int, willBeShown shown: Bool)
}

extension MenuProvider {
    public func applicationQuit() -> CommandResult { .refused("this application takes no quit request") }
    public func applicationReopen() -> CommandResult { .refused("this application takes no reopen request") }
    public func applicationOpen(_ files: [String]) -> CommandResult { .refused("this application opens no files") }
    public func applicationService(_ request: ServiceWire.Request) -> ServiceWire.Result {
        .refused("this application provides no services")
    }
    public func menu(_ index: Int, willBeShown shown: Bool) {}
    public func applicationDockMenu() -> Menu? { nil }
    public func applicationDockValidate(_ command: Command) -> Enablement { .enabled }
    public func applicationDockPerform(verb: String) -> CommandResult { .refused("this application has no Dock menu") }
}

@_spi(Otorongo)
public final class MenuService {
    public let name: String
    private let registration: Bootstrap.Registration?
    private weak var provider: MenuProvider?
    /// Connections that asked to be told when the vocabulary changes.
    private var subscribers: [Int32] = []

    /// A connection whose request has not arrived.
    private struct Waiting {
        let id: UInt64
        let fd: Int32
        let deadline: Double
    }
    private var waiting: [Waiting] = []
    private var lastID: UInt64 = 0

    /// How many connections may be silent at once; the oldest goes first.
    static let maxWaiting = 8

    /// The connections still to send their request. Watch these as well as
    /// `fd`, call `serviceReadable()` when one is readable, and look again
    /// after each call. An `id` is never reused, as a descriptor number is.
    /// The service owns each descriptor and may close it in any call, so a
    /// watcher that outlives a call watches a duplicate.
    public var waitingConnections: [(id: UInt64, fd: Int32)] { waiting.map { ($0.id, $0.fd) } }

    /// The descriptor for the application's run loop.
    public var fd: Int32 { registration?.fd ?? -1 }

    /// Publish under `name` (`MenuWire.serviceName`).
    public init(name: String, provider: MenuProvider) throws(IPCError) {
        self.name = name
        self.provider = provider
        registration = try Bootstrap.checkIn(name)
    }

    /// Unregistered, so a test can serve one end of a socket pair.
    init(unregistered provider: MenuProvider) {
        self.name = "unregistered"
        self.provider = provider
        registration = nil
    }

    /// Served under `name` by a process that holds the name itself and hands
    /// over each connection with `serve(connection:)`: `dbus-bridge`, which
    /// holds many names on one registration (Bootstrap.Registration.claim).
    /// `fd` is -1; watch `waitingConnections`.
    public init(hosting name: String, provider: MenuProvider) {
        self.name = name
        self.provider = provider
        registration = nil
    }

    /// A client's connection to `name`, which the service now owns.
    public func serve(connection c: Int32) { serve(c) }

    deinit {
        for s in subscribers { close(s) }
        for w in waiting { close(w.fd) }
        registration?.invalidate()
    }

    /// `fd`, or a waiting connection, is readable: answer what has arrived.
    public func serviceReadable() {
        for w in waiting {
            // Answering can run a nested loop, which calls back in here.
            guard let i = waiting.firstIndex(where: { $0.id == w.id }) else { continue }
            waiting.remove(at: i)
            if !answer(w.fd) {
                if MenuService.now() < w.deadline {
                    waiting.insert(w, at: min(i, waiting.count))
                } else {
                    close(w.fd)
                }
            }
        }
        while let accepted = try? registration?.accept() {
            serve(accepted.fd)
        }
    }

    /// A new connection, which the service now owns.
    func serve(_ c: Int32) {
        let flags = fcntl(c, F_GETFL, 0)
        if flags >= 0 { _ = fcntl(c, F_SETFL, flags | O_NONBLOCK) }
        guard !answer(c) else { return }
        lastID += 1
        waiting.append(Waiting(id: lastID, fd: c, deadline: MenuService.now() + Bootstrap.requestTimeout))
        while waiting.count > MenuService.maxWaiting { close(waiting.removeFirst().fd) }
    }

    /// Answer the request on `c`, if it is there, and close or keep the
    /// connection. False when there is nothing to read yet.
    private func answer(_ c: Int32) -> Bool {
        var request: Msg
        do throws(IPCError) { request = try IPC.receive(on: c) } catch {
            if case .system(let e) = error, e.errno == EAGAIN || e.errno == EWOULDBLOCK { return false }
            close(c)
            return true
        }
        request.closeFDs()   // a menu request carries no descriptors
        if request.string("method") == "subscribe" {
            var ok = Msg(); ok.set("ok", true)
            if (try? IPC.send(ok, on: c)) != nil {
                subscribers.append(c)
            } else {
                close(c)
            }
            return true
        }
        let reply = handle(request)
        do throws(IPCError) {
            try MenuWire.send(reply: reply, on: c)
        } catch {
            // Say why, if the connection can still carry it.
            try? IPC.send(MenuWire.errorReply("the reply could not be sent: \(error)"), on: c)
        }
        close(c)
        return true
    }

    private static func now() -> Double {
        var ts = timespec()
        _ = unsafe clock_gettime(CLOCK_MONOTONIC, &ts)
        return Double(ts.tv_sec) + Double(ts.tv_nsec) / 1e9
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
        switch request.string("method") {
        case "quit": return MenuWire.resultReply(p.applicationQuit())
        case "reopen": return MenuWire.resultReply(p.applicationReopen())
        case "open":
            do throws(IPCError) {
                return MenuWire.resultReply(p.applicationOpen(try MenuWire.openFiles(request)))
            } catch {
                return MenuWire.errorReply("\(error)")
            }
        case "service":
            do throws(IPCError) {
                return try ServiceWire.reply(p.applicationService(try ServiceWire.decodeRequest(request)))
            } catch {
                return MenuWire.errorReply("\(error)")
            }
        case "dockmenu":
            do throws(IPCError) {
                return try MenuWire.dockMenuReply(p.applicationDockMenu(), enablement: p.applicationDockValidate)
            } catch {
                return MenuWire.errorReply("\(error)")
            }
        case "dockactivate":
            guard let verb = request.string("verb") else { return MenuWire.errorReply("dockactivate needs a verb") }
            return MenuWire.resultReply(p.applicationDockPerform(verb: verb))
        case "opening", "closed":
            guard let index = request.uint64("menu"), index < UInt64(p.menuModel.menus.count) else {
                return MenuWire.errorReply("there is no such menu")
            }
            p.menu(Int(index), willBeShown: request.string("method") == "opening")
            return MenuWire.resultReply(.ok(nil))
        default: break
        }
        let model = p.menuModel
        do throws(IPCError) {
            switch request.string("method") {
            case "describe", "validate":
                // Validate first, then read the model again: an application
                // sets marks and titles as it validates.
                var answers: [String: Enablement] = [:]
                for c in model.commands { answers[c.verb] = p.menuValidate(c) }
                let validated = p.menuModel
                let answer = { (c: Command) in answers[c.verb] ?? p.menuValidate(c) }
                return request.string("method") == "describe"
                    ? try MenuWire.describeReply(validated, enablement: answer)
                    : try MenuWire.validateReply(validated, enablement: answer)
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
