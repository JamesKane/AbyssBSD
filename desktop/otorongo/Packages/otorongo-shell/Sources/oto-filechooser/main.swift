// SPDX-License-Identifier: BSD-2-Clause
//
// oto-filechooser (PHASE5 T3): the Open or Save panel that the FileChooser
// portal shows for a foreign application. dbus-bridge runs it with the
// request on the command line and reads its standard output (see
// FileChooserCore). It is an application like any other: its panel is a
// window of its own, with the Aqua frame.

import Foundation
@_spi(Otorongo) import AppKit
import FileChooserCore

#if canImport(Glibc)
import Glibc
#endif

@MainActor func run() -> Never {
    guard let args = ChooserArguments.parse(Array(CommandLine.arguments.dropFirst())) else {
        FileHandle.standardError.write(Data("oto-filechooser: open|save [--multiple] [--directory] [--title T] [--accept L] [--name N] [--folder F] [--filter LABEL\\1GLOB...]\n".utf8))
        exit(2)
    }
    let app = NSApplication.shared
    let panel = makeChooserPanel(args)
    let response = panel.runModal()
    let paths: [String]
    if let open = panel as? NSOpenPanel { paths = open.urls.map(\.path) } else { paths = panel.url.map { [$0.path] } ?? [] }
    let answer = chooserAnswer(response, paths: paths)
    _ = unsafe answer.withUnsafeBytes { unsafe write(1, $0.baseAddress, $0.count) }
    _ = app
    exit(0)
}

MainActor.assumeIsolated { run() }
