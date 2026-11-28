// SPDX-License-Identifier: BSD-2-Clause
//
// Golden images: each part, frozen **after** it passed its reference check
// (REFERENCE-SCREENS §2 step 6). A golden guards against regressions; it is
// never the reference.
//
// Goldens/<group>.plist lists the renders: an array of
//   { name, part, state = [flags], size = regular|small|mini, label,
//     parameters = {name: number}, width, height }
// and Goldens/<group>/<name>.png is the frozen render (the part alone, on a
// transparent canvas of width × height, filling it).
//
// OTO_GOLDEN_UPDATE=<group> rewrites that group's PNGs from the current
// renders (OTO_GOLDEN_UPDATE=all for every group). Naming the group keeps a
// rewrite from clobbering another group's frozen goldens.

import Testing
import Foundation
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import Appearance

struct Golden: Decodable, Sendable, CustomStringConvertible {
    var name: String
    var part: String
    var state: [String]?
    var size: String?
    var label: String?
    var parameters: [String: Double]?
    var width: Int
    var height: Int
    var group = ""
    var description: String { "\(group)/\(name)" }
    enum CodingKeys: String, CodingKey { case name, part, state, size, label, parameters, width, height }
}

private let goldensDir = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("Goldens")

private func allGoldens() -> [Golden] {
    let files = (try? FileManager.default.contentsOfDirectory(atPath: goldensDir.path))?.filter { $0.hasSuffix(".plist") }.sorted() ?? []
    var out: [Golden] = []
    for f in files {
        guard let data = try? Data(contentsOf: goldensDir.appendingPathComponent(f)),
              var list = try? PropertyListDecoder().decode([Golden].self, from: data) else { continue }
        for i in list.indices { list[i].group = String(f.dropLast(6)) }
        out += list
    }
    return out
}

func render(_ g: Golden) throws -> CGImage {
    let c = CGContext(data: nil, width: g.width, height: g.height, bitsPerComponent: 8, bytesPerRow: 0,
                      space: CGColorSpace(name: CGColorSpace.sRGB)!,
                      bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
    try Appearance.drawPart(g.part, state: PartState(Set(g.state ?? []), size: ControlSize(rawValue: g.size ?? "regular") ?? .regular,
                                                     label: g.label ?? "", parameters: g.parameters ?? [:]),
                            in: CGRect(x: 0, y: 0, width: g.width, height: g.height), context: c)
    return c.makeImage()!
}

@Suite struct GoldenTests {
    @Test(arguments: allGoldens())
    func partMatchesItsGolden(_ g: Golden) throws {
        let img = try render(g)
        let file = goldensDir.appendingPathComponent(g.group).appendingPathComponent("\(g.name).png")
        if let want = ProcessInfo.processInfo.environment["OTO_GOLDEN_UPDATE"], want == "all" || want == g.group {
            try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
            try #require(img.pngData()).write(to: file)
            return
        }
        let golden = try #require(CGImage.decodePNG(try Data(contentsOf: file)), "missing golden \(file.lastPathComponent)")
        #expect(golden.width == img.width && golden.height == img.height)
        // One level of tolerance per channel: rasterizer rounding may differ by a level across hosts.
        var worst = 0
        for y in 0..<img.height {
            for x in 0..<img.width {
                let a = img.pixel(x: x, y: y), b = golden.pixel(x: x, y: y)
                worst = max(worst, abs(Int(a.r) - Int(b.r)), abs(Int(a.g) - Int(b.g)), abs(Int(a.b) - Int(b.b)), abs(Int(a.a) - Int(b.a)))
            }
        }
        #expect(worst <= 1, "\(g) differs from its golden by up to \(worst) levels")
    }
}
