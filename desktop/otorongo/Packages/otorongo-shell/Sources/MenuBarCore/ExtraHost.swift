// SPDX-License-Identifier: BSD-2-Clause
//
// The bar's side of the menu extras (PHASE4 S2.6): helpers connect to its
// service and send their items (OtoIPC's MenuExtraWire); an item lasts as
// long as its helper's connection. Only the user's own processes are heard,
// and any of those may put an item in the bar.

import Foundation
@_spi(Otorongo) import AppKit
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform
#if canImport(Glibc)
import Glibc
#endif

@MainActor
package final class ExtraHost {
    package struct Extra {
        package let id: Int
        package var item: MenuExtraItem
        /// The item's menu, mirrored; the same object while its rows are.
        package var menu: NSMenu
    }

    /// How many helpers at once.
    static let limit = 16

    /// The items, left to right.
    package var extras: [Extra] {
        shown.values.sorted { ($0.item.order, $0.id) < ($1.item.order, $1.id) }
    }
    /// An item came, changed or went.
    package var onChange: (() -> Void)?
    /// Something to say in the log.
    package var report: ((String) -> Void)?

    private final class Connection {
        let fd: Int32
        var watch: RunLoopWatch?
        init(_ fd: Int32) { self.fd = fd }
        deinit { close(fd) }
    }

    private var connections: [Int: Connection] = [:]
    private var shown: [Int: Extra] = [:]
    private var lastID = 0
    private var registration: Bootstrap.Registration?
    private(set) var serviceWatch: RunLoopWatch?

    package init() {}

    /// Take the helpers that connect to `registration`.
    package func serve(_ registration: Bootstrap.Registration) {
        self.registration = registration
        serviceWatch = RunLoopWatch(registration.fd) { [weak self] in self?.acceptWaiting() ?? false }
    }

    /// False when there is nothing left to watch: bootstrapd has gone, and
    /// the name with it. Watched on, its closed connection would be readable
    /// for ever.
    private func acceptWaiting() -> Bool {
        guard let registration else { return false }
        while true {
            do throws(IPCError) {
                guard let accepted = try registration.accept() else { return true }
                if accepted.credentials.uid == getuid() {
                    adopt(accepted.fd)
                } else {
                    close(accepted.fd)
                }
            } catch {
                // A message that made no sense was read and is gone. Any
                // other failure on bootstrapd's connection (closed, reset)
                // means it has gone.
                if registration.viaBootstrap, !Self.isMalformed(error) {
                    report?("the name service has gone: no more menu extras")
                    return false
                }
                report?("a menu extra could not connect: \(error)")
                return true
            }
        }
    }

    private static func isMalformed(_ error: IPCError) -> Bool {
        if case .malformed = error { return true }
        return false
    }

    /// Hear a helper on `fd`, which is now the host's.
    package func adopt(_ fd: Int32) {
        guard connections.count < Self.limit else {
            close(fd)
            report?("too many menu extras")
            return
        }
        _ = fcntl(fd, F_SETFL, fcntl(fd, F_GETFL) | O_NONBLOCK)
        lastID += 1
        let id = lastID
        let connection = Connection(fd)
        connections[id] = connection
        connection.watch = RunLoopWatch(fd) { [weak self] in self?.read(id) ?? false }
    }

    private func read(_ id: Int) -> Bool {
        guard let connection = connections[id] else { return false }
        while true {
            do throws(IPCError) {
                var message = try IPC.receive(on: connection.fd)
                defer { message.closeFDs() }
                take(try MenuExtraWire.decodeItem(message), from: id)
            } catch {
                if case .system(let e) = error, e.errno == EAGAIN || e.errno == EWOULDBLOCK { return true }
                if case .closed = error {} else { report?("a menu extra was dropped: \(error)") }
                drop(id)
                return false
            }
        }
    }

    private func take(_ item: MenuExtraItem, from id: Int) {
        if var extra = shown[id], MenuMirror.matches(extra.menu, item.menu) {
            MenuMirror.update(extra.menu, to: item.menu, item.enablement)
            extra.item = item
            shown[id] = extra
        } else {
            shown[id] = Extra(id: id, item: item, menu: MenuMirror.make(item.menu, item.enablement))
        }
        onChange?()
    }

    private func drop(_ id: Int) {
        connections[id] = nil
        if shown.removeValue(forKey: id) != nil { onChange?() }
    }

    /// Tell the helper whose menu `menu` is that it was pressed, having no
    /// rows, or is about to show. False when it is no extra's.
    @discardableResult
    package func tell(_ notice: MenuExtraWire.Notice, menu: NSMenu) -> Bool {
        guard let extra = shown.values.first(where: { $0.menu === menu }),
              let connection = connections[extra.id] else { return false }
        try? IPC.send(MenuExtraWire.notice(notice), on: connection.fd)
        return true
    }

    /// Tell the helper whose menu `item` is that it was chosen. False when it
    /// is no extra's.
    @discardableResult
    package func choose(_ item: NSMenuItem) -> Bool {
        guard let verb = MenuMirror.verb(of: item) else { return false }
        var menu = item.menu
        while let up = menu?.supermenu { menu = up }
        guard let extra = shown.values.first(where: { $0.menu === menu }),
              let connection = connections[extra.id] else { return false }
        // A helper that isn't reading loses the choice, and keeps nothing
        // else waiting: the socket doesn't block.
        try? IPC.send(MenuExtraWire.choose(verb), on: connection.fd)
        return true
    }
}
