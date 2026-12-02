// SPDX-License-Identifier: BSD-2-Clause
//
// `org.freedesktop.portal.Settings` (PHASE4 S7): what a foreign application
// asks the desktop about its look. The values are Aqua's and nothing else's:
// each is derived from the theme (Themes/Aqua/Theme.plist) and recorded in
// `AquaSettings`, whose test reads the plist and fails if they drift. A
// value the theme doesn't say (a GTK theme's name, a cursor theme, a
// document font) is not offered, so an application asks its own defaults
// rather than being told something invented.

import DBusWire

/// Namespaces, keys and values, as `a{sa{sv}}` holds them.
struct PortalSettings: Equatable {
    /// Namespace, then key, then the value (never a variant: the callers
    /// wrap it as the method asks).
    var values: [String: [String: DBusValue]]

    /// The most namespaces one ReadAll names and the longest one.
    static let maxPatterns = 16
    static let maxPatternBytes = 256

    /// Aqua's.
    static let aqua = PortalSettings(values: AquaSettings.values)

    /// `ReadOne`/`Read`: the value, or nil for what isn't set.
    func read(_ namespace: String, _ key: String) -> DBusValue? { values[namespace]?[key] }

    /// The portal's rule for a namespace pattern: the empty string matches
    /// every namespace; a pattern ending in `*` matches every namespace that
    /// begins with what precedes the star (`org.gnome.*` takes
    /// `org.gnome.desktop.interface`); any other is an exact name.
    static func matches(_ pattern: String, _ namespace: String) -> Bool {
        let p = Array(pattern.utf8), n = Array(namespace.utf8)
        if p.isEmpty { return true }
        if p.last == UInt8(ascii: "*") { return n.starts(with: p.dropLast()) }
        return p == n
    }

    /// `ReadAll`: the namespaces any pattern matches, with all their keys.
    /// No pattern matches every namespace. Sorted, so the answer is stable.
    func readAll(_ patterns: [String]) -> DBusValue {
        var rows: [DBusValue] = []
        for namespace in values.keys.sorted() {
            guard patterns.isEmpty || patterns.contains(where: { Self.matches($0, namespace) }) else { continue }
            let entries = values[namespace]!.keys.sorted().map { key in
                DBusValue.dictEntry(key: .string(Array(key.utf8)), value: .variant(values[namespace]![key]!))
            }
            rows.append(.dictEntry(key: .string(Array(namespace.utf8)), value: .array(Self.entryType, entries)))
        }
        return .array(.dictEntry(key: .string, value: .array(Self.entryType)), rows)
    }

    /// `{sv}`.
    static let entryType = DBusType.dictEntry(key: .string, value: .variant)
}

/// What the Aqua theme says, in the portal's terms.
enum AquaSettings {
    /// `#3973c1`, the theme's `menuHighlight`: the colour of what is
    /// selected, which is what an accent colour asks for.
    static let accent: (Double, Double, Double) = (Double(0x39) / 255, Double(0x73) / 255, Double(0xC1) / 255)
    /// The theme's `fonts.interface` and `fonts.mono`, at its `fontSize`
    /// (13), as a Pango font description names them.
    static let interfaceFont = "Noto Sans 13"
    static let monospaceFont = "DejaVu Sans Mono 13"

    static let values: [String: [String: DBusValue]] = [
        // 0: no preference, 1: dark, 2: light. Aqua is light, always.
        "org.freedesktop.appearance": [
            "color-scheme": .uint32(2),
            "accent-color": .structure([.double(accent.0), .double(accent.1), .double(accent.2)]),
            "contrast": .uint32(0),
        ],
        "org.gnome.desktop.interface": [
            "font-name": .string(Array(interfaceFont.utf8)),
            "monospace-font-name": .string(Array(monospaceFont.utf8)),
            "color-scheme": .string(Array("prefer-light".utf8)),
        ],
    ]
}
