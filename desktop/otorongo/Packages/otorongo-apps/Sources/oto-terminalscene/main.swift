// SPDX-License-Identifier: BSD-2-Clause
//
// oto-terminalscene: a Terminal window showing what the `commandprompt`
// reference shows, for otorongo-refcheck's live scenes (PHASE5 T5). No shell
// runs: the reference's text is fed to the screen as a program's output. A
// development tool, not part of the product.
//
//   oto-terminalscene --scene reference

import AppKit
import Foundation
import TerminalCore

@MainActor final class Scene: NSObject, NSApplicationDelegate {
    let name: String
    private var controller: TerminalWindowController?
    init(_ name: String) { self.name = name }

    func applicationDidFinishLaunching(_ notification: Notification) {
        guard name == "reference" else {
            FileHandle.standardError.write(Data("oto-terminalscene: no scene \(name)\n".utf8))
            exit(2)
        }
        let c = TerminalWindowController(titleOverride: "Terminal \u{2014} ttyp1")
        controller = c
        c.window?.setFrameOrigin(NSPoint(x: 14, y: 0))
        c.showWindow(nil)
        c.session.display(Array(("Last login: Wed Dec 31 16:07:58 on console\r\nWelcome to Darwin!\r\n"
            + "[Jim-Midnites-Computer:~] midnite% uname -a\r\n"
            + "Darwin Jim-Midnites-Computer.local. 6.0 Darwin Kernel Version 6.0: Sat Jul 27 13:18:52 PDT 2002; "
            + "root:xnu/xnu-344.obj~1/RELEASE_PPC  Power Macintosh powerpc\r\n"
            + "[Jim-Midnites-Computer:~] midnite% ").utf8))
    }
}

let arguments = CommandLine.arguments
guard arguments.count == 3, arguments[1] == "--scene" else {
    FileHandle.standardError.write(Data("usage: oto-terminalscene --scene NAME\n".utf8))
    exit(2)
}
MainActor.assumeIsolated {
    let scene = Scene(arguments[2])
    NSApplication.shared.delegate = scene
    withExtendedLifetime(scene) { NSApplication.shared.run() }
}
