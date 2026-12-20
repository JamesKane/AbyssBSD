// SPDX-License-Identifier: BSD-2-Clause
//
// A menu extra's helper process (PHASE4 S2.6): connect to the menu bar, send
// the item whenever it changes, hear what the person chose, and end when the
// bar does. No run loop: one descriptor and a timeout.

@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform
#if canImport(Glibc)
import Glibc
#endif

package let menuBarService = "com.otorongo.SystemUIServer"

/// One extra: what it shows now, and what its menu does.
package protocol ExtraSource {
    /// The item as it is now.
    mutating func item() -> MenuExtraItem
    mutating func choose(_ verb: String)
    /// An item with no menu was pressed.
    mutating func click()
    /// The item's menu is about to show: `item()` is asked again at once.
    mutating func menuWillOpen()
    /// How long until the item may have changed by itself.
    func secondsUntilChange() -> Double
}

extension ExtraSource {
    package mutating func click() {}
    package mutating func menuWillOpen() {}
}

/// Serve `source` to the bar on `fd` until the bar closes it.
package func runExtra(_ source: inout some ExtraSource, on fd: Int32) throws(IPCError) {
    var sent: MenuExtraItem?
    while true {
        let item = source.item()
        if item != sent {
            try IPC.send(try MenuExtraWire.item(item), on: fd)
            sent = item
        }
        var waiting = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
        let milliseconds = Int32(max(1, min(3_600_000, source.secondsUntilChange() * 1000)))
        guard unsafe poll(&waiting, 1, milliseconds) > 0 else { continue }
        var message: Msg
        do throws(IPCError) { message = try IPC.receive(on: fd) } catch {
            if case .closed = error { return }
            throw error
        }
        message.closeFDs()
        if let verb = MenuExtraWire.decodeChoose(message) {
            source.choose(verb)
        } else {
            switch MenuExtraWire.decodeNotice(message) {
            case .click: source.click()
            case .opening: source.menuWillOpen()
            case nil: break
            }
        }
    }
}

/// Connect to the bar and serve `source`. For a helper's `main`: exits 0 when
/// the bar goes, 1 when it can't be reached.
package func runHelper(_ name: String, _ source: inout some ExtraSource) -> Never {
    do {
        // `release()`, not `bar.raw`: an OwnedFD is closed after its last use, which for `runExtra(on: bar.raw)` is
        // before the call (the first send then failed with "Bad file descriptor" in an optimised build). The process
        // ends when the bar does, so nothing closes the descriptor.
        let bar = try Bootstrap.lookUp(menuBarService).release()
        try runExtra(&source, on: bar)
        exit(0)
    } catch {
        let line = Array("\(name): \(error)\n".utf8)
        _ = unsafe line.withUnsafeBytes { unsafe write(2, $0.baseAddress, $0.count) }
        exit(1)
    }
}
