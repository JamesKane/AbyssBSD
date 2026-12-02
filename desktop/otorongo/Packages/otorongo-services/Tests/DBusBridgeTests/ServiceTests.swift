// SPDX-License-Identifier: BSD-2-Clause
//
// The seam for names the bridge answers itself (PHASE4 S7): what an
// application sees, and what a service may not do.

import Testing
import DBusWire
#if canImport(Glibc)
import Glibc
#endif
@_spi(Otorongo) @testable import DBusBridgeCore

private final class Echo: BusService {
    let names = [ascii("org.example.Desktop")]
    var calls: [(String, ConnectionID)] = []
    var held: [(ServiceReply) -> Void] = []
    var closedIDs: [ConnectionID] = []
    var hold = false

    func handle(_ call: Message, from: ConnectionID, respond: @escaping (ServiceReply) -> Void) {
        let member = String(decoding: call.member ?? [], as: UTF8.self)
        calls.append((member, from))
        if hold { held.append(respond); return }
        if member == "Fail" { return respond(.error("org.example.Error.Nope", "no")) }
        respond(.reply(call.body))
        respond(.reply([]))   // a second answer is ignored
    }

    func closed(_ id: ConnectionID) { closedIDs.append(id) }
}

struct ServiceTests {
    @Test func theApplicationSeesTheNameOwnedByTheBridge() throws {
        let rig = try Rig()
        let echo = Echo()
        #expect(rig.server.register(echo))
        let a = try rig.app()
        let owner = a.callDriver("GetNameOwner", [.string(ascii("org.example.Desktop"))])
        let has = a.callDriver("NameHasOwner", [.string(ascii("org.example.Desktop"))])
        let names = a.callDriver("ListNames")
        let take = a.callDriver("RequestName", [.string(ascii("org.example.Desktop")), .uint32(0)])
        let pid = a.callDriver("GetConnectionUnixProcessID", [.string(ascii("org.example.Desktop"))])
        rig.settle()
        #expect(a.reply(to: owner)?.body == [.string(DBusServer.bridgeName)])
        #expect(a.reply(to: has)?.body == [.boolean(true)])
        guard case .array(_, let list)? = a.reply(to: names)?.body.first else {
            Issue.record("no list")
            return
        }
        #expect(list.contains(.string(ascii("org.example.Desktop"))))
        #expect(a.reply(to: take)?.body == [.uint32(3)], "the name is the desktop's: exists")
        #expect(a.reply(to: pid)?.body == [.uint32(UInt32(bitPattern: getpid()))])
    }

    @Test func aCallIsAnsweredOnceFromTheBridge() throws {
        let rig = try Rig()
        let echo = Echo()
        rig.server.register(echo)
        let a = try rig.app()
        let s = a.nextSerial()
        a.send(Message(type: .methodCall, serial: s, path: "/o", interface: "org.example.I", member: "Say",
                       destination: "org.example.Desktop", body: [.string(ascii("hi"))]))
        let f = a.nextSerial()
        a.send(Message(type: .methodCall, serial: f, path: "/o", interface: "org.example.I", member: "Fail",
                       destination: "org.example.Desktop"))
        let q = a.nextSerial()
        a.send(Message(type: .methodCall, serial: q, flags: .noReplyExpected, path: "/o", member: "Quiet",
                       destination: "org.example.Desktop"))
        rig.settle()
        let said = a.reply(to: s)
        #expect(said?.body == [.string(ascii("hi"))])
        #expect(said?.sender == DBusServer.bridgeName)
        #expect(a.reply(to: f)?.errorName == ascii("org.example.Error.Nope"))
        #expect(a.reply(to: q) == nil)
        #expect(echo.calls.map(\.0) == ["Say", "Fail", "Quiet"])
    }

    @Test func aLateAnswerGoesToTheCallerAndNoneToAClosedConnection() throws {
        let rig = try Rig()
        let echo = Echo()
        echo.hold = true
        rig.server.register(echo)
        let a = try rig.app()
        let b = try rig.app()
        let sa = a.nextSerial(), sb = b.nextSerial()
        a.send(Message(type: .methodCall, serial: sa, path: "/o", member: "Slow", destination: "org.example.Desktop"))
        b.send(Message(type: .methodCall, serial: sb, path: "/o", member: "Slow", destination: "org.example.Desktop"))
        rig.settle()
        #expect(a.reply(to: sa) == nil, "nothing is said before the service answers")
        b.hangUp()
        rig.settleUntilHungUp { echo.closedIDs.count == 1 }
        for r in echo.held { r(.reply([.string(ascii("late"))])) }
        rig.settle()
        #expect(a.reply(to: sa)?.body == [.string(ascii("late"))])
        #expect(echo.closedIDs.count == 1, "the service is told which connection ended")
        #expect(rig.server.connectionCount == 1)
    }

    @Test func aNameCanBeServedOnlyOnce() throws {
        let rig = try Rig()
        #expect(rig.server.register(Echo()))
        #expect(!rig.server.register(Echo()))
    }
}
