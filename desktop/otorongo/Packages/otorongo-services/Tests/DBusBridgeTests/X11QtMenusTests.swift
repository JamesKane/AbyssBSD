// SPDX-License-Identifier: BSD-2-Clause
//
// A Qt application under XWayland (PHASE6 P6.0d): no KDE integration, so no
// surface is ever named. It registers its dbusmenu with
// `com.canonical.AppMenu.Registrar` by its X11 window id, and the WindowServer
// says (`x11`) which of its windows has which X11 id and whose it claims to
// be. The bridge pairs the two, and serves the pair like any dbusmenu window,
// from canned dbusmenu replies. The pairing needs the registering connection
// to be that very process, so an X window id, which every X client can learn,
// never lends one application's menus to another's window.

import Testing
import DBusWire
@_spi(Otorongo) @testable import DBusBridgeCore
@_spi(Otorongo) import OtoIPC

#if canImport(Glibc)
import Glibc
#endif

struct X11QtBridgeTests {
    private let target = "com.canonical.AppMenu.Registrar"

    private struct Setup {
        let rig: Rig
        let registrar: AppMenuRegistrar
    }

    private func make() throws -> Setup {
        let rig = try Rig()
        let registrar = AppMenuRegistrar(uniqueName: { [server = rig.server] in server.uniqueName(of: $0) })
        #expect(rig.server.register(registrar))
        rig.bridge.registrar = registrar
        return Setup(rig: rig, registrar: registrar)
    }

    private func qt(_ s: Setup, pid: Int32 = getpid()) throws -> FakeQt {
        let q = try FakeQt(s.rig.server, pid: pid)
        q.connect { s.rig.settle() }
        q.calculator()
        return q
    }

    private func register(_ a: FakeApp, xid: UInt32, path: String = FakeQt.path) {
        let s = a.nextSerial()
        a.send(Message(type: .methodCall, serial: s, path: "/com/canonical/AppMenu/Registrar", interface: target,
                       member: "RegisterWindow", destination: target, body: [.uint32(xid), .objectPath(ascii(path))]))
    }

    private func unregister(_ a: FakeApp, xid: UInt32) {
        let s = a.nextSerial()
        a.send(Message(type: .methodCall, serial: s, path: "/com/canonical/AppMenu/Registrar", interface: target,
                       member: "UnregisterWindow", destination: target, body: [.uint32(xid)]))
    }

    private func window(_ number: UInt64 = 21, xid: UInt32 = 0x0060_0003, pid: Int32 = getpid(),
                        appID: String = "kcalc") -> ForeignMenuWire.X11Window {
        ForeignMenuWire.X11Window(window: number, x11: xid, pid: pid, appID: appID)
    }

    private func tell(_ s: Setup, _ w: ForeignMenuWire.X11Window) throws {
        s.rig.bridge.handle(try #require(ForeignMenuWire.message(x11: w)))
    }

    @Test func aRegistrationAndItsWindowMakeMenusFromCannedDbusmenuReplies() throws {
        let s = try make()
        let q = try qt(s)
        register(q, xid: 0x0060_0003)
        s.rig.settle(q)
        #expect(s.rig.recorder.published.isEmpty, "a registration alone names no window")
        let w = window()
        try tell(s, w)
        s.rig.settle(q)
        let p = try #require(s.rig.recorder.published[w.address])
        let model = p.menuModel
        #expect(model.menus.map(\.title) == ["kcalc", "File", "Edit", "Settings"])
        #expect(q.log.first == "GetLayout 0 -1")
        #expect(p.menuValidate(try #require(model.command("file.new"))) == .enabled)
        #expect(p.menuPerform(try #require(model.command("settings.science-mode")), arguments: [:]) == .ok(nil))
        s.rig.settle(q)
        #expect(q.log.last == "Event 31 clicked")
        #expect(s.rig.bridge.windowCount == 1)
    }

    @Test func theOrderOfTheTwoHalvesDoesNotMatter() throws {
        let s = try make()
        let q = try qt(s)
        let w = window()
        try tell(s, w)
        s.rig.settle(q)
        #expect(s.rig.recorder.published.isEmpty, "a window nobody registered for has no menus")
        register(q, xid: 0x0060_0003)
        s.rig.settle(q)
        #expect(s.rig.recorder.published[w.address]?.menuModel.menus.count == 4)
    }

    @Test func aRegistrationIsNeverLentToAnotherProcessesWindow() throws {
        let s = try make()
        // The window claims process 4242; the connection that registered its id is ours.
        let q = try qt(s)
        register(q, xid: 0x0060_0003)
        s.rig.settle(q)
        try tell(s, window(pid: 4242))
        s.rig.settle(q)
        #expect(s.rig.recorder.published.isEmpty && s.rig.bridge.windowCount == 0)
        // And the other way: the genuine process's window with someone else's registration of its id.
        let other = try qt(s, pid: 4242)
        register(other, xid: 0x0060_0003)
        s.rig.settle(q, other)
        // Both registered the same X id; the window claiming 4242 pairs with 4242's connection only.
        let p = try #require(s.rig.recorder.published[window(pid: 4242).address])
        #expect(p.menuModel.menus.count == 4)
        #expect(s.rig.bridge.windowCount == 1)
        // The registration whose process is not the window's stays unserved.
        #expect(s.rig.recorder.published[window(pid: getpid()).address] == nil)
    }

    @Test func anIdNobodyRegisteredHasNoMenus() throws {
        let s = try make()
        let q = try qt(s)
        register(q, xid: 7)
        s.rig.settle(q)
        try tell(s, window(xid: 8))
        s.rig.settle(q)
        #expect(s.rig.bridge.windowCount == 0)
    }

    @Test func menusEndWithTheWindowTheRegistrationOrTheConnection() throws {
        // The window clears.
        do {
            let s = try make()
            let q = try qt(s)
            register(q, xid: 5); s.rig.settle(q)
            let w = window(xid: 5)
            try tell(s, w); s.rig.settle(q)
            #expect(s.rig.recorder.published[w.address] != nil)
            s.rig.bridge.handle(ForeignMenuWire.message(clear: w.window))
            s.rig.settle(q)
            #expect(s.rig.recorder.published.isEmpty && s.rig.bridge.windowCount == 0)
            // And it is not paired again by a later registration change.
            register(q, xid: 5); s.rig.settle(q)
            #expect(s.rig.bridge.windowCount == 0)
        }
        // The application unregisters.
        do {
            let s = try make()
            let q = try qt(s)
            register(q, xid: 5); s.rig.settle(q)
            let w = window(xid: 5)
            try tell(s, w); s.rig.settle(q)
            unregister(q, xid: 5); s.rig.settle(q)
            #expect(s.rig.recorder.published.isEmpty && s.rig.bridge.windowCount == 0)
            // Registering again brings the menus back.
            register(q, xid: 5); s.rig.settle(q)
            #expect(s.rig.recorder.published[w.address] != nil)
        }
        // The application goes.
        do {
            let s = try make()
            let q = try qt(s)
            register(q, xid: 5); s.rig.settle(q)
            let w = window(xid: 5)
            try tell(s, w); s.rig.settle(q)
            q.hangUp()
            s.rig.settleUntilHungUp { s.rig.bridge.windowCount == 0 }
            #expect(s.rig.recorder.published[w.address] == nil && s.rig.bridge.windowCount == 0)
        }
    }

    @Test func aMovedRegistrationMovesTheMenus() throws {
        let s = try make()
        let q = try qt(s)
        register(q, xid: 5); s.rig.settle(q)
        let w = window(xid: 5)
        try tell(s, w); s.rig.settle(q)
        // The same id registered at another path (Qt rebuilds its menu bar): read again from there.
        q.log.removeAll()
        register(q, xid: 5, path: "/MenuBar/2"); s.rig.settle(q)
        #expect(s.rig.bridge.windowCount == 1)
        #expect(s.rig.recorder.published[w.address] != nil)
    }

    @Test func twoQtApplicationsAreEachGivenTheirOwn() throws {
        let s = try make()
        let a = try qt(s, pid: 4001), b = try qt(s, pid: 4002)
        register(a, xid: 100); register(b, xid: 200)
        s.rig.settle(a, b)
        let wa = window(31, xid: 100, pid: 4001, appID: "kcalc"), wb = window(32, xid: 200, pid: 4002, appID: "krita")
        try tell(s, wa); try tell(s, wb)
        s.rig.settle(a, b)
        #expect(s.rig.bridge.windowCount == 2)
        #expect(s.rig.recorder.published[wa.address] != nil && s.rig.recorder.published[wb.address] != nil)
        #expect(wa.address != wb.address)
        // Choosing in one reaches that application alone.
        let p = try #require(s.rig.recorder.published[wb.address])
        _ = p.menuPerform(try #require(p.menuModel.command("file.new")), arguments: [:])
        s.rig.settle(a, b)
        #expect(b.log.last?.hasPrefix("Event") == true && a.log.filter { $0.hasPrefix("Event") }.isEmpty)
    }

    @Test func windowsToLookForAreBounded() throws {
        let s = try make()
        for n in 0..<(DBusBridge.maxWindows + 10) {
            s.rig.bridge.handle(try #require(ForeignMenuWire.message(x11: window(UInt64(n), xid: UInt32(n)))))
        }
        // Nothing registered: nothing served, and the bridge is alive and answering.
        #expect(s.rig.bridge.windowCount == 0)
        s.rig.settle()
    }
}
