// SPDX-License-Identifier: BSD-2-Clause
//
// loginwindow's tests (PHASE2 P2.14). The policy and the layout are pure.
// The session tests run the supervisor against FakeWindowServer, with
// shell processes that are `sh -c` one-liners; they report through a FIFO
// the test reads with poll(2), so nothing here sleeps.

import Foundation
import Testing
@_spi(Otorongo) import OtoPlatform
@_spi(Otorongo) import OtoIPC
@_spi(Otorongo) import LoginWindowCore

// MARK: - Policy

@Suite struct RestartPolicyTests {
    @Test func quickFailuresBuildAStreakAndGiveUpPastTheBudget() {
        let p = RestartPolicy()
        var failures = 0
        for n in 1...5 {
            #expect(p.decide(ranFor: 0.1, previousFailures: failures) == .restart(consecutiveFailures: n))
            failures = n
        }
        #expect(p.decide(ranFor: 0.1, previousFailures: failures) == .giveUp(consecutiveFailures: 6))
    }

    @Test func aHealthyRunClearsTheStreak() {
        #expect(RestartPolicy().decide(ranFor: 5, previousFailures: 4) == .restart(consecutiveFailures: 1))
        #expect(RestartPolicy().decide(ranFor: 4.99, previousFailures: 4) == .restart(consecutiveFailures: 5))
    }
}

// MARK: - Layout and environment

@Suite struct SessionLayoutTests {
    let layout = SessionLayout(runtimeDir: "/run/user/1000")

    @Test func socketsLiveInTheOtorongoDirectory() {
        #expect(layout.waylandSocket == "/run/user/1000/otorongo/wayland-0")
        #expect(layout.privilegedSocket == "/run/user/1000/otorongo/wayland-privileged")
    }

    @Test func everyChildIsToldTheDisplayAndGTKIsLeftToChooseItsFrame() {
        let env = layout.environment(for: ComponentSpec(name: "app", argv: ["true"]))
        #expect(env["GTK_CSD"] == nil)
        #expect(env["WAYLAND_DISPLAY"] == layout.waylandSocket)
        #expect(env["XDG_RUNTIME_DIR"] == "/run/user/1000")
        #expect(env["WAYLAND_SOCKET"] == nil)
    }

    /// GTK finds its session "bus" here: `dbus-bridge` listens at this path,
    /// which is in the same directory as the other sockets (S6.2).
    @Test func everyChildIsToldWhereTheBridgeListensAsItsSessionBus() {
        #expect(layout.dbusSocket == "/run/user/1000/otorongo/bus")
        let env = layout.environment(for: ComponentSpec(name: "app", argv: ["true"]))
        #expect(env["DBUS_SESSION_BUS_ADDRESS"] == "unix:path=/run/user/1000/otorongo/bus")
    }

    @Test func onlyAShellProcessGetsThePrivilegedConnectionAndNeverItsPath() {
        let env = layout.environment(for: ComponentSpec(name: "Dock", argv: ["true"], privileged: true))
        #expect(env["WAYLAND_SOCKET"] == "3")
        #expect(env["WAYLAND_DISPLAY"] == layout.waylandSocket)     // for what it launches
        #expect(!env.values.contains(layout.privilegedSocket))
    }

    @Test func theWindowServerIsToldWhereToListen() {
        #expect(layout.windowServerArguments(executable: "/ws", headless: true)
                == ["/ws", "headless", "--socket", layout.waylandSocket, "--privileged-socket", layout.privilegedSocket])
        #expect(layout.windowServerArguments(executable: "/ws", headless: false)[1] == "run")
    }

    @Test func withoutXDGRuntimeDirAPrivateOneIsMade() throws {
        let tmp = try TempDir()
        let l = try SessionLayout.prepare(environment: ["TMPDIR": tmp.path + "/"])
        #expect(l.runtimeDir == tmp.path + "/otorongo-runtime-\(geteuid())")
        for dir in [l.runtimeDir, l.socketDir] {
            var st = stat()
            #expect(lstat(dir, &st) == 0 && st.st_mode & S_IFMT == S_IFDIR && st.st_mode & 0o777 == 0o700)
        }
    }

    @Test func aSymbolicLinkInPlaceOfTheRuntimeDirIsRefused() throws {
        let tmp = try TempDir()
        #expect(symlink("/tmp", tmp.path + "/otorongo-runtime-\(geteuid())") == 0)
        #expect(throws: SystemError.self) { try SessionLayout.prepare(environment: ["TMPDIR": tmp.path]) }
    }
}

@Suite struct LoginItemsTests {
    @Test func pathsComeFromAutoLaunchedApplicationDictionary() throws {
        let tmp = try TempDir()
        let file = tmp.path + "/loginwindow.plist"
        let plist: [String: Any] = ["AutoLaunchedApplicationDictionary": [["Path": "/a", "Hide": false], ["Hide": true], ["Path": "/b"]]]
        try PropertyListSerialization.data(fromPropertyList: plist, format: .xml, options: 0).write(to: URL(fileURLWithPath: file))
        #expect(LoginItems.paths(fromPlistAt: file) == ["/a", "/b"])
        #expect(LoginItems.paths(fromPlistAt: tmp.path + "/missing.plist") == [])
    }
}

// MARK: - Readiness

@Suite struct ReadinessTests {
    /// A socket that is bound but not listening is not ready; the same one
    /// listening is.
    @Test func readinessIsAConnectionNotAFile() throws {
        let tmp = try TempDir()
        let path = tmp.path + "/s"
        let fd = try boundSocket(path)
        defer { close(fd) }
        #expect(FileManager.default.fileExists(atPath: path))
        #expect(!socketAccepts(path))
        #expect(listen(fd, 1) == 0)
        #expect(socketAccepts(path))
    }
}

// MARK: - Launch agents

@Suite struct LaunchAgentTests {
    private func plist(_ body: String) -> Data {
        Data("<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\(body)</dict></plist>".utf8)
    }
    private let program = "<key>ProgramArguments</key><array><string>/bin/echo</string><string>-n</string></array>"
    private let label = "<key>Label</key><string>org.example.agent</string>"
    private let service = "<key>MachServices</key><dict><key>org.example.service</key><true/></dict>"

    @Test func anAgentStartsOnDemandUnlessItIsKeptAlive() throws {
        let lazy = try #require(try LaunchAgent.parse(plist(label + program + service)))
        #expect(lazy == LaunchAgent(label: "org.example.agent", argv: ["/bin/echo", "-n"],
                                    serviceName: "org.example.service", keepAlive: false))
        let kept = try #require(try LaunchAgent.parse(plist(label + program + "<key>KeepAlive</key><true/>")))
        let made = LaunchAgent.components(for: [lazy, kept], besides: [])
        // The second has the first's label.
        #expect(made.components == [ComponentSpec(name: "org.example.agent", argv: ["/bin/echo", "-n"],
                                                  serviceName: "org.example.service", onDemand: true)])
        #expect(made.complaints.count == 1)
        #expect(LaunchAgent.components(for: [kept], besides: []).components.first?.onDemand == false)
        #expect(try LaunchAgent.parse(plist(label + program + service + "<key>Disabled</key><true/>")) == nil)
    }

    @Test func theCommandLinesServicesComeBeforeAnAgents() throws {
        let agent = try #require(try LaunchAgent.parse(plist(label + program + service)))
        let named = ComponentSpec(name: "other", argv: ["/bin/cat"], serviceName: "org.example.service")
        #expect(LaunchAgent.components(for: [agent], besides: [named]).components.isEmpty)
    }

    @Test func whatCantBeStartedAsSaidIsRefused() {
        let bad = [
            program + service,                                                    // no label
            "<key>Label</key><string>a,b</string>" + program + service,
            label + service,                                                      // no program
            label + "<key>ProgramArguments</key><array><string>echo</string></array>" + service,
            label + program,                                                      // nothing starts it
            label + program + "<key>MachServices</key><dict><key>a.b</key><true/><key>c.d</key><true/></dict>",
            label + program + "<key>MachServices</key><dict><key>menus.x.42</key><true/></dict>",
            label + program + service + "<key>KeepAlive</key><dict/>",
        ]
        for body in bad {
            #expect(throws: LaunchAgent.Problem.self, "\(body)") { try LaunchAgent.parse(plist(body)) }
        }
        #expect(throws: LaunchAgent.Problem.self) { try LaunchAgent.parse(Data("bplist00".utf8)) }
        #expect(throws: LaunchAgent.Problem.self) { try LaunchAgent.parse(Data()) }
        #expect(throws: LaunchAgent.Problem.self) {
            try LaunchAgent.parse(Data(repeating: 0x20, count: 70_000))
        }
    }

    @Test func aDirectorysPlistsAreReadInOrderAndWhatIsWrongIsSaid() throws {
        let dir = try TempDir()
        for (file, name) in [("b.plist", "two"), ("a.plist", "one")] {
            let body = "<key>Label</key><string>\(name)</string>" + program + "<key>KeepAlive</key><true/>"
            #expect(FileManager.default.createFile(atPath: dir.path + "/" + file, contents: plist(body)))
        }
        #expect(FileManager.default.createFile(atPath: dir.path + "/c.plist", contents: Data("no".utf8)))
        #expect(FileManager.default.createFile(atPath: dir.path + "/notes.txt", contents: Data("no".utf8)))
        #expect(mkfifo(dir.path + "/d.plist", 0o600) == 0)   // holds nothing up
        let found = LaunchAgent.load(directory: dir.path)
        #expect(found.agents.map(\.label) == ["one", "two"])
        #expect(found.complaints.count == 2)
        #expect(LaunchAgent.load(directory: dir.path + "/absent").agents.isEmpty)
    }
}

// MARK: - Sessions

@Suite(.serialized) struct SessionTests {
    @Test func theShellStartsInOrderWithItsEnvironmentAndEndsOnLogOut() throws {
        let s = try Harness()
        let report = "printf '%s %s %s %s\\n' \"$NAME\" \"${GTK_CSD:-unset}\" \"$WAYLAND_SOCKET\" \"$({ : <&3; } 2>/dev/null && echo fd3)\" > \(s.fifo)"
        let shell = ["one", "two"].map {
            ComponentSpec(name: $0, argv: ["sh", "-c", report + "; exec cat <&3 >/dev/null"],
                          environment: ["NAME": $0], privileged: true)
        }
        let item = try s.script("item", "printf 'item %s\\n' \"${GTK_CSD:-unset}\" > \(s.fifo)")
        let sup = s.supervisor(shell, loginItems: [item])
        let done = s.runInBackground(sup)

        let lines = try s.readLines(3)
        // They are started in order but run at once, so they may report in
        // any: the login item can be quicker than a component.
        #expect(lines.sorted() == ["item unset", "one unset 3 fd3", "two unset 3 fd3"])

        var status = Msg(); status.set("method", "status")
        let reply = try s.call(status)
        #expect(reply.string("components") == "one=up(0),two=up(0)")
        var quit = Msg(); quit.set("method", "logout")
        #expect(try s.call(quit).bool("ok") == true)

        #expect(done.wait() == 0)
        #expect(sup.journal.filter { $0 == "one started" || $0 == "two started" } == ["one started", "two started"])
        let stops = sup.journal.filter { $0.hasPrefix("stopping") }
        #expect(stops == ["stopping two", "stopping one", "stopping the WindowServer"])
    }

    @Test func aCrashingShellProcessIsRestartedThenDisabledAndTheSessionGoesOn() throws {
        let s = try Harness()
        let sup = s.supervisor([ComponentSpec(name: "crashy", argv: ["false"], privileged: true)],
                               policy: RestartPolicy(maxConsecutiveFailures: 3, healthyRunSeconds: 60))
        let done = s.runInBackground(sup)
        try s.waitForStatus("crashy=disabled(3)")
        var quit = Msg(); quit.set("method", "logout")
        #expect(try s.call(quit).bool("ok") == true)
        #expect(done.wait() == 0)
        #expect(sup.journal.filter { $0 == "crashy started" }.count == 4)
        #expect(sup.journal.contains("crashy failed 4 times in a row; crashy is disabled"))
    }

    @Test func aComponentThatCantStartIsDisabledAndTheRestStart() throws {
        let s = try Harness()
        let sup = s.supervisor([
            ComponentSpec(name: "missing", argv: [s.dir.path + "/no-such-program"], privileged: true),
            ComponentSpec(name: "nameless", argv: ["true"], serviceName: "com.otorongo.pbs"),   // no bootstrapd
            ComponentSpec(name: "dock", argv: ["sh", "-c", "cat <&3 >/dev/null"], privileged: true),
        ])
        let done = s.runInBackground(sup)
        try s.waitForStatus("missing=disabled(0),nameless=disabled(0),dock=up(0)")
        var quit = Msg(); quit.set("method", "logout")
        _ = try s.call(quit)
        #expect(done.wait() == 0)
        #expect(sup.journal.contains { $0.hasPrefix("missing could not start") && $0.hasSuffix("; missing is disabled") })
        #expect(sup.journal.contains { $0.contains("there is no bootstrapd") && $0.hasSuffix("; nameless is disabled") })
    }

    @Test func nothingIsRestartedOnceTheWindowServerHasExited() throws {
        let s = try Harness(windowServerOptions: ["--exit-after-privileged", "1"])
        // It exits when the WindowServer closes its connection, as a real
        // shell process would.
        let sup = s.supervisor([ComponentSpec(name: "dock", argv: ["sh", "-c", "cat <&3 >/dev/null; exit 1"], privileged: true)])
        #expect(sup.run() == 0)
        #expect(sup.journal.filter { $0 == "dock started" }.count == 1)
        #expect(sup.journal.contains("the WindowServer exited; ending the session"))
        #expect(sup.ending == .died)
    }

    /// The system menu's items: the session ends in order, and loginwindow is told what to do with the machine.
    @Test(arguments: [("restart", SessionEnding.restart), ("shutdown", .shutDown)])
    func theSessionEndsForARestart(_ method: String, _ ending: SessionEnding) throws {
        let s = try Harness()
        let sup = s.supervisor([])
        let done = s.runInBackground(sup)
        var ask = Msg(); ask.set("method", method)
        #expect(try s.call(ask).bool("ok") == true)
        #expect(done.wait() == 0)
        #expect(sup.ending == ending && sup.journal.contains("stopping the WindowServer"))
    }

    @Test func theLoginWindowComesBackAfterALogOut() throws {
        let s = try Harness()
        let sup = s.supervisor([])
        let done = s.runInBackground(sup)
        var quit = Msg(); quit.set("method", "logout")
        _ = try s.call(quit)
        #expect(done.wait() == 0)
        #expect(sup.ending == .loggedOut)
        #expect(SessionEnding.loggedOut.startsOver(upFor: 0, autologin: true))
        #expect(SessionEnding.died.startsOver(upFor: 0, autologin: false))
        // One that logs itself in and dies at once would do it for ever.
        #expect(!SessionEnding.died.startsOver(upFor: 1, autologin: true))
        for ending: SessionEnding in [.stopped, .failed, .restart, .shutDown] {
            #expect(!ending.startsOver(upFor: 100, autologin: false))
        }
    }

    @Test func aWindowServerThatNeverListensEndsTheSessionAtOnce() throws {
        let s = try Harness(windowServerOptions: ["--fail"])
        let sup = s.supervisor([ComponentSpec(name: "dock", argv: ["true"], privileged: true)])
        #expect(sup.run() == 1)
        #expect(sup.journal.contains { $0.contains("exited before it accepted a connection") })
        #expect(!sup.journal.contains("dock started"))
    }

    // MARK: bootstrapd (PHASE3 P3.7)

    @Test func bootstrapdStartsFirstAndStopsLast() throws {
        let s = try Harness()
        let sup = s.supervisor([ComponentSpec(name: "dock", argv: ["sh", "-c", "cat <&3 >/dev/null"], privileged: true)],
                               bootstrapd: s.bootstrapd())
        let done = s.runInBackground(sup)
        var quit = Msg(); quit.set("method", "logout")
        _ = try s.call(quit)
        #expect(done.wait() == 0)
        let starts = sup.journal.filter { $0.hasSuffix("started") || $0.hasPrefix("bootstrapd started") || $0.hasPrefix("WindowServer started") }
        #expect(starts.first?.hasPrefix("bootstrapd started") == true)
        #expect(sup.journal.firstIndex(of: "bootstrapd is accepting connections")! <
                sup.journal.firstIndex { $0.hasPrefix("WindowServer started") }!)
        let stops = sup.journal.filter { $0.hasPrefix("stopping") }
        #expect(stops == ["stopping dock", "stopping the WindowServer", "stopping bootstrapd"])
    }

    @Test func aServiceIsGrantedItsSystemName() throws {
        let s = try Harness()
        let report = "printf 'service %s %s\\n' \"$OTO_BOOTSTRAP_FD\" \"$({ : <&3; } 2>/dev/null && echo fd3)\" > \(s.fifo)"
        let sup = s.supervisor([ComponentSpec(name: "pbs", argv: ["sh", "-c", report + "; exec cat <&3 >/dev/null"],
                                              serviceName: "com.otorongo.pbs")],
                               bootstrapd: s.bootstrapd())
        let done = s.runInBackground(sup)
        let lines = try s.readLines(2).sorted()
        #expect(lines == ["grant com.otorongo.pbs", "service 3 fd3"])
        var quit = Msg(); quit.set("method", "logout")
        _ = try s.call(quit)
        #expect(done.wait() == 0)
    }

    /// The privileged connection is 3 and the grant 4, each named by its
    /// variable (the S1 exit's shape; the real one is the smoke run).
    @Test func aShellServiceHasItsDisplayAsThreeAndItsGrantAsFour() throws {
        let s = try Harness()
        let report = "printf 'both %s %s %s\\n' \"$WAYLAND_SOCKET\" \"$OTO_BOOTSTRAP_FD\" \"$({ : <&3 && : <&4; } 2>/dev/null && echo fds)\" > \(s.fifo)"
        let sup = s.supervisor([ComponentSpec(name: "bar", argv: ["sh", "-c", report + "; exec cat <&3 >/dev/null"],
                                              privileged: true, serviceName: "com.otorongo.menubar")],
                               bootstrapd: s.bootstrapd())
        let done = s.runInBackground(sup)
        let lines = try s.readLines(2).sorted()
        #expect(lines == ["both 3 4 fds", "grant com.otorongo.menubar"])
        var quit = Msg(); quit.set("method", "logout")
        _ = try s.call(quit)
        #expect(done.wait() == 0)
    }

    @Test func bootstrapdExitingEndsTheSession() throws {
        let s = try Harness()
        let sup = s.supervisor([ComponentSpec(name: "pbs", argv: ["sh", "-c", "exec cat <&3 >/dev/null"],
                                              serviceName: "com.otorongo.pbs")],
                               bootstrapd: s.bootstrapd(["--exit-after-grants", "1"]))
        #expect(sup.run() == 1)
        #expect(sup.journal.contains("bootstrapd exited; ending the session"))
    }

    // MARK: On request (PHASE6 S3: the screen lock)

    @Test func theLockStartsWhenAskedOnceWhileUpAndIsNotRestartedWhenItLeaves() throws {
        let s = try Harness()
        // It reports, holds the privileged connection while it runs, and goes with it; a second one, asked
        // for while the first is up, must not start (the idle time asks again and again while locked).
        let sup = s.supervisor([ComponentSpec(name: "lock", argv: ["sh", "-c", "echo ran > \(s.fifo); exec cat <&3 >/dev/null"],
                                              privileged: true, onRequest: true)])
        let done = s.runInBackground(sup)
        try s.waitForStatus("lock=idle(0)")
        var lock = Msg(); lock.set("method", "lock")
        #expect(try s.call(lock).bool("ok") == true)
        #expect(try s.readLines(1) == ["ran"])
        try s.waitForStatus("lock=up(0)")
        #expect(try s.call(lock).bool("ok") == true)
        try s.waitForStatus("lock=up(0)")
        var quit = Msg(); quit.set("method", "logout")
        _ = try s.call(quit)
        #expect(done.wait() == 0)
        #expect(sup.journal.filter { $0 == "lock started" }.count == 1)
        #expect(sup.journal.contains("session is up (0 of 0 component(s) running)"))
    }

    @Test func aLockThatExitsCleanlyIsNotStartedAgainUnlessAskedAgain() throws {
        let s = try Harness()
        let sup = s.supervisor([ComponentSpec(name: "lock", argv: ["sh", "-c", "echo ran > \(s.fifo)"],
                                              privileged: true, onRequest: true)])
        let done = s.runInBackground(sup)
        var lock = Msg(); lock.set("method", "lock")
        for starts in 0 ... 1 {
            #expect(try s.call(lock).bool("ok") == true)
            #expect(try s.readLines(1) == ["ran"])
            try s.waitForStatus("lock=idle(\(starts))")
        }
        var quit = Msg(); quit.set("method", "logout")
        _ = try s.call(quit)
        #expect(done.wait() == 0)
        #expect(sup.journal.filter { $0 == "lock started" }.count == 2)
    }

    @Test func aSessionWithNoLockRefusesTheRequest() throws {
        let s = try Harness()
        let sup = s.supervisor([])
        let done = s.runInBackground(sup)
        try s.waitForStatus("")
        var lock = Msg(); lock.set("method", "lock")
        let reply = try s.call(lock)
        #expect(reply.bool("ok") == false && reply.string("error") == "this session has no screen lock")
        var quit = Msg(); quit.set("method", "logout")
        _ = try s.call(quit)
        #expect(done.wait() == 0)
    }

    // MARK: On demand (PHASE4 S4.4)

    @Test func aServiceOnDemandStartsWhenAskedForAndAgainWhenAskedAfterItExits() throws {
        let s = try Harness()
        // It reports, then goes.
        let sup = s.supervisor([ComponentSpec(name: "lazy", argv: ["sh", "-c", "echo ran > \(s.fifo)"],
                                              serviceName: "com.otorongo.lazy", onDemand: true)],
                               bootstrapd: s.bootstrapd())
        let done = s.runInBackground(sup)
        #expect(try s.readLines(1) == ["declare com.otorongo.lazy"])
        try s.waitForStatus("lazy=idle(0)")
        for restarts in 0 ... 1 {
            try s.ask("com.otorongo.lazy")
            #expect(try s.readLines(2).sorted() == ["grant com.otorongo.lazy", "ran"])
            // It exited, and nobody starts it unasked.
            try s.waitForStatus("lazy=idle(\(restarts))")
        }
        var quit = Msg(); quit.set("method", "logout")
        _ = try s.call(quit)
        #expect(done.wait() == 0)
        #expect(sup.journal.filter { $0 == "lazy started" }.count == 2)
        #expect(sup.journal.contains("session is up (0 of 0 component(s) running)"))
    }

    /// Asked for while the last one is still going (its name given up, its
    /// process not): it starts again once that one has gone, unasked again.
    @Test func aServiceAskedForWhileItEndsIsStartedAgain() throws {
        let s = try Harness()
        let marker = s.dir.path + "/ran-before"
        // The first run waits for a line from us; the second stays.
        let gate = s.dir.path + "/gate"
        #expect(mkfifo(gate, 0o600) == 0)
        // Both ends ours from the start, so that opening it never waits.
        let held = open(gate, O_RDWR | O_NONBLOCK | O_CLOEXEC)
        defer { close(held) }
        let body = "if [ -e \(marker) ]; then echo second > \(s.fifo); exec sleep 5; "
            + "else : > \(marker); echo first > \(s.fifo); read x < \(gate); fi"
        let sup = s.supervisor([ComponentSpec(name: "lazy", argv: ["sh", "-c", body],
                                              serviceName: "com.otorongo.lazy", onDemand: true)],
                               bootstrapd: s.bootstrapd())
        let done = s.runInBackground(sup)
        #expect(try s.readLines(1) == ["declare com.otorongo.lazy"])
        try s.ask("com.otorongo.lazy")
        #expect(try s.readLines(2).sorted() == ["first", "grant com.otorongo.lazy"])
        // loginwindow reads what bootstrapd says before its control socket,
        // so the ask is heard by the time the status is answered.
        try s.ask("com.otorongo.lazy")
        try s.waitForStatus("lazy=up(0)")
        _ = write(held, "go\n", 3)
        #expect(try s.readLines(2).sorted() == ["grant com.otorongo.lazy", "second"])
        var quit = Msg(); quit.set("method", "logout")
        _ = try s.call(quit)
        #expect(done.wait() == 0)
    }

    @Test func aServiceOnDemandThatKeepsFailingIsDisabledAndWithdrawn() throws {
        let s = try Harness()
        let sup = s.supervisor([ComponentSpec(name: "lazy", argv: ["false"], serviceName: "com.otorongo.lazy",
                                              onDemand: true)],
                               policy: RestartPolicy(maxConsecutiveFailures: 1, healthyRunSeconds: 60),
                               bootstrapd: s.bootstrapd())
        let done = s.runInBackground(sup)
        #expect(try s.readLines(1) == ["declare com.otorongo.lazy"])
        try s.ask("com.otorongo.lazy")
        #expect(try s.readLines(1) == ["grant com.otorongo.lazy"])
        try s.waitForStatus("lazy=idle(0)")
        try s.ask("com.otorongo.lazy")
        #expect(try s.readLines(2) == ["grant com.otorongo.lazy", "withdraw com.otorongo.lazy"])
        try s.waitForStatus("lazy=disabled(1)")
        var quit = Msg(); quit.set("method", "logout")
        _ = try s.call(quit)
        #expect(done.wait() == 0)
    }

    /// bootstrapd may ask only for what the session starts that way.
    @Test func onlyAServiceOnDemandCanBeAskedFor() throws {
        let s = try Harness()
        let sup = s.supervisor([ComponentSpec(name: "pbs", argv: ["sleep", "5"],   // the fake closes its grant
                                              serviceName: "com.otorongo.pbs")],
                               bootstrapd: s.bootstrapd())
        let done = s.runInBackground(sup)
        #expect(try s.readLines(1) == ["grant com.otorongo.pbs"])
        try s.ask("com.otorongo.pbs")
        try s.ask("com.otorongo.unknown")
        try s.waitForStatus("pbs=up(0)")
        var quit = Msg(); quit.set("method", "logout")
        _ = try s.call(quit)
        #expect(done.wait() == 0)
        #expect(sup.journal.filter { $0 == "pbs started" }.count == 1)
    }

    @Test func forceQuitAsksTheHook() throws {
        let s = try Harness()
        let sup = s.supervisor([])
        let asked = Box<[String]>([])
        sup.onForceQuit = { app in asked.value.append(app); return app == "org.example.Hung" }
        let done = s.runInBackground(sup)
        var fq = Msg(); fq.set("method", "force-quit"); fq.set("app", "org.example.Hung")
        #expect(try s.call(fq).bool("ok") == true)
        fq.set("app", "org.example.Fine")
        #expect(try s.call(fq).bool("ok") == false)
        var quit = Msg(); quit.set("method", "logout")
        _ = try s.call(quit)
        #expect(done.wait() == 0)
        #expect(asked.value == ["org.example.Hung", "org.example.Fine"])
    }
}

// MARK: - Helpers

final class Box<T>: @unchecked Sendable { var value: T; init(_ v: T) { value = v } }

/// A private directory under /tmp, short enough for socket paths, removed
/// afterwards.
final class TempDir {
    let path: String
    init() throws {
        var t = Array("\(scratchBase)/oto-lw-XXXXXX".utf8CString)
        guard let p = mkdtemp(&t) else { throw SystemError.last("mkdtemp") }
        path = String(cString: p)
    }
    deinit { try? FileManager.default.removeItem(atPath: path) }
}

func boundSocket(_ path: String) throws -> Int32 {
    #if os(Linux)
    let fd = socket(AF_UNIX, Int32(SOCK_STREAM.rawValue), 0)
    #else
    let fd = socket(AF_UNIX, SOCK_STREAM, 0)
    #endif
    var addr = sockaddr_un()
    addr.sun_family = sa_family_t(AF_UNIX)
    let bytes = Array(path.utf8)
    withUnsafeMutableBytes(of: &addr.sun_path) { raw in for (i, b) in bytes.enumerated() { raw[i] = b } }
    let rc = withUnsafePointer(to: &addr) {
        $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
    }
    guard fd >= 0, rc == 0 else { throw SystemError.last("bind \(path)") }
    return fd
}

/// One session's worth of scaffolding: a runtime directory, the fake
/// WindowServer, a FIFO the shell reports through, and the control socket.
final class Harness {
    let dir: TempDir
    let layout: SessionLayout
    let fifo: String
    let fifoFD: Int32
    let fifoWriter: Int32
    let control: String
    let windowServer: [String]

    init(windowServerOptions: [String] = []) throws {
        dir = try TempDir()
        layout = try SessionLayout.prepare(environment: ["XDG_RUNTIME_DIR": dir.path])
        fifo = dir.path + "/report"
        guard mkfifo(fifo, 0o600) == 0 else { throw SystemError.last("mkfifo") }
        // Read side open first (non-blocking), so writers never block on it.
        fifoFD = open(fifo, O_RDONLY | O_NONBLOCK | O_CLOEXEC)
        // And a write side of our own, so the FIFO never reads as closed
        // between one writer and the next.
        fifoWriter = open(fifo, O_WRONLY | O_NONBLOCK | O_CLOEXEC)
        control = layout.socketDir + "/loginwindow.sock"
        let exe = try Platform.selfExecutable()
        let fake = URL(fileURLWithPath: exe).deletingLastPathComponent().appendingPathComponent("FakeWindowServer").path
        windowServer = layout.windowServerArguments(executable: fake, headless: true) + windowServerOptions
    }

    /// The fake bootstrapd's command line, reporting grants to the FIFO.
    func bootstrapd(_ extra: [String] = []) -> [String] {
        let exe = (try? Platform.selfExecutable()) ?? ""
        let fake = URL(fileURLWithPath: exe).deletingLastPathComponent().appendingPathComponent("FakeBootstrapd").path
        return layout.bootstrapdArguments(executable: fake) + ["--report", fifo] + extra
    }

    func supervisor(_ shell: [ComponentSpec], loginItems: [String] = [],
                    policy: RestartPolicy = RestartPolicy(), bootstrapd: [String]? = nil) -> Supervisor {
        Supervisor(bootstrapd: bootstrapd, windowServer: windowServer, layout: layout, components: shell, loginItems: loginItems,
                   policy: policy, readinessTimeout: 0.9, controlPath: control, handleSignals: false, echo: false)
    }

    /// Have the fake bootstrapd ask loginwindow to start `name`.
    func ask(_ name: String) throws {
        let connection = try IPC.connect(path: layout.bootstrapSocket)
        var m = Msg()
        m.set("ask", name)
        try IPC.send(m, on: connection.raw)
        // It closes its end once it has sent the request on.
        var p = pollfd(fd: connection.raw, events: Int16(POLLIN), revents: 0)
        guard poll(&p, 1, 900) > 0 else { throw SystemError("ask", errno: ETIMEDOUT) }
    }

    /// Ask `status` until the components read `want`, for under a second.
    func waitForStatus(_ want: String) throws {
        let deadline = monotonicSeconds() + 0.8
        var last = ""
        while monotonicSeconds() < deadline {
            var status = Msg(); status.set("method", "status")
            last = (try? call(status))?.string("components") ?? last
            if last == want { return }
            usleep(2000)
        }
        Issue.record("status stayed \(last), wanted \(want)")
    }

    /// An executable shell script in the temporary directory.
    func script(_ name: String, _ body: String) throws -> String {
        let path = dir.path + "/" + name
        try ("#!/bin/sh\n" + body + "\n").write(toFile: path, atomically: true, encoding: .utf8)
        chmod(path, 0o755)
        return path
    }

    /// The next `count` lines written to the FIFO, waiting on it with poll.
    func readLines(_ count: Int) throws -> [String] {
        var buf: [UInt8] = []
        let deadline = monotonicSeconds() + 0.9
        while buf.filter({ $0 == 10 }).count < count {
            var p = pollfd(fd: fifoFD, events: Int16(POLLIN), revents: 0)
            let left = Int32(max(0, (deadline - monotonicSeconds()) * 1000))
            guard left > 0, poll(&p, 1, left) > 0 else { throw SystemError("report fifo", errno: ETIMEDOUT) }
            var chunk = [UInt8](repeating: 0, count: 512)
            let n = read(fifoFD, &chunk, chunk.count)
            if n > 0 { buf += chunk[0..<n] }
        }
        return buf.split(separator: 10).map { String(decoding: $0, as: UTF8.self) }
    }

    /// A request on the control socket, once it accepts connections.
    func call(_ request: Msg) throws -> Msg {
        let deadline = monotonicSeconds() + 0.9
        while true {
            do {
                let sock = try IPC.connect(path: control)
                try IPC.send(request, on: sock.raw)
                return try IPC.receive(on: sock.raw)
            } catch {
                // Not serving yet: the session is still coming up.
                guard monotonicSeconds() < deadline else { throw error }
                var p = pollfd(fd: -1, events: 0, revents: 0)
                _ = poll(&p, 0, 2)
            }
        }
    }

    final class Done: @unchecked Sendable {
        private let sem = DispatchSemaphore(value: 0)
        var code: Int32 = -1
        func finish(_ c: Int32) { code = c; sem.signal() }
        func wait() -> Int32 { sem.wait(timeout: .now() + 0.9) == .success ? code : -99 }
    }

    func runInBackground(_ sup: Supervisor) -> Done {
        let done = Done()
        let box = Box(sup)
        Thread { done.finish(box.value.run()) }.start()
        return done
    }

    deinit { close(fifoFD); close(fifoWriter) }
}

@Suite struct LoginItemsPathTests {
    @Test func loginItemsAreInTheDomainWhereUserDefaultsKeepsIt() {
        #expect(LoginItems.defaultsPath(home: "/home/u", environment: [:])
                == "/home/u/.config/org.otorongo.loginwindow.plist")
        #expect(LoginItems.defaultsPath(home: "/home/u", environment: ["XDG_CONFIG_HOME": "/cfg"])
                == "/cfg/org.otorongo.loginwindow.plist")
        // The XDG specification: a relative value is ignored.
        #expect(LoginItems.defaultsPath(home: "/home/u", environment: ["XDG_CONFIG_HOME": "cfg"])
                == "/home/u/.config/org.otorongo.loginwindow.plist")
    }
}
