// SPDX-License-Identifier: BSD-2-Clause
//
// The banner's connection to `dbus-bridge` (PHASE4 S7.N): looked up through
// bootstrapd at the bridge's own name, `hello`, then the bridge's posts and
// closes in and the person's reports out (OtoIPC's NotificationWire).
//
// The banner makes the connection, so the bridge never looks anything up or
// waits for a banner. If the bridge goes (or never comes), the banner ends
// and `loginwindow` starts it again: no timer here, since a timer and a
// waiting run loop spin a processor on FreeBSD's toolchain (HANDOFF S2.8).

import Foundation
@_spi(Otorongo) import AppKit
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform
#if canImport(Glibc)
import Glibc
#endif

/// A descriptor watched from the main run loop: `readable` is called when it
/// has something, and says whether to go on watching. The same as
/// MenuBarCore's `RunLoopWatch` (which is private to that target; one day
/// both want a home in a shared place). It watches a duplicate.
@MainActor
final class DescriptorWatch {
    nonisolated(unsafe) private let source: (any DispatchSourceRead)?   // cancel is thread-safe

    private final class Box: @unchecked Sendable {
        weak var watch: DescriptorWatch?
        var source: (any DispatchSourceRead)?
        var readable: (@MainActor () -> Bool)?
    }

    init(_ fd: Int32, readable: @escaping @MainActor () -> Bool) {
        let copy = fcntl(fd, F_DUPFD_CLOEXEC, 0)
        guard copy >= 0 else { unsafe source = nil; return }
        nonisolated(unsafe) let loop = RunLoop.current
        let src = DispatchSource.makeReadSource(fileDescriptor: copy, queue: DispatchQueue(label: "org.otorongo.banner"))
        let box = Box()
        box.source = src
        box.readable = readable
        unsafe source = src
        box.watch = self
        src.setEventHandler { @Sendable in
            guard let source = box.source else { return }
            // Level-triggered: off until the loop has read.
            source.suspend()
            unsafe loop.add(Timer(timeInterval: 0, repeats: false) { _ in
                MainActor.assumeIsolated {
                    if let watch = box.watch, let readable = box.readable, box.source?.isCancelled == false,
                       !readable() {
                        watch.cancel()
                    }
                }
                box.source?.resume()
                if box.source?.isCancelled == true { box.source = nil; box.readable = nil }
            }, forMode: .common)
        }
        src.setCancelHandler { @Sendable in close(copy) }
        src.resume()
    }

    func cancel() { unsafe source?.cancel() }

    deinit { unsafe source?.cancel() }
}

@MainActor
package final class BridgeLink {
    private let fd: Int32
    private var watch: DescriptorWatch?
    /// A post or a close from the bridge.
    package var onMessage: (Msg) -> Void = { _ in }
    /// The bridge has gone (or said something no one can read).
    package var onLost: () -> Void = {}
    /// Something to say in the log.
    package var report: (String) -> Void = { _ in }

    /// Connect to the bridge and say hello: nil when it isn't there.
    package static func connect() -> BridgeLink? {
        guard let owned = try? Bootstrap.lookUp(ForeignMenuWire.serviceName) else { return nil }
        let fd = owned.release()
        // Sends never wait: a bridge that stops reading loses the banner.
        let flags = fcntl(fd, F_GETFL, 0)
        guard flags >= 0, fcntl(fd, F_SETFL, flags | O_NONBLOCK) >= 0,
              (try? IPC.send(NotificationWire.hello(), on: fd)) != nil else {
            close(fd)
            return nil
        }
        return BridgeLink(fd)
    }

    private init(_ fd: Int32) { self.fd = fd }

    deinit { close(fd) }

    package func start() {
        watch = DescriptorWatch(fd) { [weak self] in self?.read() ?? false }
    }

    package func send(_ r: NotificationWire.Report) {
        let message: Msg?
        switch r {
        case .invoked(let id, let action): message = NotificationWire.invoked(id: id, action: action)
        case .dismissed(let id): message = NotificationWire.dismissed(id: id)
        }
        guard let message else { return }
        do { try IPC.send(message, on: fd) } catch {
            report("can't tell the bridge: \(error)")
            onLost()
        }
    }

    private func read() -> Bool {
        while true {
            do throws(IPCError) {
                var message = try IPC.receive(on: fd)
                defer { message.closeFDs() }
                onMessage(message)
            } catch {
                if case .system(let e) = error, e.errno == EAGAIN || e.errno == EWOULDBLOCK { return true }
                onLost()
                return false
            }
        }
    }
}
