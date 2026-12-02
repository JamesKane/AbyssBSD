// SPDX-License-Identifier: BSD-2-Clause
//
// otomenu: ask an application what it can do, and have it do it (PHASE3
// P3.7). Imported from ADE's abyssmenu (AbyssBSD desktop/de/abyssmenu/
// main.swift, 381a0bc4), relicensed BSD-2-Clause by the owner; it finds
// applications through bootstrapd (or its fallback).
//
//     otomenu list                                # applications publishing menus
//     otomenu describe converter                  # the vocabulary: verbs, keys, arguments
//     otomenu validate converter                  # what can run now, and why not
//     otomenu run converter edit.copy             # invoke one verb; prints its result
//     otomenu run finder go.to-folder path=/tmp   # ... with typed arguments
//
// Output is line-oriented for a script. `run` exits 0 on `ok`, 1 on
// `refused` (the reason on stderr), 2 when the application could not be
// reached.

@_spi(Otorongo) import OtoIPC

#if canImport(Glibc)
import Glibc
#endif

func emit(_ fd: Int32, _ s: String) {
    let b = Array((s + "\n").utf8)
    _ = unsafe b.withUnsafeBufferPointer { unsafe write(fd, $0.baseAddress, b.count) }
}
func fail(_ s: String, code: Int32 = 2) -> Never { emit(2, "otomenu: \(s)"); exit(code) }

let usage = """
usage: otomenu list
       otomenu describe APP
       otomenu validate APP
       otomenu run APP VERB [NAME=VALUE ...]
"""

signal(SIGPIPE, SIG_IGN)
let args = Array(CommandLine.arguments.dropFirst())
guard let cmd = args.first else { emit(2, usage); exit(2) }

func service(_ i: Int) -> String {
    guard i < args.count else { emit(2, usage); exit(2) }
    do { return try MenuClient.resolve(args[i]) } catch { fail("\(error)") }
}

func state(_ e: Enablement?) -> String {
    switch e {
    case .enabled?:           return "enabled"
    case .disabled(let why)?: return "disabled (\(why))"
    case nil:                 return "unknown"
    }
}

switch cmd {
case "list":
    for s in MenuClient.services() {
        let app = (try? MenuClient.describe(s))?.model.appName ?? "?"
        emit(1, "\(app)\t\(s)")
    }

case "describe":
    let s = service(1)
    let d: (model: MenuBarModel, enablement: [String: Enablement])
    do { d = try MenuClient.describe(s) } catch { fail("\(s): \(error)") }
    emit(1, "app \(d.model.appName)")
    func show(_ menu: Menu, depth: Int) {
        let pad = String(repeating: "  ", count: depth)
        emit(1, "\(pad)menu \(menu.title)")
        for item in menu.items {
            switch item {
            case .separator: break
            case .submenu(let m): show(m, depth: depth + 1)
            case .command(let c):
                var line = "\(pad)  \(c.verb)\t\(c.title)"
                if let k = c.key { line += "\t\(k.display)" }
                line += "\t\(state(d.enablement[c.verb]))"
                if c.state != .off { line += c.state == .on ? "\tchecked" : "\tmixed" }
                emit(1, line)
                emit(1, "\(pad)    \(c.summary)")
                for a in c.arguments {
                    emit(1, "\(pad)    arg \(a.name): \(a.type.rawValue) — \(a.summary)")
                }
            }
        }
    }
    for m in d.model.menus { show(m, depth: 0) }

case "validate":
    let s = service(1)
    let v: [String: Enablement]
    do { v = try MenuClient.validate(s) } catch { fail("\(s): \(error)") }
    for verb in v.keys.sorted() { emit(1, "\(verb)\t\(state(v[verb]))") }

case "run":
    let s = service(1)
    guard args.count > 2 else { emit(2, usage); exit(2) }
    let verb = args[2]
    var arguments: [String: String] = [:]
    for a in args.dropFirst(3) {
        // NAME=VALUE, split at the first "=" byte.
        let b = Array(a.utf8)
        guard let eq = b.firstIndex(of: 0x3D) else { fail("argument \(a) is not NAME=VALUE") }
        arguments[String(decoding: b[..<eq], as: UTF8.self)] = String(decoding: b[(eq + 1)...], as: UTF8.self)
    }
    let r: CommandResult
    do { r = try MenuClient.activate(s, verb: verb, arguments: arguments) } catch {
        fail("\(s): \(error)")
    }
    switch r {
    case .ok(let value):
        emit(1, value.map { "ok \($0)" } ?? "ok")
    case .refused(let why):
        emit(1, "refused")
        fail(why, code: 1)
    }

case "-h", "--help":
    emit(1, usage)

default:
    emit(2, usage)
    exit(2)
}
