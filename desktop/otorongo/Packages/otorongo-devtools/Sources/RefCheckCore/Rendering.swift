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

/// A part's state as a recipe or the command line writes it: state names
/// (`default`, `pressed`), plus `label=Text` and `name=number` parameters
/// (`r=7`, `value=0.4`).
package struct PartSpec: Equatable, Sendable {
    package var states: Set<String>
    package var label: String
    package var parameters: [String: Double]

    package init(states: Set<String> = [], label: String = "", parameters: [String: Double] = [:]) {
        self.states = states; self.label = label; self.parameters = parameters
    }

    /// From words as written. A `name=value` whose value is not a finite
    /// number is refused, not taken for a state.
    package init(_ words: some Sequence<String>) throws(RefCheckError) {
        self.init()
        for w in words {
            if w.hasPrefix("label=") { label = String(w.dropFirst(6)); continue }
            guard let eq = w.firstIndex(of: "=") else { states.insert(w); continue }
            let k = String(w[..<eq]), v = w[w.index(after: eq)...]
            guard !k.isEmpty, let d = Double(v), d.isFinite else {
                throw .usage("state \(w): a parameter wants name=number")
            }
            parameters[k] = d
        }
    }
}

/// Draws one Aqua part. `rect` is in the context's (y-up) user space.
package protocol PartRendering {
    func draw(part: String, spec: PartSpec, size: String, in rect: CGRect, context: CGContext) throws
    func partNames() -> [String]
}

/// Draws one line of text with its baseline starting at `baseline` (y-up
/// user space), in `color`, in the font the theme gives `role`.
package protocol TextRendering {
    func draw(text: String, role: String, size: CGFloat, baseline: CGPoint, color: CGColor, context: CGContext) throws
}

package enum Render {
    /// A y-up bitmap context of `w`×`h`, cleared to `background` (nil: transparent).
    package static func context(width w: Int, height h: Int, background: Raster? = nil) -> CGContext? {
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
    package static func cgRect(_ r: PixelRect, canvasHeight h: Int) -> CGRect {
        CGRect(x: r.x, y: h - r.y - r.h, width: r.w, height: r.h)
    }

    /// Render `part` at the size of `crop`, over `background` (normally the
    /// reference crop itself, so that only the part's own pixels are judged).
    package static func part(_ name: String, spec: PartSpec, size: String, width: Int, height: Int,
                            background: Raster?, renderer: PartRendering) throws -> Raster {
        guard let c = context(width: width, height: height, background: background) else {
            throw RefCheckError.badImage("context \(width)×\(height)")
        }
        try renderer.draw(part: name, spec: spec, size: size,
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
///     accepted    Array    optional { rect: [x, y, w, h], record: String, because: String }
///     live        Dict     optional: the screen is made by the real WindowServer
///                          (PHASE2 P2.12), not drawn from `items`:
///       windows   Array    { frame: [x, y, w, h], color: "#rrggbb", title: String }, back to front;
///                          the frame includes the title bar
///       active    Int      the active window's index (default: the last)
///       app       Dict     optional { product: String, scene: String }: the
///                          windows are a real AppKit app's (PHASE3 P3.10),
///                          `otorongo-integration`'s or `otorongo-shell`'s executable `product`
///                          run with `--scene`; each window is found by title
///                          and its colour is ignored
///                          The background colour is the desktop's.
///     crop        [x, y, w, h] optional: judge only this rectangle of the
///                          reference and the render (one control); rows,
///                          columns, samples, masks and accepted regions are
///                          then in the crop's own coordinates
///
/// A key of the wrong type is refused, never read as absent.
package struct SceneRecipe: Equatable, Sendable {
    package enum Background: Equatable, Sendable { case white, clear, color(RGB), reference }
    package enum Item: Equatable, Sendable {
        case part(name: String, state: PartSpec, size: String, rect: PixelRect)
        case text(String, role: String, size: Double, baselineX: Int, baselineY: Int, color: RGB)
    }

    package var reference: String
    package var width: Int?
    package var height: Int?
    package var background: Background
    package var items: [Item]
    package var request: CompareRequest
    package var live: Live?
    package var crop: PixelRect?

    /// A screen the WindowServer makes (`oto-livescene`).
    package struct Live: Equatable, Sendable {
        package struct Window: Equatable, Sendable {
            package var frame: PixelRect
            package var color: RGB
            package var title: String
        }
        package var windows: [Window]
        package var active: Int?
        /// An AppKit app's product and scene, when the windows are its own.
        package var app: App?
        package struct App: Equatable, Sendable {
            package var product: String
            package var scene: String
        }

        /// `oto-livescene`'s arguments for a `width` × `height` canvas over
        /// `desktop`, written to `out`.
        package func arguments(width: Int, height: Int, desktop: RGB, out: String) -> [String] {
            var a = ["--width", String(width), "--height", String(height), "--desktop", desktop.hex, "--out", out]
            for w in windows {
                a += ["--window", "\(w.frame.x),\(w.frame.y),\(w.frame.w),\(w.frame.h),\(w.color.hex),\(w.title)"]
            }
            if let i = active { a += ["--active", String(i)] }
            return a
        }

        /// The same, for an AppKit app built at `appPath`.
        package func arguments(width: Int, height: Int, desktop: RGB, out: String, appPath: String) -> [String] {
            var a = arguments(width: width, height: height, desktop: desktop, out: out)
            if let app { a += ["--app", appPath, "--scene", app.scene] }
            return a
        }
    }

    package init(plist data: Data) throws(RefCheckError) {
        func fail(_ m: String) -> RefCheckError { .recipe(m) }
        guard let d = (try? PropertyListSerialization.propertyList(from: data, format: nil)) as? [String: Any] else {
            throw fail("not a dictionary")
        }
        /// `key` as a `T`, nil when absent, refused when of another type.
        func get<T>(_ dict: [String: Any], _ key: String, _ what: String) throws(RefCheckError) -> T? {
            guard let v = dict[key] else { return nil }
            guard let t = v as? T else { throw fail("\(what) is not \(T.self)") }
            return t
        }
        func number(_ v: Any, _ what: String) throws(RefCheckError) -> Int {
            if let i = v as? Int { return i }
            if let x = v as? Double, x.isFinite { return Int(x.rounded()) }
            throw fail("\(what): not a number")
        }
        func ints(_ v: Any?, _ n: Int?, _ what: String) throws(RefCheckError) -> [Int] {
            guard let a = v as? [Any], n == nil || a.count == n! else {
                throw fail("\(what) needs \(n.map(String.init) ?? "a list of") numbers")
            }
            var out: [Int] = []
            for (i, x) in a.enumerated() { out.append(try number(x, "\(what)[\(i)]")) }
            return out
        }
        func rect(_ v: Any?, _ what: String) throws(RefCheckError) -> PixelRect {
            let r = try ints(v, 4, what)
            return PixelRect(x: r[0], y: r[1], w: r[2], h: r[3])
        }

        guard let ref: String = try get(d, "reference", "reference") else { throw fail("no reference") }
        reference = ref
        width = try get(d, "width", "width")
        height = try get(d, "height", "height")
        switch try get(d, "background", "background") ?? "white" {
        case "white": background = .white
        case "clear": background = .clear
        case "reference": background = .reference
        case let s:
            guard let c = RGB(hex: s) else { throw fail("background \(s)") }
            background = .color(c)
        }

        var items: [Item] = []
        let rawItems: [Any] = try get(d, "items", "items") ?? []
        for (i, any) in rawItems.enumerated() {
            guard let raw = any as? [String: Any] else { throw fail("items[\(i)] is not a dictionary") }
            if let name: String = try get(raw, "part", "items[\(i)].part") {
                let states: [String] = try get(raw, "state", "items[\(i)].state") ?? []
                items.append(.part(name: name, state: try PartSpec(states),
                                   size: try get(raw, "size", "items[\(i)].size") ?? "regular",
                                   rect: try rect(raw["rect"], "items[\(i)].rect")))
            } else if let text: String = try get(raw, "text", "items[\(i)].text") {
                let b = try ints(raw["baseline"], 2, "items[\(i)].baseline")
                let size = try raw["size"].map { v throws(RefCheckError) -> Double in
                    if let x = v as? Double, x.isFinite, x > 0 { return x }
                    if let x = v as? Int, x > 0 { return Double(x) }
                    throw fail("items[\(i)].size is not a positive number")
                } ?? 13
                let hex: String = try get(raw, "color", "items[\(i)].color") ?? "#000000"
                guard let color = RGB(hex: hex) else { throw fail("items[\(i)].color \(hex)") }
                items.append(.text(text, role: try get(raw, "role", "items[\(i)].role") ?? "interface", size: size,
                                   baselineX: b[0], baselineY: b[1], color: color))
            } else {
                throw fail("items[\(i)] is neither a part nor text")
            }
        }
        self.items = items

        var req = CompareRequest()
        let samples: [Any] = try get(d, "samples", "samples") ?? []
        for (i, any) in samples.enumerated() {
            guard let s = any as? [Any], s.count == 2 || s.count == 3 else { throw fail("samples[\(i)] is not [x, y] or [x, y, \"gradient\"]") }
            var gradient = false
            if s.count == 3 {
                guard s[2] as? String == "gradient" else { throw fail("samples[\(i)][2] is not \"gradient\"") }
                gradient = true
            }
            req.samples.append(Sample(x: try number(s[0], "samples[\(i)].x"), y: try number(s[1], "samples[\(i)].y"),
                                      gradient: gradient))
        }
        req.scanLines = try ints(d["rows"] ?? [Any](), nil, "rows").map { ScanLine(.row, $0) }
            + (try ints(d["columns"] ?? [Any](), nil, "columns")).map { ScanLine(.column, $0) }
        let masks: [Any] = try get(d, "masks", "masks") ?? []
        for (i, m) in masks.enumerated() { req.masks.append(try rect(m, "masks[\(i)]")) }
        let accepted: [Any] = try get(d, "accepted", "accepted") ?? []
        for (i, any) in accepted.enumerated() {
            guard let a = any as? [String: Any] else { throw fail("accepted[\(i)] is not a dictionary") }
            let r = try rect(a["rect"], "accepted[\(i)].rect")
            guard let record = a["record"] as? String, !record.isEmpty else {
                throw fail("accepted[\(i)] names no record (the refcheck record whose deviations accept it)")
            }
            guard let because = a["because"] as? String, !because.isEmpty else {
                throw fail("accepted[\(i)] says no because")
            }
            req.accepted.append(Acceptance(rect: r, record: record, because: because))
        }
        request = req

        if let rawLive: [String: Any] = try get(d, "live", "live") {
            guard items.isEmpty else { throw fail("live and items: a live screen has no items") }
            var windows: [Live.Window] = []
            let raw: [Any] = try get(rawLive, "windows", "live.windows") ?? []
            for (i, any) in raw.enumerated() {
                guard let w = any as? [String: Any] else { throw fail("live.windows[\(i)] is not a dictionary") }
                let frame = try rect(w["frame"], "live.windows[\(i)].frame")
                guard frame.w > 0, frame.h > 23 else { throw fail("live.windows[\(i)].frame is smaller than a title bar") }
                let hex: String = try get(w, "color", "live.windows[\(i)].color") ?? "#ffffff"
                guard let color = RGB(hex: hex) else { throw fail("live.windows[\(i)].color \(hex)") }
                let title: String = try get(w, "title", "live.windows[\(i)].title") ?? ""
                windows.append(Live.Window(frame: frame, color: color, title: title))
            }
            guard !windows.isEmpty else { throw fail("live.windows is empty") }
            var active: Int?
            if let a = rawLive["active"] {
                let n = try number(a, "live.active")
                guard (0..<windows.count).contains(n) else { throw fail("live.active \(n) names no window") }
                active = n
            }
            var app: Live.App?
            if let rawApp: [String: Any] = try get(rawLive, "app", "live.app") {
                guard let product: String = try get(rawApp, "product", "live.app.product"), !product.isEmpty,
                      let scene: String = try get(rawApp, "scene", "live.app.scene"), !scene.isEmpty else {
                    throw fail("live.app needs a product and a scene")
                }
                // A product is a bare name, never a path.
                guard !product.utf8.contains(UInt8(ascii: "/")) else { throw fail("live.app.product is a path") }
                app = Live.App(product: product, scene: scene)
            }
            live = Live(windows: windows, active: active, app: app)
        } else {
            live = nil
        }
        crop = try d["crop"].map { v throws(RefCheckError) in try rect(v, "crop") }
    }

    /// The desktop colour of a live screen: the background's.
    package var desktop: RGB {
        if case .color(let c) = background { return c }
        return .white
    }

    /// Draw the recipe onto a canvas `w`×`h`; `reference` is used when the
    /// background is "reference".
    package func render(width w: Int, height h: Int, reference: Raster?, parts: PartRendering,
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
            case .part(let name, let spec, let size, let rect):
                try parts.draw(part: name, spec: spec, size: size, in: Render.cgRect(rect, canvasHeight: h), context: c)
            case .text(let s, let role, let size, let x, let y, let color):
                try text.draw(text: s, role: role, size: CGFloat(size), baseline: CGPoint(x: x, y: h - y),
                              color: CGColor(red: CGFloat(color.r) / 255, green: CGFloat(color.g) / 255,
                                             blue: CGFloat(color.b) / 255, alpha: 1), context: c)
            }
        }
        return Raster(c.makeImage()!)
    }
}
