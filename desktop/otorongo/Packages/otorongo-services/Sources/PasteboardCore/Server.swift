// SPDX-License-Identifier: BSD-2-Clause
//
// `pbs`'s one thread (PHASE4 S4.2): the selection, the applications' sockets
// and the transfers, all in one `poll(2)`, with every descriptor
// non-blocking and the next transfer's deadline as the timeout. Nothing here
// waits for any peer: one that takes no messages is dropped.

import CPasteboardWayland
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

@safe // owns its Wayland-side server state and frees it in deinit; pointers are private
public final class PasteboardServer {
    private struct Client {
        let calls: Int32
        var events: Int32 = -1
    }

    private var core: PasteboardCore
    private var transfers: Transfers
    private var wayland: OpaquePointer?
    private var clients: [ClientID: Client] = [:]
    private var lastClient = 0
    /// What `pbs`'s own selections carry (PasteboardWire filters the prefix
    /// from types).
    private let mark = "application/x-otorongo-source;pbs.\(getpid()).\(UInt64.random(in: .min ... .max))"
    /// When an emptied pasteboard's selection is to be emptied. A copy is a
    /// clearing and then its types, a moment apart: other programs see one
    /// change of selection, not an empty one between.
    private var emptyDue: ContinuousClock.Instant?
    private static let emptyAfter = Duration.milliseconds(20)
    /// More than this many applications aren't served.
    private static let mostClients = 128
    /// The most messages taken from one client before the others' turn.
    private static let mostMessages = 64

    public var say: (String) -> Void = { _ in }

    /// Connect to the WindowServer; nil `display` means as the environment
    /// says. Throws what is missing.
    public init(display: String? = nil, limits: PasteboardLimits = .init(),
                transferLimits: TransferLimits = .init()) throws(Failure) {
        core = PasteboardCore(limits: limits)
        transfers = Transfers(limits: transferLimits)
        var hooks = unsafe pw_hooks()
        unsafe hooks.ctx = unsafe Unmanaged.passUnretained(self).toOpaque()
        unsafe hooks.selection = { ctx, offer, mimes, n in
            let server = unsafe PasteboardServer.of(ctx)
            let names = (0..<Int(n)).compactMap { unsafe mimes?[$0].map { unsafe String(cString: $0) } }
            server.emptyDue = nil
            server.perform(server.core.selectionOffered(Int(offer), mimes: names))
        }
        unsafe hooks.emptied = { ctx in
            let server = unsafe PasteboardServer.of(ctx)
            server.perform(server.core.selectionEmptied())
        }
        unsafe hooks.send = { ctx, mime, fd in
            let server = unsafe PasteboardServer.of(ctx)
            guard let mime = unsafe mime else { close(fd); return }
            unsafe server.perform(server.core.selectionWanted(mime: String(cString: mime), fd: fd))
        }
        var why: UnsafePointer<CChar>?
        unsafe wayland = unsafe pw_new(display, &hooks, &why)
        guard unsafe wayland != nil else { throw unsafe Failure(why: why.map { unsafe String(cString: $0) } ?? "?") }
        // Only now: what there is to read already is read through `wayland`.
        guard unsafe pw_start(wayland) else { throw Failure(why: "the server went") }
    }

    public struct Failure: Error {
        public let why: String
    }

    deinit {
        unsafe pw_destroy(wayland)
        for client in clients.values { drop(client) }
    }

    private static func of(_ ctx: UnsafeMutableRawPointer?) -> PasteboardServer {
        unsafe Unmanaged<PasteboardServer>.fromOpaque(ctx!).takeUnretainedValue()
    }

    /// A new connection, which is this server's to close.
    public func adopt(_ calls: Int32) {
        guard clients.count < Self.mostClients, setNonBlocking(calls) else {
            close(calls)
            return
        }
        lastClient += 1
        clients[lastClient] = Client(calls: calls)
    }

    /// Serve until the WindowServer goes (false) or `listener` fails.
    /// `accept` is called when `listener` is readable.
    public func run(listener: Int32, accept: () -> Bool) {
        while turn(listener: listener, accept: accept, waitingAtMost: nil) {}
    }

    /// One pass: wait for something to do, at most `waitingAtMost`
    /// milliseconds (tests), and do it. False when there is no going on.
    @discardableResult
    public func turn(listener: Int32? = nil, accept: () -> Bool = { true }, waitingAtMost: Int32?) -> Bool {
        // One selection for all that changed since the last wait.
        if let names = core.selectionToSet() {
            if names.isEmpty {
                emptyDue = .now + Self.emptyAfter
            } else {
                emptyDue = nil
                setSelection(names)
            }
        }
        if let due = emptyDue, due <= .now {
            emptyDue = nil
            setSelection([])
        }
        let flushed = unsafe pw_flush(wayland)
        guard flushed >= 0 else { return false }

        let waylandEvents = Int16(POLLIN) | (flushed == 0 ? Int16(POLLOUT) : 0)
        var polled = unsafe [pollfd(fd: pw_fd(wayland), events: waylandEvents, revents: 0)]
        if let listener { polled.append(pollfd(fd: listener, events: Int16(POLLIN), revents: 0)) }
        let clientsFrom = polled.count
        let ids = clients.keys.sorted()
        polled += ids.map { pollfd(fd: clients[$0]!.calls, events: Int16(POLLIN), revents: 0) }
        let transfersFrom = polled.count
        polled += transfers.descriptors

        var wait: Int32 = -1
        if let deadline = [transfers.nextDeadline, emptyDue].compactMap({ $0 }).min() {
            let left = ContinuousClock.now.duration(to: deadline).components
            wait = Int32(clamping: max(0, left.seconds * 1000 + left.attoseconds / 1_000_000_000_000_000 + 1))
        }
        if let waitingAtMost { wait = wait < 0 ? waitingAtMost : min(wait, waitingAtMost) }
        let ready = unsafe poll(&polled, nfds_t(polled.count), wait)
        if ready < 0 { return errno == EINTR }

        // Transfers first: what ends frees a descriptor's number only after
        // all that was polled under it has been looked at.
        var results: [Transfers.Collected] = []
        for p in polled[transfersFrom...] where p.revents != 0 {
            if let done = transfers.ready(p.fd) { results.append(done) }
        }
        results += transfers.expire()
        for done in results { perform(core.collected(done.key, done.bytes)) }
        if polled[0].revents != 0, unsafe !pw_dispatch(wayland) { return false }
        for (i, id) in ids.enumerated() where polled[clientsFrom + i].revents != 0 {
            for _ in 0..<Self.mostMessages {
                serve(id)
                guard let calls = clients[id]?.calls, Self.readable(calls) else { break }
            }
        }
        if listener != nil, polled[1].revents != 0, !accept() { return false }
        return true
    }

    private func setSelection(_ names: [String]) {
        let copies = unsafe names.map { unsafe strdup($0) }
        defer { for unsafe copy in unsafe copies { unsafe free(copy) } }
        var pointers = unsafe copies.map { unsafe UnsafePointer($0) }
        unsafe pw_set_selection(wayland, &pointers, Int32(names.count), mark)
    }

    /// One message from a client.
    private func serve(_ id: ClientID) {
        guard let client = clients[id] else { return }
        var request: Msg
        do { request = try IPC.receive(on: client.calls) } catch {
            gone(id)
            return
        }
        if request.string("op") == "hello" {
            guard client.events < 0, let events = request.takeFD("events"), setNonBlocking(events) else {
                request.closeFDs()
                gone(id)
                return
            }
            request.closeFDs()
            clients[id]!.events = events
            return
        }
        guard let (reply, actions) = core.handle(&request, from: id) else {
            say("a request that makes no sense")
            gone(id)
            return
        }
        // The reply first: a client waiting for it has it before it hears of
        // anything that followed.
        if let reply, (try? IPC.send(reply, on: client.calls)) == nil {
            gone(id)
        }
        perform(actions)
    }

    private func gone(_ id: ClientID) {
        guard let client = clients.removeValue(forKey: id) else { return }
        drop(client)
        perform(core.closed(id))
    }

    private func drop(_ client: Client) {
        close(client.calls)
        if client.events >= 0 { close(client.events) }
    }

    /// Tell a client something; one that takes nothing more is dropped.
    private func tell(_ id: ClientID, _ message: Msg) {
        guard let client = clients[id], client.events >= 0 else { return }
        if (try? IPC.send(message, on: client.events)) == nil { gone(id) }
    }

    private func perform(_ actions: [Action]) {
        for action in actions {
            switch action {
            case .changed(let client, let name, let count, let types):
                var m = PasteboardService.message("changed")
                m.set("name", name)
                m.set("count", UInt64(count))
                m.set("types", bytes: PasteboardService.pack(types: types))
                tell(client, m)
            case .askOwner(let owner, let name, let type, let fd):
                var m = PasteboardService.message("send")
                m.set("name", name)
                m.set("type", type)
                m.set("into", fd: fd)
                tell(owner, m)
                close(fd)       // the message carried its own
            case .receive(let offer, let mime, let fd):
                _ = unsafe pw_receive(wayland, UInt32(offer), mime, fd)
                close(fd)
            case .serve(let bytes, let fd):
                transfers.write(bytes, to: fd)
            case .fetch(let offer, let mime, let key):
                guard let ends = try? Platform.closeOnExecPipe() else {
                    perform(core.collected(key, nil))
                    continue
                }
                let asked = unsafe pw_receive(wayland, UInt32(offer), mime, ends.write)
                close(ends.write)
                if !asked {
                    close(ends.read)
                    perform(core.collected(key, nil))
                } else if let done = transfers.collect(ends.read, key: key) {
                    perform(core.collected(done.key, done.bytes))
                }
            case .collect(let fd, let key):
                if let done = transfers.collect(fd, key: key) { perform(core.collected(done.key, done.bytes)) }
            case .close(let fd):
                close(fd)
            }
        }
    }

    private static func readable(_ fd: Int32) -> Bool {
        var p = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
        return unsafe poll(&p, 1, 0) > 0
    }

    private func setNonBlocking(_ fd: Int32) -> Bool {
        let flags = fcntl(fd, F_GETFL, 0)
        return flags >= 0 && fcntl(fd, F_SETFL, flags | O_NONBLOCK) >= 0
    }
}
