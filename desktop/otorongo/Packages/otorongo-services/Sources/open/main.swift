// SPDX-License-Identifier: BSD-2-Clause
//
// `open`: start an application from a shell, through `lsd` (PHASE4 S3.3).
//
//     open Some.app [file…]
//     open -a NAME [file…]
//     open -b BUNDLE-IDENTIFIER [file…]
//     open FOLDER…         shown in the Finder
//     open DOCUMENT…       in the application that opens its type

import Foundation
@_spi(Otorongo) import OtoIPC
#if canImport(Glibc)
import Glibc
#endif

func fail(_ line: String, status: Int32 = 1) -> Never {
    FileHandle.standardError.write(Data("open: \(line)\n".utf8))
    exit(status)
}

let usage = "usage: open Some.app [file…] | open -a name [file…] | open -b identifier [file…] | open file…"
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
case let first? where !first.hasPrefix("-"):
    openThings(arguments.map(absolute))
default:
    fail(usage, status: 2)
}

/// Folders and documents, each where it belongs; then done.
func openThings(_ paths: [String]) -> Never {
    var folders: [String] = [], failed = false
    for path in paths {
        var isFolder: ObjCBool = false
        guard unsafe FileManager.default.fileExists(atPath: path, isDirectory: &isFolder) else {
            FileHandle.standardError.write(Data("open: \(path): there is nothing there\n".utf8))
            failed = true
            continue
        }
        if isFolder.boolValue {
            folders.append(path)
            continue
        }
        // Only a plain file: what opened a pipe could wait for ever.
        var status = stat()
        guard unsafe stat(path, &status) == 0, status.st_mode & S_IFMT == S_IFREG else {
            FileHandle.standardError.write(Data("open: \(path): not a document\n".utf8))
            failed = true
            continue
        }
        do {
            let handler = try LaunchWire.handler(of: path)
            _ = try LaunchWire.launch(.path(handler.path), files: [path])
        } catch {
            FileHandle.standardError.write(Data("open: \(path): \(error)\n".utf8))
            failed = true
        }
    }
    if !folders.isEmpty {
        guard let finder = MenuClient.finderService() else { fail("no Finder runs to show a folder") }
        do {
            guard case .ok = try MenuClient.open(finder, files: folders) else { fail("the Finder refused") }
        } catch {
            fail("the Finder: \(error)")
        }
    }
    exit(failed ? 1 : 0)
}

do {
    _ = try LaunchWire.launch(target, files: arguments.map(absolute))
} catch {
    fail("\(error)")
}
