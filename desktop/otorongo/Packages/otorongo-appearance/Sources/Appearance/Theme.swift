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
    public let warnings: [String]

    public func color(_ name: String) -> CGColor? { colors[name]?.cg }
    public func metric(_ name: String) -> Double? { metrics[name] }
    public var partNames: [String] { lists.lists.keys.sorted() }

    static let topLevelKeys: Set<String> = ["name", "colors", "metrics", "parameters", "fonts", "fontSize"]

    /// Load the theme in `directory`: Theme.plist, then tokens/*.plist
    /// (more colours, metrics and parameters, one file per group of parts;
    /// a key defined twice is refused), parts/*.dl and icons/*.dl, Fonts/.
    public static func load(from directory: URL) throws -> Theme {
        func readPlist(_ url: URL) throws -> [String: Any] {
            guard let data = try? Data(contentsOf: url),
                  let d = try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any] else {
                throw ThemeError(message: "\(url.path): not a readable property list")
            }
            return d
        }
        var root = try readPlist(directory.appendingPathComponent("Theme.plist"))
        let tokenDir = directory.appendingPathComponent("tokens")
        let tokenFiles = (try? FileManager.default.contentsOfDirectory(atPath: tokenDir.path))?
            .filter { $0.hasSuffix(".plist") }.sorted() ?? []
        for f in tokenFiles {
            let more = try readPlist(tokenDir.appendingPathComponent(f))
            for (section, value) in more {
                guard ["colors", "metrics", "parameters"].contains(section), let add = value as? [String: Any] else {
                    throw ThemeError(message: "tokens/\(f): \(section) is not colors, metrics or parameters")
                }
                var merged = root[section] as? [String: Any] ?? [:]
                for (k, v) in add {
                    if merged[k] != nil { throw ThemeError(message: "tokens/\(f): \(section).\(k) is already defined") }
                    merged[k] = v
                }
                root[section] = merged
            }
        }
        if let extra = Set(root.keys).subtracting(topLevelKeys).sorted().first {
            throw ThemeError(message: "Theme.plist: \(extra) is not a theme key (\(topLevelKeys.sorted().joined(separator: ", ")))")
        }
        let name = root["name"] as? String ?? directory.lastPathComponent

        // Colours may refer to colours defined before or after them (mix).
        guard let rawColors = (root["colors"] ?? [String: String]()) as? [String: String] else {
            throw ThemeError(message: "colors: every value must be a string")
        }
        var colors: [String: Color] = [:]
        var pending = rawColors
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
            throw ThemeError(message: "Theme.plist: colour \(k) = \(v) is not a colour")
        }
        func numbers(_ key: String) throws -> [String: Double] {
            guard let d = root[key] else { return [:] }
            guard let dict = d as? [String: Any] else { throw ThemeError(message: "Theme.plist: \(key) is not a dictionary") }
            var out: [String: Double] = [:]
            for (k, v) in dict {
                guard let n = (v as? NSNumber)?.doubleValue else { throw ThemeError(message: "Theme.plist: \(key).\(k) is not a number") }
                out[k] = n
            }
            return out
        }
        let metrics = try numbers("metrics"), parameters = try numbers("parameters")
        var families: [TextRole: String] = [:]
        for (k, v) in root["fonts"] as? [String: String] ?? [:] {
            guard let role = TextRole(rawValue: k) else { throw ThemeError(message: "Theme.plist: fonts.\(k) is not a role") }
            families[role] = v
        }

        // Draw lists.
        var lists = DrawListFile(lists: [:])
        for sub in ["parts", "icons"] {
            let dir = directory.appendingPathComponent(sub)
            let files = (try? FileManager.default.contentsOfDirectory(atPath: dir.path))?.filter { $0.hasSuffix(".dl") }.sorted() ?? []
            for f in files {
                let text = try String(contentsOf: dir.appendingPathComponent(f), encoding: .utf8)
                let file: DrawListFile
                do { file = try DrawListFile(parsing: text) }
                catch let e as DrawListError { throw ThemeError(message: "\(sub)/\(f): \(e)") }
                if let dup = Set(file.lists.keys).intersection(lists.lists.keys).sorted().first {
                    throw ThemeError(message: "\(sub)/\(f): list \(dup) is already defined")
                }
                lists = lists.merging(file)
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
            throw ThemeError(message: "draw lists name tokens the theme lacks: " + missing.sorted().joined(separator: "; "))
        }

        let fontsDir = directory.appendingPathComponent("Fonts")
        let fontDirs = FileManager.default.fileExists(atPath: fontsDir.path) ? [fontsDir.path] : []
        let t = Theme(name: name, colors: colors, metrics: metrics, parameters: parameters, families: families,
                      fontSize: (root["fontSize"] as? NSNumber)?.doubleValue ?? 13, lists: lists,
                      fontDirectories: fontDirs, warnings: [])
        let legibility = Legibility.check(t)
        if let p = legibility.problems.first { throw ThemeError(message: "legibility: \(p)") }
        return Theme(name: name, colors: colors, metrics: metrics, parameters: parameters, families: families,
                     fontSize: t.fontSize, lists: lists, fontDirectories: fontDirs, warnings: legibility.warnings)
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
            case .textWidth(let a, _), .negate(let a): op(a)
            case .binary(let a, _, let b), .minimum(let a, let b), .maximum(let a, let b): op(a); op(b)
            default: break
            }
        }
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
/// P11.10): body text under 4.5:1 on its surface refuses the theme;
/// secondary text under 3:1 is a warning. Pairs are checked when both
/// tokens exist.
enum Legibility {
    enum Weight { case body, secondary }
    static let pairs: [(String, [String], Weight)] = [
        ("bodyText", ["windowBackground"], .body),
        ("titleText", ["titleBarTop", "titleBarBottom"], .body),
        ("menuText", ["menuBackground"], .body),
        ("menuTextOnHighlight", ["menuHighlight"], .body),
        ("menuBarText", ["menuBarBackground"], .body),
        ("buttonText", ["buttonFace"], .body),
        ("fieldText", ["fieldBackground"], .body),
        ("disabledText", ["windowBackground"], .secondary),
    ]

    static func luminance(_ c: Color) -> Double {
        0.2126 * Color.lin(c.r) + 0.7152 * Color.lin(c.g) + 0.0722 * Color.lin(c.b)
    }
    static func over(_ t: Color, _ b: Color) -> Color {
        Color(t.r * t.a + b.r * (1 - t.a), t.g * t.a + b.g * (1 - t.a), t.b * t.a + b.b * (1 - t.a), 1)
    }
    static func ratio(_ a: Color, _ b: Color) -> Double {
        let la = luminance(a), lb = luminance(b)
        return (max(la, lb) + 0.05) / (min(la, lb) + 0.05)
    }

    static func check(_ t: Theme) -> (problems: [String], warnings: [String]) {
        var problems: [String] = [], warnings: [String] = []
        let white = Color(1, 1, 1)
        for (fg, surfaces, weight) in pairs {
            guard let f = t.colors[fg] else { continue }
            for s in surfaces {
                guard let bg = t.colors[s] else { continue }
                let surface = over(bg, white)
                let r = ratio(over(f, surface), surface)
                let floor = weight == .body ? 4.5 : 3.0
                if r < floor {
                    let msg = "\(fg) \(f) on \(s) \(bg) is \(String(format: "%.2f", r)):1, under \(floor):1"
                    if weight == .body { problems.append(msg) } else { warnings.append(msg) }
                }
            }
        }
        return (problems, warnings)
    }
}
