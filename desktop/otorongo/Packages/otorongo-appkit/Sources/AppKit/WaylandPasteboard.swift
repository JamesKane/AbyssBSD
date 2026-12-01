// SPDX-License-Identifier: BSD-2-Clause
//
// The general pasteboard on the Wayland selection (PHASE4 S4.1), until `pbs`
// keeps it (S4.2). So what a program copied goes when it quits, and a copy
// the server refused (no recent input to quote) is still believed here.
//
// The connection belongs to the thread that serves it: the one that runs
// main-actor code, which is not always the process's main thread, nor is the
// main queue always served there (WaylandBackend.swift). A pasteboard used on
// another hands that thread's run loop what has to be said to the server: a
// write doesn't wait for it, and a read waits no longer than for the data
// itself.

import Foundation
@_spi(Otorongo) internal import OtoIPC
import WaylandClient

final class WaylandPasteboard: PasteboardSystem, @unchecked Sendable {
    /// Touched on the serving thread only.
    private weak var display: Display?
    private let pasteboard: NSPasteboard
    private let home: ServingThread

    @MainActor init(_ display: Display, _ clipboard: Clipboard, of pasteboard: NSPasteboard) {
        self.display = display
        self.pasteboard = pasteboard
        home = ServingThread()
        clipboard.onChange = { [weak self, weak clipboard] in
            guard let self, let clipboard, !clipboard.ownsSelection else { return }
            self.pasteboard._systemChanged(types: PasteboardWire.types(offering: clipboard.offeredTypes))
        }
    }

    func publish(types: [String], data: @escaping @Sendable (String) -> Data?) {
        home.perform { [self] in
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
        // The pipe is made on the serving thread; its data is awaited here.
        let descriptor = home.ask(within: Clipboard.readTimeout, abandon: { (fd: Int32) in close(fd) }) {
            [self] () -> Int32? in
            guard let clipboard = display?.clipboard,
                  let name = PasteboardWire.mime(for: type, among: clipboard.offeredTypes) else { return nil }
            return clipboard.receive(name)
        }
        guard let descriptor else { return nil }
        defer { close(descriptor) }
        return Clipboard.readToEnd(descriptor).map { Data($0) }
    }
}

/// The thread and run loop that run main-actor code, for others to reach: made
/// there, as the backend is.
struct ServingThread: @unchecked Sendable {
    private let thread: Thread
    private let loop: RunLoop

    @MainActor init() {
        thread = Thread.current
        loop = RunLoop.current
    }

    var isCurrent: Bool { Thread.current === thread }

    /// At once when already there; else at that loop's next turn, by a timer
    /// (as `_onNextLoopTurn`: it wakes the loop, and needs no main queue).
    func perform(_ body: @escaping @MainActor @Sendable () -> Void) {
        if isCurrent { return MainActor.assumeIsolated(body) }
        post { MainActor.assumeIsolated(body) }
    }

    /// At that loop's next turn, even from that thread.
    func later(_ body: @escaping @Sendable () -> Void) { post(body) }

    private func post(_ body: @escaping @Sendable () -> Void) {
        loop.add(Timer(timeInterval: 0, repeats: false) { _ in body() }, forMode: .common)
    }

    private final class Answer<Value>: @unchecked Sendable {
        // Under `lock`.
        let lock = NSLock()
        var value: Value?
        var givenUp = false
        let come = DispatchSemaphore(value: 0)
    }

    /// What `body` says, run on that thread: nil if it doesn't get to run
    /// within `limit` seconds (that thread may be waiting for the caller). An
    /// answer that comes too late goes to `abandon`.
    func ask<Value: Sendable>(within limit: Double, abandon: @escaping @Sendable (Value) -> Void,
                              _ body: @escaping @MainActor @Sendable () -> Value?) -> Value? {
        if isCurrent { return MainActor.assumeIsolated(body) }
        let answer = Answer<Value>()
        post {
            let value = MainActor.assumeIsolated(body)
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
