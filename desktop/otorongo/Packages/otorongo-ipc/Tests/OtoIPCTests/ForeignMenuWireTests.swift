// SPDX-License-Identifier: BSD-2-Clause
//
// What the WindowServer tells `dbus-bridge` (PHASE4 S6.2).

import Testing
@testable @_spi(Otorongo) import OtoIPC

@Suite struct ForeignMenuWireTests {
    private let full = ForeignMenuWire.Properties(
        window: 7, pid: 4242, appID: "org.example.Editor", uniqueName: ":1.3",
        appMenuPath: "/org/example/Editor/menus/appmenu", menuBarPath: "/org/example/Editor/menus/menubar",
        windowPath: "/org/example/Editor/window/1", applicationPath: "/org/example/Editor")

    @Test func aSetSurvivesTheWire() throws {
        let m = try #require(ForeignMenuWire.message(set: full))
        let back = try Msg.unpack(m.pack())
        #expect(ForeignMenuWire.properties(back) == full)
    }

    @Test func aDbusmenuSetSurvivesTheWireAndAGtkOneSaysNoKind() throws {
        let q = ForeignMenuWire.Properties(window: 8, pid: 99, appID: "kcalc", uniqueName: ":1.9",
                                           menuBarPath: "/MenuBar/1", kind: .dbusmenu)
        let m = try #require(ForeignMenuWire.message(set: q))
        let back = try Msg.unpack(m.pack())
        #expect(ForeignMenuWire.properties(back) == q)
        #expect(ForeignMenuWire.properties(back)?.kind == .dbusmenu)
        // A GTK `set` is what it was: no kind on the wire, and none read as GTK.
        let g = try #require(ForeignMenuWire.message(set: full))
        #expect(g.bytes("kind") == nil)
        #expect(ForeignMenuWire.properties(try Msg.unpack(g.pack()))?.kind == .gtk)
    }

    @Test func anUnknownOrBadKindIsRefused() throws {
        for bad: [UInt8] in [Array("qt".utf8), [], [0xFF], Array("dbusmenu\0".utf8), Array("GTK".utf8)] {
            var m = try #require(ForeignMenuWire.message(set: full))
            m.set("kind", bytes: bad)
            #expect(ForeignMenuWire.properties(m) == nil, "\(bad)")
        }
    }

    @Test func aClearNamesTheWindow() throws {
        let back = try Msg.unpack(ForeignMenuWire.message(clear: 9).pack())
        #expect(ForeignMenuWire.cleared(back) == 9)
        #expect(ForeignMenuWire.properties(back) == nil)
    }

    @Test func withoutAMenuBarOrAConnectionThereIsNothingToServe() {
        var p = full; p.menuBarPath = ""
        #expect(ForeignMenuWire.message(set: p) == nil)
        p = full; p.uniqueName = ""
        #expect(ForeignMenuWire.message(set: p) == nil)
    }

    @Test func anOverlongStringIsRefusedBothWays() throws {
        var p = full; p.windowPath = "/" + String(repeating: "a", count: 255)
        #expect(ForeignMenuWire.message(set: p) == nil)
        var m = try #require(ForeignMenuWire.message(set: full))
        m.set("window-path", bytes: [UInt8](repeating: 0x61, count: 256))
        #expect(ForeignMenuWire.properties(m) == nil)
    }

    @Test func aNonUTF8StringIsRefused() throws {
        var m = try #require(ForeignMenuWire.message(set: full))
        m.set("app-id", bytes: [0x61, 0xFF])
        #expect(ForeignMenuWire.properties(m) == nil)
    }

    @Test func theAddressIsAValidServiceNameWhateverTheApp() {
        for app in ["", "org.example.Editor", String(repeating: "x", count: 300), "A b/c\u{1F30A}", "..."] {
            let a = ForeignMenuWire.address(appID: app, pid: 2_147_483_647, window: UInt64.max)
            #expect(Bootstrap.isValid(a), "\(a)")
            #expect(a.hasPrefix(MenuWire.servicePrefix))
        }
    }

    @Test func onlyTheBridgesNamesHaveTheAddressShape() {
        for app in ["", "org.example.Editor", String(repeating: "x", count: 300), "A b/c\u{1F30A}", "foo_w3"] {
            let a = ForeignMenuWire.address(appID: app, pid: 77, window: 12)
            #expect(ForeignMenuWire.isAddress(a), "\(a)")
        }
        // An application's own MenuWire name never has it, whatever the app.
        for app in ["org.example.Editor", "foo_w3", "foo-w3", "x_w1"] {
            #expect(!ForeignMenuWire.isAddress(MenuWire.serviceName(app: app, pid: 77)))
        }
        for name in ["menus._w1.2", "menus.a_w.2", "menus.a_x1.2", "menus.a_w1", "menus.A_w1.2",
                     "other.a_w1.2", "menus.a_w1x.2", "menus.a_w1.02", "menus.a_b_w1.2"] {
            #expect(!ForeignMenuWire.isAddress(name), "\(name)")
        }
    }

    @Test func twoWindowsOfOneProgramHaveTwoAddresses() {
        #expect(ForeignMenuWire.address(appID: "a", pid: 5, window: 1) != ForeignMenuWire.address(appID: "a", pid: 5, window: 2))
    }
}
