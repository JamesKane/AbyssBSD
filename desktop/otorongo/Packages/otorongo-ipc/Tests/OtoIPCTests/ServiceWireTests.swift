// SPDX-License-Identifier: BSD-2-Clause
//
// Services on the wire (PHASE5 T6): the request and reply a provider is
// asked over, the list `lsd` gives, and a request served over a socket pair.

import Testing
@testable @_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform
#if canImport(Glibc)
import Glibc
#endif

private final class Provider: MenuProvider {
    let menuModel = MenuBarModel(appName: "P", menus: [])
    var seen: ServiceWire.Request?
    func menuValidate(_ c: Command) -> Enablement { .enabled }
    func menuPerform(_ c: Command, arguments: [String: String]) -> CommandResult { .ok(nil) }
    func applicationService(_ request: ServiceWire.Request) -> ServiceWire.Result {
        seen = request
        guard request.message == "shout" else { return .refused("no such message") }
        return .done(request.items.map { .init(type: $0.type, data: Array(String(decoding: $0.data, as: UTF8.self).uppercased().utf8)) })
    }
}

@Suite struct ServiceWireTests {
    @Test func aRequestComesBackAsItWasSent() throws {
        let r = ServiceWire.Request(message: "newWindow", userData: "u",
                                    items: [.init(type: "public.utf8-plain-text", data: [0, 255, 10, 65])])
        #expect(try ServiceWire.decodeRequest(ServiceWire.encode(r)) == r)
    }

    @Test func whatIsNotARequestIsRefused() throws {
        #expect(throws: IPCError.self) { try ServiceWire.encode(.init(message: "")) }
        #expect(throws: IPCError.self) { try ServiceWire.decodeRequest(Msg()) }
        let big = [ServiceWire.Item(type: "t", data: [UInt8](repeating: 1, count: ServiceWire.maxItemBytes + 1))]
        #expect(throws: IPCError.self) { try ServiceWire.encode(.init(message: "m", items: big)) }
        let many = (0...ServiceWire.maxItems).map { ServiceWire.Item(type: "t\($0)", data: []) }
        #expect(throws: IPCError.self) { try ServiceWire.encode(.init(message: "m", items: many)) }
    }

    @Test func aReplyComesBack() throws {
        for r: ServiceWire.Result in [.done([.init(type: "t", data: [1, 2])]), .done([]), .refused("why")] {
            #expect(try ServiceWire.decodeReply(ServiceWire.reply(r)) == r)
        }
        #expect(throws: IPCError.self) { try ServiceWire.decodeReply(Msg()) }
    }

    @Test func aProviderIsAskedOverItsMenuService() throws {
        let p = Provider()
        let service = MenuService(unregistered: p)
        func ask(_ r: ServiceWire.Request) throws -> ServiceWire.Result {
            let (mine, theirs) = try IPC.socketPair()
            defer { close(mine) }
            Bootstrap.applyTimeouts(mine, seconds: 0.2)
            try IPC.send(ServiceWire.encode(r), on: mine)
            service.serve(theirs)
            return try ServiceWire.decodeReply(MenuClient.receiveReply(on: mine))
        }
        #expect(try ask(.init(message: "shout", items: [.init(type: "s", data: Array("hi".utf8))]))
                == .done([.init(type: "s", data: Array("HI".utf8))]))
        #expect(try ask(.init(message: "other")) == .refused("no such message"))
        #expect(p.seen?.message == "other")
    }

    @Test func anApplicationWithoutServicesRefuses() throws {
        final class Plain: MenuProvider {
            let menuModel = MenuBarModel(appName: "P", menus: [])
            func menuValidate(_ c: Command) -> Enablement { .enabled }
            func menuPerform(_ c: Command, arguments: [String: String]) -> CommandResult { .ok(nil) }
        }
        let plain = Plain()
        let reply = MenuService(unregistered: plain).handle(try ServiceWire.encode(.init(message: "x")))
        withExtendedLifetime(plain) {}
        #expect(try ServiceWire.decodeReply(reply) == .refused("this application provides no services"))
    }

    @Test func theServiceListPagesAndComesBack() throws {
        let all = (0..<300).map {
            LaunchWire.Service(application: "a.b", title: "Do \($0)", message: "m\($0)", sendTypes: ["x", "y"],
                               returnTypes: ["z"], keyEquivalent: "k", userData: "d", timeout: 5)
        }
        var got = 0, offset = 0
        while true {
            let reply = try LaunchWire.serviceList(all, from: offset)
            var n = 0
            while reply.bytes("svc\(n)") != nil { n += 1 }
            got += n; offset += n
            if reply.bool("more") != true { break }
            #expect(n > 0)
        }
        #expect(got == 300)
        #expect(try LaunchWire.decodeRequest(LaunchWire.encode(.services(offset: 4))) == .services(offset: 4))
    }
}
