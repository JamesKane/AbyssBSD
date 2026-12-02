// SPDX-License-Identifier: BSD-2-Clause
//
// org.freedesktop.Notifications, answered by the bridge (PHASE4 S7.N): what
// an application sees, what the banner is told, and what a hostile
// application can't do.

import Testing
import DBusWire
#if canImport(Glibc)
import Glibc
#endif
@_spi(Otorongo) @testable import DBusBridgeCore
@_spi(Otorongo) import OtoIPC

/// The banner's end of its connection to the bridge.
final class FakeBanner {
    let fd: Int32
    var messages: [Msg] = []

    init(hub: NotificationHub) throws {
        let (mine, theirs) = try IPC.socketPair()
        fd = mine
        _ = fcntl(fd, F_SETFL, fcntl(fd, F_GETFL, 0) | O_NONBLOCK)
        hub.adopt(theirs)
    }

    deinit { if fd >= 0 { close(fd) } }

    func read() {
        while let m = try? IPC.receive(on: fd) { messages.append(m) }
    }

    func send(_ m: Msg) { try? IPC.send(m, on: fd) }

    var posts: [NotificationWire.Post] { messages.compactMap(NotificationWire.post) }
    var closes: [UInt32] { messages.compactMap(NotificationWire.closed) }
}

struct NotificationTests {
    static let target = "org.freedesktop.Notifications"

    struct World {
        let rig: Rig
        let hub: NotificationHub
        init(limits: DBusServerLimits = DBusServerLimits()) throws {
            rig = try Rig(limits: limits)
            hub = try #require(NotificationHub(server: rig.server))
            rig.bridge.notifications = hub
        }
    }

    static func hint(_ key: String, _ value: DBusValue) -> DBusValue {
        .dictEntry(key: .string(ascii(key)), value: .variant(value))
    }

    static func notifyBody(app: String = "App", replaces: UInt32 = 0, icon: String = "", summary: String = "Hi",
                           body: String = "", actions: [String] = [], hints: [DBusValue] = [],
                           timeout: Int32 = -1) -> [DBusValue] {
        [.string(ascii(app)), .uint32(replaces), .string(ascii(icon)), .string(ascii(summary)),
         .string(ascii(body)), .array(.string, actions.map { .string(ascii($0)) }),
         .array(.dictEntry(key: .string, value: .variant), hints), .int32(timeout)]
    }

    @discardableResult
    static func call(_ a: FakeApp, _ member: String, _ body: [DBusValue] = [], interface: String = target,
                     path: String = "/org/freedesktop/Notifications") -> UInt32 {
        let s = a.nextSerial()
        a.send(Message(type: .methodCall, serial: s, path: path, interface: interface, member: member,
                       destination: target, body: body))
        return s
    }

    /// Notify, settle, and the id (or the error's name).
    static func notify(_ w: World, _ a: FakeApp, _ body: [DBusValue]) -> (id: UInt32?, error: String?) {
        let s = call(a, "Notify", body)
        w.rig.settle()
        let r = a.reply(to: s)
        if case .uint32(let id)? = r?.body.first { return (id, nil) }
        return (nil, r?.errorName.map { String(decoding: $0, as: UTF8.self) })
    }

    static func signals(_ a: FakeApp, _ member: String) -> [[DBusValue]] {
        a.receive()
        return a.inbox.filter { $0.type == .signal && $0.member == ascii(member) }.map(\.body)
    }

    // MARK: what an application sees

    @Test func idsStartAtOneAndAReplacementKeepsItsId() throws {
        let w = try World()
        let a = try w.rig.app()
        let one = Self.notify(w, a, Self.notifyBody(summary: "one")).id
        let two = Self.notify(w, a, Self.notifyBody(summary: "two")).id
        let again = Self.notify(w, a, Self.notifyBody(replaces: one ?? 99, summary: "uno")).id
        #expect(one == 1 && two == 2)
        #expect(again == one, "replaces_id reuses the id")
        #expect(w.hub.service.count == 2)
    }

    @Test func anApplicationCannotReplaceOrCloseAnothersNotification() throws {
        let w = try World()
        let a = try w.rig.app(), b = try w.rig.app()
        let banner = try FakeBanner(hub: w.hub)
        let mine = try #require(Self.notify(w, a, Self.notifyBody(summary: "a's")).id)
        let theirs = try #require(Self.notify(w, b, Self.notifyBody(replaces: mine, summary: "b's")).id)
        #expect(theirs != mine, "b got an id of its own")
        Self.call(b, "CloseNotification", [.uint32(mine)])
        w.rig.settle()
        #expect(w.hub.service.count == 2, "b's close did nothing to a's")
        #expect(Self.signals(a, "NotificationClosed").isEmpty)
        banner.read()
        #expect(banner.posts.map(\.summary) == ["a's", "b's"])
    }

    @Test func closeSaysWhyToTheOwnerAlone() throws {
        let w = try World()
        let a = try w.rig.app(), b = try w.rig.app()
        let banner = try FakeBanner(hub: w.hub)
        let id = try #require(Self.notify(w, a, Self.notifyBody()).id)
        _ = Self.notify(w, b, Self.notifyBody())
        let s = Self.call(a, "CloseNotification", [.uint32(id)])
        Self.call(a, "CloseNotification", [.uint32(4242)])   // not there: nothing, no signal
        w.rig.settle()
        #expect(a.reply(to: s)?.type == .methodReturn)
        #expect(Self.signals(a, "NotificationClosed") == [[.uint32(id), .uint32(3)]])
        #expect(Self.signals(b, "NotificationClosed").isEmpty, "nobody else hears")
        banner.read()
        #expect(banner.closes == [id])
    }

    @Test func theServerSaysWhatItIs() throws {
        let w = try World()
        let a = try w.rig.app()
        let caps = Self.call(a, "GetCapabilities")
        let info = Self.call(a, "GetServerInformation")
        let ping = Self.call(a, "Ping", interface: "org.freedesktop.DBus.Peer", path: "/")
        let intro = Self.call(a, "Introspect", interface: "org.freedesktop.DBus.Introspectable")
        let props = Self.call(a, "GetAll", [.string(ascii(Self.target))], interface: "org.freedesktop.DBus.Properties")
        let nobody = Self.call(a, "Notify", Self.notifyBody(), path: "/elsewhere")
        let nomethod = Self.call(a, "Frobnicate")
        w.rig.settle()
        guard case .array(_, let list)? = a.reply(to: caps)?.body.first else { Issue.record("no list"); return }
        let names = list.compactMap { v -> String? in if case .string(let s) = v { return String(decoding: s, as: UTF8.self) } else { return nil } }
        #expect(names == ["actions", "body", "icon-static"], "no body-markup, no persistence, no sound")
        #expect(a.reply(to: info)?.body == ["Otorongo", "Otorongo", "0.1", "1.2"].map { .string(ascii($0)) })
        #expect(a.reply(to: ping)?.type == .methodReturn)
        guard case .string(let xml)? = a.reply(to: intro)?.body.first else { Issue.record("no xml"); return }
        #expect(String(decoding: xml, as: UTF8.self).contains("NotificationClosed"))
        #expect(a.reply(to: props)?.body.count == 1)
        #expect(a.reply(to: nobody)?.errorName == ascii("org.freedesktop.DBus.Error.UnknownObject"))
        #expect(a.reply(to: nomethod)?.errorName == ascii("org.freedesktop.DBus.Error.UnknownMethod"))
    }

    /// GDBus proxies (libnotify's) address calls to the owner's unique name,
    /// which is the bridge's.
    @Test func aCallToTheBridgesUniqueNameReachesTheServiceThatHasThePath() throws {
        let w = try World()
        let a = try w.rig.app()
        func call(_ path: String, _ member: String) -> UInt32 {
            let s = a.nextSerial()
            a.send(Message(type: .methodCall, serial: s, path: path, interface: Self.target, member: member,
                           destination: String(decoding: DBusServer.bridgeName, as: UTF8.self)))
            return s
        }
        let info = call("/org/freedesktop/Notifications", "GetServerInformation")
        let elsewhere = call("/org/freedesktop/other", "GetServerInformation")
        w.rig.settle()
        #expect(a.reply(to: info)?.body.count == 4)
        #expect(a.reply(to: elsewhere)?.errorName == ascii("org.freedesktop.DBus.Error.UnknownObject"))
    }

    // MARK: time

    @Test func theDefaultIsFiveSecondsAnUrgentOneStaysAndZeroIsForever() throws {
        let w = try World()
        let a = try w.rig.app()
        let plain = try #require(Self.notify(w, a, Self.notifyBody()).id)
        let urgent = try #require(Self.notify(w, a, Self.notifyBody(hints: [Self.hint("urgency", .byte(2))])).id)
        let never = try #require(Self.notify(w, a, Self.notifyBody(timeout: 0)).id)
        let short = try #require(Self.notify(w, a, Self.notifyBody(timeout: 1500)).id)
        w.rig.clock.now += 1.6
        w.hub.expire()
        #expect(Self.signals(a, "NotificationClosed") == [[.uint32(short), .uint32(1)]])
        w.rig.clock.now += 3.5
        w.hub.expire()
        a.inbox.removeAll()
        #expect(Self.signals(a, "NotificationClosed") == [[.uint32(plain), .uint32(1)]], "expired is reason 1")
        w.rig.clock.now += 100_000
        w.hub.expire()
        #expect(w.hub.service.count == 2)
        _ = (urgent, never)
        #expect(w.hub.nextDeadline == nil, "an urgent one and a never have no clock")
    }

    @Test func aNotificationWithNoBannerIsHeldAndShownWhenOneComes() throws {
        let w = try World()
        let a = try w.rig.app()
        let id = try #require(Self.notify(w, a, Self.notifyBody(summary: "early", timeout: 0)).id)
        _ = Self.notify(w, a, Self.notifyBody(summary: "gone soon", timeout: 100))
        w.rig.clock.now += 1
        w.hub.expire()
        let banner = try FakeBanner(hub: w.hub)
        banner.read()
        #expect(banner.posts.map(\.id) == [id], "what expired unseen is not shown late")
        #expect(banner.posts.first?.summary == "early")
    }

    // MARK: the banner

    @Test func thePersonsChoicesGoBackToTheOwnerOnly() throws {
        let w = try World()
        let a = try w.rig.app(), b = try w.rig.app()
        let banner = try FakeBanner(hub: w.hub)
        let id = try #require(Self.notify(w, a, Self.notifyBody(actions: ["open", "Open", "default", "Go"])).id)
        _ = Self.notify(w, b, Self.notifyBody())
        w.hub.service.report(.invoked(id: id, action: "nonsense"))
        #expect(w.hub.service.count == 2, "an action that was never offered does nothing")
        w.hub.service.report(.invoked(id: id, action: "open"))
        #expect(Self.signals(a, "ActionInvoked") == [[.uint32(id), .string(ascii("open"))]])
        #expect(Self.signals(a, "NotificationClosed") == [[.uint32(id), .uint32(2)]])
        #expect(Self.signals(b, "ActionInvoked").isEmpty)
        banner.read()
        #expect(banner.closes == [id])
    }

    @Test func aClickInvokesDefaultWhereThereIsOneAndAResidentSurvivesItsAction() throws {
        let w = try World()
        let a = try w.rig.app()
        let withDefault = try #require(Self.notify(w, a, Self.notifyBody(actions: ["default", ""])).id)
        let resident = try #require(Self.notify(w, a, Self.notifyBody(actions: ["x", "X"],
                                                                      hints: [Self.hint("resident", .boolean(true))])).id)
        let plain = try #require(Self.notify(w, a, Self.notifyBody()).id)
        w.hub.service.report(.dismissed(id: withDefault))
        w.hub.service.report(.dismissed(id: plain))
        w.hub.service.report(.invoked(id: resident, action: "x"))
        let invoked = Self.signals(a, "ActionInvoked")
        #expect(invoked == [[.uint32(withDefault), .string(ascii("default"))], [.uint32(resident), .string(ascii("x"))]])
        let closed = Self.signals(a, "NotificationClosed").map { $0.first }
        #expect(closed == [.uint32(withDefault), .uint32(plain)], "the resident one stays")
        #expect(w.hub.service.count == 1)
    }

    @Test func theBannerSaysHelloOverTheControlServiceAndReportsBack() throws {
        let w = try World()
        let a = try w.rig.app()
        let id = try #require(Self.notify(w, a, Self.notifyBody(summary: "held", actions: ["ok", "OK"])).id)
        let (mine, theirs) = try IPC.socketPair()
        defer { close(mine) }
        w.rig.bridge.adoptControl(theirs)
        try IPC.send(NotificationWire.hello(), on: mine)
        w.rig.settle()
        #expect(w.hub.bannerConnected)
        let first = try IPC.receive(on: mine)
        #expect(NotificationWire.post(first)?.summary == "held")
        try IPC.send(try #require(NotificationWire.invoked(id: id, action: "ok")), on: mine)
        w.rig.settle()
        #expect(Self.signals(a, "ActionInvoked") == [[.uint32(id), .string(ascii("ok"))]])
        // Nonsense from the banner is said, and changes nothing.
        var junk = Msg()
        junk.set("op", "invoked")
        try IPC.send(junk, on: mine)
        w.rig.settle()
        #expect(w.hub.bannerConnected)
    }

    @Test func aBannerThatHangsUpIsLetGoAndNothingWaitsForIt() throws {
        let w = try World()
        let a = try w.rig.app()
        let banner = try FakeBanner(hub: w.hub)
        close(banner.fd)
        let again = try w.rig.app()
        _ = Self.notify(w, again, Self.notifyBody())
        _ = Self.notify(w, a, Self.notifyBody())
        #expect(!w.hub.bannerConnected)
        #expect(w.hub.service.count == 2, "held, as with no banner")
        let next = try FakeBanner(hub: w.hub)
        next.read()
        #expect(next.posts.count == 2)
        #expect(banner.fd >= 0)
    }

    /// `notify-send` and `gdbus call` post and exit: what they posted shows.
    @Test func aNotificationOutlivesTheConnectionThatSentItAndNobodyHearsItsEnd() throws {
        let w = try World()
        let a = try w.rig.app(), b = try w.rig.app()
        let banner = try FakeBanner(hub: w.hub)
        let orphan = try #require(Self.notify(w, a, Self.notifyBody(summary: "one-shot", timeout: 2000)).id)
        let kept = try #require(Self.notify(w, b, Self.notifyBody(timeout: 0)).id)
        a.hangUp()
        w.rig.settleUntilHungUp { w.rig.server.connectionCount == 1 }
        #expect(w.hub.service.count == 2, "it stays")
        banner.read()
        #expect(banner.closes.isEmpty)
        // Its end is by its clock, and the dead hear nothing (nor does b).
        w.rig.clock.now += 3
        w.hub.expire()
        #expect(w.hub.service.count == 1)
        banner.read()
        #expect(banner.closes == [orphan])
        #expect(Self.signals(b, "NotificationClosed").isEmpty)
        // The person can still act on one: the signals go nowhere, and nothing breaks.
        w.hub.service.report(.dismissed(id: kept))
        #expect(Self.signals(b, "NotificationClosed") == [[.uint32(kept), .uint32(2)]])
    }

    @Test func whenThereIsNoRoomTheOldestOrphanGoesFirst() throws {
        let w = try World()
        var posted: [UInt32] = []
        // Four connections of 16 that post what never expires and go; the
        // fifth finds the room full of orphans.
        for _ in 0..<4 {
            let x = try w.rig.app()
            for _ in 0..<16 { posted.append(try #require(Self.notify(w, x, Self.notifyBody(timeout: 0)).id)) }
            x.hangUp()
            w.rig.settleUntilHungUp { w.rig.server.connectionCount == 0 }
        }
        #expect(w.hub.service.count == NotificationLimits().total)
        let banner = try FakeBanner(hub: w.hub)
        banner.read()
        let live = try w.rig.app()
        let fresh = try #require(Self.notify(w, live, Self.notifyBody(summary: "fresh", timeout: 0)).id)
        banner.read()
        #expect(banner.closes == [posted[0]], "the oldest orphan made room")
        #expect(fresh != 0 && w.hub.service.count == NotificationLimits().total)
    }

    // MARK: bounds

    @Test func oneApplicationCannotFillTheScreenAndTheTotalIsBounded() throws {
        let w = try World()
        let a = try w.rig.app()
        for i in 0..<20 { _ = Self.notify(w, a, Self.notifyBody(summary: "n\(i)", timeout: 0)) }
        #expect(w.hub.service.count == NotificationLimits().perConnection)
        let closed = Self.signals(a, "NotificationClosed")
        #expect(closed.count == 4)
        #expect(closed.first == [.uint32(1), .uint32(4)], "the oldest went first, reason undefined")
        var apps = [a]
        var refused: String?
        for _ in 0..<5 {
            let x = try w.rig.app()
            apps.append(x)
            for _ in 0..<16 {
                let r = Self.notify(w, x, Self.notifyBody(timeout: 0))
                if r.id == nil { refused = r.error }
            }
        }
        #expect(w.hub.service.count == NotificationLimits().total)
        #expect(refused == "org.freedesktop.DBus.Error.LimitsExceeded")
    }

    @Test func textIsBoundedPlainAndNeverCutInsideACharacter() throws {
        let w = try World()
        let a = try w.rig.app()
        let banner = try FakeBanner(hub: w.hub)
        let long = String(repeating: "é", count: 400)   // 800 bytes
        let body = "<b>bold</b> &lt;not a tag&gt; a &amp; b <a href=\"x\">link</a> <broken\u{1}\nline two"
        _ = Self.notify(w, a, Self.notifyBody(app: "A\nB", summary: long + "\nx", body: body))
        _ = Self.notify(w, a, Self.notifyBody(summary: "s", body: String(repeating: "ü", count: 2000)))
        banner.read()
        let posts = banner.posts
        #expect(posts.count == 2)
        #expect(posts[0].summary.utf8.count <= NotificationWire.maxSummary)
        #expect(posts[0].summary == String(repeating: "é", count: NotificationWire.maxSummary / 2))
        #expect(posts[0].app == "A B")
        #expect(posts[0].body == "bold <not a tag> a & b link <broken \nline two")
        #expect(posts[1].body.utf8.count == NotificationWire.maxBody)
    }

    @Test func aMalformedCallIsAnErrorAndSoAreTooManyHints() throws {
        let w = try World()
        let a = try w.rig.app()
        let wrong = Self.call(a, "Notify", [.string(ascii("x"))])
        let wrongTypes = Self.call(a, "Notify", [.uint32(1), .uint32(0), .string([]), .string([]), .string([]),
                                                  .array(.string, []), .array(.dictEntry(key: .string, value: .variant), []),
                                                  .int32(0)])
        let notStrings = Self.call(a, "Notify", Self.notifyBody().enumerated().map { i, v in
            i == 5 ? .array(.uint32, [.uint32(1), .uint32(2)]) : v
        })
        let hints = (0..<40).map { Self.hint("h\($0)", .boolean(true)) }
        let many = Self.notify(w, a, Self.notifyBody(hints: hints))
        let acts = Self.notify(w, a, Self.notifyBody(actions: (0..<20).map { "a\($0)" }))
        let close = Self.call(a, "CloseNotification", [.string(ascii("1"))])
        w.rig.settle()
        let bad = ascii("org.freedesktop.DBus.Error.InvalidArgs")
        #expect(a.reply(to: wrong)?.errorName == bad)
        #expect(a.reply(to: wrongTypes)?.errorName == bad)
        #expect(a.reply(to: notStrings)?.errorName == bad)
        #expect(a.reply(to: close)?.errorName == bad)
        #expect(many.error == "org.freedesktop.DBus.Error.LimitsExceeded")
        #expect(acts.error == "org.freedesktop.DBus.Error.LimitsExceeded")
        #expect(w.hub.service.count == 0)
    }

    @Test func hintsOfTheWrongShapeAreIgnoredAndRightOnesHonoured() throws {
        let w = try World()
        let a = try w.rig.app()
        let banner = try FakeBanner(hub: w.hub)
        // urgency as a string, a variant in a variant, a huge image, a short one.
        let nested: DBusValue = .variant(.variant(.byte(2)))
        let tooBig = DBusValue.structure([.int32(100_000), .int32(100_000), .int32(400_000), .boolean(true),
                                          .int32(8), .int32(4), .bytes([0, 0, 0, 0])])
        let short = DBusValue.structure([.int32(4), .int32(4), .int32(16), .boolean(true), .int32(8), .int32(4),
                                         .bytes([1, 2, 3])])
        _ = Self.notify(w, a, Self.notifyBody(summary: "odd", hints: [
            Self.hint("urgency", .string(ascii("high"))), .dictEntry(key: .string(ascii("urgency")), value: .variant(nested)),
            Self.hint("image-data", tooBig), Self.hint("image_data", short), Self.hint("resident", .byte(1)),
            Self.hint("category", .uint32(5))]))
        _ = Self.notify(w, a, Self.notifyBody(icon: "file:///usr/share/x.png", summary: "good", hints: [
            Self.hint("urgency", .byte(0)), Self.hint("category", .string(ascii("email.arrived"))),
            Self.hint("desktop-entry", .string(ascii("org.example.mail"))), Self.hint("transient", .boolean(true))]))
        banner.read()
        let odd = banner.posts[0], good = banner.posts[1]
        #expect(odd.urgency == .normal && odd.image == nil && !odd.resident && odd.category.isEmpty)
        #expect(good.urgency == .low && good.category == "email.arrived" && good.desktopEntry == "org.example.mail")
        #expect(good.icon == "/usr/share/x.png", "a file URL is passed on as a path; the bridge reads nothing")
    }

    @Test func anImageIsMadeSmallPremultipliedBGRA() throws {
        let w = try World()
        let a = try w.rig.app()
        let banner = try FakeBanner(hub: w.hub)
        // 2 × 1, RGBA with a row stride of 12 (padding after the 8 bytes).
        let rgba = DBusValue.structure([.int32(2), .int32(1), .int32(12), .boolean(true), .int32(8), .int32(4),
                                        .bytes([200, 100, 50, 128, 0, 255, 0, 255, 9, 9, 9, 9])])
        // 120 × 120 RGB, to be made 64 × 64. Kept under what one write to a
        // socket takes on FreeBSD (64 KiB): the fake app doesn't wait for room.
        let big = DBusValue.structure([.int32(120), .int32(120), .int32(360), .boolean(false), .int32(8), .int32(3),
                                       .bytes(.init(repeating: 77, count: 360 * 120))])
        _ = Self.notify(w, a, Self.notifyBody(summary: "small", hints: [Self.hint("image-data", rgba)]))
        _ = Self.notify(w, a, Self.notifyBody(summary: "big", hints: [Self.hint("image-data", big)]))
        banner.read()
        #expect(banner.posts[0].image == .init(width: 2, height: 1, pixels: [25, 50, 100, 128, 0, 255, 0, 255]))
        let b = try #require(banner.posts[1].image)
        #expect(b.width == 64 && b.height == 64 && b.pixels.count == 64 * 64 * 4)
        #expect(Array(b.pixels.prefix(4)) == [77, 77, 77, 255])
    }
}
