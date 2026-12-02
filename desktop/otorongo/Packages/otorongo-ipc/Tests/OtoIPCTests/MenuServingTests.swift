// SPDX-License-Identifier: BSD-2-Clause
//
// MenuWire under strain (PHASE4 S1.4): menus bigger than a record, checked
// and mixed items, peers that stall or lie, and the client call that does not
// block its caller. Everything runs over socket pairs, so nothing here needs
// a service name.

import Testing
@testable @_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform
#if canImport(Glibc)
import Glibc
#endif

private func now() -> Double {
    var ts = timespec()
    clock_gettime(CLOCK_MONOTONIC, &ts)
    return Double(ts.tv_sec) + Double(ts.tv_nsec) / 1e9
}

private func readableNow(_ fd: Int32, ms: Int32) -> Bool {
    var p = pollfd(fd: fd, events: Int16(POLLIN), revents: 0)
    return poll(&p, 1, ms) == 1
}

/// `count` commands in one flat menu, every tenth one disabled.
private final class BigApp: MenuProvider {
    let menuModel: MenuBarModel
    init(_ count: Int) {
        menuModel = MenuBarModel(appName: "Big", menus: [Menu("Window", (0..<count).map { i in
            .command(Command("window.\(i)", "Untitled document number \(i)", summary: "Bring it forward.",
                             state: i == 1 ? .on : i == 2 ? .mixed : .off))
        })])
    }
    func menuValidate(_ c: Command) -> Enablement {
        c.verb.utf8.last == UInt8(ascii: "0") ? .disabled("that window is not available now") : .enabled
    }
    func menuPerform(_ c: Command, arguments: [String: String]) -> CommandResult { .ok(nil) }
}

/// One request served over a socket pair: what the client reads back.
private func exchange(_ service: MenuService, _ method: String) throws -> Msg {
    let (mine, theirs) = try IPC.socketPair()
    defer { close(mine) }
    Bootstrap.applyTimeouts(mine, seconds: 0.2)
    var request = Msg(); request.set("method", method)
    try IPC.send(request, on: mine)
    service.serve(theirs)
    return try MenuClient.receiveReply(on: mine)
}

@Suite struct LargeMenuTests {
    @Test func aDescribeReplyOverOneRecordArrivesWhole() throws {
        let app = BigApp(1000)
        let whole = try MenuWire.describeReply(app.menuModel, enablement: app.menuValidate).pack()
        #expect(whole.count > IPC.maxRecord, "the premise: \(whole.count) bytes")
        let service = MenuService(unregistered: app)
        let d = try MenuWire.decodeDescribe(exchange(service, "describe"))
        #expect(d.model == app.menuModel)
        #expect(d.enablement.count == 1000)
    }

    @Test func aValidateReplyOverOneRecordArrivesWhole() throws {
        let app = BigApp(1600)
        let whole = try MenuWire.validateReply(app.menuModel, enablement: app.menuValidate).pack()
        #expect(whole.count > IPC.maxRecord, "the premise: \(whole.count) bytes")
        let service = MenuService(unregistered: app)
        let v = try MenuWire.decodeValidate(exchange(service, "validate"))
        #expect(v.count == 1600)
    }
}

@Suite struct PayloadTests {
    @Test func aLargeReplyTravelsAsADescriptorAndALength() throws {
        let (mine, theirs) = try IPC.socketPair()
        defer { close(mine); close(theirs) }
        var big = Msg(); big.set("ok", true)
        big.set("menus", bytes: [UInt8](repeating: 7, count: 70_000))
        try MenuWire.send(reply: big, on: theirs)
        var envelope = try IPC.receive(on: mine)
        defer { envelope.closeFDs() }
        #expect(envelope.fields.map(\.name) == ["payload", "length"])
        let file = try #require(envelope.fd("payload"))
        let length = try #require(envelope.uint64("length"))
        #expect(try Msg.unpack(MenuWire.payload(file, length: Int(length))).bytes("menus")?.count == 70_000)
    }

    /// A length the file does not have, one over the cap, and a pipe (which
    /// could keep a reader waiting) are all refused.
    @Test func aPayloadThatIsNotWhatItSaysIsRefused() throws {
        func refused(_ fd: Int32, _ length: UInt64) throws {
            let (mine, theirs) = try IPC.socketPair()
            defer { close(mine); close(theirs) }
            var envelope = Msg()
            envelope.set("payload", fd: fd)
            envelope.set("length", length)
            try IPC.send(envelope, on: theirs)
            #expect(throws: IPCError.self) { try MenuWire.receive(on: mine) }
        }
        let file = try MenuWire.payloadMemory(Array(Msg().pack()))
        try refused(file.raw, 8)
        try refused(file.raw, 6)
        try refused(file.raw, 0)
        try refused(file.raw, UInt64(MenuWire.maxPayload) + 1)
        try refused(file.raw, UInt64.max)
        var ends: [Int32] = [-1, -1]
        #expect(pipe(&ends) == 0)
        defer { close(ends[0]); close(ends[1]) }
        try refused(ends[0], 7)
    }

    /// A reply of the right bytes and length is still refused unless nothing
    /// can change it or keep its reader waiting: no fallback to a file
    /// (PHASE4 S2.1).
    @Test func onlySealedMemoryIsReadAsAPayload() throws {
        let body = try Msg().pack()
        func refused(_ fd: Int32) throws {
            #expect(throws: IPCError.self) { try MenuWire.payload(fd, length: body.count) }
        }
        var path = Array("\(scratchBase)/oto-payload-test-XXXXXX".utf8CString)
        let raw = path.withUnsafeMutableBufferPointer { mkstemp($0.baseAddress!) }
        try #require(raw >= 0)
        let file = OwnedFD(raw)
        _ = path.withUnsafeBufferPointer { unlink($0.baseAddress!) }
        #expect(body.withUnsafeBytes { write(file.raw, $0.baseAddress!, $0.count) } == body.count)
        try refused(file.raw)
        let memory = try MenuWire.payloadMemory(body)
        #expect(try MenuWire.payload(memory.raw, length: body.count) == body)
    }

    @Test func aReplyPastTheCapIsAnErrorThatSaysSo() throws {
        let (mine, theirs) = try IPC.socketPair()
        defer { close(mine); close(theirs) }
        var huge = Msg(); huge.set("menus", bytes: [UInt8](repeating: 0, count: MenuWire.maxPayload))
        try MenuWire.send(reply: huge, on: theirs)
        let reply = try MenuWire.receive(on: mine)
        #expect(reply.bool("ok") == false)
        #expect(reply.string("error")?.hasPrefix("the menus are too large") == true)
    }

    /// Silent connections do not pile up.
    @Test func onlySoManySilentClientsAreKept() throws {
        let app = BigApp(1)
        let service = MenuService(unregistered: app)
        var ends: [Int32] = []
        defer { ends.forEach { close($0) } }
        for _ in 0..<(MenuService.maxWaiting + 3) {
            let (mine, theirs) = try IPC.socketPair()
            ends.append(mine)
            service.serve(theirs)
        }
        #expect(service.waitingConnections.count == MenuService.maxWaiting)
        #expect(Set(service.waitingConnections.map(\.id)).count == MenuService.maxWaiting)
        // The oldest were hung up on.
        var byte: UInt8 = 0
        #expect(recv(ends[0], &byte, 1, Int32(MSG_DONTWAIT)) == 0)
        withExtendedLifetime(app) {}
    }
}

@Suite struct HostilePeerTests {
    @Test func aMenuNestedWithoutEndIsRefused() throws {
        var menu = Msg(); menu.set("title", "bottom")
        for _ in 0..<100 {
            menu.set("kind", "submenu")
            var outer = Msg()
            outer.set("title", "deeper")
            outer.set("items", bytes: try MenuWire.packList([menu]))
            menu = outer
        }
        var reply = Msg(); reply.set("ok", true)
        reply.set("menus", bytes: try MenuWire.packList([menu]))
        #expect(throws: MenuWireError.self) { try MenuWire.decodeDescribe(reply) }
    }

    @Test func aLongListIsReadInLinearTime() throws {
        // Built by hand: `Msg.set` looks each name up.
        let item = try Msg().pack()
        var list: [UInt8] = Array("OTOM".utf8) + [1]
        let n = 20_000
        list += [UInt8(n >> 8), UInt8(n & 0xff)]
        for i in 0..<n {
            let name = Array(String(i).utf8)
            list += [0, UInt8(name.count)] + name + [4, 0, 0, 0, UInt8(item.count)] + item
        }
        let start = now()
        #expect(try MenuWire.unpackList(list).count == n)
        #expect(now() - start < 0.5, "took \(now() - start) s")
    }

    /// A client that connects and says nothing: the application's turn of its
    /// run loop must not wait for it.
    @Test func aSilentClientDoesNotHoldTheApplication() throws {
        let app = BigApp(3)
        let service = MenuService(unregistered: app)
        let (mine, theirs) = try IPC.socketPair()
        defer { close(mine) }
        // As `accept` left it (2 s); shorter here so that failing is quick.
        Bootstrap.applyTimeouts(theirs, seconds: 0.5)
        let start = now()
        service.serve(theirs)
        #expect(now() - start < 0.2, "waited \(now() - start) s")
        // It is not dropped: its request is answered when it comes.
        var request = Msg(); request.set("method", "describe")
        #expect(throws: Never.self) { try IPC.send(request, on: mine) }
        service.serviceReadable()
        Bootstrap.applyTimeouts(mine, seconds: 0.2)
        #expect(try MenuWire.decodeDescribe(MenuClient.receiveReply(on: mine)).model.appName == "Big")
        withExtendedLifetime(app) {}
    }
}

@Suite struct MenuStateTests {
    @Test func describeCarriesCheckedAndMixed() throws {
        let app = BigApp(4)
        let service = MenuService(unregistered: app)
        let d = try MenuWire.decodeDescribe(exchange(service, "describe"))
        #expect(d.model.commands.map(\.state) == [.off, .on, .mixed, .off])
    }

    @Test func validateCarriesCheckedAndMixed() throws {
        let app = BigApp(4)
        let service = MenuService(unregistered: app)
        let s = try MenuWire.decodeValidateStates(exchange(service, "validate"))
        #expect(s == ["window.0": .off, "window.1": .on, "window.2": .mixed, "window.3": .off])
    }

    @Test func aStateNobodyDefinedIsRefused() throws {
        var item = Msg()
        item.set("kind", "command"); item.set("verb", "a"); item.set("title", "A")
        item.set("state", "sideways")
        var menu = Msg(); menu.set("title", "M")
        menu.set("items", bytes: try MenuWire.packList([item]))
        var reply = Msg(); reply.set("ok", true)
        reply.set("menus", bytes: try MenuWire.packList([menu]))
        #expect(throws: MenuWireError.self) { try MenuWire.decodeDescribe(reply) }
    }
}

@Suite struct PendingCallTests {
    /// A service that never answers: the call returns at once, and its
    /// descriptor reports the timeout later.
    @Test func aCallToASilentApplicationDoesNotBlockItsCaller() throws {
        let (mine, theirs) = try IPC.socketPair()
        defer { close(theirs) }
        let start = now()
        let pending = try MenuClient.begin(MenuClient.request("describe"), timeout: 0.3,
                                       connect: { () throws(MenuWireError) in OwnedFD(mine) },
                                       decode: { (m) throws(MenuWireError) in try MenuWire.decodeDescribe(m).model })
        #expect(now() - start < 0.1, "the caller waited \(now() - start) s")
        #expect(pending.result() == nil, "nothing has answered")
        #expect(readableNow(pending.fd, ms: 600))
        guard case .failure = pending.result() else { Issue.record("expected a timeout"); return }
    }

    /// Even a look-up that does not return (a stuck `bootstrapd`) ends in time.
    @Test func aLookUpThatHangsStillEnds() throws {
        let (mine, theirs) = try IPC.socketPair()
        defer { close(theirs) }
        let start = now()
        let pending = try MenuClient.begin(MenuClient.request("describe"), timeout: 0.15,
                                       connect: { () throws(MenuWireError) in
                                           _ = poll(nil, 0, 400)
                                           return OwnedFD(mine)
                                       },
                                       decode: { (_) throws(MenuWireError) in 0 })
        #expect(now() - start < 0.1, "the caller waited \(now() - start) s")
        #expect(readableNow(pending.fd, ms: 300))
        #expect(now() - start < 0.35, "it ended after \(now() - start) s")
    }

    /// Calls waiting on a silent application hold nothing up: a call to one
    /// that answers is answered while they wait. By state, not by the clock
    /// (a handful of calls, each with a thread of its own).
    @Test func callsToASilentApplicationDoNotDelayOthers() throws {
        var silent: [(PendingReply<Int>, Int32)] = []
        defer { for (_, peer) in silent { close(peer) } }
        for _ in 0..<8 {
            let (mine, theirs) = try IPC.socketPair()
            silent.append((try MenuClient.begin(MenuClient.request("describe"), timeout: 5,
                                                connect: { () throws(MenuWireError) in OwnedFD(mine) },
                                                decode: { (_) throws(MenuWireError) in 0 }), theirs))
        }
        let app = BigApp(4)
        let service = MenuService(unregistered: app)
        let (mine, theirs) = try IPC.socketPair()
        let pending = try MenuClient.begin(MenuClient.request("describe"), timeout: 5,
                                           connect: { () throws(MenuWireError) in OwnedFD(mine) },
                                           decode: { (m) throws(MenuWireError) in try MenuWire.decodeDescribe(m).model })
        #expect(readableNow(theirs, ms: 2000), "the request wasn't even sent")
        service.serve(theirs)
        #expect(readableNow(pending.fd, ms: 2000))
        #expect(try pending.result()?.get() == app.menuModel)
        // The silent ones were still waiting: none has a result yet.
        for (call, _) in silent { #expect(call.result() == nil, "a silent call ended with the answered one") }
    }

    /// A long deadline is not slept out once the answer has come: its thread
    /// (and what it holds) goes soon after.
    @Test func anAnswerFreesTheDeadlineThreadAtOnce() throws {
        let app = BigApp(2)
        let service = MenuService(unregistered: app)
        let (mine, theirs) = try IPC.socketPair()
        let pending = try MenuClient.begin(MenuClient.request("describe"), timeout: 30,
                                           connect: { () throws(MenuWireError) in OwnedFD(mine) },
                                           decode: { (m) throws(MenuWireError) in try MenuWire.decodeDescribe(m).model })
        #expect(readableNow(theirs, ms: 500), "the request")
        service.serve(theirs)
        #expect(readableNow(pending.fd, ms: 500))
        let end = now() + 0.8
        while pending.deadlineLive.load(ordering: .acquiring), now() < end { _ = poll(nil, 0, 5) }
        let live = pending.deadlineLive.load(ordering: .acquiring)
        #expect(!live, "the 30 s deadline thread is still sleeping")
    }

    @Test func anAnswerArrivesThroughTheDescriptor() throws {
        let app = BigApp(1000)
        let service = MenuService(unregistered: app)
        let (mine, theirs) = try IPC.socketPair()
        let pending = try MenuClient.begin(MenuClient.request("describe"), timeout: 0.5,
                                       connect: { () throws(MenuWireError) in OwnedFD(mine) },
                                       decode: { (m) throws(MenuWireError) in try MenuWire.decodeDescribe(m).model })
        #expect(readableNow(theirs, ms: 500), "the request")
        service.serve(theirs)
        #expect(readableNow(pending.fd, ms: 500))
        #expect(try pending.result()?.get() == app.menuModel)
    }
}
