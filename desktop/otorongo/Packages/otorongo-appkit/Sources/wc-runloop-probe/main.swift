// SPDX-License-Identifier: BSD-2-Clause
//
// The run-loop proof (PHASE3 P3.1): one Foundation main run loop serving a
// Wayland connection, a socket and timers together, on the main thread.
//
//   wc-runloop-probe SOCKET [--no-observer] [--verbose]
//
// It opens a window, waits until the window has been shown, then from
// timers (no Wayland event in hand):
//   - writes a byte into a socket pair whose other end is a main-queue read
//     source;
//   - asks the window to redraw (a timer-driven commit) and waits for that
//     frame to be shown;
//   - at a quiet moment, issues a raw `wl_display_sync` and does not flush,
//     to see what carries a request made outside an event handler.
// One line per finding, then `RESULT ok` when all arrived in time. Run by
// WaylandClientTests.

import Foundation
import CWaylandProtocols
/// SOCK_STREAM: an enum on glibc, a plain integer on FreeBSD.
#if os(Linux)
let streamSocketType = Int32(SOCK_STREAM.rawValue)
#else
let streamSocketType = SOCK_STREAM
#endif
@testable import WaylandClient

@MainActor
final class Run: WindowDelegate {
    let display: Display
    var window: Window!
    let startMs = Display.nowMs()
    var log: [String] = []
    var shownFrames = 0
    var framesBeforeRedraw: Int?
    var socketRead = false
    var syncSentMs: Int64?
    var syncAnsweredMs: Int64?
    var pair: [Int32] = [0, 0]
    var source: DispatchSourceRead?
    var syncListener = wl_callback_listener()

    init(display: Display) { self.display = display }

    func at() -> Int64 { Display.nowMs() - startMs }
    func note(_ s: String) { log.append("\(s)@\(at())") }

    // WindowDelegate
    nonisolated func render(_ window: Window, into buffer: PixelBuffer) {
        unsafe buffer.data.initializeMemory(as: UInt8.self, repeating: 0xC0, count: Int(buffer.stride) * Int(buffer.height))
    }
    nonisolated func windowDidConfigure(_ window: Window, change: ConfigureState.Change) {
        MainActor.assumeIsolated { note("configure") }
    }
    nonisolated func windowDidRenderFrame(_ window: Window) {
        MainActor.assumeIsolated { shownFrames += 1; note("shown") }
    }

    /// Run `body` after `seconds`. Not `Timer(timeInterval:repeats:block:)`:
    /// on swift-corelibs-foundation that one fires at once, ignoring the
    /// interval (found here; `Timer(fire:…)` and `scheduledTimer` are right).
    func after(_ seconds: Double, _ body: @escaping @MainActor () -> Void) {
        let b = body
        let t = Timer(fire: Date().addingTimeInterval(seconds), interval: 0, repeats: false) { _ in MainActor.assumeIsolated { b() } }
        RunLoop.main.add(t, forMode: .common)
    }

    func start() -> Bool {
        guard let w = Window(display: display, title: "probe", appID: "org.otorongo.probe",
                             width: 64, height: 48, delegate: self) else { return false }
        window = w
        guard unsafe socketpair(AF_UNIX, streamSocketType, 0, &pair) == 0 else { return false }
        let fd = pair[0]
        let src = DispatchSource.makeReadSource(fileDescriptor: fd, queue: .main)
        let me = self
        src.setEventHandler {
            var b: UInt8 = 0
            if unsafe read(fd, &b, 1) == 1 { MainActor.assumeIsolated { me.socketRead = true; me.note("socket") } }
        }
        src.resume()
        source = src
        after(0.02) { _ = unsafe write(self.pair[1], "x", 1); self.note("wrote") }
        return true
    }

    /// Once the first frame is shown: the timer-driven redraw.
    func redrawWhenShown() {
        guard framesBeforeRedraw == nil, shownFrames > 0, !window.framePending else { return }
        framesBeforeRedraw = shownFrames
        after(0.01) { self.note("redraw asked"); self.window.setNeedsDisplay() }
    }

    /// After the redraw was shown and things went quiet: the raw request.
    func syncWhenQuiet() {
        guard syncSentMs == nil, let before = framesBeforeRedraw, shownFrames > before, !window.framePending else { return }
        syncSentMs = -1
        after(0.05) {
            self.note("sync sent")
            self.syncSentMs = Display.nowMs()
            unsafe self.syncListener.done = { data, cb, _ in
                if let cb = unsafe cb { unsafe wl_callback_destroy(cb) }
                guard let data = unsafe data else { return }
                let me = unsafe Unmanaged<Run>.fromOpaque(data).takeUnretainedValue()
                MainActor.assumeIsolated { me.syncAnsweredMs = Display.nowMs(); me.note("sync answered") }
            }
            if let cb = unsafe wl_display_sync(self.display.display) {
                unsafe withUnsafeMutablePointer(to: &self.syncListener) { l in
                    _ = unsafe wl_proxy_add_listener(cb, UnsafeMutableRawPointer(l).assumingMemoryBound(to: (@convention(c) () -> Void)?.self),
                                              Unmanaged.passUnretained(self).toOpaque())
                }
            }
            // Deliberately no flush here.
        }
    }

    var done: Bool { socketRead && syncAnsweredMs != nil }
}

let args = CommandLine.arguments
guard args.count >= 2 else { print("usage: wc-runloop-probe SOCKET [--no-observer] [--verbose]"); exit(2) }
guard let display = Display(socket: args[1]) else { print("no compositor at \(args[1])"); exit(2) }
display.attachToMainRunLoop(useObserver: !args.contains("--no-observer"))
print("flush mechanism: \(display.flushMechanism)")

let ok: Bool = MainActor.assumeIsolated {
    let run = Run(display: display)
    guard run.start() else { print("could not start"); return false }
    let deadline = Date().addingTimeInterval(0.7)
    while Date() < deadline, !run.done {
        _ = RunLoop.main.run(mode: .default, before: Date().addingTimeInterval(0.005))
        run.redrawWhenShown()
        run.syncWhenQuiet()
    }
    let redrawShown = run.framesBeforeRedraw.map { run.shownFrames > $0 } ?? false
    print("configured and shown: \(run.shownFrames > 0)")
    print("socket read on the main loop: \(run.socketRead)")
    print("timer-driven commit shown: \(redrawShown)")
    if let s = run.syncSentMs, s > 0, let a = run.syncAnsweredMs {
        print("raw request without flush answered after \(a - s) ms")
    } else {
        print("raw request without flush answered: never")
    }
    if args.contains("--verbose") {
        print("log: \(run.log)")
        print("read wake-ups: \(display.readWakeups.map { $0 - run.startMs })")
    }
    withExtendedLifetime(run) {}
    return run.shownFrames > 0 && run.socketRead && redrawShown && run.syncAnsweredMs != nil
}
print(ok ? "RESULT ok" : "RESULT incomplete")
exit(ok ? 0 : 1)
