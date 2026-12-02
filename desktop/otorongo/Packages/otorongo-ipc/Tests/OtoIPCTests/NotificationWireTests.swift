// SPDX-License-Identifier: BSD-2-Clause

import Testing
@_spi(Otorongo) import OtoIPC

@Suite struct NotificationWireTests {
    private let post = NotificationWire.Post(
        id: 7, app: "Mail", summary: "New mail", body: "From Ada", icon: "mail-unread",
        image: .init(width: 2, height: 1, pixels: [1, 2, 3, 255, 4, 5, 6, 255]), urgency: .critical,
        actions: [.init(key: "open", label: "Open"), .init(key: "reply", label: "Reply")],
        expire: 5000, resident: true, category: "email.arrived", desktopEntry: "org.example.mail")

    private func again(_ m: Msg) throws -> Msg { try Msg.unpack(m.pack()) }

    @Test func aPostGoesOverAndBack() throws {
        let m = try again(#require(NotificationWire.message(post: post)))
        #expect(NotificationWire.post(m) == post)
        let bare = NotificationWire.Post(id: 1, summary: "x")
        #expect(NotificationWire.post(try again(#require(NotificationWire.message(post: bare)))) == bare)
    }

    @Test func aPostOverItsLimitsIsNotMade() {
        var p = post
        p.summary = String(repeating: "x", count: NotificationWire.maxSummary + 1)
        #expect(NotificationWire.message(post: p) == nil)
        p = post
        p.actions = (0...NotificationWire.maxActions).map { .init(key: "k\($0)", label: "l") }
        #expect(NotificationWire.message(post: p) == nil)
        p = post
        p.image = .init(width: 65, height: 1, pixels: .init(repeating: 0, count: 65 * 4))
        #expect(NotificationWire.message(post: p) == nil)
        p = post
        p.image = .init(width: 2, height: 2, pixels: [0, 0, 0, 0])
        #expect(NotificationWire.message(post: p) == nil)
        p = post
        p.id = 0
        #expect(NotificationWire.message(post: p) == nil)
        p = post
        p.expire = NotificationWire.maxExpire + 1
        #expect(NotificationWire.message(post: p) == nil)
    }

    @Test func aPostThatLiesIsRefusedWhenRead() throws {
        func edited(_ change: (inout Msg) -> Void) throws -> Msg {
            var m = try #require(NotificationWire.message(post: post))
            change(&m)
            return try again(m)
        }
        #expect(NotificationWire.post(try edited { $0.set("summary", bytes: [0x61, 0xFF]) }) == nil, "not UTF-8")
        #expect(NotificationWire.post(try edited { $0.set("urgency", UInt64(3)) }) == nil)
        #expect(NotificationWire.post(try edited { $0.set("id", UInt64(UInt32.max) + 1) }) == nil)
        #expect(NotificationWire.post(try edited { $0.set("id", UInt64(0)) }) == nil)
        #expect(NotificationWire.post(try edited { $0.set("body", bytes: .init(repeating: 0x61, count: 1025)) }) == nil)
        // An action list that runs past its end, or has a key with no label.
        #expect(NotificationWire.post(try edited { $0.set("actions", bytes: [0, 5, 0x61]) }) == nil)
        #expect(NotificationWire.post(try edited { $0.set("actions", bytes: [0, 1, 0x61]) }) == nil)
        #expect(NotificationWire.post(try edited { $0.set("image", bytes: [1, 2, 3]) }) == nil)
        #expect(NotificationWire.post(try edited { $0.set("op", "close") }) == nil)
    }

    @Test func theBannerSaysHelloAndWhatThePersonDid() throws {
        #expect(NotificationWire.isHello(try again(NotificationWire.hello())))
        #expect(!NotificationWire.isHello(NotificationWire.dismissed(id: 1)))
        let i = try again(#require(NotificationWire.invoked(id: 9, action: "open")))
        #expect(NotificationWire.report(i) == .invoked(id: 9, action: "open"))
        #expect(NotificationWire.report(try again(NotificationWire.dismissed(id: 4))) == .dismissed(id: 4))
        #expect(NotificationWire.invoked(id: 9, action: String(repeating: "a", count: 65)) == nil)
        var zero = NotificationWire.dismissed(id: 4)
        zero.set("id", UInt64(0))
        #expect(NotificationWire.report(zero) == nil)
        var bad = i
        bad.set("action", bytes: [0xC0])
        #expect(NotificationWire.report(bad) == nil)
    }

    @Test func aCloseNamesAnId() throws {
        #expect(NotificationWire.closed(try again(NotificationWire.message(close: 12))) == 12)
        #expect(NotificationWire.closed(NotificationWire.dismissed(id: 12)) == nil)
    }
}
