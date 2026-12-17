// SPDX-License-Identifier: BSD-2-Clause
//
// A theme: named colours, metrics and parameters, font families per role,
// and draw lists. Loaded from `Theme.plist` and `parts/*.dl` in a theme
// directory. A theme is data, never code (APPEARANCE §3): unknown keys are
// refused, and so is a draw list that names a token the theme lacks.

import Foundation
@_spi(Otorongo) import CoreGraphics

/// What a run of text is for; the theme names a family for each.
public enum TextRole: String, Sendable, CaseIterable {
    case interface      // controls, menus, body text
    case chrome         // window titles, the menu bar
    case readout        // an LCD, a clock
    case mono           // fixed pitch
}

public struct ThemeError: Error, CustomStringConvertible, Sendable {
    public let message: String
    public var description: String { message }
}

public struct Theme: Sendable {
    public let name: String
    let colors: [String: Color]
    let metrics: [String: Double]
    let parameters: [String: Double]
    /// Family per role, regular and bold.
    let families: [TextRole: String]
    let fontSize: Double
    public let lists: DrawListFile
    /// Directories whose fonts the theme ships.
    let fontDirectories: [String]
    /// Lists that came from `icons/`: pictures with their own colours, which the Graphite variant leaves alone.
    var iconLists: Set<String> = []

    public func color(_ name: String) -> CGColor? { colors[name]?.cg }
    public func metric(_ name: String) -> Double? { metrics[name] }
    public var partNames: [String] { lists.lists.keys.sorted() }

    static let topLevelKeys: Set<String> = ["name", "colors", "metrics", "parameters", "fonts", "fontSize"]

    /// Load the theme in `directory`: Theme.plist, then tokens/*.plist
    /// (more colours, metrics and parameters, one file per group of parts;
    /// a key defined twice is refused), parts/*.dl and icons/*.dl, Fonts/.
    /// Every error names the file the bad value came from.
    public static func load(from directory: URL) throws(ThemeError) -> Theme {
        func fail(_ m: String) -> ThemeError { ThemeError(message: m) }
        func readPlist(_ url: URL) throws(ThemeError) -> [String: Any] {
            guard let data = try? Data(contentsOf: url),
                  let d = (try? PropertyListSerialization.propertyList(from: data, format: nil)) as? [String: Any] else {
                throw fail("\(url.path): not a readable property list")
            }
            return d
        }
        var root = try readPlist(directory.appendingPathComponent("Theme.plist"))
        // Which file each `section.key` came from, for the error messages.
        var origin: [String: String] = [:]
        for section in ["colors", "metrics", "parameters"] {
            for k in (root[section] as? [String: Any] ?? [:]).keys { origin["\(section).\(k)"] = "Theme.plist" }
        }
        let tokenDir = directory.appendingPathComponent("tokens")
        let tokenFiles = (try? FileManager.default.contentsOfDirectory(atPath: tokenDir.path))?
            .filter { $0.hasSuffix(".plist") }.sorted() ?? []
        for f in tokenFiles {
            let more = try readPlist(tokenDir.appendingPathComponent(f))
            for (section, value) in more {
                guard ["colors", "metrics", "parameters"].contains(section), let add = value as? [String: Any] else {
                    throw fail("tokens/\(f): \(section) is not colors, metrics or parameters")
                }
                guard var merged = (root[section] ?? [String: Any]()) as? [String: Any] else {
                    throw fail("Theme.plist: \(section) is not a dictionary")
                }
                for (k, v) in add {
                    if merged[k] != nil {
                        throw fail("tokens/\(f): \(section).\(k) is already defined in \(origin["\(section).\(k)"] ?? "Theme.plist")")
                    }
                    merged[k] = v
                    origin["\(section).\(k)"] = "tokens/\(f)"
                }
                root[section] = merged
            }
        }
        func from(_ section: String, _ k: String) -> String { origin["\(section).\(k)"] ?? "Theme.plist" }
        if let extra = Set(root.keys).subtracting(topLevelKeys).sorted().first {
            throw fail("Theme.plist: \(extra) is not a theme key (\(topLevelKeys.sorted().joined(separator: ", ")))")
        }
        let name: String
        switch root["name"] {
        case nil: name = directory.lastPathComponent
        case let n as String: name = n
        default: throw fail("Theme.plist: name is not a string")
        }

        // Colours may refer to colours defined before or after them (mix).
        guard let rawColors = (root["colors"] ?? [String: String]()) as? [String: Any] else {
            throw fail("Theme.plist: colors is not a dictionary")
        }
        var pending: [String: String] = [:]
        for (k, v) in rawColors {
            guard let s = v as? String else { throw fail("\(from("colors", k)): colour \(k) is not a string") }
            pending[k] = s
        }
        var colors: [String: Color] = [:]
        var progress = true
        while !pending.isEmpty && progress {
            progress = false
            for (k, v) in pending {
                if let c = Color.parse(v, lookup: { colors[$0] }) {
                    colors[k] = c; pending[k] = nil; progress = true
                }
            }
        }
        if let (k, v) = pending.sorted(by: { $0.key < $1.key }).first {
            throw fail("\(from("colors", k)): colour \(k) = \(v) is not a colour")
        }
        func number(_ v: Any) -> Double? {
            (v as? NSNumber)?.doubleValue
        }
        func numbers(_ key: String) throws(ThemeError) -> [String: Double] {
            guard let d = root[key] else { return [:] }
            guard let dict = d as? [String: Any] else { throw fail("Theme.plist: \(key) is not a dictionary") }
            var out: [String: Double] = [:]
            for (k, v) in dict {
                guard let n = number(v), n.isFinite else { throw fail("\(from(key, k)): \(key).\(k) is not a number") }
                out[k] = n
            }
            return out
        }
        let metrics = try numbers("metrics"), parameters = try numbers("parameters")
        var families: [TextRole: String] = [:]
        if let f = root["fonts"] {
            guard let fonts = f as? [String: Any] else { throw fail("Theme.plist: fonts is not a dictionary") }
            for (k, v) in fonts {
                guard let role = TextRole(rawValue: k) else { throw fail("Theme.plist: fonts.\(k) is not a role") }
                guard let family = v as? String else { throw fail("Theme.plist: fonts.\(k) is not a family name") }
                families[role] = family
            }
        }
        var fontSize = 13.0
        if let v = root["fontSize"] {
            guard let n = number(v), n > 0, n.isFinite else { throw fail("Theme.plist: fontSize is not a positive number") }
            fontSize = n
        }

        // Draw lists, read as bytes.
        var lists = DrawListFile(lists: [:])
        var iconLists: Set<String> = []
        for sub in ["parts", "icons"] {
            let dir = directory.appendingPathComponent(sub)
            let files = (try? FileManager.default.contentsOfDirectory(atPath: dir.path))?.filter { $0.hasSuffix(".dl") }.sorted() ?? []
            for f in files {
                guard let data = try? Data(contentsOf: dir.appendingPathComponent(f)) else {
                    throw fail("\(sub)/\(f): cannot be read")
                }
                let file: DrawListFile
                do throws(DrawListError) { file = try DrawListFile(parsing: [UInt8](data)) }
                catch { throw fail("\(sub)/\(f): \(error)") }
                if let dup = Set(file.lists.keys).intersection(lists.lists.keys).sorted().first {
                    throw fail("\(sub)/\(f): list \(dup) is already defined")
                }
                lists = lists.merging(file)
                if sub == "icons" { iconLists.formUnion(file.lists.keys) }
            }
        }

        // Every token a list names must exist.
        var missing: [String] = []
        for (ln, list) in lists.lists {
            for r in list.references {
                switch r {
                case .color(let n) where colors[n] == nil: missing.append("\(ln): colour \(n)")
                case .metric(let n) where metrics[n] == nil: missing.append("\(ln): metric @\(n)")
                default: break
                }
            }
        }
        if !missing.isEmpty {
            throw fail("draw lists name tokens the theme lacks: " + missing.sorted().joined(separator: "; "))
        }

        if let p = Legibility.problems(colors).first { throw fail("legibility: \(p)") }
        let fontsDir = directory.appendingPathComponent("Fonts")
        var theme = Theme(name: name, colors: colors, metrics: metrics, parameters: parameters, families: families,
                          fontSize: fontSize, lists: lists,
                          fontDirectories: FileManager.default.fileExists(atPath: fontsDir.path) ? [fontsDir.path] : [])
        theme.iconLists = iconLists
        return theme
    }
}

enum TokenReference: Hashable { case color(String), metric(String) }

extension DrawList {
    /// The theme tokens this list names.
    var references: Set<TokenReference> {
        var out = Set<TokenReference>()
        func op(_ o: Operand) {
            switch o {
            case .metric(let n): out.insert(.metric(n))
            case .textWidth(let a, _), .negate(let a), .floor(let a): op(a)
            case .binary(let a, _, let b), .minimum(let a, let b), .maximum(let a, let b): op(a); op(b)
            default: break
            }
        }
        if let h = hotspot { op(h.x); op(h.y) }
        func col(_ c: ColorRef) {
            switch c {
            case .token(let n): out.insert(.color(n))
            case .alpha(let b, _), .shift(let b, _), .fade(let b, _): col(b)
            case .mix(let a, let b, _): col(a); col(b)
            default: break
            }
        }
        func paint(_ p: Paint) {
            switch p {
            case .solid(let c): col(c)
            case .vertical(let st): st.forEach { col($0.1) }
            case .linear(let a, let b, let c, let d, let st): [a, b, c, d].forEach(op); st.forEach { col($0.1) }
            case .radial(let a, let b, let c, let d, let e, let f, let st): [a, b, c, d, e, f].forEach(op); st.forEach { col($0.1) }
            case .conic(let a, let b, let c, let st): [a, b, c].forEach(op); st.forEach { col($0.1) }
            case .stripes(_, let w1, let c1, let w2, let c2): op(w1); op(w2); col(c1); col(c2)
            case .noise: break
            case .dots(let s, let r, let c): op(s); op(r); col(c)
            }
        }
        func shape(_ s: Shape) {
            switch s {
            case .rect(let a, let b, let c, let d, let r, _): [a, b, c, d].forEach(op); r.map(op)
            case .ellipse(let a, let b, let c, let d): [a, b, c, d].forEach(op)
            case .circle(let a, let b, let c): [a, b, c].forEach(op)
            case .arc(let a, let b, let c, let d, let e): [a, b, c, d, e].forEach(op)
            case .path(let segs, _):
                for g in segs {
                    switch g {
                    case .move(let a, let b), .line(let a, let b): op(a); op(b)
                    case .curve(let a, let b, let c, let d, let e, let f): [a, b, c, d, e, f].forEach(op)
                    case .arc(let a, let b, let c, let d, let e): [a, b, c, d, e].forEach(op)
                    }
                }
            }
        }
        for s in steps {
            if case .layer(let sh?)? = s.group { col(sh.color); [sh.dx, sh.dy, sh.blur].forEach(op) }
            switch s.op {
            case .shape(let x), .andShape(let x): shape(x)
            case .fill(let p): paint(p)
            case .stroke(let p, let w, _, _): paint(p); op(w)
            case .bevel(let w, let a, let b): op(w); col(a); col(b)
            case .innerShadow(let c, let a, let b): col(c); op(a); b.map(op)
            case .glow(let c, let a, let b): col(c); op(a); op(b)
            case .shadow(let c, let a, let b, let d): col(c); [a, b, d].forEach(op)
            case .rules(_, let a, let b, let c, let p, let w): [a, b, w].forEach(op); c.map(op); paint(p)
            case .text(let t):
                op(t.x); op(t.y); t.size.map(op); col(t.color); t.placeholder.map(col); t.halo.map(col); op(t.haloRadius)
            case .move(let a, let b), .scale(let a, let b): op(a); op(b)
            case .rotate(let a): op(a)
            case .push, .pop, .clip: break
            }
        }
        return out
    }
}

/// The floor a theme may not go below (from ADE's Legibility, PHASE11
/// P11.10): body text under 4.5:1 on its surface refuses the theme. Pairs
/// are checked when both tokens exist. (ADE also warned on secondary text
/// under 3:1; Otorongo's theme has no secondary-text token, so that check
/// would never run, and it is not carried.)
enum Legibility {
    static let pairs: [(String, [String])] = [
        ("bodyText", ["windowBackground"]),
        ("titleText", ["titleBarTop", "titleBarBottom"]),
        ("menuText", ["menuBackground"]),
        ("menuTextOnHighlight", ["menuHighlight"]),
        ("menuBarText", ["menuBarBackground"]),
        ("fieldText", ["fieldBackground"]),
    ]
    static let floor = 4.5

    /// WCAG relative luminance.
    static func luminance(_ c: Color) -> Double {
        0.2126 * ColorMath.srgbDecode(c.r) + 0.7152 * ColorMath.srgbDecode(c.g) + 0.0722 * ColorMath.srgbDecode(c.b)
    }
    static func over(_ t: Color, _ b: Color) -> Color {
        Color(t.r * t.a + b.r * (1 - t.a), t.g * t.a + b.g * (1 - t.a), t.b * t.a + b.b * (1 - t.a), 1)
    }
    static func ratio(_ a: Color, _ b: Color) -> Double {
        let la = luminance(a), lb = luminance(b)
        return (max(la, lb) + 0.05) / (min(la, lb) + 0.05)
    }

    static func problems(_ colors: [String: Color]) -> [String] {
        var problems: [String] = []
        let white = Color(1, 1, 1)
        for (fg, surfaces) in pairs {
            guard let f = colors[fg] else { continue }
            for s in surfaces {
                guard let bg = colors[s] else { continue }
                let surface = over(bg, white)
                let r = ratio(over(f, surface), surface)
                if r < floor {
                    problems.append("\(fg) \(f) on \(s) \(bg) is \(String(format: "%.2f", r)):1, under \(floor):1")
                }
            }
        }
        return problems
    }
}
