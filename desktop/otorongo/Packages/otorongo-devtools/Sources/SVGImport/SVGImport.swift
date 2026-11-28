// SPDX-License-Identifier: BSD-2-Clause
//
// SVGImport: vector artwork into a draw list, at build time.
//
// Imported from ADE (AbyssBSD e329b0c2^, de/svgimport), relicensed
// BSD-2-Clause by the owner, with the Rust port's later fixes (clip-path,
// mask and filter refused by name; round joins and caps inherited
// separately; "no gradient with that id") and Otorongo's additions for the
// Tango Icon Library 0.8.90 (PHASE1 P1.19, icons):
//
//   - editor and metadata elements are skipped: any namespaced element
//     (sodipodi:*, inkscape:*, rdf:*, cc:*, dc:*), metadata, title, desc;
//     and anything with display:none;
//   - gradients inherit stops and attributes through href / xlink:href;
//   - gradientTransform is applied: exactly to a linear gradient's end
//     points and a radial gradient's centre; a radial's radius is scaled by
//     sqrt(|det|) (an approximation: a non-uniform transform would make it an
//     ellipse); a radial's focal point (fx, fy) is not read;
//   - fill-rule:evenodd fills with the even-odd rule (`fill … evenodd`);
//   - group opacity is multiplied into each descendant's fill and stroke (an
//     approximation: SVG composites a group as one layer first);
//   - with `filters: .skip`, an element carrying a filter is dropped with a
//     warning (Tango draws its soft shadows that way; the Aqua pass draws its
//     own). By default a filter, clip-path or mask is refused by name;
//   - `aqua: true` adds the Aqua pass: a 45° drop shadow of the whole
//     icon (one layer), a specular gloss over its top half, and a caustic
//     glow near its bottom (see `AquaPass`).
//
// It stays strict: anything else outside the subset is refused by name
// rather than approximated, and so is a value it cannot read (a length in
// `pt`, a bad stop offset, a number that is not finite).
//
// The document is read as UTF-8 bytes, path data and number lists too.
//
//   elements   svg (viewBox), g, path, rect (rx), circle, ellipse, line,
//              polyline, polygon, defs, linearGradient, radialGradient, stop
//   path d     M L H V C S Q T A Z, absolute and relative
//   paint      fill, stroke, stroke-width, fill-opacity, stroke-opacity,
//              opacity, fill-rule, #rgb, #rrggbb, rgb(), a few names, none,
//              currentColor, url(#gradient)
//   transform  translate() scale() rotate() skewX() skewY() matrix()
//
// Coordinates come out as fractions of the list's rect (`w*0.25 h*0.5`), so
// an icon draws at any size.

import Foundation
@_spi(Otorongo) import CoreGraphics

package struct SVGImportError: Error, Equatable, CustomStringConvertible {
    package let message: String
    package var description: String { message }
}

package enum SVGImport {
    package enum Filters: Sendable { case refuse, skip }

    package struct Options: Sendable {
        package var filters: Filters
        package var aqua: Bool
        package var aquaPass: AquaPass
        /// Write coordinates as integers on a grid×grid square, under
        /// `scale w/grid h/grid` (0: fractions of w and h, the old form).
        package var grid: Int
        package init(filters: Filters = .refuse, aqua: Bool = false, aquaPass: AquaPass = AquaPass(), grid: Int = 0) {
            self.filters = filters; self.aqua = aqua; self.aquaPass = aquaPass; self.grid = grid
        }
    }

    package struct Result: Sendable {
        package var list: String
        package var warnings: [String]
    }

    /// Convert the SVG document `svg` (its bytes) into a draw list called `name`.
    package static func convert(named name: String, svg: [UInt8], options: Options = Options()) throws(SVGImportError) -> Result {
        var p = XMLReader(svg)
        let root = try p.document()
        guard root.name == "svg" else { throw SVGImportError(message: "the document is <\(root.name)>, not <svg>") }
        var c = Converter()
        c.filters = options.filters
        c.grid = options.grid
        try c.run(root)
        var lines = c.lines
        if options.grid > 0, !lines.isEmpty {
            lines = ["push", "scale w/\(options.grid) h/\(options.grid)"] + lines + ["pop"]
        }
        if options.aqua { lines = options.aquaPass.apply(body: lines) }
        return Result(list: "list \(name)\n" + lines.map { "  " + $0 }.joined(separator: "\n") + "\nend\n",
                      warnings: c.warnings)
    }

    package static func convert(named name: String, svg: String, options: Options = Options()) throws(SVGImportError) -> Result {
        try convert(named: name, svg: Array(svg.utf8), options: options)
    }
}

/// The Aqua pass over an imported icon (the owner's brief: "specular
/// top-half white gradient, caustic bottom glow, and 45-degree drop
/// shadow"). All in fractions of the icon's rect, so it scales with it.
package struct AquaPass: Sendable {
    /// The drop shadow: down and right by the same amount (45°).
    package var shadowOffset = 0.035
    package var shadowBlur = 0.07
    package var shadowAlpha = 0.4
    /// The gloss: white from `glossAlpha` at the top to clear at `glossEnd`.
    package var glossAlpha = 0.55
    package var glossEnd = 0.5
    /// The caustic: a soft light low in the icon.
    package var causticAlpha = 0.3
    package var causticCentre = 0.86
    package var causticRadius = 0.42
    package init() {}

    func f(_ v: Double) -> String { String(format: "%.4f", v) }

    /// The icon in one transparency layer that casts one 45° shadow. The gloss
    /// and caustic are drawn inside it with `blend sourceatop`, so they land
    /// only where the icon already has pixels: no silhouette path, no copy of
    /// the icon's geometry.
    func apply(body: [String]) -> [String] {
        guard !body.isEmpty else { return body }
        var out: [String] = []
        out.append("layer shadow rgba(0, 0, 0, \(f(shadowAlpha))) w*\(f(shadowOffset)) w*\(f(shadowOffset)) w*\(f(shadowBlur))")
        out += body
        out.append("push")
        out.append("blend sourceatop")
        out.append("rect 0 0 w h*\(f(glossEnd))")
        out.append("fill linear 0 0 0 h*\(f(glossEnd)) stops 0 rgba(1, 1, 1, \(f(glossAlpha))) 1 rgba(1, 1, 1, 0)")
        out.append("circle w*0.5 h*\(f(causticCentre)) w*\(f(causticRadius))")
        out.append("fill radial w*0.5 h*\(f(causticCentre)) w*\(f(causticRadius)) stops 0 rgba(1, 1, 1, \(f(causticAlpha))) 1 rgba(1, 1, 1, 0)")
        out.append("pop")
        out.append("endlayer")
        return out
    }
}

// MARK: - XML, enough of it

struct Element {
    var name: String
    var attrs: [String: String]
    var children: [Element]
}

struct XMLReader {
    let b: [UInt8]
    var i = 0
    init(_ b: [UInt8]) { self.b = b }

    func fail(_ m: String) -> SVGImportError { SVGImportError(message: "XML: \(m) (at byte \(i))") }
    func at(_ s: String) -> Bool { b[i...].starts(with: s.utf8) }
    mutating func skip(until s: String) throws(SVGImportError) {
        while i < b.count && !at(s) { i += 1 }
        guard at(s) else { throw fail("unterminated \(s)") }
        i += s.utf8.count
    }
    mutating func space() { while i < b.count, b[i] == 32 || b[i] == 9 || b[i] == 10 || b[i] == 13 { i += 1 } }
    mutating func misc() throws(SVGImportError) {
        while true {
            space()
            if at("<?") { try skip(until: "?>") }
            else if at("<!--") { try skip(until: "-->") }
            else if at("<!") { try skip(until: ">") }
            else { return }
        }
    }
    mutating func name() -> String {
        let s = i
        while i < b.count, !(b[i] == 32 || b[i] == 9 || b[i] == 10 || b[i] == 13 || b[i] == 47 || b[i] == 62 || b[i] == 61) { i += 1 }
        return String(decoding: b[s..<i], as: UTF8.self)
    }
    mutating func document() throws(SVGImportError) -> Element {
        try misc()
        let e = try element()
        return e
    }
    mutating func element() throws(SVGImportError) -> Element {
        guard at("<") else { throw fail("expected <") }
        i += 1
        var e = Element(name: name(), attrs: [:], children: [])
        while true {
            space()
            if at("/>") { i += 2; return e }
            if at(">") { i += 1; break }
            let k = name()
            guard !k.isEmpty else { throw fail("bad attribute in <\(e.name)>") }
            space()
            guard at("=") else { throw fail("attribute \(k) has no value") }
            i += 1; space()
            guard i < b.count, b[i] == 34 || b[i] == 39 else { throw fail("attribute \(k) is not quoted") }
            let q = b[i]; i += 1
            let s = i
            while i < b.count && b[i] != q { i += 1 }
            guard i < b.count else { throw fail("unterminated attribute \(k)") }
            e.attrs[k] = XMLReader.unescape(b[s..<i])
            i += 1
        }
        while true {
            while i < b.count && b[i] != 60 { i += 1 }        // text content is ignored
            if at("<!--") { try skip(until: "-->"); continue }
            if at("<![CDATA[") { try skip(until: "]]>"); continue }
            if at("</") {
                i += 2
                let n = name()
                guard n == e.name else { throw fail("</\(n)> closes <\(e.name)>") }
                space()
                guard at(">") else { throw fail("bad </\(n)>") }
                i += 1
                return e
            }
            guard i < b.count else { throw fail("<\(e.name)> is not closed") }
            e.children.append(try element())
        }
    }
    /// The five predefined entities, in one pass over the bytes (so
    /// `&amp;lt;` is `&lt;`, as XML means it).
    static func unescape(_ v: ArraySlice<UInt8>) -> String {
        guard v.contains(UInt8(ascii: "&")) else { return String(decoding: v, as: UTF8.self) }
        let entities: [(String, UInt8)] = [("&lt;", 0x3C), ("&gt;", 0x3E), ("&quot;", 0x22), ("&apos;", 0x27), ("&amp;", 0x26)]
        var out: [UInt8] = []
        out.reserveCapacity(v.count)
        var i = v.startIndex
        outer: while i < v.endIndex {
            if v[i] == UInt8(ascii: "&") {
                for (name, byte) in entities where v[i...].starts(with: name.utf8) {
                    out.append(byte); i += name.utf8.count
                    continue outer
                }
            }
            out.append(v[i]); i += 1
        }
        return String(decoding: out, as: UTF8.self)
    }
}

// MARK: - Conversion

struct RGBA { var r, g, b, a: Double }

enum PaintSpec { case none, color(RGBA), gradient(String) }

struct Style {
    var fill: PaintSpec = .color(RGBA(r: 0, g: 0, b: 0, a: 1))   // SVG's default fill is black
    var stroke: PaintSpec = .none
    var strokeWidth = 1.0
    var fillOpacity = 1.0, strokeOpacity = 1.0, opacity = 1.0
    var roundJoin = false, roundCap = false   // inherited separately (Rust port fix)
    var evenOdd = false
    var dash: [Double] = []
    var color = RGBA(r: 0, g: 0, b: 0, a: 1)    // currentColor
}

/// A 2-D affine transform, as SVG writes it: x' = a x + c y + e, y' = b x + d y + f.
struct Affine {
    var a = 1.0, b = 0.0, c = 0.0, d = 1.0, e = 0.0, f = 0.0
    func apply(_ x: Double, _ y: Double) -> (Double, Double) { (a * x + c * y + e, b * x + d * y + f) }
    func then(_ m: Affine) -> Affine {   // self applied first, then m
        Affine(a: m.a * a + m.c * b, b: m.b * a + m.d * b, c: m.a * c + m.c * d, d: m.b * c + m.d * d,
               e: m.a * e + m.c * f + m.e, f: m.b * e + m.d * f + m.f)
    }
    var scale: Double { (abs(a * d - b * c)).squareRoot() }
}

struct Gradient {
    var x1 = 0.0, y1 = 0.0, x2 = 1.0, y2 = 0.0
    var radial = false
    var cx = 0.5, cy = 0.5, r = 0.5
    var userSpace = false
    var stops: [(Double, RGBA)] = []
    var transform = Affine()
}

enum Seg { case move(Double, Double), line(Double, Double), curve(Double, Double, Double, Double, Double, Double), close }

struct Converter {
    var lines: [String] = []
    var warnings: [String] = []
    var filters = SVGImport.Filters.refuse
    var grid = 0
    var vb = (x: 0.0, y: 0.0, w: 1.0, h: 1.0)
    var gradients: [String: Gradient] = [:]

    func fail(_ m: String) -> SVGImportError { SVGImportError(message: m) }

    mutating func run(_ root: Element) throws(SVGImportError) {
        if let v = root.attrs["viewBox"] {
            let n = try numbers(v)
            guard n.count == 4, n[2] > 0, n[3] > 0 else { throw fail("viewBox=\"\(v)\" is not four numbers with a size") }
            vb = (n[0], n[1], n[2], n[3])
        } else if let w = try root.attrs["width"].map(length), let h = try root.attrs["height"].map(length), w > 0, h > 0 {
            vb = (0, 0, w, h)
        } else {
            throw fail("<svg> has neither a viewBox nor a width and height")
        }
        try collectGradients(root)
        try walk(root.children, style: Style(), m: Affine())
    }

    mutating func collectGradients(_ root: Element) throws(SVGImportError) {
        var raw: [String: Element] = [:]
        func gather(_ e: Element) {
            for c in e.children {
                if c.name == "linearGradient" || c.name == "radialGradient", let id = c.attrs["id"] { raw[id] = c }
                gather(c)
            }
        }
        gather(root)
        func href(_ c: Element) -> String? {
            let h = c.attrs["xlink:href"] ?? c.attrs["href"]
            guard let v = h else { return nil }
            return v.hasPrefix("#") ? String(v.dropFirst()) : v
        }
        // An attribute, from the element or the nearest gradient it inherits from.
        func attr(_ c: Element, _ k: String, _ depth: Int = 0) -> String? {
            if let v = c.attrs[k] { return v }
            guard depth < 16, let h = href(c), let p = raw[h] else { return nil }
            return attr(p, k, depth + 1)
        }
        func stops(_ c: Element, _ depth: Int = 0) -> [Element] {
            let own = c.children.filter { $0.name == "stop" }
            if !own.isEmpty || depth >= 16 { return own }
            guard let h = href(c), let p = raw[h] else { return [] }
            return stops(p, depth + 1)
        }
        for (id, c) in raw {
            if let h = href(c), raw[h] == nil { throw fail("<\(c.name) id=\"\(id)\"> href=#\(h): no gradient with that id") }
            var g = Gradient()
            g.radial = c.name == "radialGradient"
            g.userSpace = attr(c, "gradientUnits") == "userSpaceOnUse"
            func coord(_ k: String, _ d: Double) throws(SVGImportError) -> Double {
                guard let v = attr(c, k) else { return d }
                return try fraction(v, "<\(c.name) id=\"\(id)\"> \(k)")
            }
            g.x1 = try coord("x1", 0); g.y1 = try coord("y1", 0); g.x2 = try coord("x2", 1); g.y2 = try coord("y2", 0)
            g.cx = try coord("cx", 0.5); g.cy = try coord("cy", 0.5); g.r = try coord("r", 0.5)
            if let t = attr(c, "gradientTransform") { g.transform = try transform(t) }
            for s in stops(c) {
                let st = styleAttrs(s)
                let what = "<stop> in <\(c.name) id=\"\(id)\">"
                let off = try s.attrs["offset"].map { v throws(SVGImportError) in try fraction(v, "\(what) offset") } ?? 0
                var col = RGBA(r: 0, g: 0, b: 0, a: 1)       // SVG's default stop colour
                if let v = st["stop-color"] {
                    if v.trimmed == "none" {
                        // Not a stop colour SVG allows; SVG ignores it, leaving black (Tango has some).
                        warnings.append("\(what): stop-color none is not an SVG stop colour: black, as SVG reads it")
                    } else {
                        guard let parsed = Converter.color(v) else { throw fail("\(what): stop-color \(v) is not a colour svg2dl reads") }
                        col = parsed
                    }
                }
                let op = try st["stop-opacity"].map { v throws(SVGImportError) in try plainNumber(v, "\(what) stop-opacity") } ?? 1
                g.stops.append((min(1, max(0, off)), RGBA(r: col.r, g: col.g, b: col.b, a: col.a * op)))
            }
            gradients[id] = g
        }
    }

    /// Presentation attributes and `style="k: v; …"`, merged (style wins).
    func styleAttrs(_ e: Element) -> [String: String] {
        var out = e.attrs
        if let s = e.attrs["style"] {
            for decl in s.split(separator: ";") {
                let kv = decl.split(separator: ":", maxSplits: 1).map { String($0).trimmed }
                if kv.count == 2 { out[kv[0]] = kv[1] }
            }
        }
        return out
    }

    mutating func walk(_ els: [Element], style parent: Style, m parentM: Affine) throws(SVGImportError) {
        for e in els {
            if e.name.contains(":") { continue }            // sodipodi:*, inkscape:*, rdf:*: editor data
            switch e.name {
            case "title", "desc", "metadata", "defs", "linearGradient", "radialGradient": continue
            default: break
            }
            var st = parent
            let a = styleAttrs(e)
            if a["display"]?.trimmed == "none" || a["visibility"]?.trimmed == "hidden" { continue }
            if let v = a["filter"], v.trimmed != "none" {
                if filters == .skip {
                    warnings.append("<\(e.name)\(e.attrs["id"].map { " id=\"\($0)\"" } ?? "")> has filter=\"\(v)\": skipped")
                    continue
                }
                throw fail("<\(e.name)> filter=\"\(v)\": svg2dl does not import filter")
            }
            for k in ["clip-path", "mask"] {
                if let v = a[k], v.trimmed != "none" { throw fail("<\(e.name)> \(k)=\"\(v)\": svg2dl does not import \(k)") }
            }
            if let v = a["fill-rule"] { st.evenOdd = v.trimmed == "evenodd" }
            if let v = a["fill"] { st.fill = try paint(v, current: a["color"].flatMap(Converter.color) ?? st.color) }
            if let v = a["stroke"] { st.stroke = try paint(v, current: a["color"].flatMap(Converter.color) ?? st.color) }
            if let v = a["stroke-width"] { st.strokeWidth = try length(v) }
            if let v = a["fill-opacity"] { st.fillOpacity = try plainNumber(v, "fill-opacity") }
            if let v = a["stroke-opacity"] { st.strokeOpacity = try plainNumber(v, "stroke-opacity") }
            if let v = a["opacity"] { st.opacity *= try plainNumber(v, "opacity") }
            if let v = a["stroke-linejoin"] { st.roundJoin = v.trimmed == "round" }
            if let v = a["stroke-linecap"] { st.roundCap = v.trimmed == "round" }
            if let v = a["color"].flatMap(Converter.color) { st.color = v }
            if let v = a["stroke-dasharray"] { st.dash = v.trimmed == "none" ? [] : try numbers(v) }
            var m = parentM
            if let t = e.attrs["transform"] { m = try transform(t).then(parentM) }
            switch e.name {
            case "g", "svg":
                try walk(e.children, style: st, m: m)
            case "path":
                guard let d = e.attrs["d"] else { throw fail("<path> with no d") }
                var pp = PathParser(Array(d.utf8))
                try emit(try pp.parse(), st, m)
            case "rect":
                let x = try num(e, "x"), y = try num(e, "y"), w = try num(e, "width"), h = try num(e, "height")
                var rx = 0.0
                if let v = e.attrs["rx"] ?? e.attrs["ry"] { rx = try length(v) }
                rx = min(rx, w / 2, h / 2)
                if rx > 0 {
                    // A rounded rect as four arcs' worth of curves, so a transform
                    // applies to it like any other path.
                    let k = 0.5522847498 * rx
                    let s: [Seg] = [.move(x + rx, y), .line(x + w - rx, y),
                                    .curve(x + w - rx + k, y, x + w, y + rx - k, x + w, y + rx), .line(x + w, y + h - rx),
                                    .curve(x + w, y + h - rx + k, x + w - rx + k, y + h, x + w - rx, y + h), .line(x + rx, y + h),
                                    .curve(x + rx - k, y + h, x, y + h - rx + k, x, y + h - rx), .line(x, y + rx),
                                    .curve(x, y + rx - k, x + rx - k, y, x + rx, y), .close]
                    try emit(s, st, m)
                } else {
                    try emit([.move(x, y), .line(x + w, y), .line(x + w, y + h), .line(x, y + h), .close], st, m)
                }
            case "circle", "ellipse":
                let cx = try num(e, "cx"), cy = try num(e, "cy")
                let rx = e.name == "circle" ? try num(e, "r") : try num(e, "rx")
                let ry = e.name == "circle" ? rx : try num(e, "ry")
                let k = 0.5522847498
                let s: [Seg] = [.move(cx + rx, cy),
                                .curve(cx + rx, cy + k * ry, cx + k * rx, cy + ry, cx, cy + ry),
                                .curve(cx - k * rx, cy + ry, cx - rx, cy + k * ry, cx - rx, cy),
                                .curve(cx - rx, cy - k * ry, cx - k * rx, cy - ry, cx, cy - ry),
                                .curve(cx + k * rx, cy - ry, cx + rx, cy - k * ry, cx + rx, cy), .close]
                try emit(s, st, m)
            case "line":
                try emit([.move(try num(e, "x1"), try num(e, "y1")), .line(try num(e, "x2"), try num(e, "y2"))], st, m, fill: false)
            case "polyline", "polygon":
                let n = try numbers(e.attrs["points"] ?? "")
                guard n.count >= 4, n.count % 2 == 0 else { throw fail("<\(e.name)> points is not pairs") }
                var s: [Seg] = [.move(n[0], n[1])]
                for i in stride(from: 2, to: n.count, by: 2) { s.append(.line(n[i], n[i + 1])) }
                if e.name == "polygon" { s.append(.close) }
                try emit(s, st, m, fill: e.name == "polygon")
            default:
                throw fail("<\(e.name)> is not in the subset svg2dl imports (svg g path rect circle ellipse line polyline polygon linearGradient radialGradient)")
            }
        }
    }

    /// A length attribute; absent is 0, as SVG has it.
    func num(_ e: Element, _ k: String) throws(SVGImportError) -> Double { try e.attrs[k].map(length) ?? 0 }

    // MARK: output

    /// Five decimals, trailing zeros dropped, never exponent notation (the
    /// draw-list grammar reads plain decimals). `v` is finite and in range:
    /// `emit` and `paintWords` check what they format.
    func fmt(_ v: Double) -> String {
        let scaled = Int64((abs(v) * 100_000).rounded())
        if scaled == 0 { return "0" }
        let ip = scaled / 100_000, fp = scaled % 100_000
        var frac = String(fp)
        while frac.count < 5 { frac = "0" + frac }
        while frac.hasSuffix("0") { frac.removeLast() }
        return (v < 0 ? "-" : "") + String(ip) + (frac.isEmpty ? "" : "." + frac)
    }
    /// With a grid, coordinates are integers on a grid×grid square (the
    /// caller wraps the list in `scale w/grid h/grid`): short, and parsed on
    /// the number fast path. Without, fractions of `w` and `h`.
    func px(_ x: Double) -> String { grid > 0 ? g((x - vb.x) / vb.w) : "w*" + fmt((x - vb.x) / vb.w) }
    func py(_ y: Double) -> String { grid > 0 ? g((y - vb.y) / vb.h) : "h*" + fmt((y - vb.y) / vb.h) }
    /// A length as a fraction of the width.
    func len(_ v: Double) -> String { grid > 0 ? g(v) : "w*" + fmt(v) }
    func g(_ f: Double) -> String { String(Int((f * Double(grid)).rounded())) }
    func colour(_ c: RGBA, _ alpha: Double) -> String {
        grid > 0 ? hex(c, alpha) : "rgba(\(fmt(c.r)), \(fmt(c.g)), \(fmt(c.b)), \(fmt(min(1, max(0, c.a * alpha)))))"
    }

    /// `#rrggbb` or `#rrggbb/a`: the short colour form.
    func hex(_ c: RGBA, _ alpha: Double) -> String {
        let a = min(1, max(0, c.a * alpha))
        // Three decimals, then trailing zeros and a bare point dropped.
        var alphaText = String(format: "%.3f", a)
        while alphaText.hasSuffix("0") { alphaText.removeLast() }
        if alphaText.hasSuffix(".") { alphaText.removeLast() }
        return ColorMath.hexString(r: c.r, g: c.g, b: c.b) + (a < 0.9995 ? "/" + alphaText : "")
    }

    /// Refuse a value the output cannot write: not finite, or so large that
    /// it is surely a mistake (and would overflow the formatter).
    func check(_ vs: Double..., what: @autoclosure () -> String) throws(SVGImportError) {
        for v in vs where !v.isFinite || abs(v) > 1e9 {
            throw fail("\(what()): \(v) is out of range")
        }
    }

    mutating func emit(_ segs: [Seg], _ st: Style, _ m: Affine, fill: Bool = true) throws(SVGImportError) {
        // Transform, and split into subpaths.
        var subs: [[Seg]] = []
        var xs: [Double] = [], ys: [Double] = []
        for s in segs {
            switch s {
            case .move(let x, let y):
                let (a, b) = m.apply(x, y); xs.append(a); ys.append(b)
                subs.append([.move(a, b)])
            case .line(let x, let y):
                let (a, b) = m.apply(x, y); xs.append(a); ys.append(b)
                if subs.isEmpty { subs.append([]) }
                subs[subs.count - 1].append(.line(a, b))
            case .curve(let x1, let y1, let x2, let y2, let x, let y):
                let p1 = m.apply(x1, y1), p2 = m.apply(x2, y2), p = m.apply(x, y)
                xs += [p1.0, p2.0, p.0]; ys += [p1.1, p2.1, p.1]
                if subs.isEmpty { subs.append([]) }
                subs[subs.count - 1].append(.curve(p1.0, p1.1, p2.0, p2.1, p.0, p.1))
            case .close:
                if !subs.isEmpty { subs[subs.count - 1].append(.close) }
            }
        }
        subs = subs.filter { $0.count >= 2 }
        guard !subs.isEmpty else { return }
        for v in xs { try check((v - vb.x) / vb.w, what: "a path's x") }
        for v in ys { try check((v - vb.y) / vb.h, what: "a path's y") }
        try check(st.strokeWidth * m.scale / vb.w, what: "stroke-width")
        for d in st.dash { try check(d * m.scale, what: "stroke-dasharray") }
        for (i, sub) in subs.enumerated() {
            var words: [String] = [i == 0 ? "path" : "and path"]
            var closed = false
            for s in sub {
                switch s {
                case .move(let x, let y), .line(let x, let y): words += [px(x), py(y)]
                case .curve(let x1, let y1, let x2, let y2, let x, let y):
                    words += ["curve", px(x1), py(y1), px(x2), py(y2), px(x), py(y)]
                case .close: closed = true
                }
            }
            if closed { words.append("close") }
            lines.append(words.joined(separator: " "))
        }
        let bbox = (x: xs.min()!, y: ys.min()!, w: xs.max()! - xs.min()!, h: ys.max()! - ys.min()!)
        if fill, let f = try paintWords(st.fill, st.fillOpacity * st.opacity, bbox, m) {
            lines.append("fill " + f + (st.evenOdd ? " evenodd" : ""))
        }
        if let s = try paintWords(st.stroke, st.strokeOpacity * st.opacity, bbox, m) {
            var line = "stroke \(s) \(grid > 0 ? fmt(st.strokeWidth * m.scale / vb.w * Double(grid)) : "w*" + fmt(st.strokeWidth * m.scale / vb.w))"
            // The list's stroke has one switch for both; either asks for it.
            if st.roundJoin || st.roundCap { line += " round" }
            if !st.dash.isEmpty {
                // Dashes are in the SVG's units; the list's are points at the
                // drawn size, which svg2dl cannot know — so they are written at
                // the viewBox's own scale (a 64-unit icon drawn at 64 pt).
                line += " dash=" + st.dash.map { fmt($0 * m.scale) }.joined(separator: ",")
            }
            lines.append(line)
        }
    }

    func paintWords(_ p: PaintSpec, _ alpha: Double, _ bbox: (x: Double, y: Double, w: Double, h: Double),
                    _ m: Affine) throws(SVGImportError) -> String? {
        switch p {
        case .none: return nil
        case .color(let c): return colour(c, alpha)
        case .gradient(let id):
            guard let g = gradients[id] else { throw fail("url(#\(id)): no gradient with that id") }
            guard g.stops.count >= 2 else { throw fail("url(#\(id)): a gradient wants two stops") }
            let stopsText = g.stops.map { "\(fmt($0.0)) \(colour($0.1, alpha))" }.joined(separator: " ")
            if g.radial {
                var (cx, cy, r) = (g.cx, g.cy, g.r)
                (cx, cy) = g.transform.apply(cx, cy); r *= g.transform.scale
                if g.userSpace { (cx, cy) = m.apply(cx, cy); r *= m.scale }
                else { cx = bbox.x + cx * bbox.w; cy = bbox.y + cy * bbox.h; r *= max(bbox.w, bbox.h) }
                try check((cx - vb.x) / vb.w, (cy - vb.y) / vb.h, r / vb.w, what: "url(#\(id))")
                return "radial \(px(cx)) \(py(cy)) \(len(r / vb.w)) stops \(stopsText)"
            }
            var (x1, y1, x2, y2) = (g.x1, g.y1, g.x2, g.y2)
            (x1, y1) = g.transform.apply(x1, y1); (x2, y2) = g.transform.apply(x2, y2)
            if g.userSpace {
                (x1, y1) = m.apply(x1, y1); (x2, y2) = m.apply(x2, y2)
            } else {
                (x1, y1) = (bbox.x + x1 * bbox.w, bbox.y + y1 * bbox.h)
                (x2, y2) = (bbox.x + x2 * bbox.w, bbox.y + y2 * bbox.h)
            }
            try check((x1 - vb.x) / vb.w, (y1 - vb.y) / vb.h, (x2 - vb.x) / vb.w, (y2 - vb.y) / vb.h, what: "url(#\(id))")
            return "linear \(px(x1)) \(py(y1)) \(px(x2)) \(py(y2)) stops \(stopsText)"
        }
    }

    // MARK: values

    func paint(_ v: String, current: RGBA) throws(SVGImportError) -> PaintSpec {
        let s = v.trimmed
        if s == "none" { return .none }
        if s == "currentColor" { return .color(current) }
        if s.hasPrefix("url(#"), s.hasSuffix(")") { return .gradient(String(s.dropFirst(5).dropLast())) }
        guard let c = Converter.color(s) else { throw fail("\(s) is not a colour svg2dl reads (#rgb #rrggbb rgb() none url(#id))") }
        return .color(c)
    }

    static func color(_ v: String) -> RGBA? {
        let s = v.trimmed
        if s.hasPrefix("#") {
            let h = Array(s.utf8.dropFirst())
            // #rgb is #rrggbb with each digit doubled.
            guard let n = ColorMath.hex6(h.count == 3 ? h.flatMap { [$0, $0] } : h) else { return nil }
            return RGBA(r: Double(n >> 16 & 0xff) / 255, g: Double(n >> 8 & 0xff) / 255, b: Double(n & 0xff) / 255, a: 1)
        }
        if s.hasPrefix("rgb("), s.hasSuffix(")") {
            // Three numbers 0…255, each clamped (SVG clamps out-of-range values).
            let fields = s.dropFirst(4).dropLast().split(separator: ",", omittingEmptySubsequences: false)
            var n: [Double] = []
            for f in fields {
                guard let d = SVGNumber.whole(Array(String(f).trimmed.utf8)) else { return nil }
                n.append(min(255, max(0, d)))
            }
            guard n.count == 3 else { return nil }
            return RGBA(r: n[0] / 255, g: n[1] / 255, b: n[2] / 255, a: 1)
        }
        switch s {
        case "black": return RGBA(r: 0, g: 0, b: 0, a: 1)
        case "white": return RGBA(r: 1, g: 1, b: 1, a: 1)
        case "red": return RGBA(r: 1, g: 0, b: 0, a: 1)
        case "blue": return RGBA(r: 0, g: 0, b: 1, a: 1)
        case "gray", "grey": return RGBA(r: 0.5, g: 0.5, b: 0.5, a: 1)
        default: return nil
        }
    }

    func transform(_ t: String) throws(SVGImportError) -> Affine {
        var m = Affine()
        var rest = Substring(t.trimmed)
        while !rest.isEmpty {
            guard let open = rest.firstIndex(of: "("), let close = rest.firstIndex(of: ")") else {
                throw fail("transform=\"\(t)\" is not understood")
            }
            let fnName = rest[..<open].trimmingCharacters()
            let n = try numbers(String(rest[rest.index(after: open)..<close]))
            let step: Affine
            switch fnName {
            case "translate": step = Affine(e: n.first ?? 0, f: n.count > 1 ? n[1] : 0)
            case "scale": step = Affine(a: n.first ?? 1, d: n.count > 1 ? n[1] : (n.first ?? 1))
            case "rotate":
                let a = (n.first ?? 0) * .pi / 180, c = cos(a), sn = sin(a)
                let r = Affine(a: c, b: sn, c: -sn, d: c)
                if n.count == 3 {   // about (cx, cy)
                    step = Affine(e: -n[1], f: -n[2]).then(r).then(Affine(e: n[1], f: n[2]))
                } else { step = r }
            case "skewX": step = Affine(c: tan((n.first ?? 0) * .pi / 180))
            case "skewY": step = Affine(b: tan((n.first ?? 0) * .pi / 180))
            case "matrix":
                guard n.count == 6 else { throw fail("matrix() wants six numbers") }
                step = Affine(a: n[0], b: n[1], c: n[2], d: n[3], e: n[4], f: n[5])
            default: throw fail("transform \(fnName)() is not in the subset (translate, scale, rotate, skewX, skewY, matrix)")
            }
            m = step.then(m)            // listed left to right, applied right to left
            rest = rest[rest.index(after: close)...].drop { $0 == " " || $0 == "," }
        }
        return m
    }

    /// A length in user units: a number, or a number in an absolute unit
    /// (px, pt, pc, in, cm, mm, at CSS's 96 px to the inch). Relative units
    /// (`em`, `ex`, `%`) depend on what svg2dl cannot know, and are refused.
    func length(_ v: String) throws(SVGImportError) -> Double {
        let b = Array(v.trimmed.utf8)[...]
        let units: [(String, Double)] = [("px", 1), ("pt", 96.0 / 72), ("pc", 16), ("in", 96), ("cm", 96 / 2.54), ("mm", 96 / 25.4)]
        var number = b, scale = 1.0
        if let (u, k) = units.first(where: { b.hasSuffix($0.0.utf8) }) { number = b.dropLast(u.utf8.count); scale = k }
        guard let d = SVGNumber.whole(number) else {
            throw fail("\(v) is not a length svg2dl reads (a number, or px pt pc in cm mm)")
        }
        return d * scale
    }

    /// A number, or a percentage as a fraction (`50%` is 0.5).
    func fraction(_ v: String, _ what: String) throws(SVGImportError) -> Double {
        var b = Array(v.trimmed.utf8)[...]
        let percent = b.last == UInt8(ascii: "%")
        if percent { b = b.dropLast() }
        guard let d = SVGNumber.whole(b) else { throw fail("\(what)=\"\(v)\" is not a number or a percentage") }
        return percent ? d / 100 : d
    }

    func plainNumber(_ v: String, _ what: String) throws(SVGImportError) -> Double {
        guard let d = SVGNumber.whole(Array(v.trimmed.utf8)) else { throw fail("\(what)=\"\(v)\" is not a number") }
        return d
    }
}

extension ArraySlice where Element == UInt8 {
    func hasSuffix(_ s: String.UTF8View) -> Bool { count >= s.count && self.suffix(s.count).elementsEqual(s) }
}

/// SVG's number grammar, over bytes: `[+-] digits [. digits] [(e|E) [+-] digits]`,
/// finite. One scanner for path data, number lists and attributes.
enum SVGNumber {
    static func isDigit(_ c: UInt8) -> Bool { c >= 0x30 && c <= 0x39 }

    /// The number at `i` (after no skipping); advances `i` past it. Nil, with
    /// `i` unmoved, if there is none or it is not finite.
    static func scan<C: RandomAccessCollection<UInt8>>(_ c: C, _ i: inout C.Index) -> Double? {
        let s = i
        var j = i
        if j < c.endIndex, c[j] == UInt8(ascii: "-") || c[j] == UInt8(ascii: "+") { j = c.index(after: j) }
        var digits = 0, dot = false
        while j < c.endIndex {
            if isDigit(c[j]) { digits += 1 }
            else if c[j] == UInt8(ascii: "."), !dot { dot = true }
            else { break }
            j = c.index(after: j)
        }
        guard digits > 0 else { return nil }
        // An exponent only if digits follow it: `1e` is 1 then a command `e`.
        if j < c.endIndex, c[j] == UInt8(ascii: "e") || c[j] == UInt8(ascii: "E") {
            var k = c.index(after: j)
            if k < c.endIndex, c[k] == UInt8(ascii: "-") || c[k] == UInt8(ascii: "+") { k = c.index(after: k) }
            if k < c.endIndex, isDigit(c[k]) {
                while k < c.endIndex, isDigit(c[k]) { k = c.index(after: k) }
                j = k
            }
        }
        guard let d = Double(String(decoding: c[s..<j], as: UTF8.self)), d.isFinite else { return nil }
        i = j
        return d
    }

    /// `b` is exactly one number.
    static func whole<C: RandomAccessCollection<UInt8>>(_ b: C) -> Double? {
        var i = b.startIndex
        guard let d = scan(b, &i), i == b.endIndex else { return nil }
        return d
    }

    static func isSeparator(_ c: UInt8) -> Bool { c == 0x20 || c == 0x2C || c == 0x09 || c == 0x0A || c == 0x0D }
}

/// A list of numbers, separated by spaces or commas (`1,2 3-4 .5.5` is six).
func numbers(_ s: String) throws(SVGImportError) -> [Double] {
    let b = Array(s.utf8)
    var out: [Double] = [], i = 0
    while true {
        while i < b.count, SVGNumber.isSeparator(b[i]) { i += 1 }
        guard i < b.count else { return out }
        guard let d = SVGNumber.scan(b, &i) else {
            throw SVGImportError(message: "\"\(s)\" is not a list of numbers (at byte \(i))")
        }
        out.append(d)
    }
}

extension String {
    /// Without leading and trailing ASCII whitespace (bytes, so a CR LF
    /// pair goes too).
    var trimmed: String {
        var b = utf8[...]
        while let f = b.first, SVGNumber.isSeparator(f), f != 0x2C { b = b.dropFirst() }
        while let l = b.last, SVGNumber.isSeparator(l), l != 0x2C { b = b.dropLast() }
        return String(decoding: b, as: UTF8.self)
    }
}
extension Substring {
    func trimmingCharacters() -> String { String(self).trimmed }
}

// MARK: - Path data

struct PathParser {
    let c: [UInt8]
    var i = 0
    init(_ d: [UInt8]) { c = d }

    func fail(_ m: String) -> SVGImportError { SVGImportError(message: "path d: \(m)") }

    mutating func skip() { while i < c.count, SVGNumber.isSeparator(c[i]) { i += 1 } }
    mutating func number() throws(SVGImportError) -> Double {
        skip()
        guard let d = SVGNumber.scan(c, &i) else { throw fail("expected a number at \(i)") }
        return d
    }
    mutating func flag() throws(SVGImportError) -> Bool {
        skip()
        guard i < c.count, c[i] == UInt8(ascii: "0") || c[i] == UInt8(ascii: "1") else { throw fail("expected an arc flag at \(i)") }
        i += 1
        return c[i - 1] == UInt8(ascii: "1")
    }

    static func isLetter(_ b: UInt8) -> Bool { (b >= 0x41 && b <= 0x5A) || (b >= 0x61 && b <= 0x7A) }

    mutating func parse() throws(SVGImportError) -> [Seg] {
        var out: [Seg] = []
        var x = 0.0, y = 0.0, sx = 0.0, sy = 0.0
        var lastCtrl: (Double, Double)?, lastQ: (Double, Double)?
        var cmd: UInt8 = 0          // none yet
        while true {
            skip()
            guard i < c.count else { break }
            if Self.isLetter(c[i]) { cmd = c[i]; i += 1 }
            else if cmd == 0 { throw fail("expected a command at \(i)") }
            let rel = cmd >= 0x61
            let up = cmd & ~0x20
            func pt() throws(SVGImportError) -> (Double, Double) {
                let a = try number(), b = try number()
                return rel ? (x + a, y + b) : (a, b)
            }
            switch up {
            case UInt8(ascii: "M"):
                let p = try pt(); x = p.0; y = p.1; sx = x; sy = y
                out.append(.move(x, y))
                cmd = rel ? UInt8(ascii: "l") : UInt8(ascii: "L")      // further pairs are line-tos
                lastCtrl = nil; lastQ = nil
            case UInt8(ascii: "L"):
                let p = try pt(); x = p.0; y = p.1; out.append(.line(x, y)); lastCtrl = nil; lastQ = nil
            case UInt8(ascii: "H"):
                let a = try number(); x = rel ? x + a : a; out.append(.line(x, y)); lastCtrl = nil; lastQ = nil
            case UInt8(ascii: "V"):
                let a = try number(); y = rel ? y + a : a; out.append(.line(x, y)); lastCtrl = nil; lastQ = nil
            case UInt8(ascii: "C"):
                let p1 = try pt(), p2 = try pt(), p = try pt()
                out.append(.curve(p1.0, p1.1, p2.0, p2.1, p.0, p.1))
                lastCtrl = p2; lastQ = nil; x = p.0; y = p.1
            case UInt8(ascii: "S"):
                let p1 = lastCtrl.map { (2 * x - $0.0, 2 * y - $0.1) } ?? (x, y)
                let p2 = try pt(), p = try pt()
                out.append(.curve(p1.0, p1.1, p2.0, p2.1, p.0, p.1))
                lastCtrl = p2; lastQ = nil; x = p.0; y = p.1
            case UInt8(ascii: "Q"), UInt8(ascii: "T"):
                let q: (Double, Double)
                if up == UInt8(ascii: "Q") { q = try pt() } else { q = lastQ.map { (2 * x - $0.0, 2 * y - $0.1) } ?? (x, y) }
                let p = try pt()
                // A quadratic is a cubic with its controls two thirds of the way.
                out.append(.curve(x + 2 / 3 * (q.0 - x), y + 2 / 3 * (q.1 - y),
                                  p.0 + 2 / 3 * (q.0 - p.0), p.1 + 2 / 3 * (q.1 - p.1), p.0, p.1))
                lastQ = q; lastCtrl = nil; x = p.0; y = p.1
            case UInt8(ascii: "A"):
                let rx = abs(try number()), ry = abs(try number()), rot = try number()
                let large = try flag(), sweep = try flag()
                let p = try pt()
                out += arc(x, y, rx, ry, rot, large, sweep, p.0, p.1)
                lastCtrl = nil; lastQ = nil; x = p.0; y = p.1
            case UInt8(ascii: "Z"):
                out.append(.close); x = sx; y = sy; lastCtrl = nil; lastQ = nil
                // Z takes no numbers: what follows must be a command.
                cmd = 0
            default:
                throw fail("\(Character(Unicode.Scalar(cmd))) is not a path command")
            }
        }
        return out
    }

    /// An elliptical arc as cubic curves (SVG 1.1 §F.6.5: endpoint to centre
    /// parameterisation, then quarter-turn-or-less pieces).
    func arc(_ x1: Double, _ y1: Double, _ rxIn: Double, _ ryIn: Double, _ rotDeg: Double,
             _ large: Bool, _ sweep: Bool, _ x2: Double, _ y2: Double) -> [Seg] {
        if rxIn == 0 || ryIn == 0 || (x1 == x2 && y1 == y2) { return [.line(x2, y2)] }
        var rx = rxIn, ry = ryIn
        let phi = rotDeg * .pi / 180, cp = cos(phi), sp = sin(phi)
        let dx = (x1 - x2) / 2, dy = (y1 - y2) / 2
        let x1p = cp * dx + sp * dy, y1p = -sp * dx + cp * dy
        let lam = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry)
        if lam > 1 { rx *= lam.squareRoot(); ry *= lam.squareRoot() }
        let num = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p
        let den = rx * rx * y1p * y1p + ry * ry * x1p * x1p
        var co = (max(0, num) / den).squareRoot()
        if large == sweep { co = -co }
        let cxp = co * rx * y1p / ry, cyp = -co * ry * x1p / rx
        let cx = cp * cxp - sp * cyp + (x1 + x2) / 2, cy = sp * cxp + cp * cyp + (y1 + y2) / 2
        func ang(_ ux: Double, _ uy: Double, _ vx: Double, _ vy: Double) -> Double {
            let a = atan2(ux * vy - uy * vx, ux * vx + uy * vy)
            return a
        }
        let t1 = ang(1, 0, (x1p - cxp) / rx, (y1p - cyp) / ry)
        var dt = ang((x1p - cxp) / rx, (y1p - cyp) / ry, (-x1p - cxp) / rx, (-y1p - cyp) / ry)
        if !sweep && dt > 0 { dt -= 2 * .pi } else if sweep && dt < 0 { dt += 2 * .pi }
        let n = max(1, Int((abs(dt) / (.pi / 2)).rounded(.up)))
        let step = dt / Double(n), k = 4.0 / 3.0 * tan(step / 4)
        var out: [Seg] = []
        var t = t1
        func point(_ t: Double) -> (Double, Double) {
            (cx + rx * cos(t) * cp - ry * sin(t) * sp, cy + rx * cos(t) * sp + ry * sin(t) * cp)
        }
        func deriv(_ t: Double) -> (Double, Double) {
            (-rx * sin(t) * cp - ry * cos(t) * sp, -rx * sin(t) * sp + ry * cos(t) * cp)
        }
        for _ in 0..<n {
            let a = point(t), da = deriv(t), b = point(t + step), db = deriv(t + step)
            out.append(.curve(a.0 + k * da.0, a.1 + k * da.1, b.0 - k * db.0, b.1 - k * db.1, b.0, b.1))
            t += step
        }
        return out
    }
}
