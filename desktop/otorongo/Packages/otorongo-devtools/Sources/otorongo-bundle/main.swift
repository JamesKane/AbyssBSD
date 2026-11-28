// SPDX-License-Identifier: BSD-2-Clause
//
// otorongo-bundle: make Foo.app from a SwiftPM product (PHASE3 P3.8).
//
//   otorongo-bundle --executable .build/release/Foo --name Foo
//                   --identifier org.example.Foo [--version 1.0]
//                   [--principal-class NSApplication] [--resources Resources]
//                   [--info-plist Info.plist] [--output .]

import Foundation
import BundleCore

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data("otorongo-bundle: \(message)\n".utf8))
    exit(1)
}

let usage = """
usage: otorongo-bundle --executable PATH --name NAME --identifier ID [--version V]
                       [--principal-class CLASS] [--resources DIR] [--info-plist PLIST] [--output DIR]
"""

var values: [String: String] = [:]
var args = CommandLine.arguments.dropFirst()
let known: Set = ["executable", "name", "identifier", "version", "principal-class", "resources", "info-plist", "output"]
while let a = args.popFirst() {
    if a == "--help" || a == "-h" { print(usage); exit(0) }
    guard a.hasPrefix("--"), known.contains(String(a.dropFirst(2))) else { fail("unknown argument \(a)\n\(usage)") }
    guard let v = args.popFirst() else { fail("\(a) needs a value") }
    values[String(a.dropFirst(2))] = v
}
guard let exe = values["executable"], let name = values["name"], let id = values["identifier"] else {
    fail("--executable, --name and --identifier are required\n\(usage)")
}
var spec = BundleSpec(executable: exe, name: name, identifier: id, outputDirectory: values["output"] ?? ".")
if let v = values["version"] { spec.version = v }
if let p = values["principal-class"] { spec.principalClass = p }
spec.resources = values["resources"]
spec.infoTemplate = values["info-plist"]
do {
    print(try Bundler.assemble(spec))
} catch {
    fail(error.description)
}
