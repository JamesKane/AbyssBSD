// SPDX-License-Identifier: BSD-2-Clause
//
// refcheck/<name>.md: the record REFERENCE-SCREENS §2 step 5 asks for.

import Foundation

package struct RecordInfo: Sendable {
    package var name: String
    package var reference: String
    package var crop: PixelRect?
    package var date: String
    package var gitHash: String
    /// The theme directory rendered from, when it was not the bundled one
    /// (`OTO_THEME_DIR`): a private copy is not what the git hash names.
    package var themeDirectory: String?
    package var deviations: [String]
    /// An earlier record's deviations section, kept when no new ones are given.
    package var keptDeviations: String?
    package init(name: String, reference: String, crop: PixelRect? = nil, date: String = RecordInfo.today(),
                gitHash: String = "", themeDirectory: String? = nil, deviations: [String] = []) {
        self.name = name; self.reference = reference; self.crop = crop; self.date = date
        self.gitHash = gitHash; self.themeDirectory = themeDirectory; self.deviations = deviations
    }

    package static func today() -> String {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.timeZone = TimeZone(identifier: "UTC")
        f.dateFormat = "yyyy-MM-dd"
        return f.string(from: Date())
    }
}

package enum Record {
    package static func markdown(_ info: RecordInfo, _ r: CompareResult, tolerances t: Tolerances = Tolerances()) -> String {
        var s = "# refcheck: \(info.name)\n\n"
        s += "- Verdict: **\(r.exact ? "PASS" : r.passed ? "PASS with accepted deviations" : "FAIL")**\n"
        s += "- Date: \(info.date)\n"
        s += "- Reference: `\(info.reference)`" + (info.crop.map { ", crop \($0)" } ?? "") + "\n"
        s += "- Render: \(info.gitHash.isEmpty ? "(uncommitted tree)" : "git `\(info.gitHash)`")\n"
        if let t = info.themeDirectory { s += "- Theme: `\(t)` (OTO_THEME_DIR)\n" }
        s += "- Size: \(r.width)×\(r.height)\n"
        s += String(format: "- Differing pixels: %.2f %%\n", r.differingFraction * 100)
        s += String(format: "- Bars: ΔE ≤ %.1f fills, ≤ %.1f gradients (OKLab ×100); geometry %d px; regions ≥ %d px over %d\n",
                    t.fillDeltaE, t.gradientDeltaE, t.geometryPixels, t.regionMinArea, t.regionThreshold)
        if !r.reasons.isEmpty {
            s += "\n## Failures\n\n" + r.reasons.map { "- \($0)" }.joined(separator: "\n") + "\n"
        }
        if !r.acceptedReasons.isEmpty {
            s += "\n## Accepted differences\n\nEach lies inside a region the recipe accepts, citing the record whose deviations accept it.\n\n"
                + r.acceptedReasons.map { "- \($0)" }.joined(separator: "\n") + "\n"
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
        if !info.deviations.isEmpty {
            s += info.deviations.map { "- \($0)" }.joined(separator: "\n") + "\n"
        } else if let kept = info.keptDeviations, !kept.isEmpty {
            s += kept.hasSuffix("\n") ? kept : kept + "\n"
        } else {
            s += "None recorded.\n"
        }
        return s
    }

    /// The body of an existing record's "Deviations (deliberate)" section,
    /// as written (to its end, or the next `## ` heading). A re-record with no
    /// `--deviation` keeps it, so re-running a check never erases what was
    /// decided about it.
    package static func deviationsSection(of markdown: String) -> String? {
        guard let r = markdown.range(of: "\n## Deviations (deliberate)\n") else { return nil }
        var body = markdown[r.upperBound...]
        if let next = body.range(of: "\n## ") { body = body[..<next.lowerBound] }
        let t = body.trimmingCharacters(in: .whitespacesAndNewlines)
        return t.isEmpty || t == "None recorded." ? nil : t
    }
}
