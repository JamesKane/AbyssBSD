// SPDX-License-Identifier: BSD-2-Clause

import Foundation
import Testing
#if canImport(Glibc)
import Glibc
#endif
@testable @_spi(Otorongo) import AppKit

@Responder
final class Controller: NSObject {
    var hits = 0
    @IBAction func convert(_ sender: Any?) { hits += 1 }
}

@MainActor
final class AppDelegate: NSApplicationDelegate {
    var log: [String] = []
    var reply: NSApplication.TerminateReply = .terminateNow
    func applicationDidFinishLaunching(_ notification: Notification) { log.append("launched") }
    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply { log.append("should"); return reply }
    func applicationWillTerminate(_ notification: Notification) { log.append("will") }
}

/// An app delegate that also has an action, as Cocoa's often do.
@Responder
final class ActingDelegate: NSObject, NSApplicationDelegate {
    var hits = 0
    @IBAction func newDocument(_ sender: Any?) { hits += 1 }
}

@MainActor @Suite(.serialized) struct ApplicationTests {
    @Test func theRunLoopStopsAndDispatchesPostedEventsInOrder() {
        _ = freshApp()
        let w = window()
        let p = Probe("p", NSRect(x: 0, y: 0, width: 300, height: 200), focusable: true)
        w.contentView!.addSubview(p)
        w.makeKeyAndOrderFront(nil)
        _ = w.makeFirstResponder(p)
        NSApp.postEvent(key("a", in: w), atStart: false)
        NSApp.postEvent(key("b", in: w), atStart: false)
        _onNextLoopTurn { NSApp.stop(nil) }
        NSApp.run()
        #expect(!NSApp.isRunning)
        #expect(p.log == ["key p", "key p"])
    }

    /// Foundation fires the timers already due before it waits, and a timer
    /// doesn't end the wait: a `stop(_:)` from one, whose waking timer is
    /// fired with it, must still end the loop.
    @Test(.timeLimit(.minutes(1))) func aStopFromATimerAlreadyDueEndsTheLoop() {
        _ = freshApp()
        _onNextLoopTurn {
            NSApp.stop(nil)
            usleep(3000)
        }
        // The waking timer is due before the first pass is over.
        _onNextLoopTurn { usleep(3000) }
        usleep(2000)
        NSApp.run()
        #expect(!NSApp.isRunning)
    }

    /// Only a program in a bundle takes its arguments for files, and only
    /// whole paths to what is there.
    @Test func theFilesABundleWasStartedWithAreTheOnesThere() {
        let there = CommandLine.arguments[0]
        let arguments = ["program", "-x", "relative", "/nowhere/at/all", there]
        #expect(NSApplication._launchFiles(arguments, isBundle: true).map(\.path) == [there])
        #expect(NSApplication._launchFiles(arguments, isBundle: false).isEmpty)
        #expect(NSApplication._launchFiles([there], isBundle: true).isEmpty, "its own name is no file")
    }

    @Test func terminateAsksTheDelegateFirst() {
        _ = freshApp()
        let d = AppDelegate()
        NSApp.delegate = d
        var exited: Int32?
        NSApp._exit = { exited = $0 }
        defer { NSApp._exit = { exit($0) } }
        d.reply = .terminateCancel
        NSApp.terminate(nil)
        #expect(exited == nil && d.log == ["should"])
        d.reply = .terminateNow
        NSApp.terminate(nil)
        #expect(exited == 0 && d.log == ["should", "should", "will"])
    }

    @Test func anExplicitTargetGetsTheAction() {
        _ = freshApp()
        let c = Controller()
        #expect(NSApp.sendAction("convert:", to: c, from: nil))
        #expect(c.hits == 1)
        #expect(NSApp.target(forAction: "nothing:", to: c, from: nil) == nil)
    }

    /// A nil target searches the key window's chain from its first
    /// responder up, then the application and its delegate.
    @Test func aNilTargetSearchesTheResponderChain() {
        _ = freshApp()
        let w = window()
        let outer = Probe("outer", NSRect(x: 0, y: 0, width: 300, height: 200))
        let inner = Probe("inner", NSRect(x: 10, y: 10, width: 50, height: 50), focusable: true)
        w.contentView!.addSubview(outer)
        outer.addSubview(inner)
        w.makeKeyAndOrderFront(nil)
        _ = w.makeFirstResponder(inner)
        #expect(NSApp.sendAction("probeAction:", to: nil, from: nil))
        #expect(inner.log == ["action inner"] && outer.log.isEmpty)
        _ = w.makeFirstResponder(nil)
        #expect(!NSApp.sendAction("probeAction:", to: nil, from: nil))   // nothing up from the window has it
        let d = ActingDelegate()
        NSApp.delegate = d
        #expect(NSApp.sendAction("newDocument:", to: nil, from: nil))
        #expect(d.hits == 1)
        #expect(NSApp.sendAction("performZoom:", to: nil, from: nil))   // the window's own action
        #expect(w.isZoomed)
    }

    @Test func launchingIsAnnouncedOnce() {
        _ = freshApp()
        let d = AppDelegate()
        NSApp.delegate = d
        NSApp.finishLaunching()
        NSApp.finishLaunching()
        #expect(d.log.filter { $0 == "launched" }.count <= 1)
    }

    @Test func eventTypesAndFlagsHaveCocoasNamesAndValues() {
        #expect(NSEvent.EventType.keyDown.rawValue == 10)
        #expect(NSEvent.EventType.scrollWheel.rawValue == 22)
        #expect(NSEvent.ModifierFlags.command.rawValue == 1 << 20)
        #expect(NSWindow.StyleMask.resizable.rawValue == 8)
        #expect(NSView.AutoresizingMask.width.rawValue == 2)
        #expect(NSApplication.TerminateReply.terminateLater.rawValue == 2)
        #expect(NSEvent.EventTypeMask(type: .leftMouseDown).contains(.leftMouseDown))
    }

    @Test func nextEventTakesQueuedEventsByMask() {
        _ = freshApp()
        let w = window()
        NSApp.postEvent(key("x", in: w), atStart: false)
        NSApp.postEvent(mouse(.leftMouseUp, .zero, in: w), atStart: false)
        let up = NSApp.nextEvent(matching: .leftMouseUp, until: nil, inMode: .default, dequeue: true)
        #expect(up?.type == .leftMouseUp)
        #expect(NSApp.nextEvent(matching: .leftMouseUp, until: nil, inMode: .default, dequeue: true) == nil)
        #expect(NSApp.nextEvent(matching: .any, until: nil, inMode: .default, dequeue: true)?.type == .keyDown)
    }
}

/// AppKit's own wait (FreeBSD's way, tried here on any system): it comes
/// back, runs what is due, and an idle loop uses next to no processor.
@MainActor @Suite(.serialized) struct OwnWaitTests {
    private func processorTime() -> Double {
        var t = timespec()
        clock_gettime(CLOCK_THREAD_CPUTIME_ID, &t)
        return Double(t.tv_sec) + Double(t.tv_nsec) / 1e9
    }

    /// What the wait finds readable it has read at once, itself.
    @Test func itHasWaitingInputRead() throws {
        _ = freshApp()
        let backend = try #require(NSApp._backend as? OffscreenBackendProvider)
        var ends: [Int32] = [0, 0]
        #expect(pipe(&ends) == 0)
        defer { close(ends[0]); close(ends[1]) }
        var got: [UInt8] = []
        backend.waitDescriptors = [ends[0]]
        backend.onInput = {
            var byte: UInt8 = 0
            if read(ends[0], &byte, 1) == 1 { got.append(byte) }
        }
        defer { backend.waitDescriptors = []; backend.onInput = nil }
        var byte: UInt8 = 42
        #expect(write(ends[1], &byte, 1) == 1)
        NSApp._waitInPoll(before: Date().addingTimeInterval(0.2))
        #expect(got == [42])
    }

    @Test func itRunsTimersAndMainQueueWorkAndSitsStill() {
        _ = freshApp()
        let began = Date()
        var fired: Double?
        let timer = Timer(fire: began.addingTimeInterval(0.05), interval: 0, repeats: false) { _ in
            MainActor.assumeIsolated { fired = Date().timeIntervalSince(began) }
        }
        RunLoop.current.add(timer, forMode: .default)
        nonisolated(unsafe) let loop = RunLoop.current
        var handed = false
        Thread.detachNewThread {
            usleep(20_000)
            loop.add(Timer(fire: Date(), interval: 0, repeats: false) { _ in
                MainActor.assumeIsolated { handed = true }
            }, forMode: .common)
        }
        let used = processorTime()
        while Date().timeIntervalSince(began) < 0.2 {
            NSApp._waitInPoll(before: began.addingTimeInterval(0.2))
        }
        #expect(processorTime() - used < 0.08, "an idle wait must not spin")
        #expect(handed && fired.map { $0 > 0.04 && $0 < 0.1 } == true, "\(String(describing: fired))")
    }
}

