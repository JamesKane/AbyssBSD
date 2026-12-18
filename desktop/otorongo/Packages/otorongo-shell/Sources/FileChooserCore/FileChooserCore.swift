// SPDX-License-Identifier: BSD-2-Clause
//
// The file chooser a foreign application gets (PHASE5 T3, the FileChooser
// portal): `oto-filechooser` is run by dbus-bridge with the request on its
// command line (PortalFileChooser.swift there makes the same line), shows an
// Open or Save panel, and says on standard output `ok` or `cancel` and a
// NUL, then each chosen path and a NUL. Paths are bytes.
//
// A filter's patterns are `*.ext` globs; the panel's file types are those
// extensions together, since the panel has no pop-up of filters of its own.

import Foundation
@_spi(Otorongo) import AppKit

public struct ChooserArguments: Equatable {
    public enum Kind: String { case open, save }
    public var kind: Kind = .open
    public var multiple = false
    public var directory = false
    public var title = ""
    public var accept = ""
    public var name = ""
    public var folder = ""
    /// Each filter's patterns, in the order given.
    public var filters: [[String]] = []

    public init() {}

    /// nil for a line that makes no sense.
    public static func parse(_ args: [String]) -> ChooserArguments? {
        var a = ChooserArguments()
        var rest = args[...]
        guard let first = rest.popFirst(), let kind = Kind(rawValue: first) else { return nil }
        a.kind = kind
        while let flag = rest.popFirst() {
            switch flag {
            case "--multiple": a.multiple = true
            case "--directory": a.directory = true
            case "--title", "--accept", "--name", "--folder", "--filter":
                guard let value = rest.popFirst() else { return nil }
                switch flag {
                case "--title": a.title = value
                case "--accept": a.accept = value
                case "--name": a.name = value
                case "--folder": a.folder = value
                default:
                    let parts = value.split(separator: "\u{1}", omittingEmptySubsequences: true).map(String.init)
                    if parts.count > 1 { a.filters.append(Array(parts.dropFirst())) }
                }
            default: return nil
            }
        }
        return a
    }

    /// The extensions the filters allow: `*.txt` is `txt`; a pattern with more to it than an
    /// extension (`README*`) lets every file through, as no filter would.
    public var fileTypes: [String]? {
        var types: [String] = []
        for f in filters {
            for p in f {
                guard p.hasPrefix("*."), p.count > 2, !p.dropFirst(2).contains(where: { "*?[]./".contains($0) }) else { return nil }
                types.append(String(p.dropFirst(2)).lowercased())
            }
        }
        return types.isEmpty ? nil : types
    }
}

/// Make the panel for `args`, which is not shown.
@MainActor
public func makeChooserPanel(_ args: ChooserArguments) -> NSSavePanel {
    let panel: NSSavePanel
    switch args.kind {
    case .open:
        let open = NSOpenPanel()
        open.allowsMultipleSelection = args.multiple
        open.canChooseDirectories = args.directory
        open.canChooseFiles = !args.directory
        panel = open
    case .save:
        panel = NSSavePanel()
        panel.nameFieldStringValue = args.name
    }
    if !args.title.isEmpty { panel.message = args.title }
    if !args.accept.isEmpty { panel.prompt = args.accept }
    panel.allowedFileTypes = args.fileTypes
    panel.allowsOtherFileTypes = args.kind == .save
    if !args.folder.isEmpty { panel.directoryURL = URL(fileURLWithPath: args.folder, isDirectory: true) }
    return panel
}

/// What is said for an answer: `ok` and the paths, or `cancel`, each ended by a NUL.
public func chooserAnswer(_ response: NSApplication.ModalResponse, paths: [String]) -> [UInt8] {
    guard response == .OK, !paths.isEmpty else { return Array("cancel".utf8) + [0] }
    var out = Array("ok".utf8) + [0]
    for p in paths { out += Array(p.utf8) + [0] }
    return out
}
