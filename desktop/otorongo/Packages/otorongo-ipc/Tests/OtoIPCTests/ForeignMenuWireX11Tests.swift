// SPDX-License-Identifier: BSD-2-Clause
//
// The `x11` message (PHASE6 P6.0d): an X11 window, as the WindowServer names it to `dbus-bridge`.

import Testing
@testable @_spi(Otorongo) import OtoIPC

@Suite struct ForeignMenuWireX11Tests {
    private let w = ForeignMenuWire.X11Window(window: 21, x11: 0x0060_0003, pid: 4242, appID: "kcalc")

    @Test func anX11WindowSurvivesTheWireAndIsNotASet() throws {
        let m = try #require(ForeignMenuWire.message(x11: w))
        let back = try Msg.unpack(m.pack())
        #expect(ForeignMenuWire.x11Window(back) == w)
        #expect(ForeignMenuWire.properties(back) == nil && ForeignMenuWire.cleared(back) == nil)
        // Its address is the one a `set` for the same three values has.
        #expect(w.address == ForeignMenuWire.address(appID: "kcalc", pid: 4242, window: 21))
    }

    @Test func aProcessThatIsNobodyIsNotSaid() {
        for pid: Int32 in [0, 1, -1, Int32.min] {
            #expect(ForeignMenuWire.message(x11: .init(window: 1, x11: 1, pid: pid)) == nil)
        }
    }

    @Test func anAppIdPastTheLimitIsNotSaid() {
        let ok = String(repeating: "a", count: ForeignMenuWire.stringBytes)
        #expect(ForeignMenuWire.message(x11: .init(window: 1, x11: 1, pid: 9, appID: ok)) != nil)
        #expect(ForeignMenuWire.message(x11: .init(window: 1, x11: 1, pid: 9, appID: ok + "a")) == nil)
    }

    @Test func aMessageWithABadFieldIsNotAnX11Window() throws {
        let good = try #require(ForeignMenuWire.message(x11: w))
        var m = good; m.set("x11-window", UInt64(UInt32.max) + 1)
        #expect(ForeignMenuWire.x11Window(m) == nil)
        m = good; m.set("pid", UInt64(bitPattern: 1))
        #expect(ForeignMenuWire.x11Window(m) == nil)
        m = good; m.set("pid", UInt64(bitPattern: -5))
        #expect(ForeignMenuWire.x11Window(m) == nil)
        m = good; m.set("pid", UInt64(UInt32.max) + 7)
        #expect(ForeignMenuWire.x11Window(m) == nil)
        m = good; m.set("app-id", bytes: [0xFF, 0xFE])
        #expect(ForeignMenuWire.x11Window(m) == nil)
        m = good; m.set("app-id", bytes: [UInt8](repeating: 0x61, count: 256))
        #expect(ForeignMenuWire.x11Window(m) == nil)
        m = good; m.set("op", "set")
        #expect(ForeignMenuWire.x11Window(m) == nil)
        m = good; m.set("window", "twenty-one")
        #expect(ForeignMenuWire.x11Window(m) == nil)
        #expect(ForeignMenuWire.x11Window(Msg()) == nil)
    }
}
