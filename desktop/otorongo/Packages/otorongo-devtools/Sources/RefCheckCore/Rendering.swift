// SPDX-License-Identifier: BSD-2-Clause
//
// Rendering parts and scenes for comparison (PHASE1 P1.16 `part`, P1.17
// scene recipes). RefCheckCore knows nothing of Appearance or OtoText: it
// draws through these two protocols, and the otorongo-refcheck executable
// supplies the conformances.
//
// Coordinates in recipes and crops are the references' own: image pixels,
// top-left origin, y down. They are converted to CoreGraphics' y-up space
// here, once.

import Foundation
@_spi(Otorongo) import CoreGraphics

/// Draws one Aqua part. `rect` is in the context's (y-up) user space.
public protocol PartRendering {
    func draw(part: String, state: Set<String>, size: String, in rect: CGRect, context: CGContext) throws
    func partNames() -> [String]
}

/// Draws one line of text with its baseline starting at `baseline` (y-up
/// user space), in `color`, in the font the theme gives `role`.
public protocol TextRendering {
    func draw(text: String, role: String, size: CGFloat, baseline: CGPoint, color: CGColor, context: CGContext) throws
}

public enum Render {
    /// A y-up bitmap context of `w`×`h`, cleared to `background` (nil: transparent).
    public static func context(width w: Int, height h: Int, background: Raster? = nil) -> CGContext? {
        guard let c = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
                                space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue
                                    | CGBitmapInfo.byteOrder32Little.rawValue) else { return nil }
        if let bg = background, let img = bg.makeImage() {
            c.interpolationQuality = .none
            c.draw(img, in: CGRect(x: 0, y: 0, width: w, height: h))
        }
        return c
    }

    /// An image-space rect (top-left origin) as a CG rect in a canvas `height` tall.
    public static func cgRect(_ r: PixelRect, canvasHeight h: Int) -> CGRect {
        CGRect(x: r.x, y: h - r.y - r.h, width: r.w, height: r.h)
    }

    /// Render `part` at the size of `crop`, over `background` (normally the
    /// reference crop itself, so that only the part's own pixels are judged).
    public static func part(_ name: String, state: Set<String>, size: String, width: Int, height: Int,
                            background: Raster?, renderer: PartRendering) throws -> Raster {
        guard let c = context(width: width, height: height, background: background) else {
            throw RefCheckError.badImage("context \(width)×\(height)")
        }
        try renderer.draw(part: name, state: state, size: size,
                          in: CGRect(x: 0, y: 0, width: width, height: height), context: c)
        return Raster(c.makeImage()!)
    }
}

// MARK: - Scene recipes (P1.17)

/// A screen put together from parts and text, to compare with a whole
/// reference before AppKit exists. Phase 3's AppKit must reproduce the same
/// screens, and these recipes become its fixtures.
///
/// Property list (XML or binary):
///
///     reference   String   reference ID, e.g. "power-1"
///     width       Int      canvas size (defaults: the reference's size)
///     height      Int
///     background  String   "white" (default), "clear", "#rrggbb", or "reference"
///     items       Array    drawn in order; each is one of
///       { part: String, state: [String], size: "regular"|"small"|"mini", rect: [x, y, w, h] }
///       { text: String, role: String, size: Real, baseline: [x, y], color: "#rrggbb" }
///     samples     Array    optional colour samples: [x, y] or [x, y, "gradient"]
///     rows, columns  [Int] optional scan lines
///     masks       Array    optional [x, y, w, h] rectangles (text with a substitute font)
public struct SceneRecipe: Equatable, Sendable {
    public enum Background: Equatable, Sendable { case white, clear, color(RGB), reference }
    public enum Item: Equatable, Sendable {
        case part(name: String, state: Set<String>, size: String, rect: PixelRect)
        case text(String, role: String, size: Double, baselineX: Int, baselineY: Int, color: RGB)
    }

    public var reference: String
    public var width: Int?
    public var height: Int?
    public var background: Background
    public var items: [Item]
    public var request: CompareRequest

    public static func == (l: SceneRecipe, r: SceneRecipe) -> Bool {
        l.reference == r.reference && l.width == r.width && l.height == r.height && l.background == r.background
            && l.items == r.items && l.request.masks == r.request.masks && l.request.samples == r.request.samples
            && l.request.scanLines == r.request.scanLines
    }

    public init(plist data: Data) throws {
        guard let d = try PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any] else {
            throw RefCheckError.recipe("not a dictionary")
        }
        guard let ref = d["reference"] as? String else { throw RefCheckError.recipe("no reference") }
        reference = ref
        width = d["width"] as? Int
        height = d["height"] as? Int
        switch d["background"] as? String ?? "white" {
        case "white": background = .white
        case "clear": background = .clear
        case "reference": background = .reference
        case let s:
            guard let c = RGB(hex: s) else { throw RefCheckError.recipe("background \(s)") }
            background = .color(c)
        }
        func ints(_ v: Any?, _ n: Int, _ what: String) throws -> [Int] {
            guard let a = v as? [Any], a.count == n else { throw RefCheckError.recipe("\(what) needs \(n) numbers") }
            return try a.map {
                if let i = $0 as? Int { return i }
                if let x = $0 as? Double { return Int(x.rounded()) }
                throw RefCheckError.recipe("\(what): not a number")
            }
        }
        var items: [Item] = []
        for (i, raw) in (d["items"] as? [[String: Any]] ?? []).enumerated() {
            if let name = raw["part"] as? String {
                let r = try ints(raw["rect"], 4, "items[\(i)].rect")
                items.append(.part(name: name, state: Set(raw["state"] as? [String] ?? []),
                                   size: raw["size"] as? String ?? "regular",
                                   rect: PixelRect(x: r[0], y: r[1], w: r[2], h: r[3])))
            } else if let text = raw["text"] as? String {
                let b = try ints(raw["baseline"], 2, "items[\(i)].baseline")
                let size = (raw["size"] as? Double) ?? Double(raw["size"] as? Int ?? 13)
                guard let color = RGB(hex: raw["color"] as? String ?? "#000000") else {
                    throw RefCheckError.recipe("items[\(i)].color")
                }
                items.append(.text(text, role: raw["role"] as? String ?? "interface", size: size,
                                   baselineX: b[0], baselineY: b[1], color: color))
            } else {
                throw RefCheckError.recipe("items[\(i)] is neither a part nor text")
            }
        }
        self.items = items
        var req = CompareRequest()
        for s in d["samples"] as? [[Any]] ?? [] {
            guard s.count >= 2, let x = s[0] as? Int, let y = s[1] as? Int else { throw RefCheckError.recipe("sample") }
            req.samples.append(Sample(x: x, y: y, gradient: (s.count > 2 ? s[2] as? String : nil) == "gradient"))
        }
        req.scanLines = (d["rows"] as? [Int] ?? []).map { ScanLine(.row, $0) }
            + (d["columns"] as? [Int] ?? []).map { ScanLine(.column, $0) }
        req.masks = try (d["masks"] as? [Any] ?? []).enumerated().map { i, m in
            let r = try ints(m, 4, "masks[\(i)]"); return PixelRect(x: r[0], y: r[1], w: r[2], h: r[3])
        }
        req.accepted = try (d["accepted"] as? [[String: Any]] ?? []).enumerated().map { i, a in
            let r = try ints(a["rect"], 4, "accepted[\(i)].rect")
            guard let record = a["record"] as? String, !record.isEmpty else {
                throw RefCheckError.recipe("accepted[\(i)] names no record (the refcheck record whose deviations accept it)")
            }
            guard let because = a["because"] as? String, !because.isEmpty else {
                throw RefCheckError.recipe("accepted[\(i)] says no because")
            }
            return Acceptance(rect: PixelRect(x: r[0], y: r[1], w: r[2], h: r[3]), record: record, because: because)
        }
        request = req
    }

    /// Draw the recipe onto a canvas `w`×`h`; `reference` is used when the
    /// background is "reference".
    public func render(width w: Int, height h: Int, reference: Raster?, parts: PartRendering,
                       text: TextRendering) throws -> Raster {
        let bg: Raster? = switch background {
        case .white: Raster(width: w, height: h, fill: .white)
        case .clear: nil
        case .color(let c): Raster(width: w, height: h, fill: c)
        case .reference: reference
        }
        guard let c = Render.context(width: w, height: h, background: bg) else {
            throw RefCheckError.badImage("context \(w)×\(h)")
        }
        for item in items {
            switch item {
            case .part(let name, let state, let size, let rect):
                try parts.draw(part: name, state: state, size: size, in: Render.cgRect(rect, canvasHeight: h), context: c)
            case .text(let s, let role, let size, let x, let y, let color):
                try text.draw(text: s, role: role, size: CGFloat(size), baseline: CGPoint(x: x, y: h - y),
                              color: CGColor(red: CGFloat(color.r) / 255, green: CGFloat(color.g) / 255,
                                             blue: CGFloat(color.b) / 255, alpha: 1), context: c)
            }
        }
        return Raster(c.makeImage()!)
    }
}
