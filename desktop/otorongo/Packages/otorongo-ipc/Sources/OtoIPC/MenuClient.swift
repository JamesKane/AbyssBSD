// SPDX-License-Identifier: BSD-2-Clause
//
// MenuClient: asking an application what it can do (PHASE3 P3.7). Imported
// from ADE's MenuWire (AbyssBSD desktop/de/menuwire/Client.swift, 381a0bc4),
// relicensed BSD-2-Clause by the owner. Changes: services are found through
// `bootstrapd` (or its fallback); the D-Bus `target` is gone.
//
// The first consumer is `otomenu`, which cannot draw a menu at all; the menu
// bar (Phase 4) is the second. Both go through this. `otomenu` makes the plain
// calls and waits. The bar must not, so each has a `begin` form that returns
// at once with a `PendingReply`, whose descriptor the bar folds into its run
// loop as an application folds in `MenuService.fd`.

@_spi(Otorongo) import OtoPlatform
import Synchronization

#if canImport(Glibc)
import Glibc
#endif

@_spi(Otorongo)
public enum MenuClient {
    /// How long an application gets to answer. **A menu bar must never wait
    /// for ever on somebody else's program**, so every call is bounded, and a
    /// slow answer is an error the bar survives.
    public static let timeoutSeconds = 2.0

    static func connect(_ service: String, timeout: Double = timeoutSeconds) throws(MenuWireError) -> OwnedFD {
        let s: OwnedFD
        do { s = try Bootstrap.lookUp(service) } catch { throw .ipc(error) }
        Bootstrap.applyTimeouts(s.raw, seconds: timeout)
        return s
    }

    static func call(_ service: String, _ request: Msg, timeout: Double = timeoutSeconds) throws(MenuWireError) -> Msg {
        // `release()` and an explicit close: an OwnedFD is closed after its last use, which for `.raw` as the last argument is before the call.
        let s = try connect(service, timeout: timeout).release()
        defer { close(s) }
        do {
            try IPC.send(request, on: s)
            return try receiveReply(on: s)
        } catch {
            throw .ipc(error)
        }
    }

    static func receiveReply(on fd: Int32) throws(IPCError) -> Msg {
        try MenuWire.receive(on: fd)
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

    /// Ask the application to quit (`MenuProvider.applicationQuit`).
    public static func quit(_ service: String) throws(MenuWireError) -> CommandResult {
        try MenuWire.decodeResult(call(service, request("quit")))
    }

    /// Tell the application it was opened again.
    public static func reopen(_ service: String) throws(MenuWireError) -> CommandResult {
        try MenuWire.decodeResult(call(service, request("reopen")))
    }

    /// What the application adds to its Dock tile's menu
    /// (`NSApplicationDelegate.applicationDockMenu(_:)`): nil for nothing.
    /// The Dock shows its menu when the person asks, so it waits less than
    /// the menu bar does (`timeout`).
    public static func dockMenu(_ service: String, timeout: Double = 0.5) throws(MenuWireError)
        -> (menu: Menu, enablement: [String: Enablement])? {
        try MenuWire.decodeDockMenu(call(service, request("dockmenu"), timeout: timeout))
    }

    /// Choose `verb` of the menu `dockMenu` returned: the application runs
    /// the item's action. `.ok` says it was taken.
    public static func dockActivate(_ service: String, verb: String) throws(MenuWireError) -> CommandResult {
        var m = request("dockactivate")
        m.set("verb", verb)
        return try MenuWire.decodeResult(call(service, m))
    }

    static func menuRequest(_ index: Int, shown: Bool) -> Msg {
        var m = request(shown ? "opening" : "closed")
        m.set("menu", UInt64(max(index, 0)))
        return m
    }

    /// Say that a menu is about to be shown, or has been put away.
    public static func menu(_ service: String, index: Int, willBeShown shown: Bool)
        throws(MenuWireError) -> CommandResult {
        try MenuWire.decodeResult(call(service, menuRequest(index, shown: shown)))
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

// MARK: - Calls that do not wait

/// A reply on its way. `fd` becomes readable when `result()` has one, and
/// stays so: watch it in the run loop, then ask. There is a result by the
/// call's timeout, whatever the application or `bootstrapd` does. Dropping
/// this abandons the call; stop watching `fd` first.
@_spi(Otorongo)
public final class PendingReply<Value: Sendable>: Sendable {
    public let fd: Int32
    private let signal: Int32
    private let value = Mutex<Result<Value, MenuWireError>?>(nil)
    /// Whether its deadline thread is still sleeping (for tests).
    let deadlineLive = Atomic<Bool>(false)

    init() throws(MenuWireError) {
        do throws(IPCError) { (fd, signal) = try IPC.socketPair() } catch { throw .ipc(error) }
    }

    deinit { close(fd); close(signal) }

    /// The reply, or why there is none; nil while the call is in flight.
    public func result() -> Result<Value, MenuWireError>? { value.withLock { $0 } }

    /// The first to finish wins: the reply, or the deadline.
    func finish(_ result: Result<Value, MenuWireError>) {
        let first = value.withLock { v in
            if v != nil { return false }
            v = result
            return true
        }
        if first { _ = try? UnixSocket.send(signal, [1], endOfRecord: true) }
    }
}

/// A subscription's connection (`MenuClient.beginSubscribe`): `fd` becomes
/// readable with a `changed` message, or with EOF. Closed with this value.
@_spi(Otorongo)
public final class MenuSubscription: Sendable {
    public let fd: Int32
    init(_ fd: Int32) { self.fd = fd }
    deinit { close(fd) }
}

extension MenuClient {
    public static func beginDescribe(_ service: String, timeout: Double = timeoutSeconds)
        throws(MenuWireError) -> PendingReply<(model: MenuBarModel, enablement: [String: Enablement])> {
        try begin(request("describe"), timeout: timeout,
                  connect: { () throws(MenuWireError) in try connect(service) },
                  decode: { (m) throws(MenuWireError) in try MenuWire.decodeDescribe(m) })
    }

    /// As `validate`, with each command's mark as well.
    public static func beginValidate(_ service: String, timeout: Double = timeoutSeconds)
        throws(MenuWireError) -> PendingReply<(enablement: [String: Enablement], states: [String: Command.State])> {
        try begin(request("validate"), timeout: timeout,
                  connect: { () throws(MenuWireError) in try connect(service) },
                  decode: { (m) throws(MenuWireError) in
                      (enablement: try MenuWire.decodeValidate(m), states: try MenuWire.decodeValidateStates(m))
                  })
    }

    public static func beginActivate(_ service: String, verb: String, arguments: [String: String] = [:],
                                     timeout: Double = timeoutSeconds)
        throws(MenuWireError) -> PendingReply<CommandResult> {
        let m: Msg
        do throws(IPCError) { m = try MenuWire.activateRequest(verb: verb, arguments: arguments) } catch {
            throw .ipc(error)
        }
        return try begin(m, timeout: timeout,
                         connect: { () throws(MenuWireError) in try connect(service) },
                         decode: { (m) throws(MenuWireError) in try MenuWire.decodeResult(m) })
    }

    public static func beginMenu(_ service: String, index: Int, willBeShown shown: Bool,
                                 timeout: Double = timeoutSeconds)
        throws(MenuWireError) -> PendingReply<CommandResult> {
        try begin(menuRequest(index, shown: shown), timeout: timeout,
                  connect: { () throws(MenuWireError) in try connect(service) },
                  decode: { (m) throws(MenuWireError) in try MenuWire.decodeResult(m) })
    }

    /// Ask the application to open `files` (`MenuProvider.applicationOpen`).
    public static func open(_ service: String, files: [String]) throws(MenuWireError) -> CommandResult {
        let m: Msg
        do { m = try MenuWire.openRequest(files) } catch { throw .ipc(error) }
        return try MenuWire.decodeResult(call(service, m))
    }

    /// `open`, not waiting.
    public static func beginOpen(_ service: String, files: [String], timeout: Double = timeoutSeconds)
        throws(MenuWireError) -> PendingReply<CommandResult> {
        let m: Msg
        do throws(IPCError) { m = try MenuWire.openRequest(files) } catch { throw .ipc(error) }
        return try begin(m, timeout: timeout,
                         connect: { () throws(MenuWireError) in try connect(service) },
                         decode: { (m) throws(MenuWireError) in try MenuWire.decodeResult(m) })
    }

    /// The Finder's service, when one runs: its name is its identifier and
    /// its process.
    public static func finderService() -> String? {
        let prefix = "menus.com.otorongo.finder."
        return Bootstrap.list(prefix: prefix).first { Bootstrap.owningPid($0) != nil }
    }

    /// `quit`, not waiting: what was sent arrives whether or not the reply
    /// is read.
    public static func beginQuit(_ service: String, timeout: Double = timeoutSeconds)
        throws(MenuWireError) -> PendingReply<CommandResult> {
        try begin(request("quit"), timeout: timeout,
                  connect: { () throws(MenuWireError) in try connect(service) },
                  decode: { (m) throws(MenuWireError) in try MenuWire.decodeResult(m) })
    }

    /// `reopen`, not waiting.
    public static func beginReopen(_ service: String, timeout: Double = timeoutSeconds)
        throws(MenuWireError) -> PendingReply<CommandResult> {
        try begin(request("reopen"), timeout: timeout,
                  connect: { () throws(MenuWireError) in try connect(service) },
                  decode: { (m) throws(MenuWireError) in try MenuWire.decodeResult(m) })
    }

    public static func beginSubscribe(_ service: String, timeout: Double = timeoutSeconds)
        throws(MenuWireError) -> PendingReply<MenuSubscription> {
        try start(request("subscribe"), timeout: timeout,
                  connect: { () throws(MenuWireError) in try connect(service) },
                  finish: { (m, connection) throws(MenuWireError) in
                      try MenuWire.checkOK(m)
                      let kept = fcntl(connection, F_DUPFD_CLOEXEC, 0)
                      guard kept >= 0 else { throw .ipc(.system(.last("dup"))) }
                      return MenuSubscription(kept)
                  })
    }

    static func begin<Value: Sendable>(
        _ request: Msg, timeout: Double,
        connect: @escaping @Sendable () throws(MenuWireError) -> OwnedFD,
        decode: @escaping @Sendable (Msg) throws(MenuWireError) -> Value)
        throws(MenuWireError) -> PendingReply<Value> {
        try start(request, timeout: timeout, connect: connect,
                  finish: { (m, _) throws(MenuWireError) in try decode(m) })
    }

    /// The exchange on a thread of its own, which the socket's timeouts end;
    /// and a deadline, which answers if the thread has not. Neither uses the
    /// main queue, which need not be running (docs/HANDOFF.md §6).
    private static func start<Value: Sendable>(
        _ request: Msg, timeout: Double,
        connect: @escaping @Sendable () throws(MenuWireError) -> OwnedFD,
        finish: @escaping @Sendable (Msg, Int32) throws(MenuWireError) -> Value)
        throws(MenuWireError) -> PendingReply<Value> {
        let pending = try PendingReply<Value>()
        // Threads of their own for both: each may sit for the whole timeout,
        // and enough of those on libdispatch's shared workers left a call to
        // an application that answers unsent.
        let began = detachThread {
            do throws(MenuWireError) {
                let s = try connect()
                Bootstrap.applyTimeouts(s.raw, seconds: timeout)
                let reply: Msg
                do throws(IPCError) {
                    try IPC.send(request, on: s.raw)
                    reply = try receiveReply(on: s.raw)
                } catch { throw .ipc(error) }
                pending.finish(.success(try finish(reply, s.raw)))
            } catch {
                pending.finish(.failure(error))
            }
        }
        // A thread that sleeps, not `asyncAfter`: a pending libdispatch
        // timer keeps a processor busy on FreeBSD (PHASE4 §11).
        pending.deadlineLive.store(true, ordering: .releasing)
        let bounded = detachThread {
            defer { pending.deadlineLive.store(false, ordering: .releasing) }
            // Sleeping in slices that grow to a quarter of a second, so that
            // an answer that wins frees the thread, and the descriptors it
            // holds, soon, not at the deadline (30 s for a call that waits
            // long for an application to say whether it took a file).
            var left = timeout
            var slice = 0.01
            while left > 0, pending.result() == nil {
                let now = min(slice, left)
                var span = timespec(tv_sec: Int(now), tv_nsec: Int((now - Double(Int(now))) * 1_000_000_000))
                var rest = timespec()
                while unsafe nanosleep(&span, &rest) != 0, errno == EINTR { span = rest }
                left -= now
                slice = min(slice * 2, 0.25)
            }
            pending.finish(.failure(.ipc(.system(SystemError("no reply from the application", errno: ETIMEDOUT)))))
        }
        guard began, bounded else {
            throw .ipc(.system(SystemError("no thread for the call", errno: EAGAIN)))
        }
        return pending
    }
}

/// Run `body` on a new thread that nothing joins. False when none could be
/// made.
private func detachThread(_ body: @escaping @Sendable () -> Void) -> Bool {
    final class Work {
        let body: @Sendable () -> Void
        init(_ body: @escaping @Sendable () -> Void) { self.body = body }
    }
    let context = unsafe Unmanaged.passRetained(Work(body)).toOpaque()
    #if os(FreeBSD)
    var thread: pthread_t?
    let made = unsafe pthread_create(&thread, nil, { context in
        unsafe Unmanaged<Work>.fromOpaque(context!).takeRetainedValue().body()
        return nil
    }, unsafe context)
    if made == 0, let thread = unsafe thread { _ = unsafe pthread_detach(thread) }
    #else
    var thread = pthread_t()
    let made = unsafe pthread_create(&thread, nil, { context in
        unsafe Unmanaged<Work>.fromOpaque(context!).takeRetainedValue().body()
        return nil
    }, unsafe context)
    if made == 0 { _ = pthread_detach(thread) }
    #endif
    if made != 0 { unsafe Unmanaged<Work>.fromOpaque(context).release() }
    return made == 0
}
