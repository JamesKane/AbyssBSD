// SPDX-License-Identifier: BSD-2-Clause
//
// otorongo-foreign: renders Aqua parts for toolkits that are not ours (S6).
//
//   otorongo-foreign assets  <assets.tsv> <outdir>      GTK theme PNGs
//   otorongo-foreign cursors <outdir>                    Xcursor files + aliases
//   otorongo-foreign icons   <mapping.tsv> <outdir>      icon theme PNGs (outdir = the theme root)
//   otorongo-foreign check <prefix-share-dir>            read the written cursors and icon index back
//   otorongo-foreign sheet <out.png> <size> <xcursor files…>   a contact sheet, for looking at
//
// OTO_THEME_DIR names a private copy of the theme, as for every Appearance tool.

import Foundation
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import Appearance
import ForeignTheme

/// Premultiplied RGBA, top row first: the one form images pass through here.
struct Bitmap {
    var width: Int, height: Int
    var rgba: [UInt8]
    init(width: Int, height: Int) { self.width = width; self.height = height; rgba = [UInt8](repeating: 0, count: width * height * 4) }

    init(drawing draw: (CGContext, CGRect) throws -> Void, width: Int, height: Int) throws {
        self.init(width: width, height: height)
        guard let c = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
                                space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)
        else { throw Failure("no context \(width)x\(height)") }
        try draw(c, CGRect(x: 0, y: 0, width: width, height: height))
        guard let img = c.makeImage() else { throw Failure("no image") }
        for y in 0..<height { for x in 0..<width {
            let p = img.pixel(x: x, y: y), i = (y * width + x) * 4
            rgba[i] = p.r; rgba[i + 1] = p.g; rgba[i + 2] = p.b; rgba[i + 3] = p.a
        } }
    }

    /// Columns/rows `[x, x+w) × [y, y+h)`.
    func cropped(x: Int, y: Int = 0, width w: Int, height h: Int? = nil) -> Bitmap {
        let h = h ?? height - y
        var out = Bitmap(width: w, height: h)
        for r in 0..<h { for c in 0..<w {
            let s = ((y + r) * width + x + c) * 4, d = (r * w + c) * 4
            for k in 0..<4 { out.rgba[d + k] = rgba[s + k] }
        } }
        return out
    }
    /// Paste `src` with its top left at (x, y), replacing.
    mutating func paste(_ src: Bitmap, x: Int, y: Int = 0) {
        for r in 0..<src.height { for c in 0..<src.width {
            let s = (r * src.width + c) * 4, d = ((y + r) * width + x + c) * 4
            for k in 0..<4 { rgba[d + k] = src.rgba[s + k] }
        } }
    }
    func png() throws -> Data {
        guard let img = CGImage(width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: width * 4,
                                space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                bitmapInfo: CGBitmapInfo(alphaInfo: .premultipliedLast),
                                provider: CGDataProvider(data: Data(rgba))!, decode: nil,
                                shouldInterpolate: false, intent: .defaultIntent),
              let d = img.pngData() else { throw Failure("png") }
        return d
    }
    var argb: [UInt32] {
        (0..<width * height).map { i in
            UInt32(rgba[i * 4 + 3]) << 24 | UInt32(rgba[i * 4]) << 16 | UInt32(rgba[i * 4 + 1]) << 8 | UInt32(rgba[i * 4 + 2])
        }
    }
}

struct Failure: Error, CustomStringConvertible { var description: String; init(_ d: String) { description = d } }

func part(_ name: String, _ states: [String] = [], _ params: [String: Double] = [:], width: Int, height: Int,
          inset: Int = 0) throws -> Bitmap {
    try Bitmap(drawing: { c, r in
        try Appearance.drawPart(name, state: PartState(try DrawState(names: Set(states)), parameters: params),
                                in: r.insetBy(dx: CGFloat(inset), dy: CGFloat(inset)), context: c)
    }, width: width, height: height)
}

/// An asset from the manifest. `@name` parts are compositions of several parts.
func asset(_ s: AssetSpec, among all: [AssetSpec] = []) throws -> Bitmap {
    switch s.part {
    case "@crop":
        // A rectangle of another asset: states = source file, x, y, w, h.
        let a = s.states
        guard a.count == 5, let src = all.first(where: { $0.file == a[0] }), let x = Int(a[1]), let y = Int(a[2]),
              let w = Int(a[3]), let h = Int(a[4]), w == s.width, h == s.height else { throw Failure("bad @crop for \(s.file)") }
        return try asset(src, among: all).cropped(x: x, y: y, width: w, height: h)
    case "@entry-focus":
        // The field inset by the ring's 3 px, the ring around it (tasks-1: field 175x22 in a 181x28 frame).
        let ring = try part("focusring", s.states, s.parameters, width: s.width, height: s.height)
        let field = try part("textfield", [], s.parameters, width: s.width - 6, height: s.height - 6)
        var out = ring
        // The ring is a halo only; the field goes over its middle.
        for r in 0..<field.height { for c in 0..<field.width {
            let d = ((3 + r) * out.width + 3 + c) * 4, f = (r * field.width + c) * 4
            for k in 0..<4 { out.rgba[d + k] = field.rgba[f + k] }
        } }
        return out
    case "@entry-pad":
        // The field alone, in the frame the focused one has, so the box does not change size on focus.
        var out = Bitmap(width: s.width, height: s.height)
        out.paste(try part("textfield", s.states, s.parameters, width: s.width - 6, height: s.height - 6), x: 3, y: 3)
        return out
    case "@slider-knob":
        // value=0 puts the knob's centre at x 8.5: the first 17 columns are the knob.
        return try part("slider", s.states, s.parameters.merging(["value": 0, "ticks": 0]) { a, _ in a },
                        width: 100, height: s.height).cropped(x: 0, width: s.width)
    case "@progress-bar":
        // The blue body of `progress` filled to its full width, without the shadow rows beneath it.
        return try part("progress", s.states, s.parameters, width: s.width, height: s.height + 3)
            .cropped(x: 0, width: s.width, height: s.height)
    case "@slider-trough":
        // Left cap from a render with the knob at the far right, right cap from one with it at the left.
        var p = s.parameters; p["ticks"] = 0
        p["value"] = 1
        let a = try part("slider", s.states, p, width: 100, height: 24).cropped(x: 0, y: 3, width: 100, height: s.height)
        p["value"] = 0
        let b = try part("slider", s.states, p, width: 100, height: 24).cropped(x: 0, y: 3, width: 100, height: s.height)
        var out = Bitmap(width: s.width, height: s.height)
        let half = s.width / 2
        out.paste(a.cropped(x: 0, width: half), x: 0)
        out.paste(b.cropped(x: 100 - (s.width - half), width: s.width - half), x: half)
        return out
    default:
        return try part(s.part, s.states, s.parameters, width: s.width, height: s.height)
    }
}

func write(_ data: Data, to url: URL) throws {
    try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
    try data.write(to: url)
}

func run() throws {
    let args = Array(CommandLine.arguments.dropFirst())
    guard let cmd = args.first else { throw Failure("usage: otorongo-foreign assets|cursors|icons|colors …") }
    switch cmd {
    case "assets" where args.count == 3:
        let specs = try AssetSpec.parse(String(contentsOfFile: args[1], encoding: .utf8))
        for s in specs { try write(asset(s, among: specs).png(), to: URL(fileURLWithPath: args[2]).appendingPathComponent(s.file)) }
        print("assets: \(specs.count) images in \(args[2])")
    case "cursors" where args.count == 2:
        let out = URL(fileURLWithPath: args[1])
        try? FileManager.default.removeItem(at: out)
        for (name, links) in CursorNames.aliases {
            var images: [XcursorImage] = []
            for size in CursorNames.sizes {
                let bm = try Bitmap(drawing: { c, r in try Appearance.drawPart("cursor." + name, in: r, context: c) }, width: size, height: size)
                guard let hot = Appearance.hotspot(of: "cursor." + name, size: CGSize(width: size, height: size))
                else { throw Failure("cursor.\(name) has no hotspot") }
                images.append(XcursorImage(nominalSize: UInt32(size), width: UInt32(size), height: UInt32(size),
                                           xhot: UInt32(max(0, min(Double(size - 1), hot.x.rounded()))),
                                           yhot: UInt32(max(0, min(Double(size - 1), hot.y.rounded()))), pixels: bm.argb))
            }
            try write(Data(Xcursor.encode(images)), to: out.appendingPathComponent(name))
            for l in links { try FileManager.default.createSymbolicLink(atPath: out.appendingPathComponent(l).path, withDestinationPath: name) }
        }
        print("cursors: \(CursorNames.aliases.count) cursors in \(args[1])")
    case "icons" where args.count == 3:
        let root = URL(fileURLWithPath: args[2])
        var seen = Set<String>(), count = 0
        let mapping = try String(contentsOfFile: args[1], encoding: .utf8)
        var done: [String: (String, String)] = [:]      // name -> (context, list)
        for line in mapping.split(separator: "\n") where !line.hasPrefix("#") {
            let f = line.split(separator: "\t").map(String.init)
            guard f.count == 3, let d = IconNames.destination(source: f[2]) else { continue }
            if !seen.insert(d.context + "/" + d.name).inserted { continue }
            done[d.name] = (d.context, f[0])
        }
        for (name, (context, list)) in done.sorted(by: { $0.key < $1.key }) {
            for size in IconNames.sizes {
                let bm = try Bitmap(drawing: { c, r in try Appearance.drawPart(list, in: r, context: c) }, width: size, height: size)
                try write(bm.png(), to: root.appendingPathComponent("\(size)x\(size)/\(context)/\(name).png"))
                count += 1
            }
            for (alias, orig) in IconNames.aliases where orig == name && alias != name {
                for size in IconNames.sizes {
                    let dir = root.appendingPathComponent("\(size)x\(size)/\(context)")
                    let l = dir.appendingPathComponent("\(alias).png")
                    try? FileManager.default.removeItem(at: l)
                    try FileManager.default.createSymbolicLink(atPath: l.path, withDestinationPath: "\(name).png")
                }
            }
        }
        try write(Data(IconNames.indexTheme().utf8), to: root.appendingPathComponent("index.theme"))
        print("icons: \(count) images, \(done.count) names in \(args[2])")
    case "sheet" where args.count >= 3:
        // A contact sheet of Xcursor files at one size, for looking at (QA): sheet <out.png> <size> <files…>
        let size = Int(args[2]) ?? 48, files = Array(args.dropFirst(3))
        var out = Bitmap(width: files.count * (size + 8) + 8, height: size + 16)
        for i in 0..<out.width * out.height { out.rgba[i * 4] = 205; out.rgba[i * 4 + 1] = 205; out.rgba[i * 4 + 2] = 215; out.rgba[i * 4 + 3] = 255 }
        for (i, f) in files.enumerated() {
            let ims = try Xcursor.parse([UInt8](Data(contentsOf: URL(fileURLWithPath: f))))
            guard let im = ims.first(where: { Int($0.nominalSize) == size }) else { continue }
            for y in 0..<Int(im.height) { for x in 0..<Int(im.width) {
                let p = im.pixels[y * Int(im.width) + x], a = Int(p >> 24)
                let d = ((8 + y) * out.width + 8 + i * (size + 8) + x) * 4
                for (k, sh) in [16, 8, 0].enumerated() { out.rgba[d + k] = UInt8(min(255, Int((p >> UInt32(sh)) & 255) + Int(out.rgba[d + k]) * (255 - a) / 255)) }
            } }
            let hx = 8 + i * (size + 8) + Int(im.xhot), hy = 8 + Int(im.yhot)
            let d = (hy * out.width + hx) * 4; out.rgba[d] = 255; out.rgba[d + 1] = 0; out.rgba[d + 2] = 255
        }
        try write(out.png(), to: URL(fileURLWithPath: args[1]))
    case "check" where args.count == 2:
        // The written themes, read back: cursors parse and carry every size, the default arrow's tip is
        // opaque and its far corner clear; every icon directory the index lists exists.
        let icons = URL(fileURLWithPath: args[1]).appendingPathComponent("icons/Otorongo")
        var problems: [String] = []
        for (name, links) in CursorNames.aliases {
            let url = icons.appendingPathComponent("cursors/" + name)
            guard let data = try? Data(contentsOf: url), let ims = try? Xcursor.parse([UInt8](data)) else { problems.append("cursor \(name) unreadable"); continue }
            if ims.map({ Int($0.nominalSize) }) != CursorNames.sizes { problems.append("cursor \(name): sizes") }
            for l in links where (try? FileManager.default.destinationOfSymbolicLink(atPath: icons.appendingPathComponent("cursors/" + l).path)) != name {
                problems.append("cursor link \(l) does not lead to \(name)")
            }
            if name == "default", let im = ims.first(where: { $0.nominalSize == 24 }) {
                let w = Int(im.width)
                if im.pixels[3 * w + 5] >> 24 < 200 { problems.append("default arrow: tip (5,3) is not opaque") }
                if im.pixels[3 * w + 19] >> 24 != 0 { problems.append("default arrow: (19,3) is not clear") }
            }
        }
        let index = (try? String(contentsOf: icons.appendingPathComponent("index.theme"), encoding: .utf8)) ?? ""
        for d in index.split(separator: "\n").first(where: { $0.hasPrefix("Directories=") })?.dropFirst(12).split(separator: ",") ?? [] {
            if !FileManager.default.fileExists(atPath: icons.appendingPathComponent(String(d)).path) { problems.append("icon directory \(d) missing") }
        }
        if index.isEmpty { problems.append("no icon index.theme") }
        if problems.isEmpty { print("check: cursors and icon index read back") } else { throw Failure(problems.joined(separator: "\n")) }
    case "montage" where args.count >= 4:
        // PNGs side by side on grey at an integer scale, for looking at (QA): montage <out.png> <scale> <files…>
        let k = max(1, Int(args[2]) ?? 1)
        let imgs = try args.dropFirst(3).map { f -> CGImage in
            guard let i = CGImage.decodePNG(try Data(contentsOf: URL(fileURLWithPath: f))) else { throw Failure("decode \(f)") }
            return i }
        let h = (imgs.map(\.height).max() ?? 1) * k + 8, w = imgs.reduce(8) { $0 + $1.width * k + 8 }
        var out = Bitmap(width: w, height: h)
        for i in 0..<w * h { out.rgba[i * 4] = 214; out.rgba[i * 4 + 1] = 214; out.rgba[i * 4 + 2] = 214; out.rgba[i * 4 + 3] = 255 }
        var x0 = 8
        for im in imgs {
            for y in 0..<im.height * k { for x in 0..<im.width * k {
                let p = im.pixel(x: x / k, y: y / k), d = ((4 + y) * w + x0 + x) * 4, a = Int(p.a)
                out.rgba[d] = UInt8(min(255, Int(p.r) + Int(out.rgba[d]) * (255 - a) / 255))
                out.rgba[d + 1] = UInt8(min(255, Int(p.g) + Int(out.rgba[d + 1]) * (255 - a) / 255))
                out.rgba[d + 2] = UInt8(min(255, Int(p.b) + Int(out.rgba[d + 2]) * (255 - a) / 255))
            } }
            x0 += im.width * k + 8
        }
        try write(out.png(), to: URL(fileURLWithPath: args[1]))
    default: throw Failure("usage: otorongo-foreign assets <assets.tsv> <dir> | cursors <dir> | icons <mapping.tsv> <dir>")
    }
}

do { try run() } catch { FileHandle.standardError.write(Data("otorongo-foreign: \(error)\n".utf8)); exit(1) }
