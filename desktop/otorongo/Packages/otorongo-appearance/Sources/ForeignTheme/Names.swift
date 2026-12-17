// SPDX-License-Identifier: BSD-2-Clause
//
// What the foreign theme calls things: the cursor names X and GTK ask for,
// the asset manifest, and the icon names (S6).

/// The cursors the theme draws (`cursor.<css-name>` in icons/cursors.dl), and
/// the other names toolkits ask for the same shape under. The first column is
/// the file; the others are symlinks to it.
public enum CursorNames {
    public static let aliases: [(name: String, links: [String])] = [
        ("default", ["left_ptr", "arrow", "top_left_arrow", "left_ptr_help_none"]),
        ("context-menu", []),
        ("help", ["question_arrow", "whats_this", "left_ptr_help"]),
        ("progress", ["left_ptr_watch", "half-busy", "08e8e1c95fe2fc01f976f1e063a24ccd"]),
        ("wait", ["watch", "clock"]),
        ("pointer", ["hand2", "hand1", "pointing_hand", "e29285e634086352946a0e7090d73106"]),
        ("grab", ["openhand", "hand", "9d800788f1b08800ae810202380a0822"]),
        ("grabbing", ["closedhand", "dnd-none", "fcf21c00b30f7e3f83fe0dfd12e71cff"]),
        ("text", ["xterm", "ibeam"]),
        ("crosshair", ["cross", "tcross", "cross_reverse", "diamond_cross"]),
        ("alias", ["link", "dnd-link", "3085a0e285430894940527032f8b26df"]),
        ("copy", ["dnd-copy", "1081e37283d90000800003c07f3ef6bf"]),
        ("move", ["fleur", "all-scroll", "size_all", "dnd-move"]),
        ("not-allowed", ["crossed_circle", "forbidden", "no-drop", "dnd-no-drop", "circle",
                         "03b6e0fcb3499374a867c041f52298f0"]),
        ("ew-resize", ["sb_h_double_arrow", "h_double_arrow", "size_hor", "e-resize", "w-resize",
                       "col-resize", "split_h", "right_side", "left_side", "14fef782d02440884392942c11205230"]),
        ("ns-resize", ["sb_v_double_arrow", "v_double_arrow", "size_ver", "n-resize", "s-resize",
                       "row-resize", "split_v", "top_side", "bottom_side", "2870a09082c103050810ffdffffe0204"]),
        ("nwse-resize", ["size_fdiag", "bd_double_arrow", "nw-resize", "se-resize", "top_left_corner",
                         "bottom_right_corner", "c7088f0f3e6c8088236ef8e1e3e70000"]),
        ("nesw-resize", ["size_bdiag", "fd_double_arrow", "ne-resize", "sw-resize", "top_right_corner",
                         "bottom_left_corner", "fcf1c3c7cd4491d801f1e1c78f100000"]),
    ]
    /// The nominal sizes each file carries.
    public static let sizes: [Int] = [24, 32, 48, 64]
}

/// One row of tools/foreign/assets.tsv: a PNG the GTK CSS refers to, and the
/// part it is drawn from.
public struct AssetSpec: Equatable, Sendable {
    public var file: String          // "button.png" (relative to assets/)
    public var part: String          // an Appearance part, or "@name" for a composition
    public var states: [String]
    public var width: Int
    public var height: Int
    public var parameters: [String: Double]

    /// Parse a manifest: `file<TAB>part<TAB>states<TAB>WxH<TAB>params`;
    /// `-` is none; `#` starts a comment line.
    public static func parse(_ text: String) throws(XcursorError) -> [AssetSpec] {
        var out: [AssetSpec] = []
        for (n, line) in text.split(separator: "\n", omittingEmptySubsequences: false).enumerated() {
            if line.isEmpty || line.hasPrefix("#") { continue }
            let f = line.split(separator: "\t", omittingEmptySubsequences: false).map(String.init)
            guard f.count == 5 else { throw XcursorError("assets.tsv line \(n + 1): want 5 tab-separated fields") }
            let dims = f[3].split(separator: "x").compactMap { Int($0) }
            guard dims.count == 2, dims[0] > 0, dims[1] > 0 else { throw XcursorError("assets.tsv line \(n + 1): size") }
            var params: [String: Double] = [:]
            if f[4] != "-" {
                for kv in f[4].split(separator: ",") {
                    let p = kv.split(separator: "=")
                    guard p.count == 2, let v = Double(p[1]) else { throw XcursorError("assets.tsv line \(n + 1): parameter \(kv)") }
                    params[String(p[0])] = v
                }
            }
            out.append(AssetSpec(file: f[0], part: f[1], states: f[2] == "-" ? [] : f[2].split(separator: ",").map(String.init),
                                 width: dims[0], height: dims[1], parameters: params))
        }
        return out
    }
}

/// Icon names: our lists are named for Aqua; the icon theme names files for
/// freedesktop's naming. The mapping's third column (the Tango source
/// `context/name.svg`) already is that name.
public enum IconNames {
    /// (context directory, name) for a mapping.tsv source such as "places/folder.svg".
    public static func destination(source: String) -> (context: String, name: String)? {
        let parts = source.split(separator: "/")
        guard parts.count == 2, parts[1].hasSuffix(".svg") else { return nil }
        let context: String
        switch parts[0] {
        case "apps": context = "Applications"
        case "categories": context = "Categories"
        case "devices": context = "Devices"
        case "emblems": context = "Emblems"
        case "mimetypes": context = "MimeTypes"
        case "places": context = "Places"
        case "status": context = "Status"
        default: return nil
        }
        return (context, String(parts[1].dropLast(4)))
    }
    public static let sizes: [Int] = [16, 22, 24, 32, 48, 64, 128]
    /// The directory (freedesktop `Context=` value) for each Tango context.
    public static let contexts: [String] = ["Applications", "Categories", "Devices", "Emblems", "MimeTypes", "Places", "Status"]

    /// The icon theme's index.theme: every size × context directory, falling back to hicolor.
    public static func indexTheme() -> String {
        var dirs: [String] = []
        for s in sizes { for c in contexts { dirs.append("\(s)x\(s)/\(c)") } }
        var t = """
        # SPDX-License-Identifier: BSD-2-Clause
        # Generated by otorongo-foreign (tools/foreign/build-icon-theme.sh); do not edit.
        [Icon Theme]
        Name=Otorongo
        Comment=Otorongo's Aqua icons, drawn from the Tango Icon Library (public domain) with Otorongo's Aqua pass
        Inherits=hicolor
        Directories=\(dirs.joined(separator: ","))

        """
        for s in sizes { for c in contexts {
            t += "\n[\(s)x\(s)/\(c)]\nSize=\(s)\nContext=\(c)\nType=Fixed\n"
        } }
        return t
    }
    /// Extra names for icons we have: (alias, original).
    public static let aliases: [(String, String)] = [
        ("inode-directory", "folder"), ("text-plain", "text-x-generic"), ("user-desktop", "user-home"),
        ("folder-home", "user-home"), ("application-default-icon", "application-x-executable"),
        ("preferences-desktop", "preferences-system"),
    ]
}
