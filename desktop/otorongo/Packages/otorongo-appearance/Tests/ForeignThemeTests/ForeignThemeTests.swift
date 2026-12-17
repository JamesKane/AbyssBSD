// SPDX-License-Identifier: BSD-2-Clause
//
// The foreign-app theme's byte formats and its source files (S6). Nothing here
// renders: drawing the images is otorongo-foreign's job, and tools/foreign/
// build-gtk-theme.sh checks the written theme (`otorongo-foreign check`).

import Testing
import Foundation
import ForeignTheme

private let root = URL(fileURLWithPath: #filePath)
    .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
    .deletingLastPathComponent().deletingLastPathComponent()
private func text(_ path: String) throws -> String { try String(contentsOf: root.appendingPathComponent(path), encoding: .utf8) }

private func u32(_ b: [UInt8], _ at: Int) -> UInt32 {
    UInt32(b[at]) | UInt32(b[at + 1]) << 8 | UInt32(b[at + 2]) << 16 | UInt32(b[at + 3]) << 24
}

@Suite struct XcursorTests {
    private func sample(_ size: UInt32) -> XcursorImage {
        // A size×size image whose pixel (x, y) is 0xff000000 | y << 8 | x, so any transposition shows.
        var px: [UInt32] = []
        for y in 0..<size { for x in 0..<size { px.append(0xff00_0000 | y << 8 | x) } }
        return XcursorImage(nominalSize: size, width: size, height: size, xhot: 5, yhot: 3, pixels: px)
    }

    @Test func headerTocAndChunkLayout() {
        let bytes = Xcursor.encode([sample(4), sample(8)])
        #expect(Array(bytes[0..<4]) == [0x58, 0x63, 0x75, 0x72])         // "Xcur"
        #expect(u32(bytes, 4) == 16)                                       // header size
        #expect(u32(bytes, 8) == 0x0001_0000)                              // version
        #expect(u32(bytes, 12) == 2)                                       // two TOC entries
        #expect(u32(bytes, 16) == 0xfffd_0002)                             // image chunk
        #expect(u32(bytes, 20) == 4)                                       // nominal size
        #expect(u32(bytes, 16 + 12 + 4) == 8)
        let first = Int(u32(bytes, 24)), second = Int(u32(bytes, 36))
        #expect(first == 16 + 24)                                          // chunks follow the TOC
        #expect(second == first + 36 + 4 * 16)                             // each is 36 + 4·w·h bytes
        #expect(bytes.count == second + 36 + 4 * 64)
        #expect(u32(bytes, first) == 36)                                   // chunk header size
        #expect(u32(bytes, first + 12) == 1)                               // chunk version
        #expect(u32(bytes, first + 16) == 4 && u32(bytes, first + 20) == 4)
        #expect(u32(bytes, first + 24) == 5 && u32(bytes, first + 28) == 3) // hotspot
        #expect(u32(bytes, first + 36 + 4 * (1 * 4 + 2)) == 0xff00_0000 | 1 << 8 | 2) // row 1, column 2
    }

    @Test func parsesWhatItWrites() throws {
        let images = [sample(24), sample(32)]
        #expect(try Xcursor.parse(Xcursor.encode(images)) == images)
    }

    @Test func refusesDamagedFiles() {
        let good = Xcursor.encode([sample(4)])
        #expect(throws: XcursorError.self) { try Xcursor.parse([]) }
        #expect(throws: XcursorError.self) { try Xcursor.parse(Array(good.dropLast())) }          // pixels cut short
        var badMagic = good; badMagic[0] = 0x59
        #expect(throws: XcursorError.self) { try Xcursor.parse(badMagic) }
        var hugeToc = good; hugeToc[12] = 0xff; hugeToc[13] = 0xff                              // 65 535 entries
        #expect(throws: XcursorError.self) { try Xcursor.parse(hugeToc) }
        var badHot = good; badHot[16 + 12 + 24] = 9                                             // xhot 9 in a 4-px image
        #expect(throws: XcursorError.self) { try Xcursor.parse(badHot) }
        var badPos = good; badPos[24] = 0xff; badPos[25] = 0xff
        #expect(throws: XcursorError.self) { try Xcursor.parse(badPos) }
    }
}

@Suite struct ForeignSourcesTests {
    @Test func manifestParsesAndCropsHaveSources() throws {
        let specs = try AssetSpec.parse(text("tools/foreign/assets.tsv"))
        #expect(specs.count > 40)
        let files = specs.map(\.file)
        #expect(Set(files).count == files.count)
        for s in specs where s.part == "@crop" {
            #expect(s.states.count == 5 && files.contains(s.states[0]), "\(s.file) crops \(s.states.first ?? "nothing")")
        }
    }

    @Test func cssNamesOnlyManifestImages() throws {
        let files = Set(try AssetSpec.parse(text("tools/foreign/assets.tsv")).map(\.file))
        for v in ["gtk-3.0", "gtk-4.0"] {
            let css = try text("tools/foreign/\(v)/gtk.css")
            var names: [String] = []
            var rest = css[...]
            while let r = rest.range(of: "url(\"assets/") {
                rest = rest[r.upperBound...]
                guard let end = rest.range(of: "\")") else { break }
                names.append(String(rest[..<end.lowerBound]))
            }
            #expect(names.count > 40, "\(v) uses images")
            for n in names { #expect(files.contains(n), "\(v)/gtk.css names \(n), which assets.tsv does not render") }
        }
    }

    @Test func gtkThemeIndexNamesTheTrio() throws {
        let t = try text("tools/foreign/index.theme")
        #expect(t.contains("Name=Otorongo-Aqua") && t.contains("GtkTheme=Otorongo-Aqua"))
        #expect(t.contains("IconTheme=Otorongo") && t.contains("CursorTheme=Otorongo"))
        for v in ["gtk-3.0", "gtk-4.0"] { #expect(FileManager.default.fileExists(atPath: root.appendingPathComponent("tools/foreign/\(v)/gtk.css").path)) }
    }

    @Test func iconIndexListsEveryDirectoryAndFallsBack() {
        let t = IconNames.indexTheme()
        #expect(t.contains("Name=Otorongo\n") && t.contains("Inherits=hicolor\n"))
        let dirs = t.split(separator: "\n").first { $0.hasPrefix("Directories=") }!.dropFirst(12).split(separator: ",")
        #expect(dirs.count == IconNames.sizes.count * IconNames.contexts.count)
        for d in dirs {
            let section = "\n[\(d)]\n"
            #expect(t.contains(section), "section for \(d)")
            let size = d.split(separator: "x")[0]
            #expect(t.contains("\(section)Size=\(size)\nContext=\(d.split(separator: "/")[1])\nType=Fixed\n"))
        }
    }

    @Test func everyMappedIconHasADestination() throws {
        var n = 0
        for line in try text("tools/icons/mapping.tsv").split(separator: "\n") where !line.hasPrefix("#") {
            let f = line.split(separator: "\t").map(String.init)
            guard f.count == 3, f[0].hasPrefix("icon.") || f[0].hasPrefix("dock.icon.") else { continue }
            let d = IconNames.destination(source: f[2])
            #expect(d != nil && IconNames.contexts.contains(d!.context), "\(f[0]) ← \(f[2])")
            n += 1
        }
        #expect(n > 40)
    }

    @Test func cursorNamesAreDrawnAndUnique() throws {
        let dl = try text("Packages/otorongo-appearance/Sources/Appearance/Themes/Aqua/icons/cursors.dl")
        var all: [String] = []
        for (name, links) in CursorNames.aliases {
            #expect(dl.contains("\nlist cursor.\(name) hotspot "), "cursors.dl draws cursor.\(name) with a hotspot")
            all.append(name); all += links
        }
        #expect(Set(all).count == all.count)
    }
}
