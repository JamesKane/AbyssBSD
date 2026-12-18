// SPDX-License-Identifier: BSD-2-Clause

import Foundation
@testable import LaunchServicesCore

/// A directory of applications, removed with the value.
final class Tree {
    let root: String

    init() {
        root = NSTemporaryDirectory() + "oto-ls-" + UUID().uuidString.prefix(8)
        try! FileManager.default.createDirectory(atPath: root, withIntermediateDirectories: true)
    }

    deinit { try? FileManager.default.removeItem(atPath: root) }

    func write(_ path: String, _ text: String, executable: Bool = false) {
        let full = root + "/" + path
        try! FileManager.default.createDirectory(atPath: (full as NSString).deletingLastPathComponent,
                                                 withIntermediateDirectories: true)
        try! Data(text.utf8).write(to: URL(fileURLWithPath: full))
        if executable { chmod(full, 0o755) }
    }

    /// A bundle whose executable is `script`.
    @discardableResult
    func bundle(_ path: String, identifier: String, extra: String = "", script: String = "#!/bin/sh\n",
                directory: String = Application.platformDirectory, executable: String = "Run") -> String {
        write(path + "/Contents/Info.plist", """
            <?xml version="1.0" encoding="UTF-8"?>
            <plist version="1.0"><dict>
            <key>CFBundleIdentifier</key><string>\(identifier)</string>
            <key>CFBundleExecutable</key><string>\(executable)</string>
            \(extra)
            </dict></plist>
            """)
        write(path + "/Contents/\(directory)/Run", script, executable: true)
        return root + "/" + path
    }

    func entry(_ path: String, name: String, exec: String, extra: String = "") {
        write(path, "[Desktop Entry]\nType=Application\nName=\(name)\nExec=\(exec)\n\(extra)")
    }

    var index: ApplicationIndex {
        var index = ApplicationIndex(applicationDirectories: [root + "/Applications"],
                                     dataDirectories: [root + "/home", root + "/share"], searchPath: "/bin:/usr/bin")
        index.scan()
        return index
    }

    /// The file's text, once it has a whole line: a launched program writes
    /// it when it gets there.
    func read(_ path: String, within seconds: Double = 0.5) -> String? {
        let end = Date().addingTimeInterval(seconds)
        repeat {
            if let text = try? String(contentsOfFile: root + "/" + path, encoding: .utf8), text.hasSuffix("\n") {
                return String(text.dropLast())
            }
            usleep(2000)
        } while Date() < end
        return nil
    }
}
