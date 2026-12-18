// SPDX-License-Identifier: BSD-2-Clause
//
// otorongo-refcheck: compare Otorongo's renders with the Jaguar references
// (PHASE1 P1.16, REFERENCE-SCREENS §2). See refcheck/README.md.

import Foundation
import RefCheckCore

let usage = """
usage:
  otorongo-refcheck compare <ref.png> <render.png> [options]
  otorongo-refcheck part <name> --ref <ref-id> --crop x,y,w,h [--state a,b] [--size regular|small|mini]
                         [--background reference|white|clear] [options]
  otorongo-refcheck scene <recipe.plist> [options]
  otorongo-refcheck record <name> <compare|part|scene> ...   (as above, and write refcheck/<name>.md)
  otorongo-refcheck parts                                    (list the parts Appearance can draw)
options:
  --crop x,y,w,h          compare only this rectangle (compare; the reference crop for part)
  --rows y1,y2  --cols x1 scan lines for edge geometry (in the compared image's pixels)
  --samples "x,y;x,y,g"   colour samples; a third field g marks a gradient sample
  --mask x,y,w,h          leave out of colour, region and edge checks (repeatable)
  --name <name>           output name (default: derived from the inputs)
  --out <dir>             output directory (default: refcheck/out/<name>)
  --deviation "text"      a deliberate deviation, for the record (repeatable)
environment: OTO_REFERENCE_DIR (default ~/.cache/otorongo/reference/macosx102)
exit status: 0 pass, 1 fail, 2 usage or error
"""

struct Options {
    var positional: [String] = []
    var values: [String: [String]] = [:]
    func one(_ k: String) -> String? { values[k]?.last }
    func all(_ k: String) -> [String] { values[k] ?? [] }
}

func parse(_ args: ArraySlice<String>) throws -> Options {
    var o = Options()
    var it = args.makeIterator()
    while let a = it.next() {
        if a.hasPrefix("--") {
            guard let v = it.next() else { throw RefCheckError.usage("\(a) needs a value") }
            o.values[String(a.dropFirst(2)), default: []].append(v)
        } else {
            o.positional.append(a)
        }
    }
    return o
}

func request(_ o: Options) throws -> CompareRequest {
    var r = CompareRequest()
    for v in o.all("rows") {
        guard let rows = integers(v) else { throw RefCheckError.usage("bad --rows \(v)") }
        r.scanLines += rows.map { ScanLine(.row, $0) }
    }
    for v in o.all("cols") {
        guard let cols = integers(v) else { throw RefCheckError.usage("bad --cols \(v)") }
        r.scanLines += cols.map { ScanLine(.column, $0) }
    }
    for v in o.all("samples") {
        for s in v.split(separator: ";") {
            let f = s.split(separator: ",", omittingEmptySubsequences: false)
            guard f.count == 2 || (f.count == 3 && f[2] == "g"), let x = Int(f[0]), let y = Int(f[1]) else {
                throw RefCheckError.usage("bad sample \(s) (want x,y or x,y,g)")
            }
            r.samples.append(Sample(x: x, y: y, gradient: f.count == 3))
        }
    }
    for m in o.all("mask") {
        guard let rect = PixelRect(m) else { throw RefCheckError.usage("bad mask \(m)") }
        r.masks.append(rect)
    }
    return r
}

/// The repository root: the nearest directory upward holding refcheck/.
func repoRoot() -> URL {
    var u = URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
    while u.path != "/" {
        if FileManager.default.fileExists(atPath: u.appendingPathComponent("refcheck/references.tsv").path) { return u }
        u.deleteLastPathComponent()
    }
    return URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
}

func referenceURL(_ id: String) -> URL {
    let dir = ProcessInfo.processInfo.environment["OTO_REFERENCE_DIR"]
        ?? (NSHomeDirectory() + "/.cache/otorongo/reference/macosx102")
    return URL(fileURLWithPath: dir).appendingPathComponent("\(id).png")
}

func gitHash(_ root: URL) -> String {
    let p = Process()
    p.executableURL = URL(fileURLWithPath: "/usr/bin/env")
    p.arguments = ["git", "-C", root.path, "rev-parse", "--short", "HEAD"]
    let pipe = Pipe(); p.standardOutput = pipe; p.standardError = FileHandle.nullDevice
    guard (try? p.run()) != nil else { return "" }
    p.waitUntilExit()
    let s = String(decoding: pipe.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        .trimmingCharacters(in: .whitespacesAndNewlines)
    guard p.terminationStatus == 0 else { return "" }
    // Mark a dirty tree, so a record never claims a commit it was not made
    // from: changed, staged or untracked files (a new parts/*.dl) all count.
    let d = Process()
    d.executableURL = URL(fileURLWithPath: "/usr/bin/env")
    d.arguments = ["git", "-C", root.path, "status", "--porcelain"]
    let out = Pipe(); d.standardOutput = out; d.standardError = FileHandle.nullDevice
    guard (try? d.run()) != nil else { return s + "+dirty" }
    let status = out.fileHandleForReading.readDataToEndOfFile()
    d.waitUntilExit()
    return d.terminationStatus == 0 && status.isEmpty ? s : s + "+dirty"
}

/// A screen the real WindowServer makes (PHASE2 P2.12): `oto-livescene`,
/// from `OTO_LIVESCENE` or the windowserver package's debug build.
func liveScene(_ live: SceneRecipe.Live, width: Int, height: Int, desktop: RGB) throws -> Raster {
    let exe = ProcessInfo.processInfo.environment["OTO_LIVESCENE"].flatMap { $0.isEmpty ? nil : $0 }
        ?? repoRoot().appendingPathComponent("Packages/otorongo-windowserver/.build/debug/oto-livescene").path
    guard FileManager.default.isExecutableFile(atPath: exe) else {
        throw RefCheckError.usage("\(exe) is not built (swift build --product oto-livescene in otorongo-windowserver)")
    }
    let out = FileManager.default.temporaryDirectory.appendingPathComponent("oto-live-\(getpid()).png")
    defer { try? FileManager.default.removeItem(at: out) }
    let p = Process()
    p.executableURL = URL(fileURLWithPath: exe)
    if let app = live.app {
        // The AppKit app, from `OTO_REFCHECK_APPS` (a directory), or else
        // the debug build of the integration package or the shell's (the
        // Finder's scenes).
        let given = ProcessInfo.processInfo.environment["OTO_REFCHECK_APPS"].flatMap { $0.isEmpty ? nil : $0 }
        let directories = given.map { [$0] } ?? ["otorongo-integration", "otorongo-shell", "otorongo-apps"].map {
            repoRoot().appendingPathComponent("Packages/\($0)/.build/debug").path
        }
        guard let path = directories.map({ $0 + "/" + app.product })
            .first(where: FileManager.default.isExecutableFile(atPath:)) else {
            throw RefCheckError.usage("\(app.product) is not built (swift build --product \(app.product) "
                + "in its package)")
        }
        p.arguments = live.arguments(width: width, height: height, desktop: desktop, out: out.path, appPath: path)
    } else {
        p.arguments = live.arguments(width: width, height: height, desktop: desktop, out: out.path)
    }
    try p.run()
    p.waitUntilExit()
    guard p.terminationStatus == 0 else { throw RefCheckError.badImage("oto-livescene exited \(p.terminationStatus)") }
    return try Raster.load(png: out)
}

/// Run one check; returns (name, reference id, crop, result).
func check(_ verb: String, _ o: Options) throws -> (String, String, PixelRect?, CompareResult, Raster, Raster) {
    var req = try request(o)
    switch verb {
    case "compare":
        guard o.positional.count == 2 else { throw RefCheckError.usage(usage) }
        var ref = try Raster.load(png: URL(fileURLWithPath: o.positional[0]))
        var ren = try Raster.load(png: URL(fileURLWithPath: o.positional[1]))
        let crop = try o.one("crop").map { s -> PixelRect in
            guard let r = PixelRect(s) else { throw RefCheckError.usage("bad crop \(s)") }; return r
        }
        if let c = crop {
            guard let a = ref.cropped(to: c), let b = ren.cropped(to: c) else { throw RefCheckError.usage("crop outside the images") }
            ref = a; ren = b
        }
        let name = o.one("name") ?? URL(fileURLWithPath: o.positional[1]).deletingPathExtension().lastPathComponent
        let id = URL(fileURLWithPath: o.positional[0]).deletingPathExtension().lastPathComponent
        return (name, id, crop, try Compare.run(reference: ref, render: ren, req), ref, ren)
    case "part":
        guard let part = o.positional.first, let id = o.one("ref"), let cs = o.one("crop"), let crop = PixelRect(cs) else {
            throw RefCheckError.usage(usage)
        }
        guard let ref = try Raster.load(png: referenceURL(id)).cropped(to: crop) else {
            throw RefCheckError.usage("crop \(crop) is outside \(id)")
        }
        let bg: Raster? = switch o.one("background") ?? "reference" {
        case "reference": ref
        case "white": Raster(width: crop.w, height: crop.h)
        case "clear": nil
        case let s: throw RefCheckError.usage("bad background \(s)")
        }
        let spec = try PartSpec((o.one("state") ?? "").split(separator: ",").map(String.init))
        let ren = try Render.part(part, spec: spec, size: o.one("size") ?? "regular", width: crop.w, height: crop.h,
                                  background: bg, renderer: AppearanceRenderer())
        return (o.one("name") ?? "\(part)@\(id)", id, crop, try Compare.run(reference: ref, render: ren, req), ref, ren)
    case "scene":
        guard let path = o.positional.first else { throw RefCheckError.usage(usage) }
        let recipe = try SceneRecipe(plist: Data(contentsOf: URL(fileURLWithPath: path)))
        let ref = try Raster.load(png: referenceURL(recipe.reference))
        req.scanLines += recipe.request.scanLines
        req.samples += recipe.request.samples
        req.masks += recipe.request.masks
        // An acceptance must cite a record that exists.
        for a in recipe.request.accepted {
            let f = repoRoot().appendingPathComponent("refcheck/\(a.record).md")
            guard FileManager.default.fileExists(atPath: f.path) else {
                throw RefCheckError.recipe("accepted region \(a.rect) cites refcheck/\(a.record).md, which does not exist")
            }
        }
        req.accepted += recipe.request.accepted
        let w = recipe.width ?? ref.width, h = recipe.height ?? ref.height
        let ren = if let live = recipe.live {
            try liveScene(live, width: w, height: h, desktop: recipe.desktop)
        } else {
            try recipe.render(width: w, height: h, reference: ref, parts: AppearanceRenderer(), text: OtoTextRenderer())
        }
        guard ren.width == ref.width, ren.height == ref.height else {
            throw RefCheckError.sizeMismatch("recipe canvas \(ren.width)×\(ren.height) vs reference \(ref.width)×\(ref.height)")
        }
        let name = o.one("name") ?? URL(fileURLWithPath: path).deletingPathExtension().lastPathComponent
        if let c = recipe.crop {
            guard let a = ref.cropped(to: c), let b = ren.cropped(to: c) else {
                throw RefCheckError.recipe("crop \(c) is outside the reference")
            }
            return (name, recipe.reference, c, try Compare.run(reference: a, render: b, req), a, b)
        }
        return (name, recipe.reference, nil, try Compare.run(reference: ref, render: ren, req), ref, ren)
    default:
        throw RefCheckError.usage(usage)
    }
}

func main() -> Int32 {
    var args = CommandLine.arguments.dropFirst()
    guard let first = args.first else { print(usage); return 2 }
    if first == "parts" { AppearanceRenderer().partNames().forEach { print($0) }; return 0 }
    var recordName: String?
    if first == "record" {
        args = args.dropFirst()
        guard let n = args.first else { print(usage); return 2 }
        recordName = n
        args = args.dropFirst()
    }
    guard let verb = args.first else { print(usage); return 2 }
    do {
        var o = try parse(args.dropFirst())
        if let n = recordName, o.one("name") == nil { o.values["name"] = [n] }
        let (name, id, crop, result, ref, ren) = try check(verb, o)
        let root = repoRoot()
        let out = URL(fileURLWithPath: o.one("out") ?? root.appendingPathComponent("refcheck/out/\(name)").path)
        try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
        try ref.writePNG(to: out.appendingPathComponent("reference.png"))
        try ren.writePNG(to: out.appendingPathComponent("render.png"))
        try Compare.heatMap(ref, ren).writePNG(to: out.appendingPathComponent("difference.png"))
        try Compare.sideBySide(ref, ren).writePNG(to: out.appendingPathComponent("side-by-side.png"))
        try Compare.overlay(ref, ren).writePNG(to: out.appendingPathComponent("overlay.png"))
        let themeDir = ProcessInfo.processInfo.environment["OTO_THEME_DIR"].flatMap { $0.isEmpty ? nil : $0 }
        var info = RecordInfo(name: name, reference: id, crop: crop, gitHash: gitHash(root), themeDirectory: themeDir,
                              deviations: o.all("deviation"))
        let recordFile = root.appendingPathComponent("refcheck/\(name).md")
        if recordName != nil, info.deviations.isEmpty, let old = try? String(contentsOf: recordFile, encoding: .utf8) {
            info.keptDeviations = Record.deviationsSection(of: old)
        }
        let md = Record.markdown(info, result)
        try md.write(to: out.appendingPathComponent("report.md"), atomically: true, encoding: .utf8)
        if recordName != nil {
            try md.write(to: root.appendingPathComponent("refcheck/\(name).md"), atomically: true, encoding: .utf8)
        }
        print("\(result.exact ? "PASS" : result.passed ? "PASS (with \(result.acceptedReasons.count) accepted)" : "FAIL")  \(name)  (\(out.path))")
        result.reasons.forEach { print("  - \($0)") }
        return result.passed ? 0 : 1
    } catch {
        FileHandle.standardError.write(Data("otorongo-refcheck: \(error)\n".utf8))
        return 2
    }
}

exit(main())
