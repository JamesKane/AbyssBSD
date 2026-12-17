// SPDX-License-Identifier: BSD-2-Clause
//
// Bundles, the index of applications, and launching (PHASE4 S3.1–S3.3).

import Foundation
import Testing
@testable import LaunchServicesCore
@_spi(Otorongo) import OtoIPC

@Suite struct BundleTests {
    @Test func aBundleIsReadFromItsInfoPlist() throws {
        let tree = Tree()
        let path = tree.bundle("Applications/Draw.app", identifier: "org.example.draw", extra: """
            <key>CFBundleName</key><string>Drawing</string>
            <key>CFBundleIconFile</key><string>brush</string>
            <key>LSUIElement</key><true/>
            """)
        tree.write("Applications/Draw.app/Contents/Resources/brush.png", "x")
        let app = try #require(Application.bundle(at: path))
        #expect(app.identifier == "org.example.draw" && app.name == "Drawing" && app.isAccessory)
        #expect(app.program == .executable(path + "/Contents/\(Application.platformDirectory)/Run"))
        #expect(app.icon == path + "/Contents/Resources/brush.png")
    }

    @Test func theMacsExecutableDirectoryIsTheSecondPlaceLooked() throws {
        let tree = Tree()
        let path = tree.bundle("Mac.app", identifier: "a.mac", directory: "MacOS")
        #expect(try #require(Application.bundle(at: path)).program == .executable(path + "/Contents/MacOS/Run"))
        tree.write("Mac.app/Contents/\(Application.platformDirectory)/Run", "#!/bin/sh\n", executable: true)
        #expect(try #require(Application.bundle(at: path)).program
                != .executable(path + "/Contents/MacOS/Run"))
    }

    /// The plist is untrusted: it names a file in the bundle, or nothing.
    @Test func aBundleThatIsNotOneIsRefused() {
        let tree = Tree()
        for (n, name) in ["../../../../bin/sh", "/bin/sh", "..", "", "Missing"].enumerated() {
            let path = tree.bundle("\(n).app", identifier: "x", executable: name)
            #expect(Application.bundle(at: path) == nil, "\(name)")
        }
        tree.write("Bad.app/Contents/Info.plist", "not a plist {")
        tree.write("Big.app/Contents/Info.plist", String(repeating: " ", count: Application.maxPlistBytes + 1))
        #expect(Application.bundle(at: tree.root + "/Bad.app") == nil)
        #expect(Application.bundle(at: tree.root + "/Big.app") == nil)
        mkfifo(tree.root + "/fifo", 0o600)
        #expect(Application.contents(of: tree.root + "/fifo", limit: 10) == nil, "and nothing waits")
    }
}

@Suite struct ApplicationIndexTests {
    @Test func bundlesComeFirstThenEntriesInTheDirectoriesOrder() throws {
        let tree = Tree()
        tree.bundle("Applications/Utilities/Draw.app", identifier: "org.example.draw")
        tree.entry("share/applications/org.example.draw.desktop", name: "Port's Draw", exec: "draw")
        tree.entry("home/applications/edit.desktop", name: "My Edit", exec: "edit --mine")
        tree.entry("share/applications/edit.desktop", name: "Edit", exec: "edit")
        tree.entry("share/applications/kde/view.desktop", name: "View", exec: "view")
        tree.entry("share/applications/gone.desktop", name: "Gone", exec: "gone", extra: "TryExec=no-such-program-here\n")
        tree.entry("share/applications/here.desktop", name: "Here", exec: "sh", extra: "TryExec=sh\n")
        let index = tree.index
        #expect(index.applications.map(\.identifier) == ["org.example.draw", "edit", "here", "kde-view"])
        #expect(index.application(identifier: "edit")?.name == "My Edit")
        #expect(index.application(named: "draw")?.identifier == "org.example.draw", "by the bundle's name")
        #expect(index.application(named: "VIEW")?.identifier == "kde-view")
        #expect(index.application(identifier: "") == nil && index.application(named: "nothing") == nil)
    }

    /// A user's Hidden entry takes the system's away.
    @Test func anEarlierHiddenEntryHidesTheLaterOne() {
        let tree = Tree()
        tree.entry("home/applications/edit.desktop", name: "Edit", exec: "edit", extra: "Hidden=true\n")
        tree.entry("share/applications/edit.desktop", name: "Edit", exec: "edit")
        #expect(tree.index.applications.isEmpty)
    }

    @Test func theSessionsDirectoriesComeFromItsEnvironment() {
        let index = ApplicationIndex(environment: ["HOME": "/h", "XDG_DATA_DIRS": "relative:/data"])
        #expect(index.applicationDirectories.first == "/h/Applications")
        // ADR-0008: the packages' applications are in PREFIX/Applications.
        #expect(index.applicationDirectories.contains("/usr/local/Applications"))
        #expect(index.dataDirectories == ["/h/.local/share", "/data"])
    }
}

@Suite(.serialized) struct LauncherTests {
    @Test func aBundleIsStartedAtHomeWithItsFiles() throws {
        let tree = Tree()
        let path = tree.bundle("Applications/Say.app", identifier: "say",
                               script: "#!/bin/sh\necho \"in=$(pwd) got=$1\" > \"$1\"\n")
        let app = try #require(Application.bundle(at: path))
        let out = tree.root + "/out"
        let pids = try Launcher(home: tree.root).launch(app, files: [out])
        #expect(pids.count == 1 && pids[0] > 1)
        #expect(tree.read("out") == "in=\(tree.root) got=\(out)")
    }

    /// The program is told how many of its trailing arguments are the open
    /// request's files, which it alone is to take for files; with none
    /// handed over, a variable inherited from elsewhere is gone.
    @Test func aBundleIsToldWhichArgumentsAreItsFiles() throws {
        let tree = Tree()
        let path = tree.bundle("Applications/Count.app", identifier: "count",
                               script: "#!/bin/sh\necho \"n=$OTO_OPEN_FILES args=$#\" > \"$(pwd)/out$#\"\n")
        let app = try #require(Application.bundle(at: path))
        _ = try Launcher(home: tree.root).launch(app, files: ["/a", "/b"])
        #expect(tree.read("out2") == "n=2 args=2")
        _ = try Launcher(home: tree.root).launch(app)
        #expect(tree.read("out0") == "n= args=0")
    }

    /// What is added and what is taken out, for each kind of program: a
    /// count only for a bundle's with files, and the variable never passed
    /// on from what started `lsd` (which the environment given to the
    /// spawn removes whatever it holds).
    @Test func theCountIsAddedOnlyForABundlesFilesAndAlwaysTakenOutOtherwise() throws {
        let tree = Tree()
        tree.entry("share/applications/tool.desktop", name: "Tool", exec: "\(tree.root)/tool %F")
        let entry = try #require(tree.index.application(identifier: "tool"))
        let bundle = try #require(Application.bundle(at: tree.bundle("B.app", identifier: "b")))
        #expect(Launcher.environment(for: entry.program, files: ["/a"]).isEmpty, "a port is given no count")
        #expect(Launcher.environment(for: bundle.program, files: []).isEmpty)
        #expect(Launcher.environment(for: bundle.program, files: ["/a", "/b"]) == [LaunchWire.openFilesVariable: "2"])
        #expect(Launcher.removed.contains(LaunchWire.openFilesVariable) && Launcher.removed.isSuperset(of: Launcher.withheld))
    }

    @Test func anEntryIsRunAsItsArgumentsSayWithNoShell() throws {
        let tree = Tree()
        tree.write("tool", "#!/bin/sh\nfor a in \"$@\"; do printf '<%s>' \"$a\"; done > out\necho >> out\n",
                   executable: true)
        tree.entry("share/applications/tool.desktop", name: "Tool", exec: "\(tree.root)/tool ; $(id) %F",
                   extra: "Path=\(tree.root)\n")
        let app = try #require(tree.index.application(identifier: "tool"))
        _ = try Launcher(home: "/").launch(app, files: ["file:///a%20b"])
        #expect(tree.read("out") == "<;><$(id)></a b>")
    }

    @Test func whatCannotBeStartedSaysSo() throws {
        let tree = Tree()
        tree.entry("share/applications/gone.desktop", name: "Gone", exec: "\(tree.root)/nothing %f")
        let gone = try #require(tree.index.application(identifier: "gone"))
        #expect(throws: LaunchError.self) { try Launcher(home: "/").launch(gone) }
        #expect(throws: LaunchError.cannotOpen) { try Launcher(home: "/").launch(gone, files: ["-rf"]) }
        let bundle = try #require(Application.bundle(at: tree.bundle("A.app", identifier: "a")))
        #expect(throws: LaunchError.cannotOpen) { try Launcher(home: "/").launch(bundle, files: ["--help"]) }
    }
}

/// Which application a running process is (the Dock asks, S3.6).
@Suite struct ProcessIdentityTests {
    @Test func aProgramInABundleOrAnEntrysOwnProgramIsKnown() {
        let tree = Tree()
        let bundle = tree.bundle("Applications/Draw.app", identifier: "draw")
        tree.write("bin/viewer", "x", executable: true)
        tree.entry("share/applications/viewer.desktop", name: "Viewer", exec: "\(tree.root)/bin/viewer %f")
        tree.entry("share/applications/one.desktop", name: "One", exec: "sh one")
        tree.entry("share/applications/two.desktop", name: "Two", exec: "sh two")
        let index = tree.index
        // A helper forked from the bundle is the bundle's too.
        #expect(index.application(executable: bundle + "/Contents/Helpers/h")?.identifier == "draw")
        #expect(index.application(executable: tree.root + "/bin/viewer")?.identifier == "viewer")
        #expect(index.application(executable: "/bin/sh") == nil, "two entries run it")
        #expect(index.application(executable: tree.root + "/bin/other") == nil)
    }

    /// A script's executable is its shell: what was started as that process
    /// says which it is.
    @Test func aLaunchedScriptIsKnownByItsProcess() throws {
        let tree = Tree()
        tree.bundle("Applications/Wait.app", identifier: "wait", script: "#!/bin/sh\nread x < \"$1\"\n")
        mkfifo(tree.root + "/hold", 0o600)
        var service = LaunchService(index: tree.index, launcher: Launcher(home: tree.root))
        let reply = service.reply(to: try LaunchWire.encode(.launch(.identifier("wait"), files: [tree.root + "/hold"])))
        let pid = Int32(try #require(reply.uint64("pid0")))
        defer { kill(pid, SIGKILL) }
        #expect(service.reply(to: try LaunchWire.encode(.identify(pid: pid))).string("identifier") == "wait")
        let all = service.reply(to: try LaunchWire.encode(.identifyAll([0x7FFF_FFF0, pid])))
        #expect(all.uint64("answered") == 2 && all.bytes("app0") == nil)
        #expect(try Msg.unpack(#require(all.bytes("app1"))).string("identifier") == "wait")
        #expect(service.reply(to: try LaunchWire.encode(.identify(pid: 0x7FFF_FFF0))).bool("ok") == false)
    }
}


@Suite struct ServicesDeclarationTests {
    @Test func nsServicesIsReadAndBounded() {
        let tree = Tree()
        let path = tree.bundle("Applications/Edit.app", identifier: "a.edit", extra: """
            <key>NSServices</key><array>
              <dict><key>NSMenuItem</key><dict><key>default</key><string>Edit/Open Selection</string></dict>
                    <key>NSMessage</key><string>openSelection</string>
                    <key>NSSendTypes</key><array><string>public.utf8-plain-text</string></array>
                    <key>NSReturnTypes</key><array><string>public.utf8-plain-text</string></array>
                    <key>NSKeyEquivalent</key><dict><key>default</key><string>E</string></dict>
                    <key>NSTimeout</key><integer>1500</integer></dict>
              <dict><key>NSMessage</key><string>noTitle</string></dict>
              <dict><key>NSMenuItem</key><string>Plain</string><key>NSMessage</key><string>plain</string></dict>
            </array>
            """)
        let app = Application.bundle(at: path)
        #expect(app?.services.count == 2)
        #expect(app?.services.first == .init(application: "a.edit", title: "Edit/Open Selection",
                                              message: "openSelection", sendTypes: ["public.utf8-plain-text"],
                                              returnTypes: ["public.utf8-plain-text"], keyEquivalent: "E",
                                              userData: "", timeout: 1500))
        #expect(app?.services.last?.sendTypes == [])
    }

    @Test func lsdListsEveryServiceOfEveryApplication() throws {
        let tree = Tree()
        tree.bundle("Applications/A.app", identifier: "a.one", extra: """
            <key>NSServices</key><array><dict><key>NSMenuItem</key><string>One</string>
            <key>NSMessage</key><string>one</string></dict></array>
            """)
        tree.bundle("Applications/B.app", identifier: "a.two")
        var service = LaunchService(index: tree.index, launcher: Launcher(home: "/"))
        let reply = service.reply(to: try LaunchWire.encode(.services(offset: 0)))
        #expect(reply.bool("ok") == true)
        #expect(reply.bytes("svc0") != nil)
        #expect(reply.bytes("svc1") == nil)
    }
}
