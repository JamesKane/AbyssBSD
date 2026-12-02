// SPDX-License-Identifier: BSD-2-Clause
//
// `notifyd`'s one thread: the connections in one `poll(2)`, each
// non-blocking. A connection with no room for a message misses it; nobody
// else waits.

@_spi(Otorongo) import OtoIPC

#if canImport(Glibc)
import Glibc
#endif

public final class NotifyServer {
    private var core: NotifyCore
    private var clients: [ClientID: Int32] = [:]
    private var lastClient = 0
    private static let mostClients = 256
    /// The most messages taken from one connection before the others' turn.
    private static let mostMessages = 32

    public var say: (String) -> Void = { _ in }

    public init(limits: NotifyLimits = .init()) { core = NotifyCore(limits: limits) }

    deinit {
        for fd in clients.values { close(fd) }
    }

    public var connections: Int { clients.count }

    /// A new connection, which is this server's to close.
    public func adopt(_ fd: Int32) {
        let flags = fcntl(fd, F_GETFL, 0)
        guard clients.count < Self.mostClients, flags >= 0, fcntl(fd, F_SETFL, flags | O_NONBLOCK) >= 0 else {
            close(fd)
            return
        }
        lastClient += 1
        clients[lastClient] = fd
        core.opened(lastClient)
    }

    /// One pass: wait, at most `waitingAtMost` milliseconds (-1: for ever),
    /// and serve what there is. `accept` is called when `listener` is
    /// readable; false when there is no going on.
    @discardableResult
    public func turn(listener: Int32? = nil, accept: () -> Bool = { true }, waitingAtMost: Int32 = -1) -> Bool {
        var polled: [pollfd] = []
        if let listener { polled.append(pollfd(fd: listener, events: Int16(POLLIN), revents: 0)) }
        let from = polled.count
        let ids = clients.keys.sorted()
        polled += ids.map { pollfd(fd: clients[$0]!, events: Int16(POLLIN), revents: 0) }
        if unsafe poll(&polled, nfds_t(polled.count), waitingAtMost) < 0 { return errno == EINTR }
        for (i, id) in ids.enumerated() where polled[from + i].revents != 0 {
            for _ in 0..<Self.mostMessages {
                serve(id)
                guard let fd = clients[id], Self.readable(fd) else { break }
            }
        }
        if listener != nil, polled[0].revents != 0, !accept() { return false }
        return true
    }

    private static func readable(_ fd: Int32) -> Bool {
        var p = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
        return unsafe poll(&p, 1, 0) > 0
    }

    private func serve(_ id: ClientID) {
        guard let fd = clients[id] else { return }
        var message: Msg
        do { message = try IPC.receive(on: fd) } catch {
            gone(id)
            return
        }
        defer { message.closeFDs() }
        let name = message.has("name") ? NotifyWire.text(message, "name", most: NotifyWire.nameBytes) : nil
        let named = !message.has("name") || (name.map(NotifyWire.isName) ?? false)
        switch message.string("op") {
        case "watch" where named:
            if !core.watch(id, name) { say("a connection watches too many names") }
        case "unwatch" where named:
            core.unwatch(id, name)
        case "post":
            guard let note = NotifyWire.note(message), let out = NotifyWire.message("note", note) else {
                say("a post that makes no sense")
                gone(id)
                return
            }
            for recipient in core.post(id, name: note.name) {
                // No room: it misses this one. A connection that has gone is
                // found by reading it.
                if let to = clients[recipient] { try? IPC.send(out, on: to) }
            }
        default:
            say("a message that makes no sense")
            gone(id)
        }
    }

    private func gone(_ id: ClientID) {
        guard let fd = clients.removeValue(forKey: id) else { return }
        close(fd)
        core.closed(id)
    }
}
