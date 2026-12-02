// SPDX-License-Identifier: BSD-2-Clause
//
// `lsd` and `open`, run as programs, and the messages between them.

import Foundation
import Testing
@testable import LaunchServicesCore
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import OtoPlatform

/// The build products' directory: where the test runner itself is.
private func product(_ name: String) -> String {
    var directory = URL(fileURLWithPath: CommandLine.arguments[0]).resolvingSymlinksInPath()
    while directory.path != "/" {
        directory.deleteLastPathComponent()
        let candidate = directory.appendingPathComponent(name).path
        if Application.isExecutableFile(candidate) { return candidate }
    }
    return name
}

@Suite struct LaunchWireTests {
    @Test func aRequestComesBackAsItWasSent() throws {
        for request: LaunchWire.Request in [.find(.name("Draw")), .launch(.identifier("a.b"), files: []),
                                            .launch(.path("/x.app"), files: ["/a", "file:///b"]),
                                            .identifyAll([1, 2, 3]), .handler("/a/b.txt"), .list(offset: 3), .scheme("https")] {
            #expect(try LaunchWire.decodeRequest(LaunchWire.encode(request)) == request)
        }
    }

    @Test func whatIsNotARequestIsRefused() throws {
        var two = try LaunchWire.encode(.find(.name("a")))
        two.set("identifier", "b")
        var none = Msg()
        none.set("method", "find")
        var unknown = Msg()
        unknown.set("method", "quit")
        unknown.set("name", "a")
        var junk = try LaunchWire.encode(.launch(.name("a"), files: []))
        junk.set("name", String(repeating: "a", count: LaunchWire.maxTextBytes + 1))
        for message in [two, none, unknown, junk] {
            #expect(throws: IPCError.self) { try LaunchWire.decodeRequest(message) }
        }
        let many = (0...LaunchWire.maxFiles).map { "/\($0)" }
        #expect(throws: IPCError.self) { try LaunchWire.encode(.launch(.name("a"), files: many)) }
        var service = LaunchService(index: Tree().index, launcher: Launcher(home: "/"))
        #expect(service.reply(to: two).bool("ok") == false)
    }

    @Test func aRequestAboutNoProcessOrTooManyIsRefused() throws {
        var none = Msg()
        none.set("method", "identify-all")
        var many = none
        for n in 0...LaunchWire.maxProcesses { many.set("pid\(n)", UInt64(n + 1)) }
        var zero = none
        zero.set("pid0", UInt64(0))
        for message in [none, many, zero] {
            #expect(throws: IPCError.self) { try LaunchWire.decodeRequest(message) }
        }
        #expect(throws: IPCError.self) { try LaunchWire.encode(.identifyAll([])) }
    }

    /// A reply never outgrows a record: it stops, says how far it got, and
    /// every part of it fits.
    @Test func aReplyAboutManyLargeApplicationsStopsEarly() throws {
        let long = String(repeating: "a", count: LaunchWire.maxTextBytes)
        let pids = (1...Int32(LaunchWire.maxProcesses)).map { $0 }
        let reply = try LaunchWire.identified(pids) { pid in
            pid == 2 ? nil : LaunchWire.Application(identifier: long, name: long, path: long, icon: long)
        }
        let answered = try #require(reply.uint64("answered"))
        #expect(answered > 1 && answered < UInt64(pids.count))
        #expect(try reply.pack().count <= IPC.maxRecord)
        #expect(reply.bytes("app0") != nil && reply.bytes("app1") == nil && reply.bytes("app2") != nil)
        #expect(reply.bytes("app\(answered)") == nil)
    }

    /// What `lsd` gives as an application's path can be given back to it: for
    /// a port, that is its desktop entry. An entry it hasn't indexed, which
    /// would name any command, is still refused.
    @Test func anApplicationIsFoundByThePathItWasGivenAs() throws {
        let tree = Tree()
        tree.entry("share/applications/port.desktop", name: "Port", exec: "/bin/true")
        tree.entry("elsewhere/other.desktop", name: "Other", exec: "/bin/true")
        var service = LaunchService(index: tree.index, launcher: Launcher(home: tree.root))
        let found = service.reply(to: try LaunchWire.encode(.find(.name("Port"))))
        let path = try #require(found.string("path"))
        #expect(path.hasSuffix(".desktop"))
        #expect(service.reply(to: try LaunchWire.encode(.find(.path(path)))).string("identifier")
                == found.string("identifier"))
        let other = LaunchWire.Target.path(tree.root + "/elsewhere/other.desktop")
        #expect(service.reply(to: try LaunchWire.encode(.find(other))).bool("ok") == false)
    }

    @Test func aDocumentGoesToWhatSaysItOpensItBundlesFirst() throws {
        let tree = Tree()
        tree.entry("share/applications/words.desktop", name: "Words", exec: "/bin/true %f",
                   extra: "MimeType=text/plain;\n")
        tree.entry("share/applications/code.desktop", name: "Code", exec: "/bin/true %f",
                   extra: "MimeType=text/x-csrc;\n")
        tree.bundle("Applications/Pictures.app", identifier: "pictures", extra: """
            <key>CFBundleDocumentTypes</key><array><dict>
            <key>CFBundleTypeExtensions</key><array><string>PNG</string><string>*</string></array>
            </dict></array>
            """)
        var service = LaunchService(index: tree.index, launcher: Launcher(home: tree.root))
        func handler(_ file: String) throws -> String? {
            service.reply(to: try LaunchWire.encode(.handler(file))).string("identifier")
        }
        #expect(try handler("/x/notes.TXT") == "words")
        #expect(try handler("/x/main.c") == "code", "its own type before plain text")
        #expect(try handler("/x/script.py") == "words", "text goes to what reads text")
        #expect(try handler("/x/photo.png") == "pictures")
        // Nothing opens what has no type, or a program; nothing is run for it.
        for file in ["/x/photo.jpg", "/x/program", "/x/.txt", "/x/x.desktop", "/x/y.unknown"] {
            #expect(try handler(file) == nil, "\(file)")
        }
    }

    @Test func aSchemeGoesToWhatSaysItHandlesIt() throws {
        let tree = Tree()
        tree.entry("share/applications/web.desktop", name: "Web", exec: "/bin/true %u",
                   extra: "MimeType=x-scheme-handler/http;x-scheme-handler/https;\n")
        var service = LaunchService(index: tree.index, launcher: Launcher(home: tree.root))
        func handler(_ scheme: String) throws -> String? {
            service.reply(to: try LaunchWire.encode(.scheme(scheme))).string("identifier")
        }
        #expect(try handler("https") == "web")
        #expect(try handler("mailto") == nil)
        for bad in ["", "Http", "1a", "a b", String(repeating: "a", count: 33)] {
            #expect(throws: IPCError.self) { try LaunchWire.encode(.scheme(bad)) }
        }
    }

    @Test func theListComesInPagesThatEachFit() throws {
        let long = String(repeating: "n", count: LaunchWire.maxTextBytes)
        let all = (0..<40).map {
            LaunchWire.Application(identifier: "\($0)", name: long, path: long, icon: long)
        }
        var seen = 0, pages = 0, more = true
        while more, pages < 50 {
            let reply = try LaunchWire.listed(all, from: seen)
            #expect(try reply.pack().count <= IPC.maxRecord)
            var count = 0
            while reply.bytes("app\(count)") != nil { count += 1 }
            seen += count
            pages += 1
            more = reply.bool("more") == true
        }
        #expect(seen == all.count && pages > 1)
    }

    @Test func anApplicationInstalledSinceTheLastLookIsFound() throws {
        let tree = Tree()
        var service = LaunchService(index: tree.index, launcher: Launcher(home: tree.root))
        let find = try LaunchWire.encode(.find(.identifier("new")))
        #expect(service.reply(to: find).bool("ok") == false)
        let path = tree.bundle("Applications/New.app", identifier: "new")
        #expect(service.reply(to: find).string("path") == path)
        try FileManager.default.removeItem(atPath: path)
        #expect(service.reply(to: find).bool("ok") == false, "and one removed is gone")
    }
}

@Suite struct LaunchDaemonTests {
    /// `open` asks `lsd`, which starts the application, and **none of what
    /// `lsd` holds reaches it** (D7): here `lsd` has an inherited descriptor
    /// 3, as `loginwindow` passes them, and the variables that name one. No
    /// bootstrapd: the name is a socket in the runtime directory.
    @Test func openStartsAnApplicationThatInheritsNoPrivilege() throws {
        let tree = Tree()
        // One line, once: descriptors 3 to 9 open in the application, and
        // the variables.
        tree.bundle("Applications/Spy.app", identifier: "org.example.spy", script: """
            #!/bin/sh
            open=
            for n in 3 4 5 6 7 8 9; do (eval "true >&$n") 2>/dev/null && open="$open $n"; done
            echo "socket=${WAYLAND_SOCKET:-none} grant=${OTO_BOOTSTRAP_FD:-none} open=[$open]" > "$1"
            """)
        let environment = ["XDG_RUNTIME_DIR": tree.root, "OTO_RUNTIME_DIR": tree.root + "/run",
                           "OTO_APPLICATION_DIRS": tree.root + "/Applications", "HOME": tree.root,
                           "XDG_DATA_HOME": tree.root + "/none", "XDG_DATA_DIRS": tree.root + "/none",
                           "WAYLAND_SOCKET": "3"]
        let held = open("/dev/null", O_RDWR | O_CLOEXEC)
        defer { close(held) }
        let daemon = try Spawn.supervised([product("lsd")], environment: environment, passing: [held])
        defer { try? daemon.signal(SIGTERM) }
        let socket = tree.root + "/run/\(LaunchWire.serviceName).sock"
        let end = Date().addingTimeInterval(0.5)
        // Ready when it accepts a connection, not when the file is there.
        while (try? IPC.connect(path: socket)) == nil, Date() < end { usleep(2000) }
        let command = product("open")
        let out = tree.root + "/said"
        let ran = Spawn.run([command, "-a", "spy", out], environment: environment)
        #expect(ran.exitCode == 0, "\(ran.stderrText)")
        #expect(tree.read("said") == "socket=none grant=none open=[]")
        let missing = Spawn.run([command, "-b", "org.example.nothing"], environment: environment)
        #expect(missing.exitCode == 1 && missing.stderrText.contains("no such application"), "\(missing.stderrText)")
    }

    /// A real `lsd` answers for a full request, though it knows none of them.
    @Test func lsdAnswersForAFullRequest() throws {
        let tree = Tree()
        let environment = ["XDG_RUNTIME_DIR": tree.root, "OTO_RUNTIME_DIR": tree.root + "/run",
                           "OTO_APPLICATION_DIRS": tree.root + "/Applications", "HOME": tree.root,
                           "XDG_DATA_HOME": tree.root + "/none", "XDG_DATA_DIRS": tree.root + "/none"]
        let daemon = try Spawn.supervised([product("lsd")], environment: environment, passing: [])
        defer { try? daemon.signal(SIGTERM) }
        let socket = tree.root + "/run/\(LaunchWire.serviceName).sock"
        let end = Date().addingTimeInterval(0.5)
        while (try? IPC.connect(path: socket)) == nil, Date() < end { usleep(2000) }
        let pids = (0..<Int32(LaunchWire.maxProcesses)).map { 0x7FFF_0000 + $0 }
        var request = try LaunchWire.encode(.identifyAll(pids))
        defer { request.closeFDs() }
        let client = try IPC.connect(path: socket)
        try IPC.send(request, on: client.raw)
        var reply = try IPC.receive(on: client.raw)
        reply.closeFDs()
        #expect(reply.uint64("answered") == UInt64(LaunchWire.maxProcesses))
    }

    /// The names the launcher withholds are the ones the session uses.
    @Test func whatNamesAPrivilegeIsWithheld() {
        #expect(Launcher.withheld.isSuperset(of: ["WAYLAND_SOCKET", Bootstrap.grantVariable]))
    }
}
