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
    public var state: DrawState
    public var size: ControlSize
    public var label: String
    public var placeholder: String
    /// Numbers a list reads as `$name` (a radius, a slider's position).
    public var parameters: [String: Double]
    /// Colours a list reads as `$name` (a traffic light's base).
    public var colors: [String: CGColor]

    public init(_ state: DrawState = [], size: ControlSize = .regular, label: String = "",
                placeholder: String = "", parameters: [String: Double] = [:], colors: [String: CGColor] = [:]) {
        self.state = state; self.size = size; self.label = label
        self.placeholder = placeholder; self.parameters = parameters; self.colors = colors
    }
}

/// The colour variant of Aqua: Jaguar's Appearance pop-up in General (Blue or Graphite). A variant of
/// the one look, never another style: Graphite is Blue with its colour taken out.
@_spi(Otorongo)
public enum ColorVariant: String, Sendable, CaseIterable {
    case blue, graphite

    /// The user's preference, under Jaguar's key: 1 is Blue, 6 is Graphite.
    public static let preferenceKey = "AppleAquaColorVariant"
    /// The distributed notification General posts when the choice changes; its object is `rawValue`.
    public static let changedNotification = Notification.Name("AppleAquaColorVariantChanged")

    public init(preference value: Int?) { self = value == 6 ? .graphite : .blue }
    public var preferenceValue: Int { self == .graphite ? 6 : 1 }
    /// Any value the key may hold: the number, or "Graphite".
    public init(storedPreference value: Any?) {
        if let s = value as? String { self = ColorVariant(rawValue: s.lowercased()) ?? .blue }
        else { self = ColorVariant(preference: (value as? NSNumber)?.intValue) }
    }
}

/// The Highlight Color choice (General): an index into Blue, Gold, Graphite, Green, Purple, Red, Silver. Only the
/// selection colours follow it. The tints are composed (no Jaguar capture of each exists).
@_spi(Otorongo)
public enum HighlightColor {
    public static let preferenceKey = "AppleHighlightColor"
    public static let changedNotification = Notification.Name("AppleHighlightColorChanged")
    /// `selection` and `textSelection` as sRGB triples for each index; Blue (0) is the theme's own.
    static let tints: [(name: String, selection: (Double, Double, Double))] = [
        ("Blue", (0.71, 0.84, 1.0)), ("Gold", (0.99, 0.89, 0.58)), ("Graphite", (0.77, 0.79, 0.83)),
        ("Green", (0.72, 0.92, 0.72)), ("Purple", (0.84, 0.77, 0.96)), ("Red", (1.0, 0.76, 0.76)),
        ("Silver", (0.82, 0.82, 0.82)),
    ]
    public static var count: Int { tints.count }
    /// The selection colour for `index` (nil for Blue, which is the theme's own).
    public static func selection(_ index: Int) -> CGColor? {
        guard index > 0, index < tints.count else { return nil }
        let c = tints[index].selection
        return CGColor(red: c.0, green: c.1, blue: c.2, alpha: 1)
    }
}

@_spi(Otorongo)
public struct UnknownPart: Error, CustomStringConvertible {
    public let name: String
    public var description: String { "no part named \(name) in the theme" }
}

@_spi(Otorongo)
public enum Appearance {
    private struct Loaded: Sendable { let theme: Theme; let fonts: FontSet }
    private static let state = Mutex<Loaded?>(nil)
    private static let chosenVariant = Mutex<ColorVariant>(.blue)

    /// The variant parts are drawn in. Blue until a program follows the preference (`followPreference()`),
    /// so a test or a tool renders Blue whatever the user chose.
    public static var variant: ColorVariant {
        get { chosenVariant.withLock { $0 } }
        set { chosenVariant.withLock { $0 = newValue } }
    }

    /// Take the variant from the user's preference, and return it.
    @discardableResult
    public static func followPreference(_ defaults: UserDefaults = .standard) -> ColorVariant {
        let v = ColorVariant(storedPreference: defaults.object(forKey: ColorVariant.preferenceKey))
        variant = v
        return v
    }

    private static let chosenHighlight = Mutex<Int>(0)

    /// The Highlight Color index (`HighlightColor`): Blue (0) until a program follows the preference.
    public static var highlight: Int {
        get { chosenHighlight.withLock { $0 } }
        set { chosenHighlight.withLock { $0 = min(max(newValue, 0), HighlightColor.count - 1) } }
    }

    /// Take the highlight colour from the user's preference, and return it.
    @discardableResult
    public static func followHighlightPreference(_ defaults: UserDefaults = .standard) -> Int {
        highlight = (defaults.object(forKey: HighlightColor.preferenceKey) as? NSNumber)?.intValue ?? 0
        return highlight
    }

    /// Theme colour `name` as the current variant draws it: Graphite's own `graphite.<name>`, or the Blue
    /// colour with its chroma reduced. For the toolkit's catalogue colours (selection, focus).
    public static func color(_ name: String) -> CGColor? {
        let t = theme
        if highlight != 0, name == "ctl.selection" || name == "ctl.textSelection" {
            return HighlightColor.selection(highlight)
        }
        guard variant == .graphite else { return t.color(name) }
        if let own = t.color("graphite." + name) { return own }
        guard let base = t.colors[name], let scale = t.metrics["graphite.chroma"],
              let from = t.metrics["graphite.hueFrom"], let to = t.metrics["graphite.hueTo"] else { return t.color(name) }
        return base.graphite(scale: scale, from: from, to: to, feather: t.metrics["graphite.feather"] ?? 0).cg
    }

    /// Where this package's resources are. Inside an application bundle (`Finder.app/Contents/FreeBSD/Finder`) the
    /// resource bundle sits in `Contents/Resources`, where `otorongo-bundle` puts it; SwiftPM's generated
    /// `Bundle.module` looks only beside the `.app` (and then at the absolute path of the build), so a program run from
    /// an install with no build tree died on first use. Look in the application's resources first (SwiftPM names the
    /// bundle `.bundle` or `.resources` by target, so both are tried), then fall back to `Bundle.module`.
    static let resourceBundle: Bundle = {
        let name = "otorongo-appearance_Appearance"
        var folders: [URL] = []
        if let r = Bundle.main.resourceURL { folders.append(r) }
        if let exe = Bundle.main.executableURL {   // .../Contents/FreeBSD/Finder -> .../Contents/Resources
            folders.append(exe.deletingLastPathComponent().deletingLastPathComponent().appendingPathComponent("Resources"))
        }
        for folder in folders {
            for ext in ["bundle", "resources"] {
                if let found = Bundle(url: folder.appendingPathComponent("\(name).\(ext)")) { return found }
            }
        }
        return Bundle.module
    }()

    /// The directory of a theme bundled with Otorongo.
    public static func bundledTheme(_ name: String = "Aqua") -> URL? {
        resourceBundle.url(forResource: name, withExtension: nil, subdirectory: "Themes")
    }

    /// The directory of the theme used until another is chosen: the bundled
    /// Aqua, or the directory `OTO_THEME_DIR` names, so theme authors edit
    /// the source tree and see the result without rebuilding.
    public static func defaultThemeDirectory() -> URL? {
        if let dir = ProcessInfo.processInfo.environment["OTO_THEME_DIR"], !dir.isEmpty {
            return URL(fileURLWithPath: dir)
        }
        return bundledTheme()
    }

    private static let marks = Mutex<[String: CGImage]>([:])

    /// Otorongo's own mark (the owner's panther head, 2026-12-17), in the system menu and the login window
    /// where Jaguar has Apple's. `points` picks the file made for that size: 32 px for 32 points or fewer.
    /// From the theme's `Marks` directory; nil if the theme has none (the caller draws nothing).
    public static func mark(points: CGFloat) -> CGImage? {
        let file = points <= 32 ? "otorongo-32.png" : "otorongo-256.png"
        if let hit = marks.withLock({ $0[file] }) { return hit }
        guard let dir = defaultThemeDirectory(),
              let data = try? Data(contentsOf: dir.appendingPathComponent("Marks/" + file)),
              let image = CGImage.decode(data) else { return nil }
        marks.withLock { $0[file] = image }
        return image
    }

    /// The theme in use (the default theme until another is chosen).
    public static var theme: Theme { loaded().theme }

    /// Use `theme` from now on.
    public static func use(_ theme: Theme) {
        let l = Loaded(theme: theme, fonts: fontSet(for: theme))
        state.withLock { $0 = l }
    }

    /// The parts the theme can draw.
    public static func partNames() -> [String] { theme.partNames }

    /// Draw part `name` in `rect` (user space, y up). A size other than
    /// regular uses `name.small` / `name.mini` when the theme has it.
    public static func drawPart(_ name: String, state partState: PartState = PartState(), in rect: CGRect,
                                context: CGContext) throws(UnknownPart) {
        let l = loaded()
        let sized = partState.size == .regular ? name : "\(name).\(partState.size.rawValue)"
        guard let list = l.theme.lists[sized] ?? l.theme.lists[name] else { throw UnknownPart(name: name) }
        // Colours by their space (a gray or linear CGColor is not sRGB-encoded).
        // Graphite recolours the controls, never the pictures (icons, cursors) or the desktop backdrop.
        var drawState = partState.state
        if variant == .graphite, !l.theme.iconLists.contains(name), name != "wallpaper" { drawState.insert(.graphite) }
        let ctx = DrawContext(rect: rect, state: drawState, label: partState.label,
                              placeholder: partState.placeholder, parameters: partState.parameters,
                              colors: partState.colors.mapValues { Color($0) })
        Painter(theme: l.theme, fonts: l.fonts, cg: context, ctx: ctx).run(list)
    }

    /// The hotspot of a cursor part drawn at `size`: the point its list's
    /// header names (`list cursor.text hotspot w/2 h/2`), in the part's own
    /// space (origin at the top left, y down, in points). Nil when the theme
    /// has no such part or the part names no hotspot.
    public static func hotspot(of name: String, size: CGSize) -> CGPoint? {
        let l = loaded()
        guard let list = l.theme.lists[name], let h = list.hotspot,
              let scratch = CGContext(data: nil, width: 1, height: 1, bitsPerComponent: 8, bytesPerRow: 4,
                                      space: CGColorSpaceCreateDeviceRGB(),
                                      bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue) else { return nil }
        let ctx = DrawContext(rect: CGRect(origin: .zero, size: size), state: [], label: "",
                              placeholder: "", parameters: [:], colors: [:])
        // Evaluating operands draws nothing; the context is only the Painter's.
        let p = Painter(theme: l.theme, fonts: l.fonts, cg: scratch, ctx: ctx)
        return CGPoint(x: p.eval(h.x), y: p.eval(h.y))
    }

    /// The font chain the theme draws `role` text with.
    public static func fonts(_ role: TextRole, bold: Bool = false) -> [Font] {
        loaded().fonts.chain(role, bold: bold)
    }

    // MARK: -

    /// The theme in use, loading the default one on first use. The load runs
    /// under the lock, so it happens once however many threads ask.
    private static func loaded() -> Loaded {
        state.withLock { current in
            if let l = current { return l }
            let l = loadDefault()
            current = l
            return l
        }
    }

    private static func loadDefault() -> Loaded {
        guard let bundled = bundledTheme() else { fatalError("Appearance: the bundled Aqua theme is missing") }
        if let dir = defaultThemeDirectory(), dir != bundled {
            do throws(ThemeError) {
                let t = try Theme.load(from: dir)
                return Loaded(theme: t, fonts: fontSet(for: t))
            } catch {
                // A theme author's mistake should not take the desktop down.
                FileHandle.standardError.write(Data("Appearance: OTO_THEME_DIR=\(dir.path): \(error); using the bundled Aqua\n".utf8))
            }
        }
        do throws(ThemeError) {
            let t = try Theme.load(from: bundled)
            return Loaded(theme: t, fonts: fontSet(for: t))
        } catch {
            fatalError("Appearance: the bundled Aqua theme (\(bundled.path)) is invalid: \(error)")
        }
    }

    private static func fontSet(for t: Theme) -> FontSet {
        for d in t.fontDirectories { FontLibrary.addDirectory(d) }
        var fallback: [Font] = []
        if let dir = resourceBundle.url(forResource: "Fallback", withExtension: nil, subdirectory: "Themes") {
            for f in ["DejaVuSans.ttf", "DejaVuSans-Bold.ttf"] {
                if let font = Font(path: dir.appendingPathComponent(f).path) { fallback.append(font) }
            }
        }
        return FontSet(families: t.families, fallback: fallback)
    }
}
