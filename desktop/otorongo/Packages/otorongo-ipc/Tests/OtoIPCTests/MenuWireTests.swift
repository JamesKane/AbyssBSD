// SPDX-License-Identifier: BSD-2-Clause
//
// MenuWire and the bootstrap client's fallback (no bootstrapd running).
// The MenuWire tests are imported from ADE (AbyssBSD
// desktop/Tests/MenuModelTests/MenuWireTests.swift, 381a0bc4), relicensed
// BSD-2-Clause by the owner; changes: names are per-process names checked in
// through Bootstrap, pack() throws, and a stalled subscriber is tested.
// XCTest, because these set OTO_RUNTIME_DIR, which is the whole process's.

import Testing
import XCTest
@_spi(Otorongo) @testable import OtoIPC
@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

/// A provider with one of everything the wire has to carry.
private final class FakeApp: MenuProvider {
    var performed: [(String, [String: String])] = []
    var pasteEnabled = false

    let menuModel = MenuBarModel(appName: "Fake", menus: [
        Menu("Fake", [
            .command(Command("app.about", "About Fake", summary: "Say what this is.")),
        ]),
        Menu("File", [
            .command(Command("file.open", "Open", key: .cmd("o"),
                             alternateKeys: [.cmd(.down)], summary: "Open it.")),
            .separator,
            .submenu(Menu("Recent", [
                .submenu(Menu("Older", [
                    .command(Command("file.oldest", "Oldest", key: .cmd("9", [.shift, .option]),
                                     summary: "Three deep.")),
                ])),
            ])),
            .command(Command("file.go", "Go…",
                             arguments: [Argument("path", .path, "Where."),
                                         Argument("times", .integer, "How often.")],
                             summary: "Go somewhere.")),
        ]),
        Menu("Edit", [
            .command(Command("edit.paste", "Paste", key: .cmd("v"), summary: "Paste.")),
        ]),
        Menu("Empty", []),
    ])

    func menuValidate(_ c: Command) -> Enablement {
        c.verb == "edit.paste" && !pasteEnabled ? .disabled("the clipboard is empty") : .enabled
    }

    func menuPerform(_ c: Command, arguments: [String: String]) -> CommandResult {
        performed.append((c.verb, arguments))
        return c.verb == "file.go" ? .ok(arguments["path"]) : .ok(nil)
    }
}

final class MenuWireTests: XCTestCase {
    private func roundTrip(_ m: Msg) throws -> Msg { try Msg.unpack(m.pack()) }
    private var me: Int32 { getpid() }

    func testWritesRoundTrips() throws {
        let model = MenuBarModel(appName: "W", menus: [Menu("File", [
            .command(Command("file.save", "Save", summary: "Save.", writes: true)),
            .command(Command("file.close", "Close", summary: "Close.")),
        ])])
        let d = try MenuWire.decodeDescribe(roundTrip(MenuWire.describeReply(model, enablement: { _ in .enabled })))
        XCTAssertEqual(d.model.commands.map(\.writes), [true, false])
        XCTAssertEqual(d.model, model)
    }

    func testDescribeRoundTripsTheWholeTree() throws {
        let app = FakeApp()
        let d = try MenuWire.decodeDescribe(roundTrip(MenuWire.describeReply(app.menuModel,
                                                                             enablement: app.menuValidate)))
        XCTAssertEqual(d.model, app.menuModel,
                       "menus, separators, a submenu three deep, an empty menu, keys, arguments")
        XCTAssertEqual(d.enablement["edit.paste"], .disabled("the clipboard is empty"))
        XCTAssertEqual(d.enablement["file.oldest"], .enabled)
    }

    func testValidateCarriesEveryCommand() throws {
        let app = FakeApp()
        app.pasteEnabled = true
        let v = try MenuWire.decodeValidate(roundTrip(
            MenuWire.validateReply(app.menuModel, enablement: app.menuValidate)))
        XCTAssertEqual(Set(v.keys), Set(app.menuModel.commands.map(\.verb)))
        XCTAssertEqual(v["edit.paste"], .enabled)
    }

    func testEveryKeyNameRoundTrips() {
        let keys: [KeyEquivalent.Key] = [.character("a"), .character("["), .character("é"), .backspace,
                                         .forwardDelete, .up, .down, .left, .right, .enter, .escape, .tab]
        for k in keys { XCTAssertEqual(MenuWire.key(named: MenuWire.keyName(k)), k) }
        XCTAssertNil(MenuWire.key(named: "char:ab"))
        XCTAssertNil(MenuWire.key(named: "char:"))
        XCTAssertNil(MenuWire.key(named: "hyper"))
    }

    func testServiceNamesArePerProcessNames() {
        XCTAssertEqual(MenuWire.serviceName(app: "com.example.Converter", pid: 4242),
                       "menus.com.example.converter.4242")
        XCTAssertEqual(MenuWire.serviceName(app: "Text Edit!", pid: 7), "menus.text-edit-.7")
        XCTAssertEqual(Bootstrap.owningPid(MenuWire.serviceName(app: "Fake", pid: 77)), 77)
    }

    func testServicePrefixSlugsLikeServiceName() {
        let id = "com.Example.Converter"
        let name = MenuWire.serviceName(app: id, pid: 4242)
        XCTAssertTrue(name.hasPrefix(MenuWire.servicePrefix(app: id)))
        XCTAssertEqual(MenuWire.servicePrefix(app: id), "menus.com.example.converter.")
    }

    func testArgumentsAreCheckedAgainstTheirDeclaredTypes() {
        let go = FakeApp().menuModel.command("file.go")!
        XCTAssertNil(MenuService.check(go, ["path": "/tmp", "times": "2"]))
        XCTAssertEqual(MenuService.check(go, ["path": "/tmp"]), "file.go needs times (integer): How often.")
        XCTAssertEqual(MenuService.check(go, ["path": "tmp", "times": "2"]), "path must be an absolute path, not tmp")
        XCTAssertEqual(MenuService.check(go, ["path": "/tmp", "times": "two"]), "times must be an integer, not two")
        XCTAssertEqual(MenuService.check(go, ["path": "/tmp", "times": "2", "tims": "3"]),
                       "file.go takes no argument tims")
    }

    func testActivateIsRefusedWithAReasonAndNeverReachesTheApp() throws {
        let dir = try scratchRuntimeDir()
        defer { unsetenv("OTO_RUNTIME_DIR"); _ = rmdirTree(dir) }
        let app = FakeApp()
        let service = try MenuService(name: MenuWire.serviceName(app: "Fake", pid: me), provider: app)
        func run(_ verb: String, _ args: [String: String] = [:]) throws -> CommandResult {
            try MenuWire.decodeResult(roundTrip(service.handle(
                roundTrip(MenuWire.activateRequest(verb: verb, arguments: args)))))
        }
        XCTAssertEqual(try run("edit.paste"), .refused("the clipboard is empty"))
        XCTAssertEqual(try run("file.nope"), .refused("Fake has no verb file.nope"))
        XCTAssertEqual(try run("file.go", ["path": "/tmp"]), .refused("file.go needs times (integer): How often."))
        XCTAssertTrue(app.performed.isEmpty, "a refused command never reaches perform")
        XCTAssertEqual(try run("file.go", ["path": "/tmp", "times": "1"]), .ok("/tmp"))
        XCTAssertEqual(app.performed.map(\.0), ["file.go"])
    }

    func testAnUnknownMethodIsAnErrorNotAResult() throws {
        let dir = try scratchRuntimeDir()
        defer { unsetenv("OTO_RUNTIME_DIR"); _ = rmdirTree(dir) }
        let service = try MenuService(name: MenuWire.serviceName(app: "Fake", pid: me), provider: FakeApp())
        var m = Msg(); m.set("method", "dance")
        let reply = service.handle(m)
        XCTAssertEqual(reply.bool("ok"), false)
        XCTAssertThrowsError(try MenuWire.decodeResult(reply))
    }

    // MARK: a real socket, without bootstrapd

    func testDescribeActivateAndSubscribeOverTheFallbackSocket() throws {
        let dir = try scratchRuntimeDir()
        defer { unsetenv("OTO_RUNTIME_DIR"); _ = rmdirTree(dir) }
        XCTAssertFalse(Bootstrap.isRunning())
        let app = FakeApp()
        let name = MenuWire.serviceName(app: "Fake", pid: me)
        let service = try MenuService(name: name, provider: app)

        // One thread, taking turns: the connection waits until the service is
        // told its descriptor is readable, as the run loop would.
        func exchange(_ request: Msg) throws -> Msg {
            let c = try Bootstrap.lookUp(name)
            try IPC.send(request, on: c.raw)
            service.serviceReadable()
            return try IPC.receive(on: c.raw)
        }
        var describe = Msg(); describe.set("method", "describe")
        XCTAssertEqual(try MenuWire.decodeDescribe(exchange(describe)).model.appName, "Fake")
        XCTAssertEqual(try MenuWire.decodeResult(exchange(
            MenuWire.activateRequest(verb: "file.open", arguments: [:]))), .ok(nil))

        // Subscribe, then change: the push arrives on the held connection.
        let sub = try Bootstrap.lookUp(name)
        var s = Msg(); s.set("method", "subscribe")
        try IPC.send(s, on: sub.raw)
        service.serviceReadable()
        XCTAssertEqual(try IPC.receive(on: sub.raw).bool("ok"), true)
        XCTAssertEqual(service.subscriberCount, 1)
        service.changed()
        XCTAssertEqual(try IPC.receive(on: sub.raw).string("method"), "changed")

        // A subscriber that has gone is dropped the next time there is news.
        _ = consume sub
        service.changed()
        service.changed()
        XCTAssertEqual(service.subscriberCount, 0)
    }

    /// A subscriber that never reads fills its socket; the service must go
    /// on answering, never wait for it.
    func testAStalledSubscriberDoesNotBlockTheService() throws {
        let dir = try scratchRuntimeDir()
        defer { unsetenv("OTO_RUNTIME_DIR"); _ = rmdirTree(dir) }
        let name = MenuWire.serviceName(app: "Fake", pid: me)
        let app = FakeApp()
        let service = try MenuService(name: name, provider: app)
        let stalled = try Bootstrap.lookUp(name)
        var s = Msg(); s.set("method", "subscribe")
        try IPC.send(s, on: stalled.raw)
        service.serviceReadable()
        _ = try IPC.receive(on: stalled.raw)
        let start = monotonic()
        for _ in 0..<5000 { service.changed() }   // far more than a socket buffer holds
        XCTAssertLessThan(monotonic() - start, 0.5, "changed() never waits for a reader")
        XCTAssertEqual(service.subscriberCount, 1, "a slow subscriber is kept, not dropped")
        var validate = Msg(); validate.set("method", "validate")
        let c = try Bootstrap.lookUp(name)
        try IPC.send(validate, on: c.raw)
        service.serviceReadable()
        XCTAssertNoThrow(try MenuWire.decodeValidate(IPC.receive(on: c.raw)))
        withExtendedLifetime(app) {}
        _ = consume stalled
    }

    func testResolveFindsAnApplicationByName() throws {
        let dir = try scratchRuntimeDir()
        defer { unsetenv("OTO_RUNTIME_DIR"); _ = rmdirTree(dir) }
        XCTAssertThrowsError(try MenuClient.resolve("converter")) { e in
            XCTAssertEqual(e as? MenuWireError, .noSuchApplication("converter"))
        }
        let one = try MenuService(name: MenuWire.serviceName(app: "com.example.Converter", pid: me),
                                  provider: FakeApp())
        let full = "menus.com.example.converter.\(me)"
        XCTAssertEqual(try MenuClient.resolve("converter"), full, "by the bundle id's last part")
        XCTAssertEqual(try MenuClient.resolve("com.example.converter"), full)
        XCTAssertEqual(try MenuClient.resolve(full), full)

        // A socket left by a crash is not an application.
        try leaveStaleSocket("menus.com.example.converter.1")
        XCTAssertEqual(try MenuClient.resolve("converter"), full)
        withExtendedLifetime(one) {}
    }

    // MARK: the bootstrap client on its own

    func testNamesAreCheckedAsBytes() {
        XCTAssertTrue(Bootstrap.isValid("com.otorongo.pbs"))
        XCTAssertTrue(Bootstrap.isValid("menus.com.example.converter.4242"))
        for bad in ["", ".x", "x.", "a..b", "a/b", "a b", "é", String(repeating: "a", count: 65)] {
            XCTAssertFalse(Bootstrap.isValid(bad), bad)
        }
        XCTAssertEqual(Bootstrap.owningPid("menus.app.4242"), 4242)
        XCTAssertNil(Bootstrap.owningPid("com.otorongo.pbs"), "a system name")
        XCTAssertNil(Bootstrap.owningPid("menus.app.042"), "no leading zero")
        XCTAssertNil(Bootstrap.owningPid("4242"), "a pid alone is not a name")
    }

    func testWithoutBootstrapdAServiceSeesItsClientsOwnCredentials() throws {
        let dir = try scratchRuntimeDir()
        defer { unsetenv("OTO_RUNTIME_DIR"); _ = rmdirTree(dir) }
        let r = try Bootstrap.checkIn("com.otorongo.test")
        XCTAssertFalse(r.viaBootstrap)
        XCTAssertNil(try r.accept(), "nobody has connected")
        let c = try Bootstrap.lookUp("com.otorongo.test")
        let a = try XCTUnwrap(try r.accept())
        defer { close(a.fd) }
        XCTAssertEqual(a.credentials.pid, getpid())
        XCTAssertEqual(a.credentials.uid, geteuid())
        XCTAssertEqual(Bootstrap.list(prefix: "com.otorongo."), ["com.otorongo.test"])
        r.invalidate()
        XCTAssertEqual(Bootstrap.list(prefix: "com.otorongo."), [], "the name went with the registration")
        withExtendedLifetime(c) {}
    }

    func testAGrantIsTakenOnceAndNotInherited() throws {
        let (a, b) = try IPC.socketPair()
        defer { close(b) }
        setenv(Bootstrap.grantVariable, String(a), 1)
        guard let fd = Bootstrap.takeGrant() else { return XCTFail("no grant taken") }
        XCTAssertEqual(fd.raw, a)
        XCTAssertNil(getenv(Bootstrap.grantVariable), "nothing this process starts inherits it")
        XCTAssertEqual(fcntl(a, F_GETFD) & FD_CLOEXEC, FD_CLOEXEC)
        setenv(Bootstrap.grantVariable, "3x", 1)
        let refused = Bootstrap.takeGrant() == nil
        XCTAssertTrue(refused, "not a number")
    }

    // MARK: helpers

    private func monotonic() -> Double {
        var ts = timespec()
        clock_gettime(CLOCK_MONOTONIC, &ts)
        return Double(ts.tv_sec) + Double(ts.tv_nsec) / 1e9
    }

    /// What a crashed service leaves: a socket file bound and never listened on.
    private func leaveStaleSocket(_ service: String) throws {
        let path = IPC.socketPath(service)
        #if os(Linux)
        let fd = socket(AF_UNIX, Int32(SOCK_SEQPACKET.rawValue), 0)
        #else
        let fd = socket(AF_UNIX, SOCK_SEQPACKET, 0)
        #endif
        defer { close(fd) }
        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        withUnsafeMutableBytes(of: &addr.sun_path) { raw in
            let b = Array(path.utf8)
            raw.copyBytes(from: b)
            raw[b.count] = 0
        }
        let rc = withUnsafePointer(to: &addr) { p in
            p.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
        }
        XCTAssertEqual(rc, 0, "bind \(path)")
    }

    private func scratchRuntimeDir() throws -> String {
        var template = Array("\(scratchBase)/oto-mw-XXXXXX".utf8CString)
        guard let dir = template.withUnsafeMutableBufferPointer({ mkdtemp($0.baseAddress!).map { String(cString: $0) } })
        else { throw IPCError.system(.last("mkdtemp")) }
        setenv("OTO_RUNTIME_DIR", dir, 1)
        return dir
    }

    private func rmdirTree(_ path: String) -> Bool {
        if let d = opendir(path) {
            while let e = readdir(d) {
                let name = withUnsafeBytes(of: e.pointee.d_name) { raw -> String in
                    String(cString: raw.baseAddress!.assumingMemoryBound(to: CChar.self))
                }
                if name == "." || name == ".." { continue }
                unlink(path + "/" + name)
            }
            closedir(d)
        }
        return rmdir(path) == 0
    }
}

/// The requests that are of the application, not of its menus.
@Suite struct ApplicationRequestWireTests {
    private final class Quitter: MenuProvider {
        var asked: [String] = []
        var menuModel: MenuBarModel { MenuBarModel(appName: "Q", menus: []) }
        func menuValidate(_ command: Command) -> Enablement { .enabled }
        func menuPerform(_ command: Command, arguments: [String: String]) -> CommandResult { .ok(nil) }
        func applicationQuit() -> CommandResult { asked.append("quit"); return .ok(nil) }
    }

    @Test func quitAndReopenReachTheApplicationAndNotItsMenus() throws {
        let app = Quitter()
        let service = MenuService(unregistered: app)
        func ask(_ method: String) throws -> CommandResult {
            try MenuWire.decodeResult(service.handle(MenuClient.request(method)))
        }
        #expect(try ask("quit") == .ok(nil))
        // One that doesn't take a request says so.
        #expect(try ask("reopen") == .refused("this application takes no reopen request"))
        #expect(app.asked == ["quit"])
    }

    @Test func aMenusShowingReachesTheApplicationForMenusItHas() throws {
        final class Shown: MenuProvider {
            var said: [String] = []
            var menuModel: MenuBarModel { MenuBarModel(appName: "S", menus: [Menu("File", [])]) }
            func menuValidate(_ command: Command) -> Enablement { .enabled }
            func menuPerform(_ command: Command, arguments: [String: String]) -> CommandResult { .ok(nil) }
            func menu(_ index: Int, willBeShown shown: Bool) { said.append("\(index) \(shown)") }
        }
        let app = Shown()
        let service = MenuService(unregistered: app)
        for (index, shown) in [(0, true), (0, false)] {
            #expect(try MenuWire.decodeResult(service.handle(MenuClient.menuRequest(index, shown: shown))) == .ok(nil))
        }
        #expect(throws: MenuWireError.self) {
            try MenuWire.decodeResult(service.handle(MenuClient.menuRequest(1, shown: true)))
        }
        #expect(app.said == ["0 true", "0 false"])
    }

    @Test func anItemsImageTravelsWithItAndALargeOneIsRefused() throws {
        func sent(_ side: Int, scale: Int) throws -> Command {
            let image = MenuExtraImage(width: side, height: side, scale: scale,
                                       pixels: [UInt8](repeating: 9, count: side * side * 4))
            let command = Command("v", "T", summary: "", image: image)
            return try MenuWire.decodeCommand(MenuWire.encode(command, enablement: nil))
        }
        #expect(try sent(32, scale: 2).image?.pixels.count == 32 * 32 * 4)
        #expect(throws: IPCError.self) { try sent(33, scale: 2) }
        #expect(throws: IPCError.self) { try sent(17, scale: 1) }
    }

    /// An application with no menus still describes itself.
    @Test func anApplicationWithNoMenusDescribesItself() throws {
        let app = Quitter()
        let service = MenuService(unregistered: app)
        let said = try MenuWire.decodeDescribe(service.handle(MenuClient.request("describe")))
        #expect(said.model.appName == "Q" && said.model.menus.isEmpty)
    }
}

