// SPDX-License-Identifier: BSD-2-Clause
//
// The FileChooser portal (PHASE5 T3): a foreign application asks for a file
// and is answered with Otorongo's own panel. The bridge's half only: what it
// makes of the request, what it answers, and the backend that runs the panel
// program and reads what it says.

import Testing
import Foundation
import DBusWire
@_spi(Otorongo) @testable import DBusBridgeCore
@_spi(Otorongo) import OtoPlatform

#if canImport(Glibc)
import Glibc
#endif

private func str(_ s: String) -> DBusValue { .string(ascii(s)) }
private func opts(_ e: [(String, DBusValue)]) -> DBusValue {
    .array(PortalSettings.entryType, e.map { .dictEntry(key: str($0.0), value: .variant($0.1)) })
}

private struct ChooserRig {
    let rig: Rig
    let backend = FakeBackend()
    let service: PortalService

    init() throws {
        rig = try Rig()
        let server = rig.server
        service = PortalService(backend: backend, machineID: server.guid, send: { [weak server] m, id in server?.send(m, to: id) })
        #expect(server.register(service))
    }

    func call(_ a: FakeApp, _ member: String, title: String = "Open", _ options: [(String, DBusValue)] = []) -> Message? {
        let s = a.nextSerial()
        a.send(Message(type: .methodCall, serial: s, path: "/org/freedesktop/portal/desktop",
                       interface: "org.freedesktop.portal.FileChooser", member: member,
                       destination: "org.freedesktop.portal.Desktop", body: [str(""), str(title), opts(options)]))
        rig.settle()
        return a.reply(to: s)
    }

    func responses(_ a: FakeApp) -> [Message] {
        rig.settle()
        a.receive()
        let found = a.inbox.filter { $0.member == ascii("Response") }
        a.inbox.removeAll { $0.member == ascii("Response") }
        return found
    }
}

struct FileChooserPortalTests {
    @Test func openFileAsksThePanelAndAnswersWithURIs() throws {
        let p = try ChooserRig()
        let a = try p.rig.app()
        let r = p.call(a, "OpenFile", title: "Pick", [("multiple", .boolean(true)), ("accept_label", str("Choose")),
                                                       ("handle_token", str("t1"))])
        guard case .objectPath(let handle)? = r?.body.first else { Issue.record("no handle: \(String(describing: r))"); return }
        #expect(String(decoding: handle, as: UTF8.self).hasSuffix("/t1"))
        let asked = try #require(p.backend.choosers.first)
        #expect(asked.request.kind == .open && asked.request.multiple && asked.request.title == "Pick" && asked.request.acceptLabel == "Choose")
        asked.done(FileChooserResult(paths: [Array("/home/u/A b.txt".utf8)]), "")
        let got = p.responses(a)
        #expect(got.count == 1)
        guard case .uint32(0)? = got.first?.body.first, case .array(_, let entries)? = got.first?.body.last,
              case .dictEntry(.string(let k), .variant(.array(_, let uris)))? = entries.first else { Issue.record("bad response"); return }
        #expect(String(decoding: k, as: UTF8.self) == "uris")
        #expect(uris == [.string(ascii("file:///home/u/A%20b.txt"))])
    }

    @Test func cancelIsResponseOneWithNothing() throws {
        let p = try ChooserRig()
        let a = try p.rig.app()
        _ = p.call(a, "OpenFile")
        p.backend.choosers[0].done(nil, "")
        let got = p.responses(a)
        guard case .uint32(let code)? = got.first?.body.first, case .array(_, let entries)? = got.first?.body.last else { Issue.record("none"); return }
        #expect(code == 1 && entries.isEmpty)
    }

    @Test func aFailureIsResponseTwo() throws {
        let p = try ChooserRig()
        let a = try p.rig.app()
        _ = p.call(a, "OpenFile")
        p.backend.choosers[0].done(nil, "the program is not installed")
        guard case .uint32(let code)? = p.responses(a).first?.body.first else { Issue.record("none"); return }
        #expect(code == 2)
    }

    @Test func saveFileTakesTheNameFolderAndFilters() throws {
        let p = try ChooserRig()
        let a = try p.rig.app()
        let filters: DBusValue = .array(.structure([.string, .array(.structure([.uint32, .string]))]), [
            .structure([str("Text"), .array(.structure([.uint32, .string]), [.structure([.uint32(0), str("*.txt")]), .structure([.uint32(1), str("text/plain")])])]),
        ])
        _ = p.call(a, "SaveFile", title: "Save", [("current_name", str("Letter.txt")), ("current_folder", .bytes(Array("/home/u\0".utf8))),
                                                   ("filters", filters), ("multiple", .boolean(true))])
        let r = try #require(p.backend.choosers.first?.request)
        #expect(r.kind == .save && r.currentName == "Letter.txt" && r.currentFolder == Array("/home/u".utf8))
        #expect(r.filters.map(\.label) == ["Text"] && r.filters.first?.patterns == ["*.txt"], "only globs are kept")
        #expect(!r.multiple, "a save is for one name")
    }

    @Test func aCurrentFileGivesFolderAndName() throws {
        let p = try ChooserRig()
        let a = try p.rig.app()
        _ = p.call(a, "SaveFile", [("current_file", .bytes(Array("/home/u/docs/x.rtf\0".utf8)))])
        let r = try #require(p.backend.choosers.first?.request)
        #expect(r.currentFolder == Array("/home/u/docs".utf8) && r.currentName == "x.rtf")
    }

    @Test func saveFilesIsNotOffered() throws {
        let p = try ChooserRig()
        let a = try p.rig.app()
        #expect(p.call(a, "SaveFiles")?.errorName == ascii("org.freedesktop.DBus.Error.NotSupported"))
        #expect(p.backend.choosers.isEmpty)
    }

    @Test func malformedArgumentsAreRefused() throws {
        let p = try ChooserRig()
        let a = try p.rig.app()
        let s = a.nextSerial()
        a.send(Message(type: .methodCall, serial: s, path: "/org/freedesktop/portal/desktop",
                       interface: "org.freedesktop.portal.FileChooser", member: "OpenFile",
                       destination: "org.freedesktop.portal.Desktop", body: [str("")]))
        p.rig.settle()
        #expect(a.reply(to: s)?.errorName == ascii("org.freedesktop.DBus.Error.InvalidArgs"))
    }

    @Test func theVersionIsAdvertised() throws {
        let p = try ChooserRig()
        let a = try p.rig.app()
        let s = a.nextSerial()
        a.send(Message(type: .methodCall, serial: s, path: "/org/freedesktop/portal/desktop",
                       interface: "org.freedesktop.DBus.Properties", member: "Get",
                       destination: "org.freedesktop.portal.Desktop",
                       body: [str("org.freedesktop.portal.FileChooser"), str("version")]))
        p.rig.settle()
        #expect(a.reply(to: s)?.body == [.variant(.uint32(4))])
    }
}

struct FileChooserPanelProgramTests {
    @Test func theRequestBecomesACommandLine() {
        var r = FileChooserRequest()
        r.kind = .save; r.title = "Save it"; r.currentName = "a.txt"; r.currentFolder = Array("/tmp".utf8)
        r.filters = [("Text", ["*.txt", "*.md"])]
        #expect(PortalFileChooser.arguments(r) == ["save", "--title", "Save it", "--name", "a.txt", "--folder", "/tmp",
                                                   "--filter", "Text\u{1}*.txt\u{1}*.md"])
    }

    @Test func theAnswerIsBytesWithNULs() {
        let ok = Array("ok".utf8) + [0] + Array("/a/b".utf8) + [0] + [0x2F, 0xFF, 0xFE, 0]
        #expect(PortalFileChooser.parse(ok) == FileChooserResult(paths: [Array("/a/b".utf8), [0x2F, 0xFF, 0xFE]]))
        #expect(PortalFileChooser.parse(Array("cancel".utf8) + [0]) == nil)
        #expect(PortalFileChooser.parse(Array("ok".utf8) + [0]) == nil)
        #expect(PortalFileChooser.parse(Array("ok".utf8) + [0] + Array("relative".utf8) + [0]) == nil, "only absolute paths")
        #expect(PortalFileChooser.parse([]) == nil)
    }

    @Test func aPathThatIsNotUTF8IsPercentEncodedByByte() {
        #expect(PortalFileChooser.uri([0x2F, 0xFF, 0x61]) == Array("file:///%FFa".utf8))
    }

    /// The backend reads the program's pipe until it ends, with no blocking.
    @Test func theBackendReadsWhatTheProgramSays() throws {
        var ends: [Int32] = [0, 0]
        #expect(unsafe pipe(&ends) == 0)
        _ = fcntl(ends[0], F_SETFL, fcntl(ends[0], F_GETFL, 0) | O_NONBLOCK)
        let handle = LaunchServicesBackend.ChooserHandle(fd: ends[0], child: nil)
        var hooks = LaunchServicesBackend.Hooks()
        hooks.beginChooser = { _ in handle }
        let backend = LaunchServicesBackend(hooks: hooks)
        final class Box { var result: (FileChooserResult?, String)? }
        let box = Box()
        backend.chooseFiles(FileChooserRequest(), owner: 1) { box.result = ($0, $1) }
        #expect(box.result == nil && backend.jobCount == 1 && backend.watched.count == 1)
        let part = Array("ok".utf8) + [0] + Array("/x".utf8)
        _ = unsafe part.withUnsafeBytes { unsafe write(ends[1], $0.baseAddress, $0.count) }
        #expect(backend.ready(ends[0]) && box.result == nil, "half an answer waits")
        _ = unsafe [UInt8(0)].withUnsafeBytes { unsafe write(ends[1], $0.baseAddress, 1) }
        close(ends[1])
        #expect(backend.ready(ends[0]))
        #expect(box.result?.0 == FileChooserResult(paths: [Array("/x".utf8)]) && backend.jobCount == 0)
    }

    @Test func aProgramThatSaysNothingIsAFailureAndCancelIsNot() throws {
        for (said, why) in [([UInt8](), "the file chooser gave no answer"), (Array("cancel".utf8) + [0], "")] {
            var ends: [Int32] = [0, 0]
            #expect(unsafe pipe(&ends) == 0)
            _ = fcntl(ends[0], F_SETFL, fcntl(ends[0], F_GETFL, 0) | O_NONBLOCK)
            var hooks = LaunchServicesBackend.Hooks()
            let handle = LaunchServicesBackend.ChooserHandle(fd: ends[0], child: nil)
            hooks.beginChooser = { _ in handle }
            let backend = LaunchServicesBackend(hooks: hooks)
            final class Box { var result: (FileChooserResult?, String)? }
            let box = Box()
            backend.chooseFiles(FileChooserRequest(), owner: 1) { box.result = ($0, $1) }
            if !said.isEmpty { _ = unsafe said.withUnsafeBytes { unsafe write(ends[1], $0.baseAddress, $0.count) } }
            close(ends[1])
            _ = backend.ready(ends[0])
            #expect(box.result?.0 == nil && box.result?.1 == why)
        }
    }

    @Test func aMissingProgramIsAnError() {
        var hooks = LaunchServicesBackend.Hooks()
        hooks.beginChooser = { _ in throw SystemError("no program", errno: ENOENT) }
        let backend = LaunchServicesBackend(hooks: hooks)
        final class Box { var result: (FileChooserResult?, String)? }
        let box = Box()
        backend.chooseFiles(FileChooserRequest(), owner: 1) { box.result = ($0, $1) }
        #expect(box.result?.0 == nil && box.result?.1.hasPrefix("the file chooser:") == true && backend.jobCount == 0)
    }

    @Test func aTimedOutPanelIsDroppedAndCancelForgetsIt() throws {
        var ends: [Int32] = [0, 0]
        #expect(unsafe pipe(&ends) == 0)
        _ = fcntl(ends[0], F_SETFL, fcntl(ends[0], F_GETFL, 0) | O_NONBLOCK)
        var hooks = LaunchServicesBackend.Hooks()
        let handle = LaunchServicesBackend.ChooserHandle(fd: ends[0], child: nil)
        hooks.beginChooser = { _ in handle }
        let backend = LaunchServicesBackend(hooks: hooks)
        var t = 0.0
        backend.now = { t }
        final class Box { var result: (FileChooserResult?, String)? }
        let box = Box()
        backend.chooseFiles(FileChooserRequest(), owner: 7) { box.result = ($0, $1) }
        t = LaunchServicesBackend.chooserTimeout + 1
        backend.expire()
        #expect(box.result?.1 == "no answer in time" && backend.jobCount == 0)
        close(ends[1])
    }

    /// The real spawn: a stand-in for the panel program (a script) says its answer on its
    /// standard output, and the backend reads it through the pipe the way it will in the bridge.
    @Test func theRealSpawnReadsAProgramsStandardOutput() throws {
        let dir = URL(fileURLWithPath: NSHomeDirectory()).appendingPathComponent(".cache/otorongo-tmp/chooser-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let script = dir.appendingPathComponent("fake-chooser")
        try "#!/bin/sh\nprintf 'ok\\0/tmp/one\\0/tmp/two words\\0'\n".write(to: script, atomically: true, encoding: .utf8)
        #expect(chmod(script.path, 0o755) == 0)
        setenv("OTO_FILECHOOSER", script.path, 1)
        defer { unsetenv("OTO_FILECHOOSER") }
        let backend = LaunchServicesBackend()
        final class Box { var result: (FileChooserResult?, String)? }
        let box = Box()
        backend.chooseFiles(FileChooserRequest(), owner: 1) { box.result = ($0, $1) }
        var tries = 0
        while box.result == nil, tries < 200 {
            let fds = backend.watched
            if fds.isEmpty { break }
            var polled = fds
            _ = unsafe poll(&polled, nfds_t(polled.count), 20)
            for p in polled where p.revents != 0 { backend.ready(p.fd) }
            tries += 1
        }
        #expect(box.result?.0 == FileChooserResult(paths: [Array("/tmp/one".utf8), Array("/tmp/two words".utf8)]))
    }
}
