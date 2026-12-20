// SPDX-License-Identifier: BSD-2-Clause
//
// installer-scene: one step of the Installer's window, with the installer
// case's recorded machine, drawn off screen into a PNG for the reference
// check (installer/refcheck/). A development tool, not part of the product.
//
//   installer-scene STEP OUT.png
//   STEP: introduction readMe license destination installationType account
//         installing finishUp failed

@_spi(Otorongo) import AppKit
@_spi(Otorongo) import CoreGraphics
import Foundation
import InstallKit
import InstallerCore

@MainActor func shoot(_ step: String, _ out: String) -> Int32 {
    NSApplication.shared._backend = OffscreenBackendProvider()
    let c = InstallerWindowController(service: RecordedService(facts: .sample), inBackground: false,
                                      readMe: InstallerWindowController.defaultReadMe,
                                      license: InstallerWindowController.defaultLicense)
    let pane = step == "failed" ? Pane.finishUp : Pane.allCases.first { "\($0)" == step }
    guard let pane else { return 2 }
    c.fill { m in
        m.agreed = true
        m.disk = 2
        m.fullName = "Kim Doe"; m.password = "install-test"; m.verify = "install-test"
        m.timezone = "America/Chicago"
        switch step {
        case "installing": m.progress = .running(index: 9, count: 22, purpose: "copy the system")
        case "finishUp": m.progress = .done(device: "ada0")
        case "failed":
            m.progress = .stopped("The Installer could not copy the system.\n\ndd ended with status 1\ndd: /dev/ada0p3: Input/output error")
        default: break
        }
        m.pane = pane
    }
    guard let window = c.window else { return 1 }
    window.orderFront(nil)
    window.display()
    guard let backend = window._backend as? OffscreenWindowBackend, let image = backend.image,
          let png = image.pngData(), FileManager.default.createFile(atPath: out, contents: png) else { return 1 }
    return 0
}

let arguments = CommandLine.arguments
guard arguments.count == 3 else {
    FileHandle.standardError.write(Data("usage: installer-scene STEP OUT.png\n".utf8))
    exit(2)
}
exit(MainActor.assumeIsolated { shoot(arguments[1], arguments[2]) })
