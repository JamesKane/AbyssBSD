// SPDX-License-Identifier: BSD-2-Clause
//
// NSWorkspace between two AppKit programs, through the real WindowServer and
// `lsd` (PHASE4 S5.5): one opens the other, hears it come, opens it again
// and quits it.

import Foundation
#if canImport(Glibc)
import Glibc
#endif
import Testing

/// A bundle whose program is the integration app, in a folder of its own.
private struct Bundle {
    let folder = NSTemporaryDirectory() + "oto-ws-\(getpid())-\(UInt32.random(in: 0..<UInt32.max))"
    var path: String { folder + "/Other.app" }

    /// With `itself`, the program is in the bundle (a link to it, or a
    /// copy), so that it knows it is one, as a program that `lsd` started
    /// with files has to (`NSApplication._launchFiles`).
    init(running program: String, itself: Bool = false) throws {
        #if os(FreeBSD)
        let platform = "FreeBSD"
        #else
        let platform = "Linux"
        #endif
        let contents = path + "/Contents"
        try FileManager.default.createDirectory(atPath: "\(contents)/\(platform)", withIntermediateDirectories: true)
        try Data("""
            <?xml version="1.0" encoding="UTF-8"?>
            <plist version="1.0"><dict>
            <key>CFBundleIdentifier</key><string>org.otorongo.it.other</string>
            <key>CFBundleExecutable</key><string>Run</string>
            </dict></plist>
            """.utf8).write(to: URL(fileURLWithPath: contents + "/Info.plist"))
        // The same process goes on, so what `lsd` started is what is listed.
        let run = "\(contents)/\(platform)/Run"
        if itself {
            if link(program, run) != 0 {
                try FileManager.default.copyItem(atPath: program, toPath: run)
            }
            // The packages' resources (the theme, the fonts) where a bundle's
            // program looks for them; without them a program that draws
            // a window stops on FreeBSD (tools/make-finder-app.sh does this).
            let beside = (program as NSString).deletingLastPathComponent
            let resources = contents + "/Resources"
            try FileManager.default.createDirectory(atPath: resources, withIntermediateDirectories: true)
            for name in (try? FileManager.default.contentsOfDirectory(atPath: beside)) ?? []
            where name.contains("_") && (name.hasSuffix(".bundle") || name.hasSuffix(".resources")) {
                try? FileManager.default.copyItem(atPath: beside + "/" + name, toPath: resources + "/" + name)
            }
            return
        }
        try Data("#!/bin/sh\nunset OTO_IT_WORKSPACE\nexec '\(program)'\n".utf8)
            .write(to: URL(fileURLWithPath: run))
        chmod(run, 0o755)
    }

    func remove() { try? FileManager.default.removeItem(atPath: folder) }
}

extension Sessions {
@Suite struct WorkspaceTests {
    @Test(.enabled(if: Binaries.missing == nil && Binaries.lsd != nil))
    func oneProgramOpensAnotherHearsItComeAndQuitsIt() throws {
        let bundle = try Bundle(running: Binaries.app!)
        defer { bundle.remove() }
        let session = try Session(Binaries.windowServer!, Binaries.app!,
                                  appEnvironment: ["OTO_IT_WORKSPACE": bundle.path],
                                  services: [(Binaries.lsd!, "com.otorongo.lsd")],
                                  sessionEnvironment: ["OTO_APPLICATION_DIRS": bundle.folder])
        // `lsd` detaches what it starts: ended here whatever happens.
        var started: Int32 = 0
        defer { if started > 1 { kill(started, SIGKILL) } }
        let opened = try #require(session.line("ws opened "), "\(session.appLines)")
        let words = opened.split(separator: " ")
        try #require(words.count == 4 && words[2] == "org.otorongo.it.other", "\(opened)")
        started = try #require(Int32(words[3]))
        #expect(session.line("ws running ")?.hasSuffix("IntegrationApp*") == true, "\(session.appLines)")

        #expect(session.line("ws ended ") == "ws ended true 1", "\(session.appLines)")
        let said = session.appLines.filter { $0.hasPrefix("ws ") }
        let other = "org.otorongo.it.other \(started)"
        let mine = "IntegrationApp \(session.appPID)"
        func place(_ line: String) -> Int { said.firstIndex(of: line) ?? -1 }
        // It came, with its identity, and took the front from this one.
        #expect(place("ws launch \(other)") >= 0, "\(said)")
        #expect(place("ws deactivate \(mine)") >= 0 && place("ws activate \(other)") > place("ws launch \(other)"),
                "\(said)")
        // Opened again, it was the same one, and nothing was launched twice.
        #expect(said.filter { $0 == "ws opened \(other)" }.count == 2, "\(said)")
        #expect(said.filter { $0.hasPrefix("ws launch ") }.count == 1, "\(said)")
        #expect(place("ws terminate \(other)") > place("ws activate \(other)"), "\(said)")
        // It was asked, and has gone.
        #expect(Session.wait(10) { kill(started, 0) != 0 })
    }

    /// The session's real path for a document: `NSWorkspace.open(_:withApplicationAt:)`
    /// through `WorkspaceCenter.open`, `lsd` starting the bundle with the file
    /// (`Launcher`, `OTO_OPEN_FILES`) and the application's delegate hearing
    /// exactly it; then, the application running, `deliver` through
    /// `MenuClient.beginOpen` to the one that runs, which hears the other.
    @Test(.enabled(if: Binaries.missing == nil && Binaries.lsd != nil))
    func lsdStartsAnApplicationWithAFileAndAnotherIsDeliveredToIt() throws {
        let bundle = try Bundle(running: Binaries.app!, itself: true)
        defer { bundle.remove() }
        let first = bundle.folder + "/first doc.txt", second = bundle.folder + "/second.txt"
        for file in [first, second] { try Data("x".utf8).write(to: URL(fileURLWithPath: file)) }
        let log = bundle.folder + "/open.log"
        let session = try Session(Binaries.windowServer!, Binaries.app!,
                                  appEnvironment: ["OTO_IT_WORKSPACE": bundle.path,
                                                   "OTO_IT_WORKSPACE_FILES": "\(first):\(second)"],
                                  services: [(Binaries.lsd!, "com.otorongo.lsd")],
                                  sessionEnvironment: ["OTO_APPLICATION_DIRS": bundle.folder,
                                                       "OTO_IT_OPENLOG": log])
        var started: Int32 = 0
        defer { if started > 1 { kill(started, SIGKILL) } }
        let opened = try #require(session.line("ws opened "), "\(session.appLines)")
        started = Int32(opened.split(separator: " ").last ?? "") ?? 0
        // Both were taken, and the application was started once.
        try #require(session.line("ws ended ") != nil, "\(session.appLines) \((try? String(contentsOfFile: log)) ?? "no log")")
        let said = session.appLines.filter { $0.hasPrefix("ws ") }
        #expect(said.filter { $0.hasPrefix("ws launch ") }.count == 1, "\(said)")
        #expect(said.filter { $0.hasPrefix("ws opened ") }.count == 2, "\(said)")
        #expect((try? String(contentsOfFile: log, encoding: .utf8)) == "open \(first)\nopen \(second)\n",
                "\((try? String(contentsOfFile: log, encoding: .utf8)) ?? "no log")")
    }
}
}
