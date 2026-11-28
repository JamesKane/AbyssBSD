// SPDX-License-Identifier: BSD-2-Clause
//
// fontstudy SANS|MONO  NAME=REGULAR[,BOLD] ...
// Renders reference strings with OtoText and measures ink the way
// tools/fontstudy/inkwords.py measured the Jaguar references (luminance
// below 140 on white), then prints errors against the reference readings.

import Foundation
@_spi(Otorongo) import CoreGraphics
@_spi(Otorongo) import OtoText

struct Sample { let text: String; let size: CGFloat; let bold: Bool; let ink: Int; let ref: String }

// Ink widths (px) read from the references (docs/decisions/system-font.md §2).
let sans: [Sample] = [
    .init(text: "File", size: 14, bold: false, ink: 21, ref: "empty menu bar"),
    .init(text: "Edit", size: 14, bold: false, ink: 24, ref: "empty"),
    .init(text: "View", size: 14, bold: false, ink: 31, ref: "empty"),
    .init(text: "Go", size: 14, bold: false, ink: 17, ref: "empty"),
    .init(text: "Window", size: 14, bold: false, ink: 52, ref: "empty"),
    .init(text: "Help", size: 14, bold: false, ink: 28, ref: "empty"),
    .init(text: "System", size: 13, bold: false, ink: 42, ref: "menu-1 title"),
    .init(text: "Preferences", size: 13, bold: false, ink: 71, ref: "menu-1 title"),
    .init(text: "Displays", size: 11, bold: false, ink: 43, ref: "menu-1 toolbar"),
    .init(text: "Sound", size: 11, bold: false, ink: 31, ref: "menu-1"),
    .init(text: "Network", size: 11, bold: false, ink: 43, ref: "menu-1"),
    .init(text: "Startup", size: 11, bold: false, ink: 37, ref: "menu-1"),
    .init(text: "Desktop", size: 11, bold: false, ink: 43, ref: "menu-1 grid"),
    .init(text: "General", size: 11, bold: false, ink: 39, ref: "menu-1"),
    .init(text: "International", size: 11, bold: false, ink: 66, ref: "menu-1"),
    .init(text: "Account", size: 11, bold: false, ink: 42, ref: "menu-1"),
    .init(text: "Effects", size: 11, bold: false, ink: 34, ref: "menu-1"),
    .init(text: "Finder", size: 14, bold: true, ink: 44, ref: "empty menu bar (app name)"),
    .init(text: "Personal", size: 13, bold: true, ink: 55, ref: "menu-1 group header"),
]
let mono: [Sample] = [
    .init(text: "Last", size: 10, bold: false, ink: 23, ref: "commandprompt"),
    .init(text: "login", size: 10, bold: false, ink: 27, ref: "commandprompt"),
    .init(text: "Wed", size: 10, bold: false, ink: 17, ref: "commandprompt"),
    .init(text: "Dec", size: 10, bold: false, ink: 17, ref: "commandprompt"),
]
// Rows of ink (cap height of H, x-height of x) read from the references.
let rowsRef: [CGFloat: (cap: Int, x: Int)] = [14: (10, 8), 13: (9, 7), 11: (8, 6), 10: (8, 6)]

let space = CGColorSpace(name: CGColorSpace.sRGB)!
func ink(_ text: String, _ font: Font, _ size: CGFloat) -> (w: Int, rows: Int, adv: CGFloat) {
    let c = CGContext(data: nil, width: 400, height: 40, bitsPerComponent: 8, bytesPerRow: 0, space: space,
                      bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
    c.setFillColor(gray: 0, alpha: 1)
    let run = Shaper.shape(text, size: size, fonts: [font])
    c.draw(run, at: CGPoint(x: 10, y: 12))
    let img = c.makeImage()!
    var xs: [Int] = [], ys: Set<Int> = []
    for y in 0..<40 { for x in 0..<400 where img.pixel(x: x, y: y).a > 115 { xs.append(x); ys.insert(y) } }
    guard let a = xs.min(), let b = xs.max() else { return (0, 0, run.width) }
    return (b - a + 1, ys.count, run.width)
}

let args = CommandLine.arguments.dropFirst()
let isMono = args.first == "MONO"
let samples = isMono ? mono : sans
print(isMono ? "font | Last login Wed Dec | err% each | mean|err| | adv@10 | cap,x rows @10 | cap/em x/em"
             : "font | " + samples.map { "\($0.text)\($0.bold ? "(b)" : "")@\(Int($0.size))" }.joined(separator: " ") + " | mean|err| reg | bold | cap,x rows @14/13/11 | cap/em x/em")
for spec in args.dropFirst() {
    let parts = spec.split(separator: "=", maxSplits: 1)
    let name = String(parts[0])
    let files = parts[1].split(separator: ",").map(String.init)
    guard let reg = Font(path: files[0]) else { print("\(name): cannot open"); continue }
    let bold = files.count > 1 ? Font(path: files[1]) : nil
    var errs: [Double] = [], berrs: [Double] = [], cells: [String] = []
    for s in samples {
        guard let f = s.bold ? bold : reg else { cells.append("–"); continue }
        let m = ink(s.text, f, s.size)
        let e = 100 * Double(m.w - s.ink) / Double(s.ink)
        (s.bold ? { berrs.append(e) } : { errs.append(e) })()
        cells.append(String(format: "%+.0f", e))
    }
    let mean = errs.map(abs).reduce(0, +) / Double(max(errs.count, 1))
    let bmean = berrs.isEmpty ? "–" : String(format: "%.1f", berrs.map(abs).reduce(0, +) / Double(berrs.count))
    let mt = reg.metrics(size: 1000)
    let sizes: [CGFloat] = isMono ? [10] : [14, 13, 11]
    let rows = sizes.map { "\(ink("H", reg, $0).rows),\(ink("x", reg, $0).rows)" }.joined(separator: " ")
    let adv = isMono ? String(format: " | %.2f", Shaper.shape("M", size: 10, fonts: [reg]).width) : ""
    print("\(name) | \(cells.joined(separator: " ")) | \(String(format: "%.1f", mean)) | \(bmean)\(adv) | \(rows) | \(String(format: "%.3f %.3f", mt.capHeight / 1000, mt.xHeight / 1000))")
}
let refRows = (isMono ? [CGFloat(10)] : [14, 13, 11]).map { "\(rowsRef[$0]!.cap),\(rowsRef[$0]!.x)" }.joined(separator: " ")
print("reference (Lucida Grande / Monaco) rows: \(refRows)")
