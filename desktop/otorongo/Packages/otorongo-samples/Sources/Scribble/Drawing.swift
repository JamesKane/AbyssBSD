// SPDX-License-Identifier: BSD-2-Clause
//
// Scribble's model, with no view: colours and their text form, strokes and
// the shapes they make, and what a drop means. Written for Otorongo's
// samples (PHASE7 S6); not derived from any Apple sample code.

import AppKit

struct RGB: Equatable {
    var red: Double
    var green: Double
    var blue: Double

    static let black = RGB(red: 0, green: 0, blue: 0)

    /// "#rrggbb", "rrggbb" or "#rgb" (surrounding white space allowed). Read
    /// as bytes: text dropped from another program is not trusted to be ASCII.
    init?(text: String) {
        var bytes = Array(text.utf8)
        while let f = bytes.first, f == 0x20 || f == 0x09 || f == 0x0A || f == 0x0D { bytes.removeFirst() }
        while let l = bytes.last, l == 0x20 || l == 0x09 || l == 0x0A || l == 0x0D { bytes.removeLast() }
        if bytes.first == UInt8(ascii: "#") { bytes.removeFirst() }
        func nibble(_ b: UInt8) -> Int? {
            switch b {
            case UInt8(ascii: "0")...UInt8(ascii: "9"): Int(b) - 48
            case UInt8(ascii: "a")...UInt8(ascii: "f"): Int(b) - 87
            case UInt8(ascii: "A")...UInt8(ascii: "F"): Int(b) - 55
            default: nil
            }
        }
        let digits = bytes.compactMap(nibble)
        guard digits.count == bytes.count else { return nil }
        let values: [Int]
        switch digits.count {
        case 3: values = digits.map { $0 * 17 }
        case 6: values = stride(from: 0, to: 6, by: 2).map { digits[$0] * 16 + digits[$0 + 1] }
        default: return nil
        }
        self.init(red: Double(values[0]) / 255, green: Double(values[1]) / 255, blue: Double(values[2]) / 255)
    }

    init(red: Double, green: Double, blue: Double) {
        self.red = red; self.green = green; self.blue = blue
    }

    /// The red, green and blue of a colour. Otorongo's NSColor has no
    /// `redComponent` or `usingColorSpace(_:)` (samples/TWO-SDK.md, "Gaps"), so
    /// both SDKs are asked through `cgColor`, converted to sRGB first on a Mac.
    init(_ color: NSColor) {
        #if os(macOS)
        let color = color.usingColorSpace(.sRGB) ?? color
        #endif
        let c = color.cgColor.components ?? [0, 0, 0, 1]
        switch c.count {
        case 2: self.init(red: Double(c[0]), green: Double(c[0]), blue: Double(c[0]))
        case 3...: self.init(red: Double(c[0]), green: Double(c[1]), blue: Double(c[2]))
        default: self.init(red: 0, green: 0, blue: 0)
        }
    }

    var hex: String {
        let digits = Array("0123456789abcdef")
        var out = "#"
        for v in [red, green, blue] {
            let byte = Int((min(max(v, 0), 1) * 255).rounded())
            out.append(digits[byte / 16]); out.append(digits[byte % 16])
        }
        return out
    }

    var nsColor: NSColor { NSColor(calibratedRed: CGFloat(red), green: CGFloat(green), blue: CGFloat(blue), alpha: 1) }
}

enum ShapeKind: Int, CaseIterable {
    case freehand, line, rectangle, oval

    var title: String {
        switch self {
        case .freehand: "Pencil"
        case .line: "Line"
        case .rectangle: "Rectangle"
        case .oval: "Oval"
        }
    }
}

struct Stroke: Equatable {
    var kind: ShapeKind
    var color: RGB
    var width: Double
    var points: [CGPoint]

    /// The box of the first and last point, which is what a line, rectangle or oval is drawn in.
    var box: CGRect {
        guard let a = points.first, let b = points.last else { return .zero }
        return CGRect(x: min(a.x, b.x), y: min(a.y, b.y), width: abs(a.x - b.x), height: abs(a.y - b.y))
    }

    /// A press with no movement is a dot for the pencil and nothing for the rest.
    var isVisible: Bool {
        switch kind {
        case .freehand: !points.isEmpty
        case .line, .rectangle, .oval: box.width > 0 || box.height > 0
        }
    }

    /// The pencil keeps every point; the shapes keep their two ends.
    mutating func extend(to point: CGPoint) {
        if kind == .freehand {
            if points.last != point { points.append(point) }
        } else if points.count < 2 {
            points.append(point)
        } else {
            points[1] = point
        }
    }
}

struct Drawing: Equatable {
    var strokes: [Stroke] = []
}

/// What dropping something on the canvas does.
enum DropAction: Equatable {
    case setColor(RGB)
    case setBackground(URL)

    static let imageExtensions: Set<String> = ["png", "jpg", "jpeg", "tif", "tiff", "gif"]

    /// A file wins over text; the first file that is a picture, or the first
    /// text that is a colour, is used. Nil when nothing is of use.
    static func interpret(fileURLs: [URL], strings: [String]) -> DropAction? {
        if let url = fileURLs.first(where: { imageExtensions.contains($0.pathExtension.lowercased()) }) {
            return .setBackground(url)
        }
        for s in strings { if let c = RGB(text: s) { return .setColor(c) } }
        return nil
    }
}

/// A line in the file `OTO_SCRIBBLE_TRACE` names, when it names one: how a
/// smoke script sees what the app did.
func trace(_ line: String) {
    guard let path = ProcessInfo.processInfo.environment["OTO_SCRIBBLE_TRACE"] else { return }
    if !FileManager.default.fileExists(atPath: path) { _ = FileManager.default.createFile(atPath: path, contents: nil) }
    guard let handle = FileHandle(forWritingAtPath: path) else { return }
    handle.seekToEndOfFile()
    handle.write(Data((line + "\n").utf8))
    try? handle.close()
}
