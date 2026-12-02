// SPDX-License-Identifier: BSD-2-Clause
//
// The parts of WaylandClient that need no compositor: the keymap, key
// repeat, the configure sequence and the scale arithmetic.

import Foundation
import Testing
@testable import WaylandClient

// evdev key codes (linux/input-event-codes.h values, as wl_keyboard sends).
private let KEY_A: UInt32 = 30
private let KEY_ENTER: UInt32 = 28
private let KEY_LEFTSHIFT: UInt32 = 42
private let KEY_LEFTMETA: UInt32 = 125
private let KEY_LEFTALT: UInt32 = 56
private let KEY_CAPSLOCK: UInt32 = 58

@Suite struct KeyboardTests {
    private func us() throws -> KeyboardState {
        let k = try #require(KeyboardState())
        try #require(k.loadKeymap(layout: "us"), "xkeyboard-config data is missing")
        return k
    }

    @Test func aLetterGivesItsTextAndKeysym() throws {
        let k = try us()
        let e = try #require(k.event(evdev: KEY_A, pressed: true))
        #expect(e.text == "a" && e.unmodifiedText == "a")
        #expect(e.keysym == 0x61 && e.keycode == KEY_A && e.modifiers.isEmpty)
    }

    @Test func shiftChangesTheTextButNotTheUnmodifiedText() throws {
        let k = try us()
        k.updateKey(evdev: KEY_LEFTSHIFT, pressed: true)
        let e = try #require(k.event(evdev: KEY_A, pressed: true))
        #expect(e.text == "A" && e.unmodifiedText == "a" && e.modifiers == .shift)
    }

    @Test func theLogoKeyIsCommandAndAltIsOption() throws {
        let k = try us()
        k.updateKey(evdev: KEY_LEFTMETA, pressed: true)
        #expect(k.currentModifiers() == .command)
        k.updateKey(evdev: KEY_LEFTMETA, pressed: false)
        k.updateKey(evdev: KEY_LEFTALT, pressed: true)
        #expect(k.currentModifiers() == .option)
    }

    @Test func returnHasAKeysymButNoText() throws {
        let k = try us()
        let e = try #require(k.event(evdev: KEY_ENTER, pressed: true))
        #expect(e.keysym == KeySym.enter && e.text.isEmpty)
    }

    @Test func lettersRepeatAndModifiersDoNot() throws {
        let k = try us()
        #expect(k.keyRepeats(evdev: KEY_A))
        #expect(!k.keyRepeats(evdev: KEY_LEFTSHIFT))
    }

    @Test func aKeymapIsReadUpToItsTerminator() throws {
        let k = try #require(KeyboardState())
        #expect(!k.loadKeymap(text: Array("not a keymap".utf8)))
        #expect(!k.hasKeymap)
    }
}

@Suite struct RepeatScheduleTests {
    @Test func theHeldKeyRepeatsAfterTheDelayThenAtTheRate() {
        var r = RepeatSchedule(rate: 25, delayMs: 600)
        r.press(30, repeats: true, nowMs: 1000)
        #expect(r.timeoutMs(nowMs: 1000) == 600)
        #expect(r.due(nowMs: 1599) == 0)
        #expect(r.due(nowMs: 1600) == 1)
        #expect(r.timeoutMs(nowMs: 1600) == 40)
        #expect(r.due(nowMs: 1640) == 1)
    }

    @Test func afterAStallThereIsNoBurst() {
        var r = RepeatSchedule(rate: 25, delayMs: 100)
        r.press(30, repeats: true, nowMs: 0)
        #expect(r.due(nowMs: 5000) == 1)
        #expect(r.due(nowMs: 5000) == 0)
        #expect(r.timeoutMs(nowMs: 5000) == 40)
    }

    @Test func onlyTheLastKeyRepeatsAndOnlyItsReleaseStopsIt() {
        var r = RepeatSchedule(rate: 25, delayMs: 100)
        r.press(30, repeats: true, nowMs: 0)
        r.press(31, repeats: true, nowMs: 10)
        r.release(30)
        #expect(r.held?.keycode == 31)
        r.release(31)
        #expect(r.held == nil)
    }

    @Test func modifiersAndARateOfZeroDoNotRepeat() {
        var r = RepeatSchedule(rate: 25, delayMs: 100)
        r.press(42, repeats: false, nowMs: 0)
        #expect(r.held == nil)
        var off = RepeatSchedule(rate: 0, delayMs: 100)
        off.press(30, repeats: true, nowMs: 0)
        #expect(off.held == nil)
    }
}

@Suite struct ConfigureStateTests {
    @Test func theFirstConfigureAppliesSizeAndStatesTogether() {
        var c = ConfigureState(width: 400, height: 300)
        c.toplevel(width: 0, height: 0, states: [.activated])
        let ch = c.apply()
        #expect(ch.first && ch.size && ch.states)
        #expect(c.width == 400 && c.height == 300 && c.states == [.activated] && c.configured)
    }

    @Test func nothingTakesEffectUntilTheSurfaceConfigure() {
        var c = ConfigureState(width: 400, height: 300)
        _ = c.apply()
        c.toplevel(width: 800, height: 600, states: [.maximized, .activated])
        #expect(c.width == 400 && !c.states.contains(.maximized))
        let ch = c.apply()
        #expect(ch.size && ch.states && !ch.first)
        #expect(c.width == 800 && c.states.contains(.maximized))
    }

    @Test func aSizeLeftToTheClientStaysWithinTheBounds() {
        var c = ConfigureState(width: 2000, height: 1500)
        c.bounds(width: 1024, height: 742)
        c.toplevel(width: 0, height: 0, states: [])
        _ = c.apply()
        #expect(c.width == 1024 && c.height == 742)
    }

    @Test func maximizedIgnoresTheBounds() {
        var c = ConfigureState(width: 400, height: 300)
        c.bounds(width: 1024, height: 742)
        c.toplevel(width: 1280, height: 778, states: [.maximized])
        _ = c.apply()
        #expect(c.width == 1280 && c.height == 778)
    }

    @Test func suspensionIsReportedApartFromTheOtherStates() {
        var c = ConfigureState(width: 100, height: 100)
        c.toplevel(width: 0, height: 0, states: [.activated])
        _ = c.apply()
        c.toplevel(width: 0, height: 0, states: [.activated, .suspended])
        let ch = c.apply()
        #expect(ch.suspension && !ch.states && !ch.size)
    }

    @Test func xdgStateValuesMapToStates() {
        #expect(ToplevelStates(xdgStates: [1, 4, 9, 5]) == [.maximized, .activated, .suspended])
    }
}

@Suite struct SurfaceScaleTests {
    @Test func fractionalScaleRoundsPixelsHalfUp() {
        var s = SurfaceScale(fractional: true)
        #expect(s.pixels(101) == 101)
        s.preferred120(180)                     // 1.5
        #expect(s.scale == 1.5 && s.pixels(101) == 152 && s.bufferScale == 1)
    }

    @Test func integerScaleSetsTheBufferScale() {
        var s = SurfaceScale(fractional: false)
        let changed = s.integer(2)
        #expect(changed)
        #expect(s.bufferScale == 2 && s.pixels(100) == 200)
        let again = s.integer(2)
        #expect(!again, "no change, no redraw")
    }

    @Test func anIntegerScaleIsIgnoredWhenScalingIsFractional() {
        var s = SurfaceScale(fractional: true)
        let ignored = s.integer(2)
        #expect(!ignored)
        #expect(s.scale == 1)
    }
}

@Suite struct ShellListingTests {
    private func application(_ app: UInt32) -> ShellApplication {
        ShellApplication(app: app, appID: "a\(app)", processID: 0, isHidden: false, windows: [])
    }

    @Test func windowsJoinTheirApplicationAndDoneEndsOneAnswer() {
        var listing = ShellListing()
        var answers: [[UInt32]] = []
        listing.ask { list in answers.append(list.map { $0.app * 10 + UInt32($0.windows.count) }) }
        listing.ask { list in answers.append(list.map(\.app)) }
        listing.add(application(1))
        listing.add(ShellWindow(id: 5, title: "w", isMinimized: false), of: 1)
        listing.add(ShellWindow(id: 6, title: "x", isMinimized: true), of: 1)
        // A window of an application that wasn't named is dropped.
        listing.add(ShellWindow(id: 7, title: "y", isMinimized: false), of: 9)
        listing.add(application(2))
        if let (answer, list) = listing.done() { answer(list) }
        if let (answer, list) = listing.done() { answer(list) }
        #expect(answers == [[12, 20], []])
        #expect(listing.done() == nil, "nobody left to answer")
    }

    /// A pushed listing takes nothing from an answer being waited for.
    @Test func aPushedListingAnswersNoOne() {
        var listing = ShellListing()
        var answers = 0
        listing.ask { _ in answers += 1 }
        listing.add(application(1))
        #expect(listing.pushed().map(\.app) == [1])
        #expect(listing.pushed().isEmpty && answers == 0)
        listing.add(application(2))
        if let (answer, list) = listing.done() { answer(list); #expect(list.map(\.app) == [2]) }
        #expect(answers == 1)
    }
}

/// The pipes a selection travels through, with another application at the
/// far end that may stall, flood or leave.
@Suite struct ClipboardPipeTests {
    private func pipes() -> (read: Int32, write: Int32) {
        var fds: [Int32] = [0, 0]
        #expect(pipe(&fds) == 0)
        return (fds[0], fds[1])
    }

    @Test func aReadTakesAllToTheEndAndNoMoreThanTheLimit() {
        let text = [UInt8](repeating: 7, count: 100_000)
        var p = pipes()
        Clipboard.send(text, to: p.write, timeoutMs: 400)
        #expect(Clipboard.readToEnd(p.read, timeoutMs: 400, limit: 1 << 20) == text, "more than a pipe holds")
        close(p.read)
        p = pipes()
        Clipboard.send(text, to: p.write, timeoutMs: 400)
        #expect(Clipboard.readToEnd(p.read, timeoutMs: 400, limit: 50_000) == nil)
        close(p.read)
    }

    @Test func aSilentOwnerIsGivenUpOn() {
        let p = pipes()
        defer { close(p.read); close(p.write) }
        _ = [UInt8]([1, 2, 3]).withUnsafeBytes { write(p.write, $0.baseAddress, $0.count) }
        #expect(Clipboard.readToEnd(p.read, timeoutMs: 20, limit: 1024) == nil, "not the part that came")
    }

    /// One that sends a byte often enough never to look silent still has an
    /// end put to it.
    @Test func aTricklingOwnerIsGivenUpOn() {
        let p = pipes()
        let stopped = DispatchSemaphore(value: 0)
        let reading = Flag()
        Thread.detachNewThread {
            var byte: UInt8 = 1
            while reading.set { _ = write(p.write, &byte, 1); usleep(5_000) }
            stopped.signal()
        }
        let began = Date()
        #expect(Clipboard.readToEnd(p.read, timeoutMs: 100, limit: 1 << 20, withinMs: 50) == nil)
        #expect(Date().timeIntervalSince(began) < 0.4)
        reading.set = false
        #expect(stopped.wait(timeout: .now() + 0.5) == .success)
        close(p.read); close(p.write)
    }

    private final class Flag: @unchecked Sendable { var set = true }

    /// A reader that leaves raises SIGPIPE in the writer, which must not end
    /// the program; and the caller never waits.
    @Test func aReaderThatHasGoneEndsOnlyTheWrite() {
        let p = pipes()
        close(p.read)
        let finished = DispatchSemaphore(value: 0)
        Clipboard.send([UInt8](repeating: 1, count: 200_000), to: p.write, timeoutMs: 400) { finished.signal() }
        #expect(finished.wait(timeout: .now() + 0.3) == .success, "ended by the broken pipe, not the timeout")
    }
}



@Suite struct VersionTests {
    @Test func aGlobalIsBoundAtTheLowerOfWhatIsOfferedAndWhatIsHandled() {
        #expect(Display.versionToBind("otorongo_shell_v1", offered: 99) == 3)
        #expect(Display.versionToBind("otorongo_shell_v1", offered: 2) == 2)
        #expect(Display.versionToBind("wl_seat", offered: 9) == 5)
        // What isn't in the table is bound at the first version.
        #expect(Display.versionToBind("zzz_unknown_v1", offered: 7) == 1)
        // Every cap is at least 1, so nothing is bound at none.
        #expect(Display.versionCaps.values.allSatisfy { $0 >= 1 })
    }
}
