// SPDX-License-Identifier: BSD-2-Clause
//
// The modal loop (PHASE4 S5, for NSAlert), from Apple's public pages for
// `runModal(for:)`, `stopModal()`, `stopModal(withCode:)`, `abortModal()`,
// `modalWindow` and `NSApplication.ModalResponse`.
//
// `runModal(for:)` shows the window, makes it key and turns the loop until
// something stops it; while it turns, the pointer and the keys reach only
// that window (and a panel that `worksWhenModal`).
//
// **Not there:** modal sessions (`beginModalSession`), and the page's
// "does not perform any tasks (such as firing timers) that are not
// associated with the modal run loop": every timer goes on firing here.
//
// **Unverified:** the raw values of the responses (the pages give none; see
// `CAppKit.h`).

import CoreFoundation
import Foundation

/// The result of a modal loop or sheet: Jaguar's integers, Apple's modern
/// names.
public struct NSModalResponse: RawRepresentable, Hashable, Sendable {
    public let rawValue: Int
    public init(rawValue: Int) { self.rawValue = rawValue }
    public init(_ rawValue: Int) { self.rawValue = rawValue }

    public static let OK = NSModalResponse(rawValue: 1)
    public static let cancel = NSModalResponse(rawValue: 0)
    public static let stop = NSModalResponse(rawValue: -1000)
    public static let abort = NSModalResponse(rawValue: -1001)
    public static let `continue` = NSModalResponse(rawValue: -1002)
    public static let alertFirstButtonReturn = NSModalResponse(rawValue: 1000)
    public static let alertSecondButtonReturn = NSModalResponse(rawValue: 1001)
    public static let alertThirdButtonReturn = NSModalResponse(rawValue: 1002)
}

/// One modal loop under way.
@MainActor
final class _ModalRun {
    let window: NSWindow
    var response: NSModalResponse?
    /// Stops the wait in progress; see `NSApplication.stop(_:)`.
    var waking: Timer?
    init(window: NSWindow) { self.window = window }
}

extension NSApplication {
    /// The window of the modal loop under way, or nil.
    public var modalWindow: NSWindow? { _modalRuns.last?.window }

    func _isRelease(_ type: NSEvent.EventType) -> Bool {
        type == .leftMouseUp || type == .rightMouseUp || type == .otherMouseUp
    }

    func _isInput(_ type: NSEvent.EventType) -> Bool {
        switch type {
        case .leftMouseDown, .leftMouseUp, .rightMouseDown, .rightMouseUp, .otherMouseDown, .otherMouseUp,
             .leftMouseDragged, .rightMouseDragged, .otherMouseDragged, .mouseMoved, .scrollWheel,
             .keyDown, .keyUp, .flagsChanged:
            return true
        default:
            return false
        }
    }

    /// Show `window`, make it key and run until it is stopped; the response
    /// is what `stopModal(withCode:)` was given, `.stop` or `.abort`.
    @discardableResult
    public func runModal(for window: NSWindow) -> NSApplication.ModalResponse {
        let run = _ModalRun(window: window)
        _modalRuns.append(run)
        // A hidden application shows what it asks, or the loop would swallow
        // the input of windows no one can see.
        if isHidden { unhide(nil) }
        window.makeKeyAndOrderFront(nil)
        // A window closed under the loop ends it: nothing else could. The
        // pages say nothing of it; `abort` is this port's choice.
        let closing = NotificationCenter.default.addObserver(
            forName: NSWindow.willCloseNotification, object: window, queue: nil) { [weak self, weak run] _ in
            MainActor.assumeIsolated { if let self, let run { self._end(run, .abort) } }
        }
        defer {
            NotificationCenter.default.removeObserver(closing)
            run.waking?.invalidate()
            _modalRuns.removeAll { $0 === run }
            window.orderOut(nil)
        }
        while run.response == nil {
            _turnLoop(before: .distantFuture)
        }
        return run.response ?? .abort
    }

    public func stopModal() { stopModal(withCode: .stop) }

    public func stopModal(withCode returnCode: NSApplication.ModalResponse) { _end(returnCode) }

    public func abortModal() { _end(.abort) }

    private func _end(_ response: NSApplication.ModalResponse) {
        guard let run = _modalRuns.last else { return }
        _end(run, response)
    }

    private func _end(_ run: _ModalRun, _ response: NSApplication.ModalResponse) {
        guard run.response == nil else { return }
        run.response = response
        guard run.waking == nil else { return }
        // As `stop(_:)`: a timer firing doesn't end Foundation's wait, so
        // one that stops the wait it fires in, until the loop has returned.
        let timer = Timer(fire: Date(), interval: 0.01, repeats: true) { _ in
            CFRunLoopStop(CFRunLoopGetCurrent())
        }
        RunLoop.current.add(timer, forMode: .common)
        run.waking = timer
    }
}
