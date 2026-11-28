// SPDX-License-Identifier: BSD-2-Clause
//
// Imported from ADE (AbyssBSD e329b0c2^, de/aquadraw/DrawList.swift),
// relicensed BSD-2-Clause by the owner. The model and the parser are ADE's;
// tokens are now named (checked against the theme when it is loaded, not
// against a compiled schema), and the runner is new: Painter.swift draws
// through CoreGraphics instead of cairo.
//
// DrawList: a widget's drawing as data (PHASE11.md P11.3, P11.4).
//
// PRODUCT §8.3: a theme is data, not code. Layer 2 — *how* a control is painted
// — is a **draw list**: a short sequence of declarative ops over a widget's
// rectangle, parameterised by the theme's tokens, its bounded parameters and
// the widget's state. The interpreter here is the only thing that turns one
// into pixels, and it cannot execute anything: no variables, no loops, no
// calls, no conditions beyond picking a state.
//
// A file holds any number of lists:
//
//   list button
//     rect 0 0 w h h/2                     the current shape: x y w h [radius [top|bottom]]
//     glow menuHighlight 8                  a blurred halo of the shape (cached)
//     fill vertical stops 0 buttonWhiteTop 1 buttonWhiteBottom
//     when pressed fill #000000/0.1         an op for some states only
//     bevel 1 #ffffff/0.4 #000000/0.6       top-left light, bottom-right shade
//     stroke controlBorder 1
//     text $label w/2 h/2 center color=buttonTextOnWhite
//   end
//
// Coordinates are the widget's own: 0 0 is its top-left, `w` and `h` its size.
// A cursor's list names its hotspot in its header — `list cursor.text hotspot
// w/2 h/2` — the one thing a list says that is not drawing (BACKLOG U.7).
//
// **Operands** are arithmetic in the manner of CSS `calc()`: numbers, `w`, `h`,
// `@metric` (a theme metric), `$param` (a theme parameter, or one the widget
// passes — a slider's thumb position), `textw(size)` (the label's width at a
// size), `min(a, b)`, `max(a, b)`, + - * / and parentheses — `w-h/2-3`,
// `(w-h)/2`, `min(w,h)*0.26`. That is the whole of it: there are no names a
// list can define, so a list is a formula, never a program (PHASE11 §6.5).
//
// **Colours** are a token name, `#rrggbb[/a]`, `rgb(r, g, b)` / `rgba(r, g, b, a)`
// in fractions, `$param` (a colour the widget
// passes — a traffic light's base), any of those with `/a` (alpha replaced),
// `mix(a, b, t)` (OKLCH, as theme.ini's), or `shift(c, d)` (d added to each of
// r g b, clamped — Aqua's "a touch darker when pressed"), or `fade(c, $p)`
// (alpha times a parameter — a sheet's dimming as it slides out).
//
// **Shapes:** `rect x y w h [radius [top|bottom|all]]`, `ellipse x y w h`,
// `circle cx cy r`, `arc cx cy r from to` (radians, clockwise from 3 o'clock),
// `path x y  x y | curve x1 y1 x2 y2 x y  … [close]`; `and SHAPE` adds a subpath to
// the current shape, so one fill or stroke covers both.
//
// **Paints:** a colour; `vertical stops …` (top to bottom of the current
// shape); `linear x0 y0 x1 y1 stops …`; `radial cx cy r stops …` or `radial
// x0 y0 r0 x1 y1 r1 stops …`; `conic cx cy r stops …` (cairo mesh patches,
// PHASE11 §4.1); `stripes angle w1 c1 w2 c2`; `noise seed alpha`. `stops` is
// followed by offset/colour pairs. `dots SPACING RADIUS COLOUR` is a dot grid.
//
// **Ops:** `fill PAINT`; `stroke PAINT WIDTH [round] [dash=on,off…]`; `bevel W LIGHT SHADE`;
// `innershadow COLOUR SIZE [EXTENT]`; `glow COLOUR RADIUS [STRENGTH]`;
// `shadow COLOUR DX DY BLUR` (the shape's cast shadow — an icon's, P11.8);
// `rules across FROM EVERY PAINT WIDTH` (hairlines across the shape, FROM
// its top, EVERY apart — a pinstripe); `rules slant FROM EVERY UNTIL PAINT
// WIDTH` (45° lines rising left to right — a progress bar's candy stripe);
// `text "…"|$label X Y [left|center|right] [baseline] [bold] [upper]
// [tracking=N] [size=S] [color=C] [placeholder=C] [ghost="…"] [ghostalpha=A]
// [role=interface|chrome|readout|mono] [halo=C] [halor=R]` (halo: a glow under
// the run, R its radius — a title's, an LCD's bloom);
// `push`, `pop`, `clip`; `move dx dy`, `rotate radians`, `scale sx sy` (for
// what follows, until the `pop` of an enclosing `push`). `pi` is an operand.
//
// **States:** `when a,b op…` runs the op when the widget has any of those
// states; `unless a op…` when it has none. The states are normal, hover,
// pressed, disabled, focused, selected, active.

import Foundation


#if canImport(Glibc)
import Glibc
#elseif canImport(Darwin)
import Darwin
#endif

// MARK: - The model

public struct DrawListError: Error, Equatable, Sendable, CustomStringConvertible {
    public let line: Int
    public let message: String
    public var description: String { "line \(line): \(message)" }
}

/// A widget's state, as a set. ADE's seven states, plus the ones Jaguar's
/// controls need: `default` (the pulsing default button), `inactive` (in a
/// window that is not key), `on` and `mixed` (checkboxes, radios), and
/// `graphite` (the Graphite variant).
public struct DrawState: OptionSet, Hashable, Sendable {
    public let rawValue: UInt16
    public init(rawValue: UInt16) { self.rawValue = rawValue }
    public static let hover    = DrawState(rawValue: 1 << 0)
    public static let pressed  = DrawState(rawValue: 1 << 1)
    public static let disabled = DrawState(rawValue: 1 << 2)
    public static let focused  = DrawState(rawValue: 1 << 3)
    public static let selected = DrawState(rawValue: 1 << 4)
    public static let active   = DrawState(rawValue: 1 << 5)
    public static let `default` = DrawState(rawValue: 1 << 6)
    public static let inactive = DrawState(rawValue: 1 << 7)
    public static let on       = DrawState(rawValue: 1 << 8)
    public static let mixed    = DrawState(rawValue: 1 << 9)
    public static let graphite = DrawState(rawValue: 1 << 10)
    public static let normal: DrawState = []

    static let names: [(String, DrawState)] = [
        ("normal", []), ("hover", .hover), ("pressed", .pressed), ("disabled", .disabled),
        ("focused", .focused), ("selected", .selected), ("active", .active), ("default", .default),
        ("inactive", .inactive), ("on", .on), ("mixed", .mixed), ("graphite", .graphite),
    ]

    public init(names: Set<String>) {
        var s = DrawState()
        for (n, v) in Self.names where names.contains(n) { s.insert(v) }
        self = s
    }
}

/// An operand: arithmetic over numbers, the widget's size, metrics,
/// parameters and the label's width.
// Only the recursive cases are indirect: a plain number must not cost a heap
// allocation (icon paths hold tens of thousands of them).
enum Operand: Equatable, Sendable {
    case number(Double)
    case width, height
    case metric(String)              // a theme metric, by name
    case parameter(String)
    indirect case textWidth(Operand, TextRole)   // size, role
    indirect case negate(Operand)
    indirect case binary(Operand, Character, Operand)
    indirect case minimum(Operand, Operand)
    indirect case maximum(Operand, Operand)
    indirect case floor(Operand)      // floor(x): whole pixels (Jaguar's slider ticks)
}

/// A colour, resolved when the list runs so a theme reload reaches it.
indirect enum ColorRef: Equatable, Sendable {
    case literal(Color)
    case token(String)               // a theme colour, by name
    case parameter(String)
    case alpha(ColorRef, Double)
    case shift(ColorRef, Double)
    case fade(ColorRef, String)      // alpha times a parameter — a sheet's dimming as it slides
    case mix(ColorRef, ColorRef, Double)
}

enum Paint: Sendable {
    case solid(ColorRef)
    case vertical([(Double, ColorRef)])
    case linear(Operand, Operand, Operand, Operand, [(Double, ColorRef)])
    case radial(Operand, Operand, Operand, Operand, Operand, Operand, [(Double, ColorRef)])
    case conic(Operand, Operand, Operand, [(Double, ColorRef)])
    case stripes(Double, Operand, ColorRef, Operand, ColorRef)
    case noise(UInt32, Double)
    case dots(Operand, Operand, ColorRef)   // spacing, radius, colour — a dot grid
}

enum Shape: Equatable, Sendable {
    enum Corners: Equatable, Sendable { case all, top, bottom }
    case rect(Operand, Operand, Operand, Operand, Operand?, Corners)
    case ellipse(Operand, Operand, Operand, Operand)
    case circle(Operand, Operand, Operand)
    case arc(Operand, Operand, Operand, Operand, Operand)   // cx cy r from to (radians, clockwise)
    case path([PathSegment], closed: Bool)
}

enum PathSegment: Equatable, Sendable {
    case move(Operand, Operand)
    case line(Operand, Operand)
    case curve(Operand, Operand, Operand, Operand, Operand, Operand)
    case arc(Operand, Operand, Operand, Operand, Operand)   // cx cy r from to: a line to its start, then the arc
}

enum TextAlign: Equatable, Sendable { case left, center, right }
enum RuleKind: Equatable, Sendable { case across, slant }

struct TextOp: Sendable {
    var content: String              // "\u{0}label" for $label
    var x: Operand, y: Operand
    var align = TextAlign.left
    var baseline = false
    var bold = false, upper = false
    var tracking = 0.0
    var size: Operand?
    var color = ColorRef.token("bodyText")
    var placeholder: ColorRef?
    var ghost: String?
    var ghostAlpha = 0.13
    var role = TextRole.interface
    var halo: ColorRef?              // a blurred glow under the run (P11.9)
    var haloRadius: Operand = .number(6)
}

enum Op: Sendable {
    case shape(Shape)
    case andShape(Shape)             // one more subpath in the current shape
    case fill(Paint)
    case stroke(Paint, Operand, round: Bool, dash: [Double])
    case bevel(Operand, ColorRef, ColorRef)
    case innerShadow(ColorRef, Operand, Operand?)
    case glow(ColorRef, Operand, Operand)
    case shadow(ColorRef, Operand, Operand, Operand)   // colour dx dy blur
    case rules(RuleKind, Operand, Operand, Operand?, Paint, Operand)
    case text(TextOp)
    case push, pop, clip
    case move(Operand, Operand)      // translate what follows
    case rotate(Operand)             // radians, clockwise
    case scale(Operand, Operand)
}

struct Step: Sendable {
    let line: Int
    let when: DrawState?     // any of these
    let unless: DrawState?   // none of these
    let op: Op
    /// `fill … evenodd` / `clip evenodd`: the even-odd rule instead of nonzero.
    var evenOdd = false
    /// `layer`, `endlayer` and `blend` are carried here rather than as `Op`
    /// cases, so code that switches over every op is unaffected. When set,
    /// `op` is a placeholder (`.push`) and is not run.
    var group: Group? = nil
}

/// Compositing groups:
///
///   layer [shadow COLOUR DX DY BLUR]   begin a transparency layer; what is
///                                      drawn until `endlayer` composites as
///                                      one, casting one shadow (offset in
///                                      widget space, y down)
///   endlayer
///   blend MODE                         normal sourceatop sourcein sourceout
///                                      destinationover multiply screen
///                                      overlay darken lighten plusLighter
///                                      copy clear; until the enclosing `pop`
enum Group: Sendable {
    case layer(shadow: (color: ColorRef, dx: Operand, dy: Operand, blur: Operand)?)
    case endLayer
    case blend(String)

    static let blendModes: Set<String> = ["normal", "sourceatop", "sourcein", "sourceout", "destinationover",
                                          "multiply", "screen", "overlay", "darken", "lighten", "plusLighter",
                                          "copy", "clear"]
}

public struct DrawList: Sendable {
    public let name: String
    let steps: [Step]
    /// A cursor's hotspot (BACKLOG U.7), from `list cursor.text hotspot w/2 h/2`:
    /// the point of the drawing that IS the pointer's position, in the list's
    /// own coordinates. With the drawing, so a theme that draws its arrow
    /// differently says where its tip is.
    var hotspot: (x: Operand, y: Operand)? = nil
}

/// A parsed draw-list file.
public struct DrawListFile: Sendable {
    public private(set) var lists: [String: DrawList]

    public init(parsing text: String) throws {
        lists = try DrawListParser.parse(text)
    }
    init(lists: [String: DrawList]) { self.lists = lists }

    public subscript(_ name: String) -> DrawList? { lists[name] }

    /// These lists, with `other`'s replacing any of the same name.
    public func merging(_ other: DrawListFile) -> DrawListFile {
        DrawListFile(lists: lists.merging(other.lists) { _, new in new })
    }
}

// MARK: - Parsing

enum DrawListParser {
    /// Split a line into words, keeping `"quoted strings"` and `(…)` groups
    /// whole, and dropping a trailing `# comment`.
    static func words(_ line: Substring) -> [String] {
        // Over UTF-8 bytes: every character the syntax cares about is ASCII,
        // and walking grapheme clusters made a theme of large icons slow to
        // load (PHASE1 P1.19). Quoted text may hold any UTF-8; it is copied
        // through as bytes.
        var out: [String] = []
        var cur: [UInt8] = []
        var depth = 0
        var quote = false
        func flush() { if !cur.isEmpty { out.append(String(decoding: cur, as: UTF8.self)); cur.removeAll(keepingCapacity: true) } }
        for b in line.utf8 {
            if quote {
                cur.append(b)
                if b == UInt8(ascii: "\"") { quote = false }
                continue
            }
            switch b {
            case UInt8(ascii: "\""): quote = true; cur.append(b)
            case UInt8(ascii: "("): depth += 1; cur.append(b)
            case UInt8(ascii: ")"): depth -= 1; cur.append(b)
            case UInt8(ascii: " "), UInt8(ascii: "\t"):
                if depth > 0 { cur.append(b) } else { flush() }
            default: cur.append(b)
            }
        }
        flush()
        // A comment is a word that begins with '#' and is not a colour.
        if let i = out.firstIndex(where: { $0.hasPrefix("#") && !isHexColor($0) }) {
            out.removeSubrange(i...)
        }
        return out
    }

    static func isHexColor(_ s: String) -> Bool {
        let body = s.dropFirst().split(separator: "/", maxSplits: 1)
        guard let h = body.first, h.count == 6, UInt32(h, radix: 16) != nil else { return false }
        return true
    }

    static func parse(_ text: String) throws -> [String: DrawList] {
        var lists: [String: DrawList] = [:]
        var current: (name: String, line: Int, steps: [Step], hotspot: (x: Operand, y: Operand)?)?
        for (i, raw) in text.split(separator: "\n", omittingEmptySubsequences: false).enumerated() {
            let n = i + 1
            var w = words(raw)
            if w.isEmpty { continue }
            // words() keeps a (…) group whole, so an unclosed one has swallowed
            // the rest of the line — say that, not whatever it looks like now.
            if let open = w.first(where: { word in
                var depth = 0
                for b in word.utf8 { if b == UInt8(ascii: "(") { depth += 1 } else if b == UInt8(ascii: ")") { depth -= 1 } }
                return depth != 0
            }) {
                throw DrawListError(line: n, message: "\(open): a ( is not closed")
            }
            if w[0] == "list" {
                guard current == nil else { throw DrawListError(line: n, message: "list inside list \(current!.name) (missing end?)") }
                guard w.count == 2 || (w.count == 5 && w[2] == "hotspot") else {
                    throw DrawListError(line: n, message: "want: list <name> [hotspot <x> <y>]")
                }
                guard lists[w[1]] == nil else { throw DrawListError(line: n, message: "a second list called \(w[1])") }
                let hot = w.count == 5 ? (x: try operand(w[3], line: n), y: try operand(w[4], line: n)) : nil
                current = (w[1], n, [], hot)
                continue
            }
            if w[0] == "end" {
                guard let c = current else { throw DrawListError(line: n, message: "end with no list") }
                lists[c.name] = DrawList(name: c.name, steps: c.steps, hotspot: c.hotspot)
                current = nil
                continue
            }
            guard current != nil else { throw DrawListError(line: n, message: "\(w[0]) outside a list") }
            var when: DrawState?, unless: DrawState?
            if w[0] == "when" || w[0] == "unless" {
                guard w.count >= 3 else { throw DrawListError(line: n, message: "\(w[0]) wants states and an op") }
                let st = try states(w[1], line: n)
                if w[0] == "when" { when = st } else { unless = st }
                w.removeFirst(2)
            }
            // A trailing `evenodd` on fill or clip picks the even-odd rule.
            var evenOdd = false
            if (w[0] == "fill" || w[0] == "clip"), w.count >= 2, w.last == "evenodd" {
                evenOdd = true
                w.removeLast()
            }
            if let g = try group(w, line: n) {
                current!.steps.append(Step(line: n, when: when, unless: unless, op: .push, group: g))
                continue
            }
            let op = try parseOp(w, line: n)
            current!.steps.append(Step(line: n, when: when, unless: unless, op: op, evenOdd: evenOdd))
        }
        if let c = current { throw DrawListError(line: c.line, message: "list \(c.name) has no end") }
        return lists
    }

    /// `layer …`, `endlayer`, `blend MODE`; nil for any other op.
    static func group(_ w: [String], line: Int) throws -> Group? {
        switch w[0] {
        case "endlayer":
            guard w.count == 1 else { throw DrawListError(line: line, message: "endlayer takes nothing") }
            return .endLayer
        case "layer":
            if w.count == 1 { return .layer(shadow: nil) }
            guard w.count == 6, w[1] == "shadow" else {
                throw DrawListError(line: line, message: "want: layer [shadow COLOUR DX DY BLUR]")
            }
            return .layer(shadow: (try color(w[2], line: line), try operand(w[3], line: line),
                                   try operand(w[4], line: line), try operand(w[5], line: line)))
        case "blend":
            guard w.count == 2, Group.blendModes.contains(w[1]) else {
                throw DrawListError(line: line, message: "want: blend \(Group.blendModes.sorted().joined(separator: "|"))")
            }
            return .blend(w[1])
        default: return nil
        }
    }

    static func states(_ s: String, line: Int) throws -> DrawState {
        var out: DrawState = []
        for name in s.split(separator: ",") {
            guard let st = DrawState.names.first(where: { $0.0 == name })?.1 else {
                throw DrawListError(line: line, message: "\(name) is not a state (normal hover pressed disabled focused selected active)")
            }
            out.formUnion(st)
        }
        return out
    }

    // MARK: operands

    /// `calc()`-style arithmetic, recursive descent: + - bind looser than * /,
    /// both left to right — the order Swift evaluates the same expression in,
    /// which is what lets a list reproduce a Swift recipe to the bit.
    static func operand(_ s: String, line: Int) throws -> Operand {
        // Most operands are plain numbers (icon paths are thousands of them):
        // read those directly instead of through the expression grammar.
        if let f = s.utf8.first, f == UInt8(ascii: "-") || f == UInt8(ascii: ".") || (f >= 48 && f <= 57),
           s.utf8.allSatisfy({ ($0 >= 48 && $0 <= 57) || $0 == UInt8(ascii: ".") || $0 == UInt8(ascii: "-") }),
           let d = Double(s) {
            return .number(d)
        }
        // svg2dl writes coordinates as fractions of the rect, `w*0.25` and
        // `h*0.5`: read those directly too.
        let u = Array(s.utf8)
        if u.count > 2, (u[0] == UInt8(ascii: "w") || u[0] == UInt8(ascii: "h")), u[1] == UInt8(ascii: "*"),
           u[2...].allSatisfy({ ($0 >= 48 && $0 <= 57) || $0 == UInt8(ascii: ".") || $0 == UInt8(ascii: "-") }),
           let d = Double(String(decoding: u[2...], as: UTF8.self)) {
            return .binary(u[0] == UInt8(ascii: "w") ? .width : .height, "*", .number(d))
        }
        var p = ExprParser(chars: Array(s), line: line, source: s)
        let e = try p.expression()
        guard p.i == p.chars.count else { throw p.fail("unexpected \(String(p.chars[p.i...]))") }
        return e
    }

    struct ExprParser {
        let chars: [Character]
        var i = 0
        let line: Int
        let source: String
        init(chars: [Character], line: Int, source: String) { self.chars = chars; self.line = line; self.source = source }

        func fail(_ why: String) -> DrawListError {
            DrawListError(line: line, message: "\(source): \(why)")
        }
        var peek: Character? { i < chars.count ? chars[i] : nil }

        mutating func expression() throws -> Operand {
            var l = try term()
            while let c = peek, c == "+" || c == "-" { i += 1; l = .binary(l, c, try term()) }
            return l
        }
        mutating func term() throws -> Operand {
            var l = try factor()
            while let c = peek, c == "*" || c == "/" { i += 1; l = .binary(l, c, try factor()) }
            return l
        }
        mutating func factor() throws -> Operand {
            guard let c = peek else { throw fail("an operand is missing") }
            if c == "-" { i += 1; return .negate(try factor()) }
            if c == "(" {
                i += 1
                let e = try expression()
                guard peek == ")" else { throw fail("a ( is not closed") }
                i += 1
                return e
            }
            if c.isNumber || c == "." {
                let start = i
                while let d = peek, d.isNumber || d == "." { i += 1 }
                guard let v = Double(String(chars[start..<i])) else { throw fail("\(String(chars[start..<i])) is not a number") }
                return .number(v)
            }
            if c == "@" || c == "$" {
                i += 1
                let name = identifier(dotted: c == "@")   // @finder.rowHeight
                guard !name.isEmpty else { throw fail("\(c) wants a name") }
                if c == "$" { return .parameter(name) }
                // Checked against the theme when the theme is loaded.
                return .metric(name)
            }
            let name = identifier()
            switch name {
            case "w": return .width
            case "h": return .height
            case "pi": return .number(Double.pi)
            case "min", "max", "textw", "floor":
                guard peek == "(" else { throw fail("\(name) wants (…)") }
                i += 1
                let a = try expression()
                if name == "floor" {
                    guard peek == ")" else { throw fail("want floor(x)") }
                    i += 1
                    return .floor(a)
                }
                if name == "textw" {
                    // textw(size) or textw(size, role): measured as it is drawn.
                    var role = TextRole.interface
                    if peek == "," {
                        i += 1
                        while peek == " " { i += 1 }
                        let rn = identifier()
                        guard let r = TextRole(rawValue: rn) else {
                            throw fail("\(rn) is not a role (interface chrome readout mono)")
                        }
                        role = r
                    }
                    guard peek == ")" else { throw fail("want textw(size) or textw(size, role)") }
                    i += 1
                    return .textWidth(a, role)
                }
                guard peek == "," else { throw fail("\(name) wants two operands") }
                i += 1
                while peek == " " { i += 1 }
                let b = try expression()
                guard peek == ")" else { throw fail("\(name) wants two operands") }
                i += 1
                return name == "min" ? .minimum(a, b) : .maximum(a, b)
            case "": throw fail("\(c) is not an operand (a number, w, h, @metric, $parameter, textw, min, max or floor)")
            default: throw fail("\(name) is not an operand (a number, w, h, @metric, $parameter, textw, min, max or floor)")
            }
        }
        mutating func identifier(dotted: Bool = false) -> String {
            let start = i
            while let d = peek, d.isLetter || d.isNumber || d == "_" || (dotted && d == ".") { i += 1 }
            return String(chars[start..<i])
        }
    }

    // MARK: colours

    static func color(_ s: String, line: Int) throws -> ColorRef {
        func fn(_ name: String) -> [String]? {
            guard s.hasPrefix(name + "("), s.hasSuffix(")") else { return nil }
            return s.dropFirst(name.count + 1).dropLast().split(separator: ",").map { String($0).trimmingCharacters(in: .whitespaces) }
        }
        if let args = fn("mix") {
            guard args.count == 3, let t = Double(args[2]), t >= 0, t <= 1 else {
                throw DrawListError(line: line, message: "\(s): want mix(colour, colour, 0…1)")
            }
            return .mix(try color(args[0], line: line), try color(args[1], line: line), t)
        }
        if let args = fn("shift") {
            guard args.count == 2, let d = Double(args[1]), d >= -1, d <= 1 else {
                throw DrawListError(line: line, message: "\(s): want shift(colour, -1…1)")
            }
            return .shift(try color(args[0], line: line), d)
        }
        if let args = fn("rgb") ?? fn("rgba") {
            let f = args.compactMap { Double($0) }
            guard f.count == args.count, f.count == (s.hasPrefix("rgba(") ? 4 : 3),
                  f.allSatisfy({ $0 >= 0 && $0 <= 1 }) else {
                throw DrawListError(line: line, message: "\(s): want rgb(r, g, b) or rgba(r, g, b, a), each 0…1")
            }
            return .literal(Color(f[0], f[1], f[2], f.count == 4 ? f[3] : 1))
        }
        if let args = fn("fade") {
            guard args.count == 2, args[1].hasPrefix("$"), args[1].count > 1 else {
                throw DrawListError(line: line, message: "\(s): want fade(colour, $parameter)")
            }
            return .fade(try color(args[0], line: line), String(args[1].dropFirst()))
        }
        if s.hasPrefix("#") {
            guard let c = Color.parse(s, lookup: { _ in nil }) else {
                throw DrawListError(line: line, message: "\(s) is not a colour")
            }
            return .literal(c)
        }
        // name or $name, optionally /alpha
        var name = Substring(s), alpha: Double?
        if let slash = s.firstIndex(of: "/") {
            name = s[..<slash]
            guard let a = Double(s[s.index(after: slash)...]), a >= 0, a <= 1 else {
                throw DrawListError(line: line, message: "\(s): the alpha after / wants 0…1")
            }
            alpha = a
        }
        let base: ColorRef
        if name.hasPrefix("$"), name.count > 1 {
            base = .parameter(String(name.dropFirst()))
        } else if let f = name.unicodeScalars.first, CharacterSet.letters.contains(f),
                  name.unicodeScalars.allSatisfy({ CharacterSet.alphanumerics.contains($0) || $0 == "." }) {
            // A token name; the theme loader refuses one the theme does not define.
            base = .token(String(name))
        } else {
            throw DrawListError(line: line, message: "\(name) is not a colour token")
        }
        return alpha.map { .alpha(base, $0) } ?? base
    }

    static func stops(_ w: ArraySlice<String>, line: Int) throws -> [(Double, ColorRef)] {
        guard w.first == "stops" else { throw DrawListError(line: line, message: "want: stops <offset> <colour> …") }
        let pairs = Array(w.dropFirst())
        guard pairs.count >= 4, pairs.count % 2 == 0 else {
            throw DrawListError(line: line, message: "stops wants at least two offset/colour pairs")
        }
        return try stride(from: 0, to: pairs.count, by: 2).map { i in
            guard let off = Double(pairs[i]), off >= 0, off <= 1 else {
                throw DrawListError(line: line, message: "\(pairs[i]) is not a stop offset (0…1)")
            }
            return (off, try color(pairs[i + 1], line: line))
        }
    }

    // MARK: paints

    /// A paint at the head of `w`, and how many words it took. A gradient's
    /// stops run to the end of `w`, so a caller with words after a paint hands
    /// over only the paint's.
    static func paint(_ w: ArraySlice<String>, line: Int) throws -> (Paint, Int) {
        guard let head = w.first else { throw DrawListError(line: line, message: "want a paint") }
        let a = Array(w)
        func need(_ k: Int) throws { if a.count < k { throw DrawListError(line: line, message: "\(head) wants \(k - 1) arguments") } }
        let stopsAt = a.firstIndex(of: "stops")
        switch head {
        case "vertical":
            guard stopsAt == 1 else { throw DrawListError(line: line, message: "want: vertical stops …") }
            return (.vertical(try stops(w.dropFirst(1), line: line)), a.count)
        case "linear":
            guard stopsAt == 5 else { throw DrawListError(line: line, message: "want: linear x0 y0 x1 y1 stops …") }
            let st = try stops(w.dropFirst(5), line: line)
            return (.linear(try operand(a[1], line: line), try operand(a[2], line: line),
                            try operand(a[3], line: line), try operand(a[4], line: line), st), a.count)
        case "radial":
            if stopsAt == 4 {
                let st = try stops(w.dropFirst(4), line: line)
                let cx = try operand(a[1], line: line), cy = try operand(a[2], line: line)
                return (.radial(cx, cy, .number(0), cx, cy, try operand(a[3], line: line), st), a.count)
            }
            guard stopsAt == 7 else { throw DrawListError(line: line, message: "want: radial cx cy r stops … or radial x0 y0 r0 x1 y1 r1 stops …") }
            let o = try (1...6).map { try operand(a[$0], line: line) }
            return (.radial(o[0], o[1], o[2], o[3], o[4], o[5], try stops(w.dropFirst(7), line: line)), a.count)
        case "conic":
            guard stopsAt == 4 else { throw DrawListError(line: line, message: "want: conic cx cy r stops …") }
            let st = try stops(w.dropFirst(4), line: line)
            return (.conic(try operand(a[1], line: line), try operand(a[2], line: line), try operand(a[3], line: line), st), a.count)
        case "stripes":
            try need(6)
            guard let ang = Double(a[1]) else { throw DrawListError(line: line, message: "stripes wants an angle in degrees") }
            return (.stripes(ang, try operand(a[2], line: line), try color(a[3], line: line),
                             try operand(a[4], line: line), try color(a[5], line: line)), 6)
        case "dots":
            try need(4)
            return (.dots(try operand(a[1], line: line), try operand(a[2], line: line), try color(a[3], line: line)), 4)
        case "noise":
            try need(3)
            guard let seed = UInt32(a[1]), let al = Double(a[2]), al >= 0, al <= 1 else {
                throw DrawListError(line: line, message: "noise wants a seed and an alpha 0…1")
            }
            return (.noise(seed, al), 3)
        default:
            return (.solid(try color(head, line: line)), 1)
        }
    }

    // MARK: ops

    static func parseOp(_ w: [String], line: Int) throws -> Op {
        if w[0] == "and" {
            guard w.count >= 2, case .shape(let sh) = try parseOp(Array(w.dropFirst()), line: line) else {
                throw DrawListError(line: line, message: "and wants a shape (rect ellipse circle path)")
            }
            return .andShape(sh)
        }
        let name = w[0]
        let args = Array(w.dropFirst())
        func o(_ i: Int) throws -> Operand { try operand(args[i], line: line) }
        switch name {
        case "rect":
            guard args.count >= 4, args.count <= 6 else { throw DrawListError(line: line, message: "want: rect x y w h [radius [top|bottom]]") }
            var corners = Shape.Corners.all
            if args.count == 6 {
                switch args[5] {
                case "top": corners = .top
                case "bottom": corners = .bottom
                case "all": corners = .all
                default: throw DrawListError(line: line, message: "\(args[5]) is not top, bottom or all")
                }
            }
            return .shape(.rect(try o(0), try o(1), try o(2), try o(3), args.count >= 5 ? try o(4) : nil, corners))
        case "ellipse":
            guard args.count == 4 else { throw DrawListError(line: line, message: "want: ellipse x y w h") }
            return .shape(.ellipse(try o(0), try o(1), try o(2), try o(3)))
        case "circle":
            guard args.count == 3 else { throw DrawListError(line: line, message: "want: circle cx cy r") }
            return .shape(.circle(try o(0), try o(1), try o(2)))
        case "arc":
            guard args.count == 5 else { throw DrawListError(line: line, message: "want: arc cx cy r from to") }
            return .shape(.arc(try o(0), try o(1), try o(2), try o(3), try o(4)))
        case "path":
            let closed = args.last == "close"
            let a = closed ? Array(args.dropLast()) : args
            let usage = "want: path x y, then x y, curve x1 y1 x2 y2 x y or arc cx cy r from to …, [close]"
            var segs: [PathSegment] = [], i = 0
            while i < a.count {
                if a[i] == "arc" {
                    guard i + 6 <= a.count else { throw DrawListError(line: line, message: usage) }
                    let o = try (1...5).map { try operand(a[i + $0], line: line) }
                    segs.append(.arc(o[0], o[1], o[2], o[3], o[4])); i += 6
                } else if a[i] == "curve" {
                    guard !segs.isEmpty, i + 7 <= a.count else {
                        throw DrawListError(line: line, message: usage)
                    }
                    let o = try (1...6).map { try operand(a[i + $0], line: line) }
                    segs.append(.curve(o[0], o[1], o[2], o[3], o[4], o[5])); i += 7
                } else {
                    guard i + 1 < a.count else { throw DrawListError(line: line, message: usage) }
                    let x = try operand(a[i], line: line), y = try operand(a[i + 1], line: line)
                    segs.append(segs.isEmpty ? .move(x, y) : .line(x, y)); i += 2
                }
            }
            guard segs.count >= 2 || segs.contains(where: { if case .arc = $0 { return true }; return false })
            else { throw DrawListError(line: line, message: usage) }
            return .shape(.path(segs, closed: closed))
        case "fill":
            let (p, used) = try paint(args[...], line: line)
            guard used == args.count else { throw DrawListError(line: line, message: "fill: unexpected \(args[used...].joined(separator: " "))") }
            return .fill(p)
        case "stroke":
            var a = args, round = false, dash: [Double] = []
            while let last = a.last, last == "round" || last.hasPrefix("dash=") {
                if last == "round" { round = true } else {
                    let d = last.dropFirst(5).split(separator: ",").compactMap { Double($0) }
                    guard !d.isEmpty, d.allSatisfy({ $0 >= 0 }), d.contains(where: { $0 > 0 }) else {
                        throw DrawListError(line: line, message: "\(last): want dash=on,off,… in pixels")
                    }
                    dash = d
                }
                a.removeLast()
            }
            guard a.count >= 2 else { throw DrawListError(line: line, message: "want: stroke <paint> <width> [round] [dash=on,off]") }
            let (p, used) = try paint(a.dropLast(), line: line)
            guard used == a.count - 1 else { throw DrawListError(line: line, message: "stroke: unexpected arguments") }
            return .stroke(p, try operand(a.last!, line: line), round: round, dash: dash)
        case "bevel":
            guard args.count == 3 else { throw DrawListError(line: line, message: "want: bevel <width> <light> <shade>") }
            return .bevel(try o(0), try color(args[1], line: line), try color(args[2], line: line))
        case "innershadow":
            guard args.count == 2 || args.count == 3 else { throw DrawListError(line: line, message: "want: innershadow <colour> <size> [extent]") }
            return .innerShadow(try color(args[0], line: line), try o(1), args.count == 3 ? try o(2) : nil)
        case "glow":
            guard args.count == 2 || args.count == 3 else { throw DrawListError(line: line, message: "want: glow <colour> <radius> [strength]") }
            if args.count == 3, let s = Double(args[2]), s < 0 || s > 4 {
                throw DrawListError(line: line, message: "glow strength wants 0…4")
            }
            return .glow(try color(args[0], line: line), try o(1), args.count == 3 ? try o(2) : .number(1))
        case "shadow":
            guard args.count == 4 else { throw DrawListError(line: line, message: "want: shadow <colour> <dx> <dy> <blur>") }
            return .shadow(try color(args[0], line: line), try o(1), try o(2), try o(3))
        case "rules":
            guard let kind = args.first, kind == "across" || kind == "slant" else {
                throw DrawListError(line: line, message: "want: rules across FROM EVERY PAINT WIDTH, or rules slant FROM EVERY UNTIL PAINT WIDTH")
            }
            let fixed = kind == "across" ? 3 : 4       // kind + operands before the paint
            guard args.count >= fixed + 2 else { throw DrawListError(line: line, message: "rules \(kind) wants a paint and a width") }
            let (p, used) = try paint(args[fixed..<(args.count - 1)], line: line)
            guard fixed + used == args.count - 1 else { throw DrawListError(line: line, message: "rules: unexpected arguments") }
            return .rules(kind == "across" ? .across : .slant, try o(1), try o(2),
                          kind == "slant" ? try o(3) : nil, p, try operand(args.last!, line: line))
        case "text":
            guard args.count >= 3 else { throw DrawListError(line: line, message: "want: text <\"string\"|$label> x y [options]") }
            let content: String
            if args[0].hasPrefix("\""), args[0].hasSuffix("\""), args[0].count >= 2 {
                content = String(args[0].dropFirst().dropLast())
            } else if args[0] == "$label" {
                content = "\u{0}label"
            } else {
                throw DrawListError(line: line, message: "text wants a \"quoted string\" or $label")
            }
            var t = TextOp(content: content, x: try o(1), y: try o(2))
            for opt in args.dropFirst(3) {
                switch opt {
                case "left": t.align = .left
                case "center": t.align = .center
                case "right": t.align = .right
                case "baseline": t.baseline = true
                case "bold": t.bold = true
                case "upper": t.upper = true
                default:
                    guard let eq = opt.firstIndex(of: "=") else { throw DrawListError(line: line, message: "\(opt) is not a text option") }
                    let k = String(opt[..<eq]), v = String(opt[opt.index(after: eq)...])
                    switch k {
                    case "tracking": guard let n = Double(v) else { throw DrawListError(line: line, message: "tracking wants a number") }; t.tracking = n
                    case "size": t.size = try operand(v, line: line)
                    case "color": t.color = try color(v, line: line)
                    case "placeholder": t.placeholder = try color(v, line: line)
                    case "ghost":
                        if v == "eights" { t.ghost = "\u{0}eights"; break }
                        guard v.hasPrefix("\""), v.hasSuffix("\""), v.count >= 2 else { throw DrawListError(line: line, message: "ghost wants a \"quoted string\" or eights") }
                        t.ghost = String(v.dropFirst().dropLast())
                    case "ghostalpha": guard let a = Double(v), a >= 0, a <= 1 else { throw DrawListError(line: line, message: "ghostalpha wants 0…1") }; t.ghostAlpha = a
                    case "halo": t.halo = try color(v, line: line)
                    case "halor": t.haloRadius = try operand(v, line: line)
                    case "role":
                        guard let r = TextRole(rawValue: v) else {
                            throw DrawListError(line: line, message: "\(v) is not a role (interface chrome readout mono)")
                        }
                        t.role = r
                    default: throw DrawListError(line: line, message: "\(k) is not a text option")
                    }
                }
            }
            return .text(t)
        case "move":
            guard args.count == 2 else { throw DrawListError(line: line, message: "want: move dx dy") }
            return .move(try o(0), try o(1))
        case "rotate":
            guard args.count == 1 else { throw DrawListError(line: line, message: "want: rotate radians") }
            return .rotate(try o(0))
        case "scale":
            guard args.count == 2 else { throw DrawListError(line: line, message: "want: scale sx sy") }
            return .scale(try o(0), try o(1))
        case "push": return .push
        case "pop": return .pop
        case "clip": return .clip
        default:
            throw DrawListError(line: line, message: "\(name) is not an op (rect ellipse circle arc path fill stroke bevel innershadow glow shadow rules text push pop clip move rotate scale)")
        }
    }
}

