// SPDX-License-Identifier: BSD-2-Clause
//
// The general pasteboard on the Wayland selection (PHASE4 S4.1), until `pbs`
// keeps it (S4.2). So what a program copied goes when it quits, and a copy
// the server refused (no recent input to quote) is still believed here.
//
// The connection belongs to the main thread. A pasteboard used elsewhere
// hands the main thread what has to be said to the server: a write doesn't
// wait for it, and a read waits no longer than for the data itself.

import Foundation
@_spi(Otorongo) internal import OtoIPC
import WaylandClient

final class WaylandPasteboard: PasteboardSystem, @unchecked Sendable {
    /// Touched on the main thread only.
    private weak var display: Display?
    private let pasteboard: NSPasteboard

    @MainActor init(_ display: Display, _ clipboard: Clipboard, of pasteboard: NSPasteboard) {
        self.display = display
        self.pasteboard = pasteboard
        clipboard.onChange = { [weak self, weak clipboard] in
            guard let self, let clipboard, !clipboard.ownsSelection else { return }
            self.pasteboard._systemChanged(types: PasteboardWire.types(offering: clipboard.offeredTypes))
        }
    }

    func publish(types: [String], data: @escaping @Sendable (String) -> Data?) {
        Self.onMain { [self] in
            guard let clipboard = display?.clipboard else { return }
            guard !types.isEmpty else { return clipboard.relinquish() }
            var byName: [String: String] = [:]
            var names: [String] = []
            for type in types {
                for name in PasteboardWire.mimeTypes(for: type) where byName[name] == nil {
                    byName[name] = type
                    names.append(name)
                }
            }
            clipboard.offer(names) { name in byName[name].flatMap(data).map { Array($0) } }
        }
    }

    func read(type: String) -> Data? {
        // The pipe is made on the main thread; its data is awaited here.
        let descriptor = MainThread.ask(within: Clipboard.readTimeout, abandon: { (fd: Int32) in close(fd) }) {
            [self] () -> Int32? in
            guard let clipboard = display?.clipboard,
                  let name = PasteboardWire.mime(for: type, among: clipboard.offeredTypes) else { return nil }
            return clipboard.receive(name)
        }
        guard let descriptor else { return nil }
        defer { close(descriptor) }
        return Clipboard.readToEnd(descriptor).map { Data($0) }
    }

    private static func onMain(_ body: @escaping @MainActor @Sendable () -> Void) {
        if Thread.isMainThread {
            MainActor.assumeIsolated(body)
        } else {
            DispatchQueue.main.async { MainActor.assumeIsolated(body) }
        }
    }
}

/// A question for the main thread, from any thread.
enum MainThread {
    private final class Answer<Value>: @unchecked Sendable {
        // Under `lock`.
        let lock = NSLock()
        var value: Value?
        var givenUp = false
        let come = DispatchSemaphore(value: 0)
    }

    /// What `body` says, run on the main thread: nil if it doesn't get to run
    /// within `limit` seconds (the main thread may be waiting for the
    /// caller). An answer that comes too late goes to `abandon`.
    static func ask<Value: Sendable>(within limit: Double, abandon: @escaping @Sendable (Value) -> Void,
                                     _ body: @escaping @MainActor @Sendable () -> Value?) -> Value? {
        if Thread.isMainThread { return MainActor.assumeIsolated(body) }
        return wait(within: limit, abandon: abandon, post: { DispatchQueue.main.async(execute: $0) }) {
            MainActor.assumeIsolated(body)
        }
    }

    /// `ask`, with the way to the other thread given (tests).
    static func wait<Value: Sendable>(within limit: Double, abandon: @escaping @Sendable (Value) -> Void,
                                      post: (@escaping @Sendable () -> Void) -> Void,
                                      _ body: @escaping @Sendable () -> Value?) -> Value? {
        let answer = Answer<Value>()
        post {
            let value = body()
            answer.lock.lock()
            let late = answer.givenUp
            if !late { answer.value = value }
            answer.lock.unlock()
            if late, let value { abandon(value) }
            answer.come.signal()
        }
        _ = answer.come.wait(timeout: .now() + limit)
        answer.lock.lock()
        defer { answer.lock.unlock() }
        answer.givenUp = answer.value == nil
        return answer.value
    }
}
