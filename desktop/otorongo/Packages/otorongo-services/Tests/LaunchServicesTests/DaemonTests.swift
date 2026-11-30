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
                                            .launch(.path("/x.app"), files: ["/a", "file:///b"])] {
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

    /// The names the launcher withholds are the ones the session uses.
    @Test func whatNamesAPrivilegeIsWithheld() {
        #expect(Launcher.withheld.isSuperset(of: ["WAYLAND_SOCKET", Bootstrap.grantVariable]))
    }
}
