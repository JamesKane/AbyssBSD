// SPDX-License-Identifier: BSD-2-Clause
//
// refcheck/<name>.md: the record REFERENCE-SCREENS §2 step 5 asks for.

import Foundation

public struct RecordInfo: Sendable {
    public var name: String
    public var reference: String
    public var crop: PixelRect?
    public var date: String
    public var gitHash: String
    public var deviations: [String]
    public init(name: String, reference: String, crop: PixelRect? = nil, date: String = RecordInfo.today(),
                gitHash: String = "", deviations: [String] = []) {
        self.name = name; self.reference = reference; self.crop = crop; self.date = date
        self.gitHash = gitHash; self.deviations = deviations
    }

    public static func today() -> String {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.timeZone = TimeZone(identifier: "UTC")
        f.dateFormat = "yyyy-MM-dd"
        return f.string(from: Date())
    }
}

public enum Record {
    public static func markdown(_ info: RecordInfo, _ r: CompareResult, tolerances t: Tolerances = Tolerances()) -> String {
        var s = "# refcheck: \(info.name)\n\n"
        s += "- Verdict: **\(r.passed ? "PASS" : "FAIL")**\n"
        s += "- Date: \(info.date)\n"
        s += "- Reference: `\(info.reference)`" + (info.crop.map { ", crop \($0)" } ?? "") + "\n"
        s += "- Render: \(info.gitHash.isEmpty ? "(uncommitted tree)" : "git `\(info.gitHash)`")\n"
        s += "- Size: \(r.width)×\(r.height)\n"
        s += String(format: "- Differing pixels: %.2f %%\n", r.differingFraction * 100)
        s += String(format: "- Bars: ΔE ≤ %.1f fills, ≤ %.1f gradients (OKLab ×100); geometry %d px; regions ≥ %d px over %d\n",
                    t.fillDeltaE, t.gradientDeltaE, t.geometryPixels, t.regionMinArea, t.regionThreshold)
        if !r.reasons.isEmpty {
            s += "\n## Failures\n\n" + r.reasons.map { "- \($0)" }.joined(separator: "\n") + "\n"
        }
        if !r.edges.isEmpty {
            s += "\n## Geometry\n\n| Line | Paired (ref→render) | Missing | Extra |\n|---|---|---|---|\n"
            for e in r.edges {
                s += "| \(e.line.axis) \(e.line.index) | \(e.pairs.map { "\($0.0)→\($0.1)" }.joined(separator: " ")) | \(e.missing) | \(e.extra) |\n"
            }
        }
        if !r.samples.isEmpty {
            s += "\n## Colour\n\n| Point | Reference | Render | ΔE |\n|---|---|---|---|\n"
            for x in r.samples {
                s += String(format: "| %d,%d%@ | %@ | %@ | %.2f |\n", x.sample.x, x.sample.y,
                            x.sample.gradient ? " (gradient)" : "", x.reference.hex, x.render.hex, x.deltaE)
            }
        }
        if !r.regions.isEmpty {
            s += "\n## Regions that differ\n\n" + r.regions.map { "- \($0.bounds): \($0.area) px" }.joined(separator: "\n") + "\n"
        }
        s += "\n## Deviations (deliberate)\n\n"
        s += info.deviations.isEmpty ? "None recorded.\n" : info.deviations.map { "- \($0)" }.joined(separator: "\n") + "\n"
        return s
    }
}
