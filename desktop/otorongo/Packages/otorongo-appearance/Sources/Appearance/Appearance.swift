// SPDX-License-Identifier: BSD-2-Clause
//
// Appearance: Otorongo's look, as data (APPEARANCE.md). AppKit's cells and
// the WindowServer's foreign-window frames ask it to draw *parts*: a push
// button's bezel in a state, in a rectangle. Nothing else paints Aqua.
//
// The bundled theme is Aqua (Themes/Aqua: Theme.plist, parts/*.dl, icons/*.dl,
// Fonts/). Its lists are parsed once, on first use. ADE generated Swift from
// its lists at build time; parsing them once takes a few milliseconds, so
// Otorongo does not need the generator (PHASE1 P1.11 records this).

import Foundation
import Synchronization
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import OtoText

@_spi(Otorongo)
public enum ControlSize: String, Sendable, CaseIterable {
    case regular, small, mini
}

/// What a part is drawn as: its states (`pressed`, `default`, `disabled`,
/// `on`, …), its size, its label, and any parameters the list reads.
@_spi(Otorongo)
public struct PartState: Sendable {
    public var flags: Set<String>
    public var size: ControlSize
    public var label: String
    public var placeholder: String
    /// Numbers a list reads as `$name` (a radius, a slider's position).
    public var parameters: [String: Double]
    /// Colours a list reads as `$name` (a traffic light's base).
    public var colors: [String: CGColor]

    public init(_ flags: Set<String> = [], size: ControlSize = .regular, label: String = "",
                placeholder: String = "", parameters: [String: Double] = [:], colors: [String: CGColor] = [:]) {
        self.flags = flags; self.size = size; self.label = label
        self.placeholder = placeholder; self.parameters = parameters; self.colors = colors
    }
}

@_spi(Otorongo)
public struct UnknownPart: Error, CustomStringConvertible {
    public let name: String
    public var description: String { "no part named \(name) in the theme" }
}

@_spi(Otorongo)
public enum Appearance {
    private struct Loaded: @unchecked Sendable { let theme: Theme; let fonts: FontSet }
    private static let state = Mutex<Loaded?>(nil)

    /// The directory of a theme bundled with Otorongo. `OTO_THEME_DIR`, when
    /// set, names the theme directory to use instead: theme authors edit the
    /// source tree and see the result without rebuilding.
    public static func bundledTheme(_ name: String = "Aqua") -> URL? {
        if let dir = ProcessInfo.processInfo.environment["OTO_THEME_DIR"], !dir.isEmpty {
            return URL(fileURLWithPath: dir)
        }
        return Bundle.module.url(forResource: name, withExtension: nil, subdirectory: "Themes")
    }

    /// The theme in use (the bundled Aqua until another is chosen).
    public static var theme: Theme { loaded().theme }

    /// Use `theme` from now on.
    public static func use(_ theme: Theme) {
        state.withLock { $0 = Loaded(theme: theme, fonts: fontSet(for: theme)) }
    }

    /// The parts the theme can draw.
    public static func partNames() -> [String] { theme.partNames }

    /// Draw part `name` in `rect` (user space, y up). A size other than
    /// regular uses `name.small` / `name.mini` when the theme has it.
    public static func drawPart(_ name: String, state partState: PartState = PartState(), in rect: CGRect,
                                context: CGContext) throws {
        let l = loaded()
        let sized = partState.size == .regular ? name : "\(name).\(partState.size.rawValue)"
        guard let list = l.theme.lists[sized] ?? l.theme.lists[name] else { throw UnknownPart(name: name) }
        let ctx = DrawContext(rect: rect, state: DrawState(names: partState.flags), label: partState.label,
                              placeholder: partState.placeholder, parameters: partState.parameters,
                              colors: partState.colors.mapValues { c in
                                  let v = c.components ?? [0, 0, 0, 1]
                                  return v.count >= 4 ? Color(Double(v[0]), Double(v[1]), Double(v[2]), Double(v[3]))
                                                      : Color(Double(v[0]), Double(v[0]), Double(v[0]), Double(v.last ?? 1))
                              })
        Painter(theme: l.theme, fonts: l.fonts, cg: context, ctx: ctx).run(list)
    }

    /// The font chain the theme draws `role` text with.
    public static func fonts(_ role: TextRole, bold: Bool = false) -> [Font] {
        loaded().fonts.chain(role, bold: bold)
    }

    // MARK: -

    private static func loaded() -> Loaded {
        if let l = state.withLock({ $0 }) { return l }
        let t: Theme
        do {
            guard let dir = bundledTheme() else { fatalError("Appearance: the bundled Aqua theme is missing") }
            t = try Theme.load(from: dir)
        } catch {
            fatalError("Appearance: the bundled Aqua theme is invalid: \(error)")
        }
        let l = Loaded(theme: t, fonts: fontSet(for: t))
        state.withLock { if $0 == nil { $0 = l } }
        return state.withLock { $0! }
    }

    private static func fontSet(for t: Theme) -> FontSet {
        for d in t.fontDirectories { FontLibrary.addDirectory(d) }
        var fallback: [Font] = []
        if let dir = Bundle.module.url(forResource: "Fallback", withExtension: nil, subdirectory: "Themes")
            ?? bundledTheme().map({ $0.deletingLastPathComponent().appendingPathComponent("Fallback") }) {
            for f in ["DejaVuSans.ttf", "DejaVuSans-Bold.ttf"] {
                if let font = Font(path: dir.appendingPathComponent(f).path) { fallback.append(font) }
            }
        }
        return FontSet(families: t.families, fallback: fallback)
    }
}
