// SPDX-License-Identifier: BSD-2-Clause
//
// The bar's calls to an application (PHASE4 S2.3). Nothing here waits: each
// call returns at once and answers on the main run loop. The seam lets tests
// stand in for the application.

@unsafe @preconcurrency import Dispatch
import Foundation
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform
#if canImport(Glibc)
import Glibc
#endif

@MainActor
package protocol MenuCalls: AnyObject {
    /// Ask to hear of changes. `ready` is told once, whether or not that
    /// could be arranged; `changed` each time after. What is returned keeps
    /// the subscription: drop it to end it.
    func subscribe(_ address: String, ready: @escaping @MainActor () -> Void,
                   changed: @escaping @MainActor () -> Void) -> AnyObject
    /// One call and its reply. Drop what is returned to stop hearing; what
    /// was asked is still sent.
    func describe(_ address: String,
                  reply: @escaping @MainActor (Result<(model: MenuBarModel, enablement: [String: Enablement]),
                                                      MenuWireError>) -> Void) -> AnyObject
    func validate(_ address: String,
                  reply: @escaping @MainActor (Result<(enablement: [String: Enablement],
                                                       states: [String: Command.State]),
                                                      MenuWireError>) -> Void) -> AnyObject
    func activate(_ address: String, verb: String,
                  reply: @escaping @MainActor (Result<CommandResult, MenuWireError>) -> Void) -> AnyObject
    /// Say that menu `index` is about to be shown, or has been put away.
    /// What is returned keeps the call.
    func show(_ address: String, menu index: Int, _ shown: Bool) -> AnyObject?
}

extension MenuCalls {
    package func show(_ address: String, menu index: Int, _ shown: Bool) -> AnyObject? { nil }
}

/// A descriptor watched from the main run loop: `readable` is called when it
/// has something, and says whether to go on watching. It watches a duplicate,
/// so the owner may close its own whenever it likes.
@MainActor
final class RunLoopWatch {
    nonisolated(unsafe) private let source: (any DispatchSourceRead)?   // cancel is thread-safe

    /// The source and what to do, for the handler on the source's queue.
    private final class Box: @unchecked Sendable {
        weak var watch: RunLoopWatch?
        var source: (any DispatchSourceRead)?
        var readable: (@MainActor () -> Bool)?
    }

    init(_ fd: Int32, readable: @escaping @MainActor () -> Bool) {
        let copy = fcntl(fd, F_DUPFD_CLOEXEC, 0)
        guard copy >= 0 else { unsafe source = nil; return }
        // Not the main queue, which need not be running, and a timer to wake
        // a sleeping loop: AppKit's MenuExport.watch says why.
        nonisolated(unsafe) let loop = RunLoop.current
        let src = DispatchSource.makeReadSource(fileDescriptor: copy, queue: DispatchQueue(label: "org.otorongo.menubar"))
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

    var isCancelled: Bool { unsafe source?.isCancelled ?? true }

    deinit { unsafe source?.cancel() }
}

/// The real thing, over MenuWire.
@MainActor
package final class WireMenuCalls: MenuCalls {
    package init() {}

    /// A call in flight, or a subscription held.
    final class Flight {
        var watch: RunLoopWatch?
        var keep: AnyObject?
    }

    /// Hold `pending` and answer once its reply is in.
    private func follow<V: Sendable>(_ pending: PendingReply<V>, in flight: Flight,
                                     _ reply: @escaping @MainActor (Result<V, MenuWireError>) -> Void) {
        flight.watch = RunLoopWatch(pending.fd) {
            guard let result = pending.result() else { return true }
            reply(result)
            return false
        }
    }

    private func call<V: Sendable>(_ begin: () throws(MenuWireError) -> PendingReply<V>,
                                   _ reply: @escaping @MainActor (Result<V, MenuWireError>) -> Void) -> AnyObject {
        let flight = Flight()
        do throws(MenuWireError) {
            follow(try begin(), in: flight, reply)
        } catch {
            // Out of descriptors, say. Answered on the next turn, as any reply.
            let failure = error
            let answer = reply
            RunLoop.current.add(Timer(timeInterval: 0, repeats: false) { _ in
                MainActor.assumeIsolated { answer(.failure(failure)) }
            }, forMode: .common)
        }
        return flight
    }

    package func describe(_ address: String,
                         reply: @escaping @MainActor (Result<(model: MenuBarModel, enablement: [String: Enablement]),
                                                             MenuWireError>) -> Void) -> AnyObject {
        call({ () throws(MenuWireError) in try MenuClient.beginDescribe(address) }, reply)
    }

    package func validate(_ address: String,
                         reply: @escaping @MainActor (Result<(enablement: [String: Enablement],
                                                              states: [String: Command.State]),
                                                             MenuWireError>) -> Void) -> AnyObject {
        call({ () throws(MenuWireError) in try MenuClient.beginValidate(address) }, reply)
    }

    package func activate(_ address: String, verb: String,
                         reply: @escaping @MainActor (Result<CommandResult, MenuWireError>) -> Void) -> AnyObject {
        call({ () throws(MenuWireError) in try MenuClient.beginActivate(address, verb: verb) }, reply)
    }

    package func show(_ address: String, menu index: Int, _ shown: Bool) -> AnyObject? {
        call({ () throws(MenuWireError) in
            try MenuClient.beginMenu(address, index: index, willBeShown: shown)
        }, { _ in })
    }

    package func subscribe(_ address: String, ready: @escaping @MainActor () -> Void,
                          changed: @escaping @MainActor () -> Void) -> AnyObject {
        let flight = Flight()
        let begun: PendingReply<MenuSubscription>
        do throws(MenuWireError) { begun = try MenuClient.beginSubscribe(address) } catch {
            let answer = ready
            RunLoop.current.add(Timer(timeInterval: 0, repeats: false) { _ in
                MainActor.assumeIsolated { answer() }
            }, forMode: .common)
            return flight
        }
        follow(begun, in: flight) { [weak flight] result in
            guard let flight else { return }
            if case .success(let subscription) = result {
                flight.keep = subscription
                // The next watch replaces this one, which ends by itself.
                let fd = subscription.fd
                _ = fcntl(fd, F_SETFL, fcntl(fd, F_GETFL) | O_NONBLOCK)
                flight.watch = RunLoopWatch(fd) {
                    var heard = false, open = true
                    while open {
                        do throws(IPCError) {
                            var message = try IPC.receive(on: fd)
                            message.closeFDs()
                            heard = true
                        } catch {
                            if case .system(let e) = error, e.errno == EAGAIN || e.errno == EWOULDBLOCK { break }
                            // The application has gone: stop, or this would
                            // be readable for ever.
                            open = false
                        }
                    }
                    if heard { changed() }
                    return open
                }
            }
            ready()
        }
        return flight
    }
}
