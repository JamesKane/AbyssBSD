// SPDX-License-Identifier: BSD-2-Clause
//
// otorongo-bundle: make Foo.app from a SwiftPM product (PHASE3 P3.8, PHASE7 S2).
//
//   swift build -c release --product Foo
//   otorongo-bundle --build-dir .build/release --product Foo --identifier org.example.Foo
//                   [--name "Foo Pro"] [--version 1.0] [--principal-class NSApplication]
//                   [--document-type "name=Foo text;ext=foo,fooml;role=Editor;uti=org.example.foo;mime=text/x-foo"]...
//                   [--service "message=makeUpper;menu=Foo/Make Upper;port=Foo;send=public.utf8-plain-text;return=public.utf8-plain-text"]...
//                   [--icon-file Foo.png] [--resources DIR] [--info-plist TEMPLATE] [--output DIR]
//                   [--link-resources-into DIR] [--platform FreeBSD|Linux] [--print-executable]
//
// `--executable PATH` replaces `--build-dir` + `--product` when the program is somewhere else; then the
// package's resource bundles are only taken if `--build-dir` is also given.

import Foundation
import BundleCore

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data("otorongo-bundle: \(message)\n".utf8))
    exit(1)
}

let usage = """
usage: otorongo-bundle (--build-dir DIR --product NAME | --executable PATH [--build-dir DIR]) --identifier ID
                       [--name NAME] [--version V] [--principal-class CLASS] [--document-type SPEC]... [--service SPEC]...
                       [--icon-file FILE] [--resources DIR] [--info-plist PLIST] [--output DIR]
                       [--link-resources-into DIR] [--platform NAME] [--architecture amd64|aarch64] [--print-executable]
  The bundle is NAME.app/Contents/<platform>/<executable>; the package's resource bundles
  (Package_Target.bundle on FreeBSD, .resources on Linux) from --build-dir go to Contents/Resources,
  copied or, with --link-resources-into, linked to one shared copy in DIR.
  --document-type SPEC is name=TEXT;ext=a,b;role=Viewer|Editor|Shell|None;uti=u1,u2;mime=m1,m2;class=Module.Class
    (class= is NSDocumentClass, which Apple's AppKit reads)
  --service SPEC is message=METHOD;menu=Group/Item;port=NAME;send=t1,t2;return=t1,t2;key=K;data=TEXT;timeout=MS
    (NSServices: message and menu are required)
"""

var values: [String: String] = [:]
var documentSpecs: [String] = []
var serviceSpecs: [String] = []
var printExecutable = false
var args = CommandLine.arguments.dropFirst()
let known: Set = ["executable", "build-dir", "product", "name", "identifier", "version", "principal-class", "resources",
                  "info-plist", "output", "document-type", "service", "icon-file", "link-resources-into", "platform",
                  "architecture"]
while let a = args.popFirst() {
    if a == "--help" || a == "-h" { print(usage); exit(0) }
    if a == "--print-executable" { printExecutable = true; continue }
    guard a.hasPrefix("--"), known.contains(String(a.dropFirst(2))) else { fail("unknown argument \(a)\n\(usage)") }
    guard let v = args.popFirst() else { fail("\(a) needs a value") }
    if a == "--document-type" { documentSpecs.append(v) } else if a == "--service" { serviceSpecs.append(v) } else { values[String(a.dropFirst(2))] = v }
}
guard let id = values["identifier"] else { fail("--identifier is required\n\(usage)") }
let product = values["product"]
guard let name = values["name"] ?? product else { fail("--name or --product is required\n\(usage)") }
let exe: String
if let e = values["executable"] {
    exe = e
} else if let b = values["build-dir"], let p = product {
    exe = (b as NSString).appendingPathComponent(p)
} else {
    fail("--executable, or --build-dir with --product, is required\n\(usage)")
}
var spec = BundleSpec(executable: exe, name: name, identifier: id, outputDirectory: values["output"] ?? ".")
let exeName = (exe as NSString).lastPathComponent
if exeName != name { spec.executableName = exeName }
if let v = values["version"] { spec.version = v }
if let p = values["principal-class"] { spec.principalClass = p }
if let p = values["platform"] { spec.platform = p }
if let a = values["architecture"] {
    guard ["amd64", "aarch64"].contains(a) else { fail("--architecture is amd64 or aarch64, not \(a)") }
    spec.architecture = a
}
spec.resources = values["resources"]
spec.infoTemplate = values["info-plist"]
spec.resourceBundlesFrom = values["build-dir"]
spec.linkResourceBundlesInto = values["link-resources-into"]
spec.iconFile = values["icon-file"]
do {
    for d in documentSpecs { spec.documentTypes.append(try DocumentType(parsing: d)) }
    for d in serviceSpecs { spec.services.append(try ServiceSpec(parsing: d)) }
    let app = try Bundler.assemble(spec)
    print(printExecutable ? "\(app)/Contents/\(spec.platform)/\(spec.executableName ?? spec.name)" : app)
} catch {
    fail(error.description)
}
