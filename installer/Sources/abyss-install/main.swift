// SPDX-License-Identifier: BSD-2-Clause
//
// abyss-install: the installer's root service (docs/INSTALLER.md §5.1).
//
//   abyss-install [--dry-run] PLAN.plist
//
// Reads a plan, takes the machine's facts itself (nothing the caller says
// about the disks is trusted), and runs the steps InstallKit compiles, or
// says why there are none. --dry-run prints the steps and changes nothing.
// Exit status: 0 done, 1 a step failed, 2 refused or unusable input.

import Foundation
import InstallKit
@_spi(Otorongo) import OtoPlatform

func say(_ s: String) { FileHandle.standardError.write(Data(("abyss-install: " + s + "\n").utf8)) }

func usage() -> Never {
    say("usage: abyss-install [--dry-run] PLAN.plist")
    exit(2)
}

var args = Array(CommandLine.arguments.dropFirst())
let dryRun = args.first == "--dry-run"
if dryRun { args.removeFirst() }
guard args.count == 1 else { usage() }

// Base's tools by their names, whatever the caller's PATH was.
unsafe setenv("PATH", "/sbin:/bin:/usr/sbin:/usr/bin:/usr/local/sbin:/usr/local/bin", 1)

let plan: Plan
do {
    let data = try Data(contentsOf: URL(fileURLWithPath: args[0]))
    plan = try PropertyListDecoder().decode(Plan.self, from: data)
} catch {
    say("cannot read the plan \(args[0]): \(error)")
    exit(2)
}

if !dryRun, getuid() != 0 {
    say("must run as root (or with --dry-run)")
    exit(2)
}

// MARK: The machine's facts

let payloadDir = ProcessInfo.processInfo.environment["ABYSS_INSTALL_PAYLOAD"] ?? "/usr/local/share/abyss-install"

func size(_ path: String) -> UInt64 {
    ((try? FileManager.default.attributesOfItem(atPath: path))?[.size] as? NSNumber)?.uint64Value ?? 0
}

/// A list of packages the medium carries (`desktops/<name>`, `system`): one
/// package name a line; nil where there is no list.
func carried(_ list: String) -> [String] {
    guard let data = FileManager.default.contents(atPath: "\(payloadDir)/\(list)") else { return [] }
    return Array(data).split(separator: UInt8(ascii: "\n")).map { String(decoding: $0, as: UTF8.self) }
        .map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty && !$0.hasPrefix("#") }
}

/// The packages of each desktop the medium carries.
func carriedDesktops() -> [Desktop: [String]] {
    var out: [Desktop: [String]] = [:]
    for d in Desktop.allCases where d != .none {
        let packages = carried("desktops/\(d.rawValue)")
        if !packages.isEmpty { out[d] = packages }
    }
    return out
}

func keymaps() -> Set<String> {
    let names = (try? FileManager.default.contentsOfDirectory(atPath: "/usr/share/vt/keymaps")) ?? []
    return Set(names.filter { $0.hasSuffix(".kbd") }.map { String($0.dropLast(4)) })
}

func timezones() -> Set<String> {
    let base = "/usr/share/zoneinfo"
    var out: Set<String> = []
    for rel in (try? FileManager.default.subpathsOfDirectory(atPath: base)) ?? [] {
        let type = (try? FileManager.default.attributesOfItem(atPath: "\(base)/\(rel)"))?[.type] as? FileAttributeType
        if type == .typeRegular, !rel.hasSuffix(".tab"), !rel.hasSuffix(".zi"), rel != "leapseconds", rel != "tzdata.zi" {
            out.insert(rel)
        }
    }
    return out
}

let confxml = Spawn.run(["sysctl", "-b", "kern.geom.confxml"])
guard confxml.succeeded else {
    say("cannot read GEOM's disks (sysctl kern.geom.confxml): \(confxml.stderrText)")
    exit(2)
}
let inventory: Inventory
do {
    inventory = try Inventory(confxml: confxml.stdout)
} catch {
    say("cannot read GEOM's disks: \(error)")
    exit(2)
}
var medium: Set<String> = []
for v in Platform.volumes() where v.source.hasPrefix("/dev/") {
    if let d = inventory.disk(holding: v.source) { medium.insert(d.name) }
}
let payload = Payload(espImage: "\(payloadDir)/esp.img", espBytes: size("\(payloadDir)/esp.img"),
                      rootImage: "\(payloadDir)/root.img", rootBytes: size("\(payloadDir)/root.img"),
                      repositories: "\(payloadDir)/repos", desktops: carriedDesktops(), system: carried("system"))
guard payload.rootBytes > 0, payload.espBytes > 0 else {
    say("this medium carries no system to install (\(payloadDir)/esp.img and root.img)")
    exit(2)
}
let machine = Machine(inventory: inventory, mediumDisks: medium, keymaps: keymaps(), timezones: timezones(),
                      payload: payload)

// MARK: Compile, then run

let steps: [Step]
switch compile(plan, on: machine) {
case .failure(let refusal):
    say(refusal.description)
    exit(2)
case .success(let s):
    steps = s
}
if dryRun {
    print(render(steps), terminator: "")
    exit(0)
}

for (i, step) in steps.enumerated() {
    say("step \(i + 1) of \(steps.count): \(step.purpose)")
    switch step.action {
    case .run(let argv, let input):
        let r = Spawn.run(argv, input: input?.bytes, stderr: .merge)
        guard r.succeeded else {
            say("could not \(step.purpose): \(argv[0]) ended with status \(r.code)")
            FileHandle.standardError.write(Data(r.stdout.suffix(4096)))
            exit(1)
        }
    case .write(let path, let contents):
        guard FileManager.default.createFile(atPath: path, contents: Data(contents.utf8)) else {
            say("could not \(step.purpose): cannot write \(path)")
            exit(1)
        }
    case .append(let path, let contents):
        guard let h = FileHandle(forWritingAtPath: path) else {
            say("could not \(step.purpose): cannot open \(path)")
            exit(1)
        }
        h.seekToEndOfFile()
        h.write(Data(contents.utf8))
        h.closeFile()
    }
}
say("done: \(plan.disk.device) holds the new system")
