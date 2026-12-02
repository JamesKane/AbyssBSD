// SPDX-License-Identifier: BSD-2-Clause
//
// The portals (PHASE4 S7): Settings, OpenURI, FileManager1, the Request
// objects, and what a hostile application can do to them. The backend is a
// fake that records what it was asked and answers when the test says.

import Testing
import Foundation
import DBusWire
@_spi(Otorongo) @testable import DBusBridgeCore
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

final class FakeBackend: PortalBackend {
    enum Ask: Equatable {
        case link(String, String)
        case document(String)
        case reveal([String])
    }
    var asked: [Ask] = []
    var owners: [ConnectionID] = []
    var held: [(Bool, String) -> Void] = []
    var cancelled: [ConnectionID] = []
    var answer: (Bool, String)?
    var choosers: [(request: FileChooserRequest, done: (FileChooserResult?, String) -> Void)] = []

    private func take(_ ask: Ask, _ owner: ConnectionID, _ done: @escaping (Bool, String) -> Void) {
        asked.append(ask)
        owners.append(owner)
        if let answer { done(answer.0, answer.1) } else { held.append(done) }
    }
    func openLink(_ uri: String, scheme: String, owner: ConnectionID, done: @escaping (Bool, String) -> Void) {
        take(.link(uri, scheme), owner, done)
    }
    func openDocument(_ path: String, owner: ConnectionID, done: @escaping (Bool, String) -> Void) {
        take(.document(path), owner, done)
    }
    func reveal(_ paths: [String], owner: ConnectionID, done: @escaping (Bool, String) -> Void) {
        take(.reveal(paths), owner, done)
    }
    func chooseFiles(_ request: FileChooserRequest, owner: ConnectionID, done: @escaping (FileChooserResult?, String) -> Void) {
        owners.append(owner)
        choosers.append((request, done))
    }
    func cancel(owner: ConnectionID) { cancelled.append(owner) }
}

private let desktop = "org.freedesktop.portal.Desktop"
private let desktopPath = "/org/freedesktop/portal/desktop"

private struct PortalRig {
    let rig: Rig
    let backend = FakeBackend()
    let service: PortalService

    init(limits: PortalLimits = PortalLimits(), kinds: [String: PortalFileKind] = [:]) throws {
        rig = try Rig()
        let server = rig.server
        service = PortalService(backend: backend, machineID: server.guid,
                                send: { [weak server] m, id in server?.send(m, to: id) }, limits: limits,
                                fileKind: { kinds[$0] })
        #expect(server.register(service))
        #expect(server.register(FileManagerService(backend: backend, machineID: server.guid, limits: limits,
                                                    fileKind: { kinds[$0] })))
    }

    func call(_ a: FakeApp, _ interface: String, _ member: String, _ body: [DBusValue] = [],
              path: String = desktopPath, to name: String = desktop) -> Message? {
        let s = a.nextSerial()
        a.send(Message(type: .methodCall, serial: s, path: path, interface: interface, member: member,
                       destination: name, body: body))
        rig.settle()
        return a.reply(to: s)
    }

    func settings(_ a: FakeApp, _ member: String, _ body: [DBusValue]) -> Message? {
        call(a, "org.freedesktop.portal.Settings", member, body)
    }

    func open(_ a: FakeApp, _ uri: String, token: String? = nil, extra: [(String, DBusValue)] = []) -> Message? {
        call(a, "org.freedesktop.portal.OpenURI", "OpenURI", [str(""), str(uri), options(token: token, extra)])
    }

    /// The Response signals the app has been sent.
    func responses(_ a: FakeApp) -> [Message] {
        rig.settle()
        a.receive()
        let found = a.inbox.filter { $0.member == ascii("Response") }
        a.inbox.removeAll { $0.member == ascii("Response") }
        return found
    }
}

private func str(_ s: String) -> DBusValue { .string(ascii(s)) }

private func options(token: String? = nil, _ extra: [(String, DBusValue)] = []) -> DBusValue {
    var entries = extra
    if let token { entries.append(("handle_token", str(token))) }
    return .array(PortalSettings.entryType, entries.map { .dictEntry(key: str($0.0), value: .variant($0.1)) })
}

private func strings(_ s: [String]) -> DBusValue { .array(.string, s.map(str)) }

struct PortalSettingsTests {
    @Test func theLookIsAquas() throws {
        let p = try PortalRig()
        let a = try p.rig.app()
        #expect(p.settings(a, "ReadOne", [str("org.freedesktop.appearance"), str("color-scheme")])?.body
                == [.variant(.uint32(2))])
        #expect(p.settings(a, "ReadOne", [str("org.freedesktop.appearance"), str("contrast")])?.body
                == [.variant(.uint32(0))])
        guard case .variant(.structure(let accent))? = p.settings(a, "ReadOne", [str("org.freedesktop.appearance"), str("accent-color")])?.body.first,
              accent.count == 3 else { Issue.record("no accent"); return }
        for case .double(let c) in accent { #expect((0...1).contains(c)) }
        #expect(p.settings(a, "ReadOne", [str("org.gnome.desktop.interface"), str("font-name")])?.body
                == [.variant(.string(ascii("Noto Sans 13")))])
    }

    @Test func theDeprecatedReadWrapsTheVariantTwice() throws {
        let p = try PortalRig()
        let a = try p.rig.app()
        #expect(p.settings(a, "Read", [str("org.freedesktop.appearance"), str("color-scheme")])?.body
                == [.variant(.variant(.uint32(2)))])
    }

    @Test func aMissingSettingIsNotFound() throws {
        let p = try PortalRig()
        let a = try p.rig.app()
        let r = p.settings(a, "ReadOne", [str("org.freedesktop.appearance"), str("nope")])
        #expect(r?.errorName == ascii("org.freedesktop.portal.Error.NotFound"))
        #expect(p.settings(a, "ReadOne", [str("org.x"), str("y")])?.errorName == ascii("org.freedesktop.portal.Error.NotFound"))
    }

    private func names(_ m: Message?) -> [String] {
        guard case .array(_, let rows)? = m?.body.first else { return ["<none>"] }
        return rows.compactMap { if case .dictEntry(.string(let k), _) = $0 { String(decoding: k, as: UTF8.self) } else { nil } }
    }

    @Test func readAllFollowsTheGlobRules() throws {
        let p = try PortalRig()
        let a = try p.rig.app()
        let all = ["org.freedesktop.appearance", "org.gnome.desktop.interface"]
        #expect(names(p.settings(a, "ReadAll", [strings([])])) == all, "no pattern: every namespace")
        #expect(names(p.settings(a, "ReadAll", [strings([""])])) == all, "the empty pattern matches all")
        #expect(names(p.settings(a, "ReadAll", [strings(["org.freedesktop.appearance"])])) == [all[0]])
        #expect(names(p.settings(a, "ReadAll", [strings(["org.gnome.*"])])) == [all[1]])
        #expect(names(p.settings(a, "ReadAll", [strings(["org.gnome"])])) == [], "no star: the whole name")
        #expect(names(p.settings(a, "ReadAll", [strings(["org.gnome.desktop.*", "org.freedesktop.appearance"])])) == all)
        #expect(names(p.settings(a, "ReadAll", [strings(["org.*"])])) == all)
        #expect(names(p.settings(a, "ReadAll", [strings(["com.*"])])) == [])
        #expect(PortalSettings.matches("org.gnome.*", "org.gnome.") && !PortalSettings.matches("org.gnome.*", "org.gnom"))
    }

    @Test func badArgumentsAreRefused() throws {
        let p = try PortalRig()
        let a = try p.rig.app()
        let bad = ascii("org.freedesktop.DBus.Error.InvalidArgs")
        #expect(p.settings(a, "ReadOne", [str("a")])?.errorName == bad)
        #expect(p.settings(a, "ReadOne", [.uint32(1), str("a")])?.errorName == bad)
        #expect(p.settings(a, "ReadAll", [str("a")])?.errorName == bad)
        #expect(p.settings(a, "ReadAll", [strings((0..<17).map { "n\($0)" })])?.errorName == bad, "too many namespaces")
        #expect(p.settings(a, "ReadAll", [strings([String(repeating: "x", count: 300)])])?.errorName == bad)
        #expect(p.settings(a, "Nope", [])?.errorName == ascii("org.freedesktop.DBus.Error.UnknownMethod"))
    }

    @Test func settingChangedReachesWhoAsked() throws {
        let p = try PortalRig()
        let asked = try p.rig.app(), other = try p.rig.app()
        _ = p.settings(asked, "ReadAll", [strings([])])
        p.service.settingChanged("org.freedesktop.appearance", "color-scheme", .uint32(1))
        p.rig.settle()
        asked.receive(); other.receive()
        let signals = asked.inbox.filter { $0.member == ascii("SettingChanged") }
        #expect(signals.count == 1)
        #expect(signals.first?.interface == ascii("org.freedesktop.portal.Settings"))
        #expect(signals.first?.sender == DBusServer.bridgeName)
        #expect(signals.first?.body == [str("org.freedesktop.appearance"), str("color-scheme"), .variant(.uint32(1))])
        #expect(other.inbox.isEmpty, "who never asked hears nothing")
        #expect(p.settings(asked, "ReadOne", [str("org.freedesktop.appearance"), str("color-scheme")])?.body
                == [.variant(.uint32(1))])
    }

    /// The table is the theme's: if the plist moves, so must the table.
    @Test func theTableAgreesWithTheTheme() throws {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<4 { url.deleteLastPathComponent() }   // Packages/
        url.appendPathComponent("otorongo-appearance/Sources/Appearance/Themes/Aqua/Theme.plist")
        let data = try Data(contentsOf: url)
        let plist = try #require(try PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any])
        let colors = try #require(plist["colors"] as? [String: String])
        let fonts = try #require(plist["fonts"] as? [String: String])
        let size = try #require(plist["fontSize"] as? Double)
        let hex = try #require(colors["menuHighlight"])
        let rgb = stride(from: 1, to: 7, by: 2).map { i -> Double in
            let s = hex.index(hex.startIndex, offsetBy: i)
            return Double(Int(hex[s..<hex.index(s, offsetBy: 2)], radix: 16)!) / 255
        }
        #expect(AquaSettings.accent == (rgb[0], rgb[1], rgb[2]))
        #expect(AquaSettings.interfaceFont == "\(fonts["interface"]!) \(Int(size))")
        #expect(AquaSettings.monospaceFont == "\(fonts["mono"]!) \(Int(size))")
    }
}

struct PortalObjectTests {
    @Test func theObjectAnswersPeerIntrospectableAndProperties() throws {
        let p = try PortalRig()
        let a = try p.rig.app()
        #expect(p.call(a, "org.freedesktop.DBus.Peer", "Ping")?.type == .methodReturn)
        #expect(p.call(a, "org.freedesktop.DBus.Peer", "GetMachineId")?.body == [.string(p.rig.server.guid)])
        guard case .string(let xml)? = p.call(a, "org.freedesktop.DBus.Introspectable", "Introspect")?.body.first else {
            Issue.record("no XML"); return
        }
        let text = String(decoding: xml, as: UTF8.self)
        for want in ["portal.Settings", "portal.OpenURI", "portal.FileChooser", "ReadOne", "SettingChanged"] { #expect(text.contains(want)) }
        for absent in ["Screenshot", "Inhibit", "Notification"] {
            #expect(!text.contains(absent), "\(absent) is not advertised")
        }
        #expect(p.call(a, "org.freedesktop.DBus.Properties", "Get", [str("org.freedesktop.portal.Settings"), str("version")])?.body
                == [.variant(.uint32(2))])
        #expect(p.call(a, "org.freedesktop.DBus.Properties", "Get", [str("org.freedesktop.portal.OpenURI"), str("version")])?.body
                == [.variant(.uint32(4))])
        let all = p.call(a, "org.freedesktop.DBus.Properties", "GetAll", [str("org.freedesktop.portal.OpenURI")])
        #expect(all?.body == [.array(PortalSettings.entryType, [.dictEntry(key: str("version"), value: .variant(.uint32(4)))])])
        #expect(p.call(a, "org.freedesktop.DBus.Properties", "Get", [str("org.freedesktop.portal.OpenURI"), str("nope")])?.errorName
                == ascii("org.freedesktop.DBus.Error.UnknownProperty"))
        #expect(p.call(a, "org.freedesktop.DBus.Properties", "Get", [str("org.freedesktop.portal.FileChooser"), str("version")])?.body
                == [.variant(.uint32(4))])
        #expect(p.call(a, "org.freedesktop.DBus.Properties", "Get", [str("org.freedesktop.portal.Screenshot"), str("version")])?.errorName
                == ascii("org.freedesktop.DBus.Error.UnknownInterface"))
        #expect(p.call(a, "org.freedesktop.DBus.Properties", "Set", [str("org.freedesktop.portal.OpenURI"), str("version"), .variant(.uint32(9))])?.errorName
                == ascii("org.freedesktop.DBus.Error.PropertyReadOnly"))
    }

    @Test func otherInterfacesAndObjectsAreNotThere() throws {
        let p = try PortalRig()
        let a = try p.rig.app()
        #expect(p.call(a, "org.freedesktop.portal.Screenshot", "Screenshot", [])?.errorName
                == ascii("org.freedesktop.DBus.Error.UnknownInterface"))
        #expect(p.call(a, "org.freedesktop.portal.Settings", "ReadOne", [], path: "/other")?.errorName
                == ascii("org.freedesktop.DBus.Error.UnknownObject"))
        #expect(p.call(a, "org.freedesktop.portal.Request", "Close", [], path: "/org/freedesktop/portal/desktop/request/1_9/x")?.errorName
                == ascii("org.freedesktop.DBus.Error.UnknownObject"))
    }
}

struct PortalOpenURITests {
    private func handle(_ m: Message?) -> String? {
        guard case .objectPath(let b)? = m?.body.first else { return nil }
        return String(decoding: b, as: UTF8.self)
    }

    private func requestPath(_ a: FakeApp, _ token: String) -> String {
        let n = String(decoding: a.unique, as: UTF8.self).dropFirst().replacingOccurrences(of: ".", with: "_")
        return "/org/freedesktop/portal/desktop/request/\(n)/\(token)"
    }

    @Test func aLinkIsOpenedAndTheRequestSaysResponse() throws {
        let p = try PortalRig()
        let a = try p.rig.app()
        let r = p.open(a, "HTTPS://example.org/a%20b?x=1#f", token: "tok_1")
        #expect(handle(r) == requestPath(a, "tok_1"), "the spec's path: the sender's name with : gone and . as _")
        #expect(p.backend.asked == [.link("HTTPS://example.org/a%20b?x=1#f", "https")])
        #expect(p.service.requestCount == 1)
        #expect(p.responses(a).isEmpty, "nothing is said before it is done")
        p.backend.held[0](true, "")
        let signals = p.responses(a)
        #expect(signals.count == 1)
        #expect(signals.first?.path == ascii(requestPath(a, "tok_1")))
        #expect(signals.first?.interface == ascii("org.freedesktop.portal.Request"))
        #expect(signals.first?.sender == DBusServer.bridgeName)
        #expect(signals.first?.body == [.uint32(0), .array(PortalSettings.entryType, [])])
        #expect(p.service.requestCount == 0, "the object goes with its response")
        #expect(p.call(a, "org.freedesktop.portal.Request", "Close", [], path: requestPath(a, "tok_1"))?.errorName
                == ascii("org.freedesktop.DBus.Error.UnknownObject"))
    }

    @Test func aFailureIsResponseTwo() throws {
        let p = try PortalRig()
        let a = try p.rig.app()
        _ = p.open(a, "mailto:someone@example.org")
        p.backend.held[0](false, "no application opens mailto: links")
        #expect(p.responses(a).first?.body.first == .uint32(2))
    }

    @Test func whatIsNotOpenedAnswersTwoWithoutAsking() throws {
        let p = try PortalRig(kinds: ["/etc/passwd": .file, "/dev/null": .other])
        let a = try p.rig.app()
        let refused = ["gopher://x/", "javascript:alert(1)", "ftp://example.org/", "https:", "https:x", "mailto:", "x",
                       "", "file://evil.example/etc/passwd", "file:///etc/../etc/passwd", "file:///etc/%2e%2e/etc/passwd",
                       "file:///nonexistent", "file:///dev/null", "file:///etc/pa%00ss", "file://", "https://exa mple.org/",
                       "https://example.org/\u{1}", "https://exämple.org/", "file:///etc/pass%zz"]
        for uri in refused {
            #expect(handle(p.open(a, uri)) != nil, "\(uri) still answers a handle")
        }
        let signals = p.responses(a)
        #expect(signals.count == refused.count)
        #expect(signals.allSatisfy { $0.body.first == .uint32(2) })
        #expect(p.backend.asked.isEmpty)
        #expect(p.service.requestCount == 0)
    }

    @Test func aFileIsOpenedInItsApplicationAndAFolderInTheFinder() throws {
        let p = try PortalRig(kinds: ["/home/u/a b.txt": .file, "/home/u": .directory])
        let a = try p.rig.app()
        _ = p.open(a, "file:///home/u/a%20b.txt#frag")
        _ = p.open(a, "file://localhost/home/u/")
        #expect(p.backend.asked == [.document("/home/u/a b.txt"), .reveal(["/home/u"])])
    }

    @Test func descriptorsAreNotAccepted() throws {
        let p = try PortalRig()
        let a = try p.rig.app()
        for member in ["OpenFile", "OpenDirectory"] {
            var pipe: [Int32] = [-1, -1]
            #expect(unsafe Glibc.pipe(&pipe) == 0)
            let s = a.nextSerial()
            a.send(Message(type: .methodCall, serial: s, path: desktopPath, interface: "org.freedesktop.portal.OpenURI",
                           member: member, destination: desktop, unixFDs: 1,
                           body: [str(""), .unixFD(0), options()]), descriptors: [pipe[0]])
            p.rig.settle()
            #expect(a.reply(to: s)?.errorName == ascii("org.freedesktop.DBus.Error.NotSupported"), "\(member)")
            close(pipe[0]); close(pipe[1])
        }
        #expect(p.backend.asked.isEmpty)
    }

    @Test func schemeSupportedSaysWhatOpens() throws {
        let p = try PortalRig()
        let a = try p.rig.app()
        for (scheme, yes) in [("https", true), ("HTTP", true), ("mailto", true), ("file", true), ("gopher", false), ("", false)] {
            #expect(p.call(a, "org.freedesktop.portal.OpenURI", "SchemeSupported", [str(scheme), options()])?.body == [.boolean(yes)], "\(scheme)")
        }
    }

    @Test func closeEndsTheRequestWithNoResponse() throws {
        let p = try PortalRig()
        let a = try p.rig.app(), b = try p.rig.app()
        _ = p.open(a, "https://example.org/", token: "t")
        let path = requestPath(a, "t")
        #expect(p.call(b, "org.freedesktop.portal.Request", "Close", [], path: path)?.errorName
                == ascii("org.freedesktop.DBus.Error.UnknownObject"), "only the asker may close it")
        #expect(p.service.requestCount == 1)
        #expect(p.call(a, "org.freedesktop.portal.Request", "Close", [], path: path)?.type == .methodReturn)
        p.backend.held[0](true, "")
        #expect(p.responses(a).isEmpty)
        #expect(p.service.requestCount == 0)
    }

    @Test func aConnectionThatEndsTakesItsRequestsWithIt() throws {
        let p = try PortalRig()
        let a = try p.rig.app()
        let id = try #require(a.id)
        _ = p.open(a, "https://example.org/")
        a.hangUp()
        p.rig.settleUntilHungUp { p.backend.cancelled.contains(id) }
        #expect(p.backend.cancelled.contains(id))
        #expect(p.service.requestCount == 0)
        p.backend.held[0](true, "")   // a late answer reaches nobody
        p.rig.settle()
    }

    @Test func tokensAndCountsAreChecked() throws {
        var limits = PortalLimits()
        limits.maxRequestsPerConnection = 3
        let p = try PortalRig(limits: limits)
        let a = try p.rig.app(), b = try p.rig.app()
        let invalid = ascii("org.freedesktop.DBus.Error.InvalidArgs")
        for bad in ["", "a/b", "a.b", "a-b", "é", String(repeating: "a", count: 65), "a b"] {
            #expect(p.open(a, "https://x.org/", token: bad)?.errorName == invalid, "token \(bad)")
        }
        #expect(p.open(a, "https://x.org/", extra: [("handle_token", .uint32(1))])?.errorName == invalid)
        #expect(handle(p.open(a, "https://x.org/", token: "one")) != nil)
        #expect(p.open(a, "https://x.org/", token: "one")?.errorName == invalid, "a token already open")
        #expect(handle(p.open(b, "https://x.org/", token: "one")) != nil, "another connection's path differs")
        #expect(handle(p.open(a, "https://x.org/", token: "two")) != nil)
        #expect(handle(p.open(a, "https://x.org/")) != nil)
        #expect(p.open(a, "https://x.org/")?.errorName == ascii("org.freedesktop.DBus.Error.LimitsExceeded"))
        #expect(handle(p.open(b, "https://x.org/")) != nil, "the limit is each connection's own")
        p.backend.held[0](true, "")
        #expect(handle(p.open(a, "https://x.org/")) != nil, "a finished request frees its place")
    }

    @Test func oversizeAndMalformedCallsAreRefused() throws {
        var limits = PortalLimits()
        limits.maxOptions = 4
        let p = try PortalRig(limits: limits)
        let a = try p.rig.app()
        let invalid = ascii("org.freedesktop.DBus.Error.InvalidArgs")
        let long = "https://example.org/" + String(repeating: "a", count: 4096)
        #expect(p.open(a, long)?.errorName == invalid)
        #expect(handle(p.open(a, String(long.prefix(4096)))) != nil, "exactly the limit is taken")
        #expect(p.open(a, "https://x.org/", extra: (0..<5).map { ("k\($0)", .uint32(0)) })?.errorName == invalid)
        #expect(p.open(a, "https://x.org/", extra: [(String(repeating: "k", count: 65), .uint32(0))])?.errorName == invalid)
        #expect(p.open(a, "https://x.org/", extra: [("s", str(String(repeating: "v", count: 4097)))])?.errorName == invalid)
        let call = { (body: [DBusValue]) in p.call(a, "org.freedesktop.portal.OpenURI", "OpenURI", body)?.errorName }
        #expect(call([]) == invalid)
        #expect(call([str(""), str("https://x.org/")]) == invalid)
        #expect(call([.uint32(1), str("https://x.org/"), options()]) == invalid)
        #expect(call([str(String(repeating: "w", count: 257)), str("https://x.org/"), options()]) == invalid)
        #expect(call([str(""), str("https://x.org/"), .array(.string, [])]) == invalid)
        #expect(p.backend.asked.count == 1)
    }

    @Test func aFlaggedNoReplyCallIsAnswered_NeverStarted() throws {
        let p = try PortalRig()
        let a = try p.rig.app()
        let s = a.nextSerial()
        a.send(Message(type: .methodCall, serial: s, flags: .noReplyExpected, path: desktopPath,
                       interface: "org.freedesktop.portal.OpenURI", member: "OpenURI", destination: desktop,
                       body: [str(""), str("https://x.org/"), options(token: "q")]))
        p.rig.settle()
        #expect(a.reply(to: s) == nil)
    }
}

struct FileManagerTests {
    private let name = "org.freedesktop.FileManager1"
    private let path = "/org/freedesktop/FileManager1"
    private let kinds: [String: PortalFileKind] = ["/a/f.txt": .file, "/a": .directory, "/a/b": .directory,
                                                   "/dev/null": .other]

    private func show(_ p: PortalRig, _ a: FakeApp, _ member: String, _ uris: [String]) -> Message? {
        p.call(a, "org.freedesktop.FileManager1", member, [strings(uris), str("")], path: path, to: name)
    }

    @Test func foldersAreShownAndItemsAreShownSelectedInTheirFolders() throws {
        let p = try PortalRig(kinds: kinds)
        let a = try p.rig.app()
        #expect(show(p, a, "ShowFolders", ["file:///a/b", "file:///a", "file:///a/b"])?.type == .methodReturn)
        #expect(show(p, a, "ShowItems", ["file:///a/f.txt"])?.type == .methodReturn)
        #expect(show(p, a, "ShowItemProperties", ["file:///a/f.txt", "file:///a/b"])?.type == .methodReturn)
        #expect(show(p, a, "ShowItems", ["file:///dev/null"])?.type == .methodReturn)
        #expect(p.backend.asked == [.reveal(["/a/b", "/a"]), .reveal(["/a/f.txt"]),
                                    .reveal(["/a/f.txt", "/a"]), .reveal(["/dev"])],
                "a folder in ShowItems is shown by its parent, which the Finder can't select in")
        #expect(p.backend.owners.count == 4)
    }

    @Test func badURIsAndMissingThingsAreRefused() throws {
        let p = try PortalRig(kinds: kinds)
        let a = try p.rig.app()
        let invalid = ascii("org.freedesktop.DBus.Error.InvalidArgs")
        #expect(show(p, a, "ShowFolders", ["https://example.org/"])?.errorName == invalid)
        #expect(show(p, a, "ShowFolders", ["file:///a", "file://other/a"])?.errorName == invalid)
        #expect(show(p, a, "ShowItems", ["file:///gone"])?.errorName == ascii("org.freedesktop.DBus.Error.FileNotFound"))
        #expect(show(p, a, "ShowItems", (0..<33).map { "file:///a/\($0)" })?.errorName == invalid, "too many")
        #expect(show(p, a, "ShowItems", ["file:///" + String(repeating: "a", count: 4100)])?.errorName == invalid)
        #expect(p.call(a, "org.freedesktop.FileManager1", "ShowItems", [str("file:///a"), str("")], path: path, to: name)?.errorName == invalid)
        #expect(show(p, a, "ShowItems", ["file:///gone", "file:///a/f.txt"])?.type == .methodReturn, "what exists is shown")
        #expect(p.backend.asked == [.reveal(["/a/f.txt"])])
        #expect(show(p, a, "ShowFolders", [])?.type == .methodReturn)
        #expect(p.call(a, "org.freedesktop.FileManager1", "Open", [], path: path, to: name)?.errorName
                == ascii("org.freedesktop.DBus.Error.UnknownMethod"))
        #expect(p.call(a, "org.freedesktop.FileManager1", "ShowItems", [], path: "/x", to: name)?.errorName
                == ascii("org.freedesktop.DBus.Error.UnknownObject"))
    }

    @Test func itIntrospectsAndIsOwnedByTheBridge() throws {
        let p = try PortalRig(kinds: kinds)
        let a = try p.rig.app()
        guard case .string(let xml)? = p.call(a, "org.freedesktop.DBus.Introspectable", "Introspect", [], path: path, to: name)?.body.first else {
            Issue.record("no XML"); return
        }
        #expect(String(decoding: xml, as: UTF8.self).contains("ShowItems"))
        let owner = a.callDriver("GetNameOwner", [str(name)])
        p.rig.settle()
        #expect(a.reply(to: owner)?.body == [.string(DBusServer.bridgeName)])
    }
}

/// `LaunchServicesBackend` against a fake `lsd` (and a fake Finder): the
/// steps in order, nothing waited for, nothing kept after a cancel.
struct LaunchServicesBackendTests {
    final class FakeLsd {
        var clock = 100.0
        var ends: [Int32] = []
        var finder: String?
        var finderOpens: [(String, [String])] = []
        let backend = LaunchServicesBackend()

        init() {
            backend.now = { [unowned self] in clock }
            backend.hooks.connectToLsd = { [unowned self] in
                let (mine, theirs) = try IPC.socketPair()
                ends.append(theirs)
                return mine
            }
            backend.hooks.finderService = { [unowned self] in finder }
        }

        deinit { for fd in ends { close(fd) } }

        /// The request the backend made on its latest connection, and the reply.
        func serve(_ reply: Msg) throws -> LaunchWire.Request {
            let fd = try #require(ends.last)
            var m = try IPC.receive(on: fd)
            m.closeFDs()
            try IPC.send(reply, on: fd)
            backend.ready(try #require(backend.watched.first).fd)
            return try LaunchWire.decodeRequest(m)
        }

        func found(_ id: String) -> Msg {
            LaunchWire.found(.init(identifier: id, name: id, path: "/apps/\(id)"))
        }
    }

    @Test func aLinkTakesTwoStepsAndNeitherWaits() throws {
        let lsd = FakeLsd()
        var result: (Bool, String)?
        lsd.backend.openLink("https://x.org/", scheme: "https", owner: 7) { result = ($0, $1) }
        #expect(result == nil)
        #expect(lsd.backend.jobCount == 1)
        #expect(try lsd.serve(lsd.found("web")) == .scheme("https"))
        #expect(result == nil, "the launch is still to come")
        #expect(try lsd.serve(LaunchWire.launched([42])) == .launch(.identifier("web"), files: ["https://x.org/"]))
        #expect(result?.0 == true)
        #expect(lsd.backend.jobCount == 0)
        #expect(lsd.backend.watched.isEmpty)
    }

    @Test func aDocumentAsksWhoOpensItThenLaunches() throws {
        let lsd = FakeLsd()
        var result: (Bool, String)?
        lsd.backend.openDocument("/a/b.txt", owner: 7) { result = ($0, $1) }
        #expect(try lsd.serve(lsd.found("words")) == .handler("/a/b.txt"))
        #expect(try lsd.serve(LaunchWire.refusal("no application can open it")) == .launch(.identifier("words"), files: ["/a/b.txt"]))
        #expect(result?.0 == false)
        #expect(result?.1.contains("no application can open it") == true)
    }

    @Test func aRefusedFirstStepEndsItAtOnce() throws {
        let lsd = FakeLsd()
        var result: (Bool, String)?
        lsd.backend.openLink("mailto:a@b.c", scheme: "mailto", owner: 7) { result = ($0, $1) }
        _ = try lsd.serve(LaunchWire.refusal("no application opens mailto: links"))
        #expect(result?.0 == false)
        #expect(lsd.ends.count == 1, "no second request was made")
    }

    @Test func silenceEndsAtTheDeadlineAndNeverBefore() throws {
        let lsd = FakeLsd()
        var results: [Bool] = []
        lsd.backend.openLink("https://x.org/", scheme: "https", owner: 7) { ok, _ in results.append(ok) }
        lsd.clock += LaunchServicesBackend.stepTimeout - 0.1
        lsd.backend.expire()
        #expect(results.isEmpty)
        #expect(lsd.backend.nextDeadline == 100 + LaunchServicesBackend.stepTimeout)
        lsd.clock += 0.2
        lsd.backend.expire()
        #expect(results == [false])
        #expect(lsd.backend.jobCount == 0 && lsd.backend.watched.isEmpty)
    }

    @Test func lsdThatIsNotThereOrHangsUpFailsTheStep() throws {
        let lsd = FakeLsd()
        lsd.backend.hooks.connectToLsd = { throw IPCError.closed }
        var results: [Bool] = []
        lsd.backend.openDocument("/a", owner: 1) { ok, _ in results.append(ok) }
        #expect(results == [false])
        let hung = FakeLsd()
        hung.backend.openDocument("/a", owner: 1) { ok, _ in results.append(ok) }
        close(hung.ends.removeLast())
        hung.backend.ready(try #require(hung.backend.watched.first).fd)
        #expect(results == [false, false])
        #expect(hung.backend.jobCount == 0)
    }

    @Test func aCancelledOwnerIsNeverToldAndItsSocketIsClosed() throws {
        let lsd = FakeLsd()
        var told = 0
        lsd.backend.openLink("https://x.org/", scheme: "https", owner: 7) { _, _ in told += 1 }
        lsd.backend.openLink("https://y.org/", scheme: "https", owner: 8) { _, _ in told += 1 }
        lsd.backend.cancel(owner: 7)
        #expect(lsd.backend.jobCount == 1 && lsd.backend.watched.count == 1)
        lsd.clock += 10
        lsd.backend.expire()
        #expect(told == 1, "only the other owner's step ended")
    }

    @Test func atMostSomeStepsAreUnderWay() throws {
        let lsd = FakeLsd()
        var refused = 0
        for _ in 0..<(LaunchServicesBackend.maxJobs + 3) {
            lsd.backend.openLink("https://x.org/", scheme: "https", owner: 1) { ok, why in if !ok, why.contains("too many") { refused += 1 } }
        }
        #expect(lsd.backend.jobCount == LaunchServicesBackend.maxJobs)
        #expect(refused == 3)
    }

    @Test func theFinderIsAskedOverItsServiceOrStartedByLsd() throws {
        let lsd = FakeLsd()
        var result: (Bool, String)?
        lsd.backend.reveal(["/a"], owner: 1) { result = ($0, $1) }
        // No Finder runs: lsd starts it with the folder.
        #expect(try lsd.serve(LaunchWire.launched([5])) == .launch(.identifier("com.otorongo.finder"), files: ["/a"]))
        #expect(result?.0 == true)
        lsd.finder = "menus.com.otorongo.finder.9"
        var asked: (String, [String])?
        lsd.backend.hooks.beginFinderOpen = { service, files in
            asked = (service, files)
            throw MenuWireError.service("not here")
        }
        result = nil
        lsd.backend.reveal(["/b"], owner: 1) { result = ($0, $1) }
        #expect(asked?.0 == "menus.com.otorongo.finder.9" && asked?.1 == ["/b"])
        #expect(result?.0 == false, "a Finder that can't be asked is a failure, not a wait")
        #expect(lsd.ends.count == 1)
    }
}


/// GDBus proxies call the owner's unique name, not the well-known one, so a
/// service must claim its objects' paths (found live with `notify-send`).
struct UniqueNameCallTests {
    @Test func theDesktopAndTheFileManagerAnswerACallToTheBridgesUniqueName() throws {
        let p = try PortalRig()
        let a = try p.rig.app()
        let portal = p.call(a, "org.freedesktop.DBus.Peer", "Ping", to: ":1.0")
        let files = p.call(a, "org.freedesktop.DBus.Peer", "Ping", path: "/org/freedesktop/FileManager1", to: ":1.0")
        let stray = p.call(a, "org.freedesktop.DBus.Peer", "Ping", path: "/elsewhere", to: ":1.0")
        #expect(portal?.type == .methodReturn)
        #expect(files?.type == .methodReturn)
        #expect(stray?.errorName == ascii(Driver.Error.unknownObject))
    }
}
