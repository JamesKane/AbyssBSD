// SPDX-License-Identifier: BSD-2-Clause
//
// `open`: start an application from a shell, through `lsd` (PHASE4 S3.3).
//
//     open Some.app [file…]
//     open -a NAME [file…]
//     open -b BUNDLE-IDENTIFIER [file…]
//
// Opening a file in whatever application handles its type isn't built: that
// needs the types (S5).

import Foundation
@_spi(Otorongo) import OtoIPC

func fail(_ line: String, status: Int32 = 1) -> Never {
    FileHandle.standardError.write(Data("open: \(line)\n".utf8))
    exit(status)
}

let usage = "usage: open Some.app [file…] | open -a name [file…] | open -b identifier [file…]"
var arguments = Array(CommandLine.arguments.dropFirst())

/// A path from here, made whole. A URL stays as it is.
func absolute(_ s: String) -> String {
    if s.hasPrefix("/") || s.contains("://") || s.lowercased().hasPrefix("file:") { return s }
    return URL(fileURLWithPath: s).standardizedFileURL.path
}

let target: LaunchWire.Target
switch arguments.first {
case "-a", "-b":
    guard arguments.count >= 2 else { fail(usage, status: 2) }
    target = arguments[0] == "-a" ? .name(arguments[1]) : .identifier(arguments[1])
    arguments.removeFirst(2)
case let first? where first.hasSuffix(".app") || first.hasSuffix(".app/"):
    var path = absolute(first)
    if path.hasSuffix("/") { path.removeLast() }
    target = .path(path)
    arguments.removeFirst()
default:
    fail(usage, status: 2)
}

do {
    _ = try LaunchWire.launch(target, files: arguments.map(absolute))
} catch {
    fail("\(error)")
}
