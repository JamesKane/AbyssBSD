// SPDX-License-Identifier: BSD-2-Clause
//
// oto-profilerscene: System Profiler's window with the Orange Pi's recorded
// facts, drawn off screen into a PNG (backlog D42; there is no reference
// screenshot, refcheck/systemprofiler-composed.md). A development tool, not
// part of the product.
//
//   oto-profilerscene FIXTURES_DIR profile|devices OUT.png

@_spi(Otorongo) import SystemProfilerCore
@_spi(Otorongo) import AppKit
@_spi(Otorongo) import CoreGraphics
import Foundation

@MainActor func shoot(_ fixtures: String, _ tab: String, _ out: String) -> Int32 {
    NSApplication.shared._backend = OffscreenBackendProvider()
    let facts = RecordedFacts.orangePi(fixtures: fixtures) { FileManager.default.contents(atPath: $0).map { [UInt8]($0) } }
    let c = SystemProfilerWindowController(source: facts, inBackground: false)
    if tab == "devices" { c.selectTab(1) }
    guard let window = c.window else { return 1 }
    window.orderFront(nil)
    window.display()
    guard let backend = window._backend as? OffscreenWindowBackend, let image = backend.image,
          let png = image.pngData(), FileManager.default.createFile(atPath: out, contents: png) else { return 1 }
    return 0
}

let arguments = CommandLine.arguments
guard arguments.count == 4, ["profile", "devices"].contains(arguments[2]) else {
    FileHandle.standardError.write(Data("usage: oto-profilerscene FIXTURES_DIR profile|devices OUT.png\n".utf8))
    exit(2)
}
exit(MainActor.assumeIsolated { shoot(arguments[1], arguments[2], arguments[3]) })
