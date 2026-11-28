// SPDX-License-Identifier: BSD-2-Clause
//
// svg2dl: turn an SVG icon into a draw list, at build time.
//
//   svg2dl [--aqua] [--skip-filters] [--grid N] NAME FILE.svg >> icons/<set>.dl
//
// --grid N writes coordinates as integers on an N×N grid under
// `scale w/N h/N`: about half the text, and faster to load.
//
// --aqua adds the Aqua pass (drop shadow, gloss, caustic; SVGImport.swift).
// --skip-filters drops filtered elements (soft shadows) with a warning
// instead of refusing the file. Anything else outside the subset is refused
// by name, and svg2dl exits 1. Imported from ADE (e329b0c2^, de/svg2dl),
// relicensed BSD-2-Clause by the owner.

import Foundation
import SVGImport

func die(_ m: String) -> Never {
    FileHandle.standardError.write(Data("svg2dl: \(m)\n".utf8))
    exit(1)
}

var args = Array(CommandLine.arguments.dropFirst())
var options = SVGImport.Options()
while let a = args.first, a.hasPrefix("--") {
    switch a {
    case "--aqua": options.aqua = true
    case "--skip-filters": options.filters = .skip
    case "--grid":
        args.removeFirst()
        guard let n = args.first.flatMap({ Int($0) }), n > 0 else { die("--grid wants a positive integer") }
        options.grid = n
    default: die("unknown option \(a)")
    }
    args.removeFirst()
}
guard args.count == 2 else { die("usage: svg2dl [--aqua] [--skip-filters] [--grid N] NAME FILE.svg") }
guard let data = FileManager.default.contents(atPath: args[1]) else { die("cannot read \(args[1])") }
do {
    let r = try SVGImport.convert(named: args[0], svg: String(decoding: data, as: UTF8.self), options: options)
    for w in r.warnings { FileHandle.standardError.write(Data("svg2dl: \(args[1]): \(w)\n".utf8)) }
    print(r.list, terminator: "")
} catch {
    die("\(args[1]): \(error)")
}
