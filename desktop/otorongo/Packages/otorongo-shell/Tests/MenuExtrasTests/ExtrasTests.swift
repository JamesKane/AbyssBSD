// SPDX-License-Identifier: BSD-2-Clause
//
// The clock and volume helpers (PHASE4 S2.6), the volume with a stand-in
// for the mixer, and the loop that serves one to the bar.

import Testing
import Dispatch
import Synchronization
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform
@testable import MenuExtras
#if canImport(Glibc)
import Glibc
#endif

private final class FakeFeed: VolumeFeed, Sendable {
    private let state: Mutex<(volume: Int?, set: [Int])>
    init(_ volume: Int?) { state = Mutex((volume, [])) }
    func volume() -> Int? { state.withLock { $0.volume } }
    func setVolume(_ v: Int) { state.withLock { $0.volume = v; $0.set.append(v) } }
    var sets: [Int] { state.withLock { $0.set } }
}

@Suite struct ClockExtraTests {
    @Test func theTimeIsSaidAsTheReferenceSaysIt() {
        #expect(ClockExtra.title(weekday: 3, hour: 16, minute: 10) == "Wed 4:10 PM")
        #expect(ClockExtra.title(weekday: 0, hour: 0, minute: 5) == "Sun 12:05 AM")
        #expect(ClockExtra.title(weekday: 6, hour: 12, minute: 0) == "Sat 12:00 PM")
        #expect(ClockExtra.date(weekday: 1, month: 10, day: 30, year: 2026) == "Monday, November 30, 2026")
    }

    @Test func itWaitsForTheNextMinute() {
        var clock = ClockExtra(now: { 120 + 59.5 })
        #expect(abs(clock.secondsUntilChange() - 0.51) < 0.001)
        let item = clock.item()
        #expect(item.order == ClockExtra.order && item.image == nil && !item.title.isEmpty)
        #expect(item.menu.commands.allSatisfy { item.enablement[$0.verb]?.isEnabled == false })
        #expect(throws: Never.self) { try MenuExtraWire.item(item) }
    }
}

@Suite struct VolumeExtraTests {
    @Test func theSpeakerHasAWaveForEachThird() {
        #expect([0, 1, 33, 34, 66, 67, 100].map(VolumeExtra<FakeFeed>.waves) == [0, 1, 1, 2, 2, 3, 3])
    }

    @Test func itDrawsTheSpeakerAndChecksTheNearestStep() throws {
        let feed = FakeFeed(70)
        var extra = VolumeExtra(feed: feed)
        let item = extra.item()
        let image = try #require(item.image), highlighted = try #require(item.highlightedImage)
        #expect(image.width == 22 && image.height == 18 && image.pixels.contains { $0 != 0 })
        #expect(highlighted.pixels != image.pixels)
        #expect(item.menu.commands.filter { $0.state == .on }.map(\.title) == ["High"])
        extra.choose("volume.0")
        let muted = extra.item()
        #expect(feed.sets == [0] && muted.image != image)
        #expect(muted.menu.commands.filter { $0.state == .on }.map(\.title) == ["Mute"])
        extra.choose("nonsense")
        #expect(feed.sets == [0])
        // A mixer that stops answering leaves the last volume shown.
        #expect(throws: Never.self) { try MenuExtraWire.item(muted) }
    }

    /// Over a socket as the bar holds it: the item arrives, a choice is acted
    /// on and the new item follows, and closing ends the helper's loop.
    @Test func theLoopSendsActsAndEndsWithTheBar() throws {
        let pair = try IPC.socketPair()
        let feed = FakeFeed(100)
        let ended = DispatchSemaphore(value: 0)
        let helper = pair.1
        DispatchQueue.global().async {
            var extra = VolumeExtra(feed: feed)
            _ = try? runExtra(&extra, on: helper)
            close(helper)
            ended.signal()
        }
        // An upper bound only: a debug build on a slow core takes longer than half a second to draw the first item.
        Bootstrap.applyTimeouts(pair.0, seconds: 10)
        var first = try IPC.receive(on: pair.0)
        first.closeFDs()
        #expect(try MenuExtraWire.decodeItem(first).menu.commands.first?.state == .on)
        try IPC.send(MenuExtraWire.choose("volume.25"), on: pair.0)
        var second = try IPC.receive(on: pair.0)
        second.closeFDs()
        #expect(try MenuExtraWire.decodeItem(second).menu.commands[3].state == .on)
        #expect(feed.sets == [25])
        close(pair.0)
        #expect(ended.wait(timeout: .now() + 10) == .success)
    }
}
