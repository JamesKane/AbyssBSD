// SPDX-License-Identifier: BSD-2-Clause
//
// The notification service and its banner, as the bridge holds them
// (PHASE4 S7.N). The banner (a shell process) connects to the bridge's own
// service name and says hello (NotificationWire); the bridge then tells it
// of every notification and what ends it. **The bridge never waits for it:**
// the connection is non-blocking, and a banner that doesn't take a message
// (a full socket) or has gone is let go, and one that comes back is told of
// everything still live. With none there, notifications are held (bounded,
// in the service) until they expire.

import DBusWire
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform
#if canImport(Glibc)
import Glibc
#endif

/// The connection to the banner, as a `NotificationDisplay`.
final class BannerLink: NotificationDisplay {
    let fd: Int32
    private var live = true
    /// Called once, when the link can no longer be written to.
    var onLost: () -> Void = {}

    init(fd: Int32) { self.fd = fd }
    deinit { close(fd) }

    func show(_ post: NotificationWire.Post) {
        // Over its limits it was never made by the service; nothing to say.
        if let m = NotificationWire.message(post: post) { push(m) }
    }

    func hide(_ id: UInt32) { push(NotificationWire.message(close: id)) }

    private func push(_ m: Msg) {
        guard live else { return }
        do { try IPC.send(m, on: fd) } catch { lose() }
    }

    func lose() {
        guard live else { return }
        live = false
        onLost()
    }
}

@_spi(Otorongo) public final class NotificationHub {
    public let service: NotificationService
    private var link: BannerLink?
    public var say: (String) -> Void = { _ in }
    /// The most reports taken from the banner in one turn.
    static let maxMessagesPerTurn = 64

    /// Registers `org.freedesktop.Notifications` on `server`; nil if the name
    /// can't be had.
    public init?(server: DBusServer) {
        let service = NotificationService(machineID: server.guid, now: { server.now() }) { [weak server] id, m in
            server?.send(m, to: id)
        }
        guard server.register(service) else { return nil }
        self.service = service
    }

    public var bannerConnected: Bool { link != nil }

    /// A connection from the banner, which the hub now owns. A banner that
    /// was there is let go.
    public func adopt(_ fd: Int32) {
        let flags = fcntl(fd, F_GETFL, 0)
        guard flags >= 0, fcntl(fd, F_SETFL, flags | O_NONBLOCK) >= 0 else {
            close(fd)
            return
        }
        let l = BannerLink(fd: fd)
        l.onLost = { [weak self, weak l] in
            guard let self, let l, self.link === l else { return }
            self.drop()
        }
        link = l
        service.attach(l)
        say("the banner is here")
    }

    private func drop() {
        link = nil
        service.detach()
        say("the banner has gone")
    }

    public var watched: [pollfd] { link.map { [pollfd(fd: $0.fd, events: Int16(POLLIN), revents: 0)] } ?? [] }

    public func owns(_ fd: Int32) -> Bool { link?.fd == fd }

    /// The banner has said something, or hung up.
    public func ready(_ fd: Int32) {
        guard let l = link, l.fd == fd else { return }
        for _ in 0..<Self.maxMessagesPerTurn {
            var m: Msg
            do { m = try IPC.receive(on: fd) } catch {
                if case .system(let e) = error, e.errno == EAGAIN || e.errno == EWOULDBLOCK { return }
                l.lose()
                return
            }
            m.closeFDs()
            if let r = NotificationWire.report(m) { service.report(r) } else { say("a report from the banner that makes no sense") }
            if link !== l { return }
        }
    }

    public var nextDeadline: Double? { service.nextDeadline }
    public func expire() { service.expire() }

    public func shutdown() {
        link = nil
        service.detach()
    }
}
